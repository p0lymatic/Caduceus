use crate::config::HermesInstance;
use crate::state::{
    BackendEvent, ConnectionStatus, ToolPhase, ToolStatus, ToolUpdate, TurnStamp, UiCommand,
};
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

    let mut active_session_id: Option<String> = None;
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
                        let response_id = val.get("id").and_then(Value::as_u64);
                        if response_id == Some(new_sess_id) {
                            let sid = val["result"]["sessionId"].as_str().filter(|s| !s.is_empty());
                            let Some(sid) = sid else {
                                let error = val["error"]["message"].as_str().unwrap_or("ACP session/new returned no session ID");
                                let _ = ev_tx.send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(error.into()))).await;
                                let _ = child.kill().await;
                                return None;
                            };
                            if active_session_id.is_none() {
                                let _ = ev_tx.send(BackendEvent::ConnectionChanged(ConnectionStatus::Connected)).await;
                                let _ = ev_tx.send(BackendEvent::SessionCreated {
                                    owner: None,
                                    live_id: sid.into(),
                                    stored_id: sid.into(),
                                    title: instance.name.clone(),
                                    for_spotlight: false,
                                    execution_generation: 0,
                                }).await;
                                active_session_id = Some(sid.into());
                            }
                            continue;
                        }
                        if let (Some(sid), Some(pid)) = (active_session_id.as_deref(), prompt_rpc_id) {
                            if response_id == Some(pid) {
                                if let Some(event) = prompt_end(sid, pid, &val) {
                                    prompt_rpc_id = None;
                                    let _ = ev_tx.send(event).await;
                                }
                            } else if let Some(event) = update_event(sid, pid, &val) {
                                let _ = ev_tx.send(event).await;
                            }
                        }
                    }
                    Ok(None) | Err(_) => {
                        if active_session_id.is_some() {
                            let _ = ev_tx.send(BackendEvent::ConnectionChanged(ConnectionStatus::Disconnected)).await;
                        }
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
                        let Some(sid) = active_session_id.as_deref().filter(|_| prompt_rpc_id.is_none()) else { continue; };
                        let id = next_acp_id();
                        prompt_rpc_id = Some(id);
                        let _ = ev_tx.send(BackendEvent::MessageStart {
                            turn: acp_turn(id), notice: None, session_id: sid.to_owned()
                        }).await;
                        let req = json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "method": "session/prompt",
                            "params": {
                                "sessionId": sid,
                                "prompt": [{ "type": "text", "text": text }]
                            }
                        });
                        let mut line = serde_json::to_string(&req).unwrap_or_default();
                        line.push('\n');
                        let _ = stdin.write_all(line.as_bytes()).await;
                    }
                    Ok(UiCommand::Interrupt { live_session_id, .. }) => {
                        let Some(sid) = active_session_id.as_deref().filter(|s| *s == live_session_id && prompt_rpc_id.is_some())
                            else { continue; };
                        let notif = json!({
                            "jsonrpc": "2.0",
                            "method": "session/cancel",
                            "params": { "sessionId": sid }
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

fn acp_turn(prompt: u64) -> TurnStamp {
    TurnStamp {
        id: Some(format!("acp:{prompt}")),
        ..Default::default()
    }
}

fn prompt_end(sid: &str, pid: u64, response: &Value) -> Option<BackendEvent> {
    let terminal = matches!(
        response["result"]["stopReason"].as_str(),
        Some("end_turn" | "max_tokens" | "max_turn_requests" | "refusal" | "cancelled")
    );
    let error = response["error"]["message"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if !terminal && error.is_none() {
        return None;
    }
    Some(BackendEvent::MessageComplete {
        session_id: sid.into(),
        turn: acp_turn(pid),
        text: String::new(),
        error,
        error_surface: None,
    })
}

fn update_event(sid: &str, pid: u64, frame: &Value) -> Option<BackendEvent> {
    let params = &frame["params"];
    if frame["method"] != "session/update" || params["sessionId"].as_str() != Some(sid) {
        return None;
    }
    let update = &params["update"];
    let turn = acp_turn(pid);
    let session_id = sid.to_owned();
    match update["sessionUpdate"].as_str()? {
        "agent_message_chunk" => Some(BackendEvent::MessageDelta {
            session_id,
            turn,
            text: Some(update["content"]["text"].as_str()?.into()),
        }),
        "agent_thought_chunk" => Some(BackendEvent::ReasoningDelta {
            session_id,
            turn,
            text: update["content"]["text"].as_str()?.into(),
        }),
        kind @ ("tool_call" | "tool_call_update") => {
            let id = update["toolCallId"]
                .as_str()
                .filter(|s| !s.is_empty())?
                .to_owned();
            let title = update["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            // ACP's display content is optional (often omitted/null). Don't
            // synthesize an empty receipt or fetch/copy rawInput/rawOutput.
            let display = || {
                let mut parts = update["content"]
                    .as_array()?
                    .iter()
                    .filter(|part| part["type"] == "content" && part["content"]["type"] == "text")
                    .filter_map(|part| part["content"]["text"].as_str());
                let mut text = parts.next()?.to_owned();
                for part in parts {
                    text.push('\n');
                    text.push_str(part);
                }
                Some(text)
            };
            let status = match update.get("status") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_str()?),
            };
            let (phase, args) = match status {
                Some(status @ ("completed" | "failed")) => (
                    ToolPhase::Completed {
                        status: if status == "failed" {
                            ToolStatus::Error
                        } else {
                            ToolStatus::Done
                        },
                        receipt: display(),
                        duration_s: None,
                        order: None,
                    },
                    None,
                ),
                None | Some("pending" | "in_progress") if kind == "tool_call" => {
                    (ToolPhase::Started, display())
                }
                _ => return None,
            };
            Some(BackendEvent::Tool {
                session_id,
                turn,
                update: ToolUpdate {
                    id,
                    name: title,
                    args,
                    phase,
                },
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(sid: &str, update: Value) -> Value {
        json!({"method":"session/update","params":{"sessionId":sid,"update":update}})
    }

    #[test]
    fn acp_explicit_tool_verdict_does_not_invent_optional_output() {
        for (wire, expected) in [
            ("completed", ToolStatus::Done),
            ("failed", ToolStatus::Error),
        ] {
            let frame = frame(
                "fixture",
                json!({"sessionUpdate":"tool_call_update","toolCallId":"t","status":wire,
                "content":null,"rawOutput":"must not be shown"}),
            );
            let Some(BackendEvent::Tool { turn, update, .. }) = update_event("fixture", 8, &frame)
            else {
                panic!("expected ACP fixture receipt");
            };
            assert_eq!(turn.id.as_deref(), Some("acp:8"));
            assert!(
                matches!(update.phase,ToolPhase::Completed{status,receipt:None,..} if status==expected)
            );
        }
    }

    #[test]
    fn acp_display_text_and_scope_are_not_raw_or_session_defaults() {
        let start = json!({"sessionUpdate":"tool_call","toolCallId":"t","status":"in_progress","title":"Synthetic",
            "content":[{"type":"content","content":{"type":"text","text":"input"}}],
            "rawInput":{"different":true}});
        assert!(update_event("fixture", 9, &frame("other", start.clone())).is_none());
        let Some(BackendEvent::Tool { update, .. }) =
            update_event("fixture", 9, &frame("fixture", start))
        else {
            panic!()
        };
        assert_eq!(update.args.as_deref(), Some("input"));
        let result = frame(
            "fixture",
            json!({"sessionUpdate":"tool_call_update","toolCallId":"t","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":""}}],"rawOutput":"not displayed"}),
        );
        assert!(
            matches!(update_event("fixture",9,&result),Some(BackendEvent::Tool{update:ToolUpdate{
            phase:ToolPhase::Completed{receipt:Some(s),..},..},..}) if s.is_empty())
        );
        for invalid in [
            json!({"sessionUpdate":"tool_call","title":"missing ID"}),
            json!({"sessionUpdate":"tool_call","toolCallId":"t","status":true}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"t","status":"running"}),
        ] {
            assert!(update_event("fixture", 9, &frame("fixture", invalid)).is_none());
        }
    }

    #[test]
    fn acp_terminal_prompt_response_is_not_a_generic_ack() {
        let valid = json!({"result":{"stopReason":"cancelled"}});
        assert!(
            matches!(prompt_end("fixture",11,&valid),Some(BackendEvent::MessageComplete{turn,..})
            if turn.id.as_deref()==Some("acp:11"))
        );
        assert!(
            matches!(prompt_end("fixture",11,&json!({"error":{"message":"failure"}})),
            Some(BackendEvent::MessageComplete{error:Some(s),..}) if s=="failure")
        );
        for rogue in [
            json!({"result":{"acknowledged":true}}),
            json!({"result":{"stopReason":"unknown"}}),
            json!({"error":{"message":""}}),
            json!({}),
        ] {
            assert!(prompt_end("fixture", 11, &rogue).is_none());
        }
    }
}
