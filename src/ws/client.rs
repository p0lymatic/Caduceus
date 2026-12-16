use crate::config::{normalize_ws_url, AgentKind, Config, HermesInstance};
use crate::protocol::{
    build_approval_respond, build_client_capabilities, build_config_get, build_config_set,
    build_file_attach, build_image_attach_bytes, build_model_options, build_ping,
    build_prompt_submit, build_server_request_reply, build_session_active_list,
    build_session_close, build_session_create, build_session_delete, build_session_interrupt,
    build_session_list, build_session_resume, build_session_title, build_skills_manage,
    build_skills_reload, parse_coalesced_frames, parse_context_usage, parse_model_options,
    parse_session_list, parse_skills_list, parse_skills_search, parse_tools_map,
    parse_transcript_messages, GatewayEvent, IncomingFrame, JsonRpcRequest, ServerRequest,
};
use crate::screenshot;
use crate::state::{Attachment, BackendEvent, ConnectionStatus, UiCommand};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

static RPC_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_id(prefix: &str) -> String {
    let n = RPC_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{n}")
}

#[derive(Debug)]
enum PendingRpc {
    Capabilities,
    Ping,
    SessionList,
    SessionCreate {
        for_spotlight: bool,
        pending_prompt: Option<(String, Vec<Attachment>)>,
    },
    SessionResume {
        for_spotlight: bool,
    },
    SessionDelete {
        stored_id: String,
    },
    ActiveListBeforeDelete {
        stored_id: String,
        fallback_live_id: Option<String>,
    },
    SessionCloseBeforeDelete {
        stored_id: String,
        remaining_closes: usize,
    },
    SkillsList,
    SkillsSearch,
    SkillsInstall {
        name: String,
    },
    SkillsReload,
    HermesConfigGet,
    HermesConfigSet {
        key: String,
    },
    ModelOptions,
    AttachBeforePrompt,
    SimpleAck,
}

struct ResolvedWsTarget {
    url: String,
    subprotocols: Option<String>,
    bearer_token: Option<String>,
}

fn append_token_query(url: &str, token: &str) -> String {
    if url.contains("token=") || url.contains("ticket=") {
        return url.to_string();
    }
    if url.contains('?') {
        format!("{url}&token={token}")
    } else {
        format!("{url}?token={token}")
    }
}

fn extract_host_port(ws_url: &str) -> Option<String> {
    let rest = ws_url
        .strip_prefix("ws://")
        .or_else(|| ws_url.strip_prefix("wss://"))?;
    let host_port = rest.split('/').next()?.split('?').next()?;
    if host_port.is_empty() {
        None
    } else {
        Some(host_port.to_string())
    }
}

async fn probe_hermes_session_token(host_port: &str) -> Option<String> {
    let addr = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:80")
    };
    let mut stream = tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(&addr))
        .await
        .ok()?
        .ok()?;
    let req = format!("GET / HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    tokio::time::timeout(Duration::from_secs(2), stream.write_all(req.as_bytes()))
        .await
        .ok()?
        .ok()?;

    let mut buf = vec![0u8; 32 * 1024];
    let mut total = 0usize;
    while total < buf.len() {
        match tokio::time::timeout(Duration::from_millis(800), stream.read(&mut buf[total..])).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => {
                total += n;
                if let Some(tok) = find_session_token_in_html(&buf[..total]) {
                    return Some(tok);
                }
            }
            Ok(Err(_)) => break,
        }
    }
    find_session_token_in_html(&buf[..total])
}

