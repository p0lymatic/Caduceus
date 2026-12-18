use crate::config::HermesInstance;
use crate::state::{BackendEvent, ConnectionStatus, UiCommand};
use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

static ACP_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_acp_id() -> u64 {
    ACP_SEQ.fetch_add(1, Ordering::Relaxed)
}

pub async fn run_acp_backend(
    instance: &HermesInstance,
    debug_ws: bool,
    ui_rx: &async_channel::Receiver<UiCommand>,
    ev_tx: &async_channel::Sender<BackendEvent>,
) -> Option<crate::config::Config> {
    let cmd_str = instance.acp_command.trim();
    if cmd_str.is_empty() {
        let _ = ev_tx
            .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                "Не указана команда ACP".to_string(),
            )))
            .await;
        while let Ok(cmd) = ui_rx.recv().await {
            if let UiCommand::Reconnect(cfg) = cmd {
                return Some(cfg);
            }
        }
        return None;
    }

    let mut command = Command::new(cmd_str);
    command
        .args(&instance.acp_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(err) => {
            let _ = ev_tx
                .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                    format!("ACP spawn: {err}"),
                )))
                .await;
            return None;
        }
    };

    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let mut lines = BufReader::new(stdout).lines();

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": next_acp_id(),
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": {}
        }
    });
    let mut init_line = serde_json::to_string(&init_req).unwrap_or_default();
    init_line.push('\n');
    if stdin.write_all(init_line.as_bytes()).await.is_err() {
        return None;
    }

    let _ = ev_tx
        .send(BackendEvent::ConnectionChanged(ConnectionStatus::Connected))
        .await;

    let mut active_session_id = "acp-default".to_string();
    let _ = ev_tx
        .send(BackendEvent::SessionCreated {
            live_id: active_session_id.clone(),
            stored_id: active_session_id.clone(),
            title: instance.name.clone(),
            for_spotlight: false,
            execution_generation: 0,
        })
        .await;

    let new_sess_id = next_acp_id();
    let new_sess_req = json!({
        "jsonrpc": "2.0",
        "id": new_sess_id,
        "method": "session/new",
        "params": {
            "cwd": std::env::current_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "/home".to_string()),
            "mcpServers": []
        }
    });
    let mut new_sess_line = serde_json::to_string(&new_sess_req).unwrap_or_default();
    new_sess_line.push('\n');
    let _ = stdin.write_all(new_sess_line.as_bytes()).await;

    let mut prompt_rpc_id: Option<u64> = None;

    loop {
        tokio::select! {
            line_res = lines.next_line() => {
                match line_res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if debug_ws {
                            eprintln!("[ACP <-] {trimmed}");
                        }
                        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                            continue;
                        };
                        if val.get("id").and_then(|v| v.as_u64()) == Some(new_sess_id) {
                            if let Some(sid) = val.get("result").and_then(|r| r.get("sessionId")).and_then(|v| v.as_str()) {
                                active_session_id = sid.to_string();
                            }
                            continue;
                        }
                        if let Some(pid) = prompt_rpc_id {
                            if val.get("id").and_then(|v| v.as_u64()) == Some(pid) {
                                prompt_rpc_id = None;
                                let _ = ev_tx.send(BackendEvent::MessageComplete {
                                    session_id: active_session_id.clone(),
                                    text: String::new(),
                                    status: "complete".to_string(),
                                    error: val.get("error").and_then(|e| e.get("message")).and_then(|v| v.as_str()).map(|s| s.to_string()),
                                }).await;
                                continue;
                            }
                        }
                        if val.get("method").and_then(|v| v.as_str()) == Some("session/update") {
                            let params = val.get("params").cloned().unwrap_or(Value::Null);
                            let update = params.get("update").cloned().unwrap_or(Value::Null);
                            let kind = update.get("sessionUpdate").and_then(|v| v.as_str()).unwrap_or("");
                            match kind {
                                "agent_message_chunk" => {
                                    if let Some(text) = update.get("content").and_then(|c| c.get("text")).and_then(|v| v.as_str()) {
                                        let _ = ev_tx.send(BackendEvent::MessageDelta {
                                            session_id: active_session_id.clone(),
                                            text: Some(text.to_string()),
                                        }).await;
                                    }
                                }
                                "agent_thought_chunk" => {
                                    if let Some(text) = update.get("content").and_then(|c| c.get("text")).and_then(|v| v.as_str()) {
                                        let _ = ev_tx.send(BackendEvent::ReasoningDelta {
                                            session_id: active_session_id.clone(),
                                            text: text.to_string(),
                                        }).await;
                                    }
                                }
                                "tool_call" => {
                                    let tool_id = update.get("toolCallId").and_then(|v| v.as_str()).unwrap_or("tool").to_string();
                                    let name = update.get("title").or_else(|| update.get("kind")).and_then(|v| v.as_str()).unwrap_or("tool").to_string();
                                    let _ = ev_tx.send(BackendEvent::ToolStart {
                                        session_id: active_session_id.clone(),
                                        tool_id,
                                        name,
                                        args_text: String::new(),
                                    }).await;
                                }
                                "tool_call_update" => {
                                    let status = update.get("status").and_then(|v| v.as_str()).unwrap_or("");
                                    if status == "completed" || status == "failed" {
                                        let tool_id = update.get("toolCallId").and_then(|v| v.as_str()).unwrap_or("tool").to_string();
                                        let name = update.get("title").and_then(|v| v.as_str()).unwrap_or("tool").to_string();
                                        let _ = ev_tx.send(BackendEvent::ToolComplete {
                                            session_id: active_session_id.clone(),
                                            tool_id,
                                            name,
                                            result_text: String::new(),
                                            is_error: status == "failed",
                                            duration_s: None,
                                        }).await;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Ok(None) | Err(_) => {
                        let _ = child.kill().await;
                        return None;
                    }
                }
            }
            cmd_res = ui_rx.recv() => {
                match cmd_res {
                    Ok(UiCommand::Reconnect(cfg)) => {
                        let _ = child.kill().await;
                        return Some(cfg);
                    }
                    Ok(UiCommand::SubmitPrompt { text, .. }) => {
                        let id = next_acp_id();
                        prompt_rpc_id = Some(id);
                        let _ = ev_tx.send(BackendEvent::MessageStart { turn_id: None, notice: None, session_id: active_session_id.clone() }).await;
                        let req = json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "method": "session/prompt",
                            "params": {
                                "sessionId": active_session_id,
                                "prompt": [{ "type": "text", "text": text }]
                            }
                        });
                        let mut line = serde_json::to_string(&req).unwrap_or_default();
                        line.push('\n');
                        let _ = stdin.write_all(line.as_bytes()).await;
                    }
                    Ok(UiCommand::Interrupt { .. }) => {
                        let notif = json!({
                            "jsonrpc": "2.0",
                            "method": "session/cancel",
                            "params": { "sessionId": active_session_id }
                        });
                        let mut line = serde_json::to_string(&notif).unwrap_or_default();
                        line.push('\n');
                        let _ = stdin.write_all(line.as_bytes()).await;
                    }
                    Ok(_) => {}
                    Err(_) => {
                        let _ = child.kill().await;
                        return None;
                    }
                }
            }
        }
    }
}