fn find_session_token_in_html(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let marker = "window.__HERMES_SESSION_TOKEN__=\"";
    let start = text.find(marker)? + marker.len();
    let end = text[start..].find('"')?;
    let token = text[start..start + end].trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

async fn probe_hermes_gateway_attach() -> Option<(String, String)> {
    let out = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::process::Command::new("hermes")
            .args(["gateway", "attach", "--json"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let url = val.get("url")?.as_str()?.to_string();
    let protos = val
        .get("protocols")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if protos.is_empty() {
        None
    } else {
        Some((url, protos))
    }
}

async fn resolve_connection_target(instance: &HermesInstance) -> ResolvedWsTarget {
    if instance.is_local {
        if let Some(token) = probe_hermes_session_token("127.0.0.1:9119").await {
            return ResolvedWsTarget {
                url: append_token_query("ws://127.0.0.1:9119/api/ws", &token),
                subprotocols: None,
                bearer_token: Some(token),
            };
        }
        if let Some((url, protos)) = probe_hermes_gateway_attach().await {
            return ResolvedWsTarget {
                url,
                subprotocols: Some(protos),
                bearer_token: None,
            };
        }
        return ResolvedWsTarget {
            url: normalize_ws_url(&instance.ws_url),
            subprotocols: None,
            bearer_token: None,
        };
    }

    let mut url = normalize_ws_url(&instance.ws_url);
    let token = instance.auth_token.trim().to_string();
    if !token.is_empty() {
        url = append_token_query(&url, &token);
        return ResolvedWsTarget {
            url,
            subprotocols: None,
            bearer_token: Some(token),
        };
    }

    if url.starts_with("ws://") {
        if let Some(hp) = extract_host_port(&url) {
            if let Some(auto_tok) = probe_hermes_session_token(&hp).await {
                url = append_token_query(&url, &auto_tok);
                return ResolvedWsTarget {
                    url,
                    subprotocols: None,
                    bearer_token: Some(auto_tok),
                };
            }
        }
    }

    ResolvedWsTarget {
        url,
        subprotocols: None,
        bearer_token: None,
    }
}

pub async fn run_backend(
    mut config: Config,
    debug_ws: bool,
    ui_rx: async_channel::Receiver<UiCommand>,
    ev_tx: async_channel::Sender<BackendEvent>,
) {
    let mut backoff_secs = 1u64;

    loop {
        let _ = ev_tx
            .send(BackendEvent::ConnectionChanged(ConnectionStatus::Connecting))
            .await;

        let active = config.active_instance();
        match active.kind {
            AgentKind::Acp => {
                if let Some(new_cfg) =
                    crate::ws::acp::run_acp_backend(&active, debug_ws, &ui_rx, &ev_tx).await
                {
                    config = new_cfg;
                    backoff_secs = 1;
                    continue;
                }
                if !wait_reconnect_or_command(&ui_rx, &ev_tx, &mut config, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }
            AgentKind::OpenClaw => {
                if let Some(new_cfg) =
                    crate::ws::openclaw::run_openclaw_backend(&active, debug_ws, &ui_rx, &ev_tx)
                        .await
                {
                    config = new_cfg;
                    backoff_secs = 1;
                    continue;
                }
                if !wait_reconnect_or_command(&ui_rx, &ev_tx, &mut config, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }
            AgentKind::Hermes => {}
        }

        let target = resolve_connection_target(&active).await;

        if debug_ws {
            eprintln!("[WS] Connecting to {}", target.url);
        }

        let mut req = match target.url.as_str().into_client_request() {
            Ok(r) => r,
            Err(err) => {
                let msg = format!("Invalid WebSocket URL: {err}");
                tracing::error!("{msg}");
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(msg)))
                    .await;
                if !wait_reconnect_or_command(&ui_rx, &ev_tx, &mut config, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }
        };

        if let Some(ref protos) = target.subprotocols {
            if let Ok(hv) = HeaderValue::from_str(protos) {
                req.headers_mut().insert("Sec-WebSocket-Protocol", hv);
            }
        }
        if let Some(ref tok) = target.bearer_token {
            let val = format!("Bearer {tok}");
            if let Ok(hv) = HeaderValue::from_str(&val) {
                req.headers_mut().insert("Authorization", hv);
            }
        }

        match tokio_tungstenite::connect_async(req).await {
            Ok((ws_stream, resp)) => {
                backoff_secs = 1;
                if debug_ws {
                    eprintln!("[WS] Handshake HTTP {}", resp.status());
                }
                tracing::info!("Connected to Hermes gateway ({})", active.name);
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Connected))
                    .await;

                let reconnect_now =
                    handle_connection(ws_stream, &mut config, debug_ws, &ui_rx, &ev_tx).await;

                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(
                        ConnectionStatus::Disconnected,
                    ))
                    .await;

                if reconnect_now {
                    backoff_secs = 1;
                    continue;
                }
            }
            Err(err) => {
                let msg = format!("{err}");
                if debug_ws {
                    eprintln!("[WS] Connect failed: {msg}");
                }
                tracing::warn!("WebSocket connect failed: {msg}");
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(msg)))
                    .await;
            }
        }

        if !wait_reconnect_or_command(&ui_rx, &ev_tx, &mut config, backoff_secs).await {
            break;
        }
        backoff_secs = (backoff_secs * 2).min(30);
    }
}

async fn wait_reconnect_or_command(
    ui_rx: &async_channel::Receiver<UiCommand>,
    ev_tx: &async_channel::Sender<BackendEvent>,
    config: &mut Config,
    secs: u64,
) -> bool {
    let sleep = tokio::time::sleep(Duration::from_secs(secs));
    tokio::pin!(sleep);

    loop {
        tokio::select! {
            _ = &mut sleep => return true,
            cmd_res = ui_rx.recv() => {
                match cmd_res {
                    Ok(UiCommand::Reconnect(new_cfg)) => {
                        *config = new_cfg;
                        return true;
                    }
                    Ok(UiCommand::UpdateConfig(new_cfg)) => {
                        *config = new_cfg;
                    }
                    Ok(UiCommand::CaptureScreenshot { target, max_width, jpeg_quality }) => {
                        spawn_screenshot_task(target, max_width, jpeg_quality, ev_tx.clone());
                    }
                    Ok(_) => {}
                    Err(_) => return false,
                }
            }
        }
    }
}

fn spawn_screenshot_task(
    target: crate::state::CaptureTarget,
    max_width: u32,
    jpeg_quality: u8,
    ev_tx: async_channel::Sender<BackendEvent>,
) {
    tokio::spawn(async move {
        match screenshot::capture_screenshot(max_width, jpeg_quality).await {
            Ok(att) => {
                let _ = ev_tx
                    .send(BackendEvent::ScreenshotCaptured {
                        target,
                        attachment: att,
                    })
                    .await;
            }
            Err(err) => {
                let _ = ev_tx
                    .send(BackendEvent::ScreenshotFailed { target, error: err })
                    .await;
            }
        }
    });
}

async fn handle_connection<S>(
    ws_stream: tokio_tungstenite::WebSocketStream<S>,
    config: &mut Config,
    debug_ws: bool,
    ui_rx: &async_channel::Receiver<UiCommand>,
    ev_tx: &async_channel::Sender<BackendEvent>,
) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut write, mut read) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let mut pending: HashMap<String, PendingRpc> = HashMap::new();

    let send_rpc = |req: JsonRpcRequest,
                    kind: PendingRpc,
                    pending: &mut HashMap<String, PendingRpc>,
                    out_tx: &mpsc::UnboundedSender<String>| {
        let line = req.to_json_line();
        if debug_ws {
            eprintln!("[WS ->] {line}");
        }
        pending.insert(req.id, kind);
        let _ = out_tx.send(line);
    };

    send_rpc(
        build_client_capabilities(&next_id("cap")),
        PendingRpc::Capabilities,
        &mut pending,
        &out_tx,
    );
    send_rpc(
        build_session_list(&next_id("list"), 100),
        PendingRpc::SessionList,
        &mut pending,
        &out_tx,
    );
    send_rpc(
        build_model_options(&next_id("models")),
        PendingRpc::ModelOptions,
        &mut pending,
        &out_tx,
    );

    let mut ping_interval = tokio::time::interval(Duration::from_secs(15));
    ping_interval.tick().await;

    loop {
        tokio::select! {
            Some(line) = out_rx.recv() => {
                if let Err(err) = write.send(Message::Text(line.into())).await {
                    tracing::warn!("WS write failed: {err}");
                    return false;
                }
            }
            _ = ping_interval.tick() => {
                send_rpc(build_ping(&next_id("ping")), PendingRpc::Ping, &mut pending, &out_tx);
            }
            ws_msg = read.next() => {
                match ws_msg {
                    Some(Ok(Message::Text(text))) => {
                        let s = text.as_str();
                        if debug_ws {
                            for line in s.lines() {
                                if !line.trim().is_empty() {
                                    eprintln!("[WS <-] {line}");
                                }
                            }
                        }
                        for frame in parse_coalesced_frames(s) {
                            handle_incoming_frame(
                                frame,
                                &mut pending,
                                &out_tx,
                                ev_tx,
                                debug_ws,
                            ).await;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        return false;
                    }
                    Some(Err(err)) => {
                        tracing::warn!("WS read error: {err}");
                        return false;
                    }
                    _ => {}
                }
            }
            cmd_res = ui_rx.recv() => {
                match cmd_res {
                    Ok(cmd) => {
                        match cmd {
                            UiCommand::Reconnect(new_cfg) => {
                                *config = new_cfg;
                                return true;
                            }
                            UiCommand::UpdateConfig(new_cfg) => {
                                *config = new_cfg;
                            }
                            UiCommand::FetchSessions => {
                                send_rpc(
                                    build_session_list(&next_id("list"), 100),
                                    PendingRpc::SessionList,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::CreateSession { for_spotlight } => {
                                send_rpc(
                                    build_session_create(&next_id("create")),
                                    PendingRpc::SessionCreate {
                                        for_spotlight,
                                        pending_prompt: None,
                                    },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::ResumeSession { stored_id, for_spotlight } => {
                                send_rpc(
                                    build_session_resume(&next_id("resume"), &stored_id),
                                    PendingRpc::SessionResume { for_spotlight },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::RenameSession { session_id, title } => {
                                send_rpc(
                                    build_session_title(&next_id("title"), &session_id, &title),
                                    PendingRpc::SimpleAck,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::DeleteSession { stored_id, live_id } => {
                                send_rpc(
                                    build_session_active_list(&next_id("alist")),
                                    PendingRpc::ActiveListBeforeDelete {
                                        stored_id,
                                        fallback_live_id: live_id,
                                    },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::SubmitPrompt { live_session_id, for_spotlight, text, attachments } => {
                                if let Some(lid) = live_session_id {
                                    queue_attachments_and_prompt(
                                        &lid,
                                        &text,
                                        &attachments,
                                        &mut pending,
                                        &out_tx,
                                        debug_ws,
                                    );
                                } else {
                                    send_rpc(
                                        build_session_create(&next_id("create")),
                                        PendingRpc::SessionCreate {
                                            for_spotlight,
                                            pending_prompt: Some((text, attachments)),
                                        },
                                        &mut pending,
                                        &out_tx,
                                    );
                                }
                            }
                            UiCommand::Interrupt { live_session_id } => {
                                send_rpc(
                                    build_session_interrupt(&next_id("int"), &live_session_id),
                                    PendingRpc::SimpleAck,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::RespondApproval { live_session_id, server_rpc_id, request_id, allow } => {
                                if let Some(srq_id) = server_rpc_id {
                                    let choice = if allow { "once" } else { "deny" };
                                    let reply = build_server_request_reply(&srq_id, json!({ "choice": choice }));
                                    if debug_ws {
                                        eprintln!("[WS ->] {reply}");
                                    }
                                    let _ = out_tx.send(reply);
                                } else {
                                    send_rpc(
                                        build_approval_respond(&next_id("appr"), &live_session_id, &request_id, allow),
                                        PendingRpc::SimpleAck,
                                        &mut pending,
                                        &out_tx,
                                    );
                                }
                            }
                            UiCommand::CaptureScreenshot { target, max_width, jpeg_quality } => {
                                spawn_screenshot_task(target, max_width, jpeg_quality, ev_tx.clone());
                            }
                            UiCommand::FetchSkills => {
                                send_rpc(
                                    build_skills_manage(&next_id("sklist"), "list", None),
                                    PendingRpc::SkillsList,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::SearchSkills(query) => {
                                send_rpc(
                                    build_skills_manage(&next_id("sksearch"), "search", Some(&query)),
                                    PendingRpc::SkillsSearch,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::InstallSkill(name) => {
                                send_rpc(
                                    build_skills_manage(&next_id("skinst"), "install", Some(&name)),
                                    PendingRpc::SkillsInstall { name },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::ReloadSkills => {
                                send_rpc(
                                    build_skills_reload(&next_id("skrel")),
                                    PendingRpc::SkillsReload,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::FetchModels => {
                                send_rpc(
                                    build_model_options(&next_id("models")),
                                    PendingRpc::ModelOptions,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::FetchHermesConfig => {
                                send_rpc(
                                    build_config_get(&next_id("cfgget"), "full"),
                                    PendingRpc::HermesConfigGet,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::SetHermesConfig { key, value } => {
                                send_rpc(
                                    build_config_set(&next_id("cfgset"), &key, value),
                                    PendingRpc::HermesConfigSet { key },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                        }
                    }
                    Err(_) => return false,
                }
            }
        }
    }
}

fn queue_attachments_and_prompt(
    live_id: &str,
    text: &str,
    attachments: &[Attachment],
    pending: &mut HashMap<String, PendingRpc>,
    out_tx: &mpsc::UnboundedSender<String>,
    debug_ws: bool,
) {
    let mut prompt_text = text.to_string();
    for att in attachments {
        if att.is_image {
            let ext = att
                .name
                .rsplit('.')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("jpg");
            let req = build_image_attach_bytes(
                &next_id("img"),
                live_id,
                &att.base64_data,
                &att.name,
                ext,
            );
            let line = req.to_json_line();
            if debug_ws {
                eprintln!("[WS ->] {line}");
            }
            pending.insert(req.id, PendingRpc::AttachBeforePrompt);
            let _ = out_tx.send(line);
        } else {
            let data_url = format!("data:{};base64,{}", att.mime, att.base64_data);
            let req = build_file_attach(&next_id("file"), live_id, &data_url, &att.name);
            let line = req.to_json_line();
            if debug_ws {
                eprintln!("[WS ->] {line}");
            }
            pending.insert(req.id, PendingRpc::AttachBeforePrompt);
            let _ = out_tx.send(line);
        }
    }
    if prompt_text.trim().is_empty() && !attachments.is_empty() {
        prompt_text = " ".to_string();
    }
    let req = build_prompt_submit(&next_id("prompt"), live_id, &prompt_text);
    let line = req.to_json_line();
    if debug_ws {
        eprintln!("[WS ->] {line}");
    }
    pending.insert(req.id, PendingRpc::SimpleAck);
    let _ = out_tx.send(line);
}

async fn handle_incoming_frame(
    frame: IncomingFrame,
    pending: &mut HashMap<String, PendingRpc>,
    out_tx: &mpsc::UnboundedSender<String>,
    ev_tx: &async_channel::Sender<BackendEvent>,
    debug_ws: bool,
) {
    match frame {
        IncomingFrame::Response { id, result, error } => {
            let Some(rpc) = pending.remove(&id) else {
                return;
            };
            if let Some(err) = error {
                match rpc {
                    PendingRpc::Ping | PendingRpc::Capabilities => {}
                    PendingRpc::SessionCloseBeforeDelete {
                        stored_id,
                        remaining_closes,
                    } => {
                        if remaining_closes <= 1 {
                            let del_req = build_session_delete(&next_id("del"), &stored_id);
                            let line = del_req.to_json_line();
                            pending.insert(del_req.id, PendingRpc::SessionDelete { stored_id });
                            let _ = out_tx.send(line);
                        }
                    }
                    PendingRpc::HermesConfigSet { key } => {
                        let _ = ev_tx
                            .send(BackendEvent::HermesConfigSaved {
                                key,
                                ok: false,
                                message: err.message,
                            })
                            .await;
                    }
                    _ => {
                        let _ = ev_tx
                            .send(BackendEvent::BackendError {
                                session_id: None,
                                message: err.message,
                            })
                            .await;
                    }
                }
                return;
            }
            let val = result.unwrap_or(serde_json::Value::Null);
            match rpc {
                PendingRpc::Capabilities
                | PendingRpc::Ping
                | PendingRpc::SimpleAck
                | PendingRpc::AttachBeforePrompt => {}
                PendingRpc::SessionList => {
                    let sessions = parse_session_list(&val);
                    let _ = ev_tx.send(BackendEvent::SessionsLoaded(sessions)).await;
                }
                PendingRpc::SessionCreate {
                    for_spotlight,
                    pending_prompt,
                } => {
                    let live_id = val
                        .get("session_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let stored_id = val
                        .get("stored_session_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&live_id)
                        .to_string();
                    let title = val
                        .get("info")
                        .and_then(|i| i.get("title"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Новая сессия")
                        .to_string();
                    let _ = ev_tx
                        .send(BackendEvent::SessionCreated {
                            live_id: live_id.clone(),
                            stored_id,
                            title,
                            for_spotlight,
                        })
                        .await;
                    if let Some((text, atts)) = pending_prompt {
                        queue_attachments_and_prompt(
                            &live_id,
                            &text,
                            &atts,
                            pending,
                            out_tx,
                            debug_ws,
                        );
                    }
                    let list_req = build_session_list(&next_id("list"), 100);
                    let line = list_req.to_json_line();
                    pending.insert(list_req.id, PendingRpc::SessionList);
                    let _ = out_tx.send(line);
                }
                PendingRpc::SessionResume { for_spotlight } => {
                    let live_id = val
                        .get("session_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let stored_id = val
                        .get("stored_session_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&live_id)
                        .to_string();
                    let title = val
                        .get("info")
                        .and_then(|i| i.get("title"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Сессия")
                        .to_string();
                    let running = val.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
                    let messages = parse_transcript_messages(&val);
                    let tools = parse_tools_map(val.get("info").and_then(|i| i.get("tools")));
                    if !tools.is_empty() {
                        let _ = ev_tx.send(BackendEvent::ToolsLoaded(tools)).await;
                    }
                    let usage = val.get("info").and_then(|i| i.get("usage")).and_then(parse_context_usage);
                    let _ = ev_tx
                        .send(BackendEvent::SessionResumed {
                            live_id: live_id.clone(),
                            stored_id,
                            title,
                            messages,
                            running,
                            for_spotlight,
                        })
                        .await;
                    if let Some(u) = usage {
                        let _ = ev_tx
                            .send(BackendEvent::UsageUpdated {
                                session_id: live_id,
                                usage: u,
                            })
                            .await;
                    }
                }
                PendingRpc::ActiveListBeforeDelete {
                    stored_id,
                    fallback_live_id,
                } => {
                    let mut live_ids: Vec<String> = val
                        .get("sessions")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter(|s| {
                                    s.get("session_key").and_then(|v| v.as_str()) == Some(&stored_id)
                                        || s.get("id").and_then(|v| v.as_str()) == Some(&stored_id)
                                })
                                .filter_map(|s| s.get("id").and_then(|v| v.as_str()).map(|x| x.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some(fl) = fallback_live_id {
                        if !live_ids.contains(&fl) {
                            live_ids.push(fl);
                        }
                    }
                    if live_ids.is_empty() {
                        let del_req = build_session_delete(&next_id("del"), &stored_id);
                        let line = del_req.to_json_line();
                        pending.insert(del_req.id, PendingRpc::SessionDelete { stored_id });
                        let _ = out_tx.send(line);
                    } else {
                        let count = live_ids.len();
                        for lid in live_ids {
                            let close_req = build_session_close(&next_id("close"), &lid);
                            let line = close_req.to_json_line();
                            pending.insert(
                                close_req.id,
                                PendingRpc::SessionCloseBeforeDelete {
                                    stored_id: stored_id.clone(),
                                    remaining_closes: count,
                                },
                            );
                            let _ = out_tx.send(line);
                        }
                    }
                }
                PendingRpc::SessionCloseBeforeDelete {
                    stored_id,
                    remaining_closes,
                } => {
                    if remaining_closes <= 1 {
                        let del_req = build_session_delete(&next_id("del"), &stored_id);
                        let line = del_req.to_json_line();
                        pending.insert(del_req.id, PendingRpc::SessionDelete { stored_id });
                        let _ = out_tx.send(line);
                    }
                }
                PendingRpc::SessionDelete { stored_id } => {
                    let _ = ev_tx.send(BackendEvent::SessionDeleted { stored_id }).await;
                }
                PendingRpc::SkillsList => {
                    let cats = parse_skills_list(&val);
                    let _ = ev_tx.send(BackendEvent::SkillsLoaded(cats)).await;
                }
                PendingRpc::SkillsSearch => {
                    let hits = parse_skills_search(&val);
                    let _ = ev_tx.send(BackendEvent::SkillsSearchResults(hits)).await;
                }
                PendingRpc::SkillsInstall { name } => {
                    let ok = val.get("installed").and_then(|v| v.as_bool()).unwrap_or(true);
                    let _ = ev_tx
                        .send(BackendEvent::SkillInstalled { name, ok })
                        .await;
                    let list_req = build_skills_manage(&next_id("sklist"), "list", None);
                    let line = list_req.to_json_line();
                    pending.insert(list_req.id, PendingRpc::SkillsList);
                    let _ = out_tx.send(line);
                }
                PendingRpc::SkillsReload => {
                    let list_req = build_skills_manage(&next_id("sklist"), "list", None);
                    let line = list_req.to_json_line();
                    pending.insert(list_req.id, PendingRpc::SkillsList);
                    let _ = out_tx.send(line);
                }
                PendingRpc::HermesConfigGet => {
                    let cfg = val.get("config").cloned().unwrap_or(val);
                    let _ = ev_tx.send(BackendEvent::HermesConfigLoaded(cfg)).await;
                }
                PendingRpc::HermesConfigSet { key } => {
                    let _ = ev_tx
                        .send(BackendEvent::HermesConfigSaved {
                            key,
                            ok: true,
                            message: String::new(),
                        })
                        .await;
                }
                PendingRpc::ModelOptions => {
                    let (current_model, models) = parse_model_options(&val);
                    let _ = ev_tx
                        .send(BackendEvent::ModelsLoaded {
                            current_model,
                            models,
                        })
                        .await;
                }
            }
        }
        IncomingFrame::ServerRequest { id: _, request } => match request {
            ServerRequest::Approval(approval) => {
                let sid = approval.session_id.clone();
                let _ = ev_tx
                    .send(BackendEvent::ApprovalRequested {
                        session_id: sid,
                        approval,
                    })
                    .await;
            }
            ServerRequest::Other { .. } => {}
        },
        IncomingFrame::Event(ev) => {
            let mapped = match ev {
                GatewayEvent::GatewayReady => None,
                GatewayEvent::MessageStart { session_id } => {
                    Some(BackendEvent::MessageStart { session_id })
                }
                GatewayEvent::MessageDelta { session_id, text } => {
                    Some(BackendEvent::MessageDelta { session_id, text })
                }
                GatewayEvent::ReasoningDelta { session_id, text } => {
                    Some(BackendEvent::ReasoningDelta { session_id, text })
                }
                GatewayEvent::MessageInterim {
                    session_id,
                    text,
                    already_streamed,
                } => Some(BackendEvent::MessageInterim {
                    session_id,
                    text,
                    already_streamed,
                }),
                GatewayEvent::MessageComplete {
                    session_id,
                    text,
                    status,
                    error,
                    usage,
                } => {
                    if let Some(u) = usage {
                        let _ = ev_tx
                            .send(BackendEvent::UsageUpdated {
                                session_id: session_id.clone(),
                                usage: u,
                            })
                            .await;
                    }
                    Some(BackendEvent::MessageComplete {
                        session_id,
                        text,
                        status,
                        error,
                    })
                }
                GatewayEvent::SessionUsage { session_id, usage } => {
                    Some(BackendEvent::UsageUpdated { session_id, usage })
                }
                GatewayEvent::SessionInfo {
                    session_id: _,
                    model,
                    tools,
                } => {
                    if !tools.is_empty() {
                        let _ = ev_tx.send(BackendEvent::ToolsLoaded(tools)).await;
                    }
                    if !model.is_empty() {
                        let _ = ev_tx
                            .send(BackendEvent::ModelsLoaded {
                                current_model: model,
                                models: Vec::new(),
                            })
                            .await;
                    }
                    None
                }
                GatewayEvent::ToolGenerating { session_id, name } => {
                    Some(BackendEvent::ToolGenerating { session_id, name })
                }
                GatewayEvent::ToolStart {
                    session_id,
                    tool_id,
                    name,
                    args_text,
                } => Some(BackendEvent::ToolStart {
                    session_id,
                    tool_id,
                    name,
                    args_text,
                }),
                GatewayEvent::ToolComplete {
                    session_id,
                    tool_id,
                    name,
                    result_text,
                    is_error,
                    duration_s,
                } => Some(BackendEvent::ToolComplete {
                    session_id,
                    tool_id,
                    name,
                    result_text,
                    is_error,
                    duration_s,
                }),
                GatewayEvent::StatusUpdate {
                    session_id,
                    kind,
                    text,
                } => Some(BackendEvent::StatusUpdate {
                    session_id,
                    kind,
                    text,
                }),
                GatewayEvent::SessionTitle { session_id, title } => {
                    Some(BackendEvent::SessionTitleUpdated { session_id, title })
                }
                GatewayEvent::RequestCancel {
                    session_id,
                    request_id,
                } => Some(BackendEvent::RequestCancelled {
                    session_id,
                    request_id,
                }),
                GatewayEvent::Error {
                    session_id,
                    message,
                } => Some(BackendEvent::BackendError {
                    session_id,
                    message,
                }),
            };
            if let Some(ev) = mapped {
                let _ = ev_tx.send(ev).await;
            }
        }
        IncomingFrame::Unknown => {}
    }
}
