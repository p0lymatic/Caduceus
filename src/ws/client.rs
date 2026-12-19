use crate::config::{normalize_ws_url, redact_url, AgentKind, Config, HermesInstance};
use crate::protocol::{
    apply_mcp_servers_status, build_client_capabilities, build_commands_catalog, build_config_get,
    build_config_set, build_file_attach, build_image_attach_bytes, build_mcp_servers_add,
    build_mcp_servers_list, build_mcp_servers_remove, build_mcp_servers_status,
    build_mcp_servers_test, build_model_options, build_ping, build_plugins_list,
    build_plugins_manage_toggle, build_prompt_submit, build_prompt_submit_with_attachments,
    build_reload_mcp, build_session_active_list, build_session_close, build_session_compress,
    build_session_create, build_session_delete, build_session_interrupt, build_session_list,
    build_session_resume, build_session_steer, build_session_title, build_skills_manage,
    build_skills_reload, build_slash_exec, parse_commands_catalog, parse_connection_frames,
    parse_context_usage, parse_mcp_servers_list, parse_plugins_list, parse_session_list,
    parse_skills_list, parse_skills_search, parse_tools_map, parse_transcript_messages,
    GatewayEvent, IncomingFrame, JsonRpcRequest, ServerRequest,
};
use crate::screenshot;
use crate::state::{Attachment, BackendEvent, ConnectionStatus, UiCommand};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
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

#[derive(Debug, Clone)]
struct AttachmentPlan {
    session_id: String,
    text: String,
    remaining: Vec<Attachment>,
    staged: Vec<(String, String)>,
    current_is_image: bool,
}

#[derive(Debug)]
enum PendingRpc {
    Answer(crate::prompts::Key),
    Desktop {
        reply:
            tokio::sync::oneshot::Sender<Result<serde_json::Value, crate::desktop_api::WireError>>,
        first: bool,
    },
    Capabilities,
    Ping,
    SessionList,
    SessionCreate {
        owner: Option<crate::desktop_api::Api>,
        for_spotlight: bool,
        pending_prompt: Option<(String, Vec<Attachment>)>,
    },
    SessionResume {
        selection: u64,
        for_spotlight: bool,
        requested: String,
        owner: Option<crate::desktop_api::Api>,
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
    ModelOptions {
        owner: Option<crate::desktop_api::Api>,
    },
    CommandsCatalog,
    SessionCompress {
        session_id: String,
    },
    SessionSteer,
    SlashExec {
        session_id: String,
    },
    McpServersList,
    McpServersStatus,
    McpAction {
        refresh_list: bool,
    },
    PluginsList,
    PluginsToggle,
    AttachStep {
        plan: AttachmentPlan,
    },
    PromptSubmit {
        session_id: String,
    },
    SimpleAck,
}

struct ResolvedWsTarget {
    url: String,
    subprotocols: Option<String>,
    bearer_token: Option<String>,
    /// Human-readable connection mode shown in the UI, so a green dot
    /// always says *how* we are connected (direct serve vs gateway).
    note: Option<String>,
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
        match tokio::time::timeout(Duration::from_millis(800), stream.read(&mut buf[total..])).await
        {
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

async fn probe_hermes_gateway_attach(profile: &str) -> Option<(String, String)> {
    let mut command = tokio::process::Command::new("hermes");
    if !profile.is_empty() {
        command.args(["-p", profile]);
    }
    let out = tokio::time::timeout(
        Duration::from_secs(4),
        command
            .kill_on_drop(true)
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
                note: Some("Hermes serve".to_string()),
            };
        }
        if let Some((url, protos)) = probe_hermes_gateway_attach("").await {
            return ResolvedWsTarget {
                url,
                subprotocols: Some(protos),
                bearer_token: None,
                note: Some("Hermes gateway".to_string()),
            };
        }
        return ResolvedWsTarget {
            url: normalize_ws_url(&instance.ws_url),
            subprotocols: None,
            bearer_token: None,
            note: Some("Hermes".to_string()),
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
            note: Some("Hermes remote".to_string()),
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
                    note: Some("Hermes remote".to_string()),
                };
            }
        }
    }

    ResolvedWsTarget {
        url,
        subprotocols: None,
        bearer_token: None,
        note: Some("Hermes remote".to_string()),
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
            .send(BackendEvent::ConnectionChanged(
                ConnectionStatus::Connecting,
            ))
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
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(
                        ConnectionStatus::Disconnected,
                    ))
                    .await;
                if !wait_reconnect_or_command(&ui_rx, &ev_tx, &mut config, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }
            AgentKind::Hermes => {}
        }

        let target = if active.is_local && !active.profile.is_empty() {
            // An explicit profile must never fall back to the default home.
            let Some((url, protocols)) = probe_hermes_gateway_attach(&active.profile).await else {
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                        format!("Hermes · {} · gateway unavailable", active.profile),
                    )))
                    .await;
                if !wait_reconnect_or_command(&ui_rx, &ev_tx, &mut config, backoff_secs).await {
                    break;
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            };
            ResolvedWsTarget {
                url,
                subprotocols: Some(protocols),
                bearer_token: None,
                note: Some(format!("Hermes gateway · {}", active.profile)),
            }
        } else {
            resolve_connection_target(&active).await
        };
        if let Some(note) = &target.note {
            let _ = ev_tx.send(BackendEvent::ConnectionNote(note.clone())).await;
        }

        if debug_ws {
            eprintln!("[WS] Connecting to {}", redact_url(&target.url));
        }

        let mut req = match target.url.as_str().into_client_request() {
            Ok(r) => r,
            Err(err) => {
                let msg = format!("Invalid WebSocket URL: {err}");
                tracing::error!("{msg}");
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                        msg,
                    )))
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
                tracing::info!("Hermes transport ready ({}), verifying RPC…", active.name);

                let (rpc_tx, rpc_rx) = mpsc::channel(64);
                let desktop = match crate::desktop_api::Api::new(
                    &target.url,
                    target.subprotocols.is_some(),
                    target.bearer_token,
                    &active.profile,
                    rpc_tx,
                ) {
                    Ok(api) => {
                        let api = api.pin_first_route(&config);
                        let _ = ev_tx.send(BackendEvent::DesktopApi(api.clone())).await;
                        Some(api)
                    }
                    Err(error) => {
                        tracing::warn!("Hermes management API unavailable: {error}");
                        None
                    }
                };
                let reconnect_now = handle_connection(
                    ws_stream,
                    &mut config,
                    debug_ws,
                    &ui_rx,
                    &ev_tx,
                    rpc_rx,
                    desktop,
                )
                .await;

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
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                        msg,
                    )))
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
    mut desktop_rx: mpsc::Receiver<crate::desktop_api::Rpc>,
    desktop: Option<crate::desktop_api::Api>,
) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut write, mut read) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let mut pending: HashMap<String, PendingRpc> = HashMap::new();
    let mut generations = HashMap::new();
    let mut verified = false;
    let verify_deadline = tokio::time::sleep(Duration::from_secs(8));
    tokio::pin!(verify_deadline);
    let model_deadline = tokio::time::sleep(Duration::from_secs(15));
    tokio::pin!(model_deadline);
    let mut model_request = Some(next_id("models"));

    let send_rpc = |mut req: JsonRpcRequest,
                    kind: PendingRpc,
                    pending: &mut HashMap<String, PendingRpc>,
                    out_tx: &mpsc::UnboundedSender<String>| {
        if req.method == "session.create" && desktop.as_ref().is_some_and(|api| api.native()) {
            req.params["request_id"] = json!(uuid::Uuid::new_v4().to_string());
        }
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
        build_model_options(
            model_request.as_deref().unwrap(),
            desktop.as_ref().map(|api| api.profile.as_str()),
        ),
        PendingRpc::ModelOptions {
            owner: desktop.clone(),
        },
        &mut pending,
        &out_tx,
    );
    send_rpc(
        build_commands_catalog(&next_id("cmds")),
        PendingRpc::CommandsCatalog,
        &mut pending,
        &out_tx,
    );
    send_rpc(
        build_mcp_servers_list(&next_id("mcplist")),
        PendingRpc::McpServersList,
        &mut pending,
        &out_tx,
    );
    send_rpc(
        build_mcp_servers_status(&next_id("mcpstat")),
        PendingRpc::McpServersStatus,
        &mut pending,
        &out_tx,
    );
    send_rpc(
        build_plugins_list(&next_id("pluglist")),
        PendingRpc::PluginsList,
        &mut pending,
        &out_tx,
    );

    let mut ping_interval = tokio::time::interval(Duration::from_secs(15));
    ping_interval.tick().await;

    loop {
        tokio::select! {
            Some(call) = desktop_rx.recv() => {
                if !call.reply.is_closed() {
                    let req = JsonRpcRequest::new(next_id("desktop"), call.method, call.params);
                    let line = req.to_json_line();
                    if let Some(first) = call.first {
                        // This is the last check before writing on the captured socket.
                        // A retired UI visit can never launch a later upload or submit.
                        if !first.dispatch() || call.reply.is_closed() {
                            let _ = call.reply.send(Err("First message no longer active".into()));
                            continue;
                        }
                        pending.insert(req.id, PendingRpc::Desktop { reply: call.reply, first: true });
                        if let Err(err) = write.send(Message::Text(line.into())).await {
                            tracing::warn!("WS write failed: {err}");
                            return false;
                        }
                    } else {
                        pending.insert(req.id, PendingRpc::Desktop { reply: call.reply, first: false });
                        let _ = out_tx.send(line);
                    }
                }
            }
            Some(line) = out_rx.recv() => {
                if let Err(err) = write.send(Message::Text(line.into())).await {
                    tracing::warn!("WS write failed: {err}");
                    return false;
                }
            }
            _ = ping_interval.tick() => {
                pending.retain(|_, rpc| !matches!(rpc, PendingRpc::Desktop { reply, .. } if reply.is_closed()));
                send_rpc(build_ping(&next_id("ping")), PendingRpc::Ping, &mut pending, &out_tx);
            }
            _ = &mut model_deadline, if model_request.is_some() => {
                if let Some(PendingRpc::ModelOptions { owner }) =
                    model_request.take().and_then(|id| pending.remove(&id))
                {
                    let _ = ev_tx.send(BackendEvent::ModelCatalogue {
                        owner, state: crate::state::ModelCatalogue::Failed,
                    }).await;
                }
            }
            _ = &mut verify_deadline, if !verified => {
                tracing::warn!("Hermes RPC verification timed out");
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                        "Hermes не отвечает на запросы".to_string(),
                    )))
                    .await;
                return false;
            }
            ws_msg = read.next() => {
                match ws_msg {
                    Some(Ok(Message::Text(text))) => {
                        let s = text.as_str();
                        if debug_ws {
                            eprintln!("[WS <-] {} bytes", s.len());
                        }
                        for frame in parse_connection_frames(s, &mut generations) {
                            if let IncomingFrame::Response { id, .. } = &frame {
                                if model_request.as_ref() == Some(id) {
                                    model_request = None;
                                }
                            }
                            handle_incoming_frame(
                                frame,
                                &mut pending,
                                &out_tx,
                                ev_tx,
                                debug_ws,
                                &mut verified,
                                desktop.as_ref(),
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
                        if let Some(api) = desktop.as_ref().filter(|a| a.native()) {
                            if dispatch_session_edit(api, &cmd, ev_tx) { continue; }
                        }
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
                                        owner: desktop.clone(),
                                        for_spotlight,
                                        pending_prompt: None,
                                    },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::ResumeSession { stored_id, for_spotlight, selection, guard } => {
                                // A queued Quick Switch must not resolve the same textual
                                // id on a different profile/socket after a reconnect.
                                if guard.as_ref().is_some_and(|g| !verified
                                    || !desktop.as_ref().is_some_and(|api| g.allows(api, config))) {
                                    let _ = ev_tx.send(BackendEvent::ResumeFailed {
                                        selection, for_spotlight,
                                        message: "The chat selection is no longer active".into(),
                                    }).await;
                                    continue;
                                }
                                pending.retain(|_,r|!matches!(r, PendingRpc::SessionResume{for_spotlight:f,..} if *f==for_spotlight));
                                let mut req = build_session_resume(&next_id("resume"), &stored_id);
                                let pending_resume = PendingRpc::SessionResume {
                                    selection, for_spotlight, requested:stored_id, owner:desktop.clone()
                                };
                                if let Some(guard) = guard {
                                    let api = desktop.as_ref().expect("verified scoped chat route");
                                    req.params["profile"] = json!(api.profile);
                                    let line = req.to_json_line();
                                    if !guard.allows(api, config) { continue; }
                                    pending.insert(req.id, pending_resume);
                                    if let Err(err) = write.send(Message::Text(line.into())).await {
                                        tracing::warn!("WS write failed: {err}");
                                        return false;
                                    }
                                } else {
                                    send_rpc(req, pending_resume, &mut pending, &out_tx);
                                }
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
                                } else if for_spotlight {
                                    // The main composer owns its first send through
                                    // a socket-fenced create and staged admission.
                                    send_rpc(
                                        build_session_create(&next_id("create")),
                                        PendingRpc::SessionCreate {
                                            owner: desktop.clone(),
                                            for_spotlight,
                                            pending_prompt: Some((text, attachments)),
                                        },
                                        &mut pending,
                                        &out_tx,
                                    );
                                }
                            }
                            UiCommand::Interrupt {
                                live_session_id,
                                execution_generation,
                            } => {
                                send_rpc(
                                    build_session_interrupt(
                                        &next_id("int"),
                                        &live_session_id,
                                        execution_generation,
                                    ),
                                    PendingRpc::SimpleAck,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::Respond(reply) => {
                                let crate::prompts::Reply {key, method, params} = *reply;
                                if key.generation.is_some_and(|g| generations.get(&key.session).is_some_and(|n| *n > g)) {
                                    let _ = ev_tx.send(BackendEvent::AnswerResult { key, error:None }).await;
                                } else if let Some(id) = &key.rpc {
                                    let frame = json!({"jsonrpc":"2.0", "id":id, "result":params});
                                    let error = out_tx.send(frame.to_string()).err().map(|e|e.to_string());
                                    let _ = ev_tx.send(BackendEvent::AnswerResult { key, error }).await;
                                } else {
                                    let req = JsonRpcRequest::new(next_id("answer"), method, params);
                                    let line = req.to_json_line();
                                    pending.insert(req.id, PendingRpc::Answer(key));
                                    let _ = out_tx.send(line);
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
                                // Preferences already has an explicit refresh path;
                                // opening/searching the composer picker never adds one.
                                if let Some(stale) = model_request.take() {
                                    pending.remove(&stale);
                                }
                                let id = next_id("models");
                                send_rpc(
                                    build_model_options(&id, desktop.as_ref().map(|api| api.profile.as_str())),
                                    PendingRpc::ModelOptions { owner: desktop.clone() },
                                    &mut pending,
                                    &out_tx,
                                );
                                model_request = Some(id);
                                model_deadline.as_mut().reset(
                                    tokio::time::Instant::now() + Duration::from_secs(15)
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
                            UiCommand::CompressSession { live_session_id } => {
                                send_rpc(
                                    build_session_compress(&next_id("compress"), &live_session_id),
                                    PendingRpc::SessionCompress {
                                        session_id: live_session_id,
                                    },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::SteerSession {
                                live_session_id,
                                text,
                                execution_generation,
                            } => {
                                send_rpc(
                                    build_session_steer(
                                        &next_id("steer"),
                                        &live_session_id,
                                        &text,
                                        execution_generation,
                                    ),
                                    PendingRpc::SessionSteer,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::ExecuteSlash {
                                live_session_id,
                                command,
                            } => {
                                if let Some(lid) = live_session_id {
                                    send_rpc(
                                        build_slash_exec(&next_id("slash"), &lid, &command),
                                        PendingRpc::SlashExec { session_id: lid },
                                        &mut pending,
                                        &out_tx,
                                    );
                                }
                            }
                            UiCommand::FetchCommandsCatalog => {
                                send_rpc(
                                    build_commands_catalog(&next_id("cmds")),
                                    PendingRpc::CommandsCatalog,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::FetchMcpServers => {
                                send_rpc(
                                    build_mcp_servers_list(&next_id("mcplist")),
                                    PendingRpc::McpServersList,
                                    &mut pending,
                                    &out_tx,
                                );
                                send_rpc(
                                    build_mcp_servers_status(&next_id("mcpstat")),
                                    PendingRpc::McpServersStatus,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::TestMcpServer { name } => {
                                send_rpc(
                                    build_mcp_servers_test(&next_id("mcptest"), &name),
                                    PendingRpc::McpAction { refresh_list: true },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::AddMcpServer { name, config } => {
                                send_rpc(
                                    build_mcp_servers_add(&next_id("mcpadd"), &name, config),
                                    PendingRpc::McpAction { refresh_list: true },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::RemoveMcpServer { name } => {
                                send_rpc(
                                    build_mcp_servers_remove(&next_id("mcprm"), &name),
                                    PendingRpc::McpAction { refresh_list: true },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::ReloadMcp => {
                                send_rpc(
                                    build_reload_mcp(&next_id("mcpreload")),
                                    PendingRpc::McpAction { refresh_list: true },
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::FetchPlugins => {
                                send_rpc(
                                    build_plugins_list(&next_id("pluglist")),
                                    PendingRpc::PluginsList,
                                    &mut pending,
                                    &out_tx,
                                );
                            }
                            UiCommand::TogglePlugin { key, enable } => {
                                send_rpc(
                                    build_plugins_manage_toggle(&next_id("plugtog"), &key, enable),
                                    PendingRpc::PluginsToggle,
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
    let plan = AttachmentPlan {
        session_id: live_id.to_string(),
        text: text.to_string(),
        remaining: attachments.to_vec(),
        staged: Vec::new(),
        current_is_image: false,
    };
    continue_attachment_plan(plan, pending, out_tx, debug_ws);
}

/// Stage attachments one at a time, then submit the prompt. Image staging returns
/// a `{path, mime}` pair that must ride on `prompt.submit`; files return an
/// `@file:` ref that must be appended to the prompt text.
fn continue_attachment_plan(
    mut plan: AttachmentPlan,
    pending: &mut HashMap<String, PendingRpc>,
    out_tx: &mpsc::UnboundedSender<String>,
    debug_ws: bool,
) {
    if plan.remaining.is_empty() {
        let mut prompt_text = plan.text;
        if prompt_text.trim().is_empty() && !plan.staged.is_empty() {
            prompt_text = " ".to_string();
        }
        let req = build_prompt_submit_with_attachments(
            &next_id("prompt"),
            &plan.session_id,
            &prompt_text,
            &plan.staged,
        );
        let line = req.to_json_line();
        if debug_ws {
            eprintln!("[WS ->] {line}");
        }
        pending.insert(
            req.id,
            PendingRpc::PromptSubmit {
                session_id: plan.session_id,
            },
        );
        let _ = out_tx.send(line);
        return;
    }

    let att = plan.remaining.remove(0);
    plan.current_is_image = att.is_image;
    let req = if att.is_image {
        let ext = att
            .name
            .rsplit('.')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("jpg");
        build_image_attach_bytes(
            &next_id("img"),
            &plan.session_id,
            &att.base64_data,
            &att.name,
            ext,
        )
    } else {
        let data_url = format!("data:{};base64,{}", att.mime, att.base64_data);
        build_file_attach(&next_id("file"), &plan.session_id, &data_url, &att.name)
    };
    let line = req.to_json_line();
    if debug_ws {
        eprintln!("[WS ->] {line}");
    }
    pending.insert(req.id, PendingRpc::AttachStep { plan });
    let _ = out_tx.send(line);
}

fn resume_identity(
    row: &Value,
    requested: &str,
    profile: Option<&str>,
) -> Option<(String, String)> {
    let (live, owner) = resume_owners(row, requested, profile)?;
    (owner == requested).then(|| (live.to_owned(), owner.to_owned()))
}
fn resume_owners<'a>(
    row: &'a Value,
    requested: &str,
    profile: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let live = row["session_id"]
        .as_str()
        .filter(|s| !s.trim().is_empty())?;
    if requested.is_empty()
        || profile.is_some_and(|expected| {
            // Canonical snapshots carry info.profile_name. A later
            // session.info notification is too late to protect these rows
            // if the correlated resume already claimed a different owner.
            [row, &row["info"]].iter().any(|part| {
                ["profile", "profile_name"]
                    .iter()
                    .any(|field| match part.get(field) {
                        None | Some(Value::Null) => false,
                        Some(Value::String(p)) => !p.is_empty() && p != expected,
                        Some(_) => true,
                    })
            })
        })
    {
        return None;
    }
    let resumed = row["resumed"].as_str().filter(|s| !s.is_empty());
    if resumed.is_some_and(|s| s != requested) {
        return None;
    }
    let owner = row["stored_session_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            row["info"]["stored_session_id"]
                .as_str()
                .filter(|s| !s.is_empty())
        })
        .or(resumed)
        .or_else(|| row["session_key"].as_str().filter(|s| *s == requested))
        .unwrap_or(live);
    Some((live, owner))
}
fn lineage_proves(root: &str, tip: &str, proof: &Value) -> bool {
    proof["requested_session_id"] == root
        && proof["path"].as_array().is_some_and(|path| {
            path.first().is_some_and(|s| s == root)
                && path.last() == proof.get("session_id")
                && path.iter().any(|s| s == tip)
        })
}
async fn scoped_resume(
    row: &Value,
    requested: &str,
    api: Option<&crate::desktop_api::Api>,
) -> Option<(String, String)> {
    let profile = api.map(|a| a.profile.as_str());
    if let Some(ids) = resume_identity(row, requested, profile) {
        return Some(ids);
    }
    let (live, root) = resume_owners(row, requested, profile)?;
    let api = api.filter(|a| a.is_active() && live == root && row["stored_session_id"] == root)?;
    // The canonical owner may normalize a compressed physical tip to its
    // logical root. Verify that exact relation once, on this same profile.
    let path = format!(
        "/api/sessions/{}/latest-descendant",
        crate::desktop_api::enc(root)
    );
    let proof = tokio::time::timeout(std::time::Duration::from_secs(3), api.get(&path))
        .await
        .ok()?
        .ok()?;
    lineage_proves(root, requested, &proof).then(|| (live.into(), root.into()))
}

async fn handle_incoming_frame(
    frame: IncomingFrame,
    pending: &mut HashMap<String, PendingRpc>,
    out_tx: &mpsc::UnboundedSender<String>,
    ev_tx: &async_channel::Sender<BackendEvent>,
    debug_ws: bool,
    verified: &mut bool,
    desktop: Option<&crate::desktop_api::Api>,
) {
    match frame {
        IncomingFrame::Response {
            id,
            result,
            error,
            well_formed,
        } => {
            let Some(rpc) = pending.remove(&id) else {
                return;
            };
            if let PendingRpc::Answer(key) = rpc {
                let error = error.map(|e| e.message).or_else(|| {
                    let v = result.as_ref()?;
                    v["error"].as_str().map(str::to_owned)
                });
                let _ = ev_tx.send(BackendEvent::AnswerResult { key, error }).await;
                return;
            }
            if let PendingRpc::Desktop { reply, first } = rpc {
                let _ = reply.send(if first && !well_formed {
                    Err(crate::desktop_api::WireError::Invalid)
                } else {
                    match error {
                        Some(err) => Err(crate::desktop_api::WireError::Remote(err)),
                        None => Ok(result.unwrap_or(serde_json::Value::Null)),
                    }
                });
                return;
            }
            // Hermes sends its initial gateway.ready before dispatching any
            // RPC. When bootstrap answers first, this socket never advertised
            // canonical create options; a late notification cannot arm it.
            if !*verified && matches!(rpc, PendingRpc::SessionList) {
                if let Some(api) = desktop {
                    api.note_gateway_ready(false);
                }
            }
            if let Some(err) = error {
                if !*verified && matches!(rpc, PendingRpc::SessionList) {
                    // Chat readiness depends on the session API, not optional plugins.
                    *verified = true;
                    let _ = ev_tx
                        .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                            err.message.clone(),
                        )))
                        .await;
                }
                match rpc {
                    PendingRpc::SessionResume {
                        selection,
                        for_spotlight,
                        ..
                    } => {
                        let _ = ev_tx
                            .send(BackendEvent::ResumeFailed {
                                selection,
                                for_spotlight,
                                message: err.message,
                            })
                            .await;
                    }
                    PendingRpc::Ping | PendingRpc::Capabilities => {}
                    PendingRpc::ModelOptions { owner } => {
                        let _ = ev_tx
                            .send(BackendEvent::ModelCatalogue {
                                owner,
                                state: crate::state::ModelCatalogue::Failed,
                            })
                            .await;
                    }
                    PendingRpc::SessionCreate {
                        for_spotlight: true,
                        ..
                    } => {
                        let _ = ev_tx
                            .send(BackendEvent::SpotlightStartFailed(err.message))
                            .await;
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
                    PendingRpc::HermesConfigSet { key } => {
                        let _ = ev_tx
                            .send(BackendEvent::HermesConfigSaved {
                                key,
                                ok: false,
                                message: err.message,
                            })
                            .await;
                    }
                    PendingRpc::PromptSubmit { session_id } => {
                        let _ = ev_tx
                            .send(BackendEvent::PromptRejected {
                                session_id,
                                message: err.message,
                            })
                            .await;
                    }
                    PendingRpc::AttachStep { plan } => {
                        let _ = ev_tx
                            .send(BackendEvent::PromptRejected {
                                session_id: plan.session_id,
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
            if !*verified && matches!(rpc, PendingRpc::SessionList) {
                if let Some(api) = desktop {
                    api.note_first_protocol(&val);
                }
                *verified = true;
                let _ = ev_tx
                    .send(BackendEvent::ConnectionChanged(ConnectionStatus::Connected))
                    .await;
            }
            match rpc {
                PendingRpc::Desktop { .. } | PendingRpc::Answer(_) => unreachable!(),
                PendingRpc::Capabilities
                | PendingRpc::Ping
                | PendingRpc::SimpleAck
                | PendingRpc::PromptSubmit { .. } => {}
                PendingRpc::AttachStep { mut plan } => {
                    if plan.current_is_image {
                        let path = val
                            .get("path")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let mime = val
                            .get("mime")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if path.is_empty() || mime.is_empty() {
                            let _ = ev_tx
                                .send(BackendEvent::PromptRejected {
                                    session_id: plan.session_id.clone(),
                                    message: "Не удалось прикрепить изображение".to_string(),
                                })
                                .await;
                        } else {
                            plan.staged.push((path, mime));
                            continue_attachment_plan(plan, pending, out_tx, debug_ws);
                        }
                    } else {
                        if let Some(ref_text) = val.get("ref_text").and_then(|v| v.as_str()) {
                            if !plan.text.trim().is_empty() {
                                plan.text.push(' ');
                            }
                            plan.text.push_str(ref_text);
                        }
                        continue_attachment_plan(plan, pending, out_tx, debug_ws);
                    }
                }
                PendingRpc::SessionList => {
                    let sessions = parse_session_list(&val);
                    let _ = ev_tx.send(BackendEvent::SessionsLoaded(sessions)).await;
                }
                PendingRpc::SessionCreate {
                    owner,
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
                    let invalid = !crate::desktop_api::saved_history::valid_id(&live_id)
                        || !crate::desktop_api::saved_history::valid_id(&stored_id)
                        || val.get("ok").is_some_and(|ok| ok.as_bool() != Some(true))
                        || owner.as_ref().is_some_and(|api| {
                            val["info"]
                                .get("profile_name")
                                .is_some_and(|p| p.as_str() != Some(&api.profile))
                        });
                    if invalid {
                        if for_spotlight {
                            let _ = ev_tx
                                .send(BackendEvent::SpotlightStartFailed(
                                    "Hermes did not confirm the new chat".into(),
                                ))
                                .await;
                        }
                        return;
                    }
                    let title = val
                        .get("info")
                        .and_then(|i| i.get("title"))
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let execution_generation = val
                        .get("execution_generation")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let _ = ev_tx
                        .send(BackendEvent::SessionCreated {
                            owner,
                            live_id: live_id.clone(),
                            stored_id,
                            title,
                            for_spotlight,
                            execution_generation,
                        })
                        .await;
                    send_session_info(ev_tx, &live_id, &val).await;
                    if let Some((text, atts)) = pending_prompt {
                        queue_attachments_and_prompt(
                            &live_id, &text, &atts, pending, out_tx, debug_ws,
                        );
                    }
                    let list_req = build_session_list(&next_id("list"), 100);
                    let line = list_req.to_json_line();
                    pending.insert(list_req.id, PendingRpc::SessionList);
                    let _ = out_tx.send(line);
                }
                PendingRpc::SessionResume {
                    selection,
                    for_spotlight,
                    requested,
                    owner,
                } => {
                    let scope = scoped_resume(&val, &requested, owner.as_ref()).await;
                    let Some((live_id, stored_id)) = scope else {
                        let _ = ev_tx.send(BackendEvent::ResumeFailed { selection, for_spotlight, message: "Hermes returned a different session or profile; history was not applied".into() }).await;
                        return;
                    };
                    let title = val
                        .get("info")
                        .and_then(|i| i.get("title"))
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let running = val
                        .get("running")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let mut messages = parse_transcript_messages(&val);
                    crate::transcript::recovery::apply(&mut messages, &val, running);
                    let tools = parse_tools_map(val.get("info").and_then(|i| i.get("tools")));
                    if !tools.is_empty() {
                        let _ = ev_tx.send(BackendEvent::ToolsLoaded(tools)).await;
                    }
                    let usage = val
                        .get("info")
                        .and_then(|i| i.get("usage"))
                        .and_then(parse_context_usage);
                    let execution_generation = val
                        .get("execution_generation")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let _ = ev_tx
                        .send(BackendEvent::SessionResumed {
                            selection,
                            owner,
                            live_id: live_id.clone(),
                            stored_id,
                            title,
                            messages,
                            running,
                            for_spotlight,
                            execution_generation,
                        })
                        .await;
                    send_session_info(ev_tx, &live_id, &val).await;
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
                                    s.get("session_key").and_then(|v| v.as_str())
                                        == Some(&stored_id)
                                        || s.get("id").and_then(|v| v.as_str()) == Some(&stored_id)
                                })
                                .filter_map(|s| {
                                    s.get("id").and_then(|v| v.as_str()).map(|x| x.to_string())
                                })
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
                    let ok = val
                        .get("installed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let _ = ev_tx.send(BackendEvent::SkillInstalled { name, ok }).await;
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
                PendingRpc::ModelOptions { owner } => {
                    let scoped = owner.as_ref().is_none_or(|api| {
                        ["profile", "profile_name"].iter().all(|field| {
                            val.get(field)
                                .is_none_or(|v| v.as_str() == Some(&api.profile))
                        })
                    });
                    let state = (well_formed && scoped)
                        .then(|| crate::protocol::model_picker::catalogue(&val))
                        .flatten()
                        .map(|catalogue| {
                            crate::state::ModelCatalogue::Ready(std::sync::Arc::new(catalogue))
                        })
                        .unwrap_or(crate::state::ModelCatalogue::Failed);
                    let _ = ev_tx
                        .send(BackendEvent::ModelCatalogue { owner, state })
                        .await;
                }
                PendingRpc::CommandsCatalog => {
                    let cmds = parse_commands_catalog(&val);
                    let _ = ev_tx.send(BackendEvent::CommandsCatalogLoaded(cmds)).await;
                }
                PendingRpc::SessionCompress { session_id } => {
                    let msg = val
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Context compacted")
                        .to_string();
                    let _ = ev_tx
                        .send(BackendEvent::SessionCompressed {
                            session_id,
                            message: msg,
                        })
                        .await;
                }
                PendingRpc::SessionSteer => {}
                PendingRpc::SlashExec { session_id } => {
                    let output = val
                        .get("output")
                        .or_else(|| val.get("notice"))
                        .or_else(|| val.get("warning"))
                        .or_else(|| val.get("display"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !output.is_empty() {
                        let _ = ev_tx
                            .send(BackendEvent::SlashOutput { session_id, output })
                            .await;
                    } else if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
                        let req = build_prompt_submit(&next_id("prompt"), &session_id, msg);
                        let line = req.to_json_line();
                        pending.insert(
                            req.id,
                            PendingRpc::PromptSubmit {
                                session_id: session_id.clone(),
                            },
                        );
                        let _ = out_tx.send(line);
                    }
                }
                PendingRpc::McpServersList => {
                    let rows = parse_mcp_servers_list(&val);
                    let _ = ev_tx.send(BackendEvent::McpServersLoaded(rows)).await;
                }
                PendingRpc::McpServersStatus => {
                    // Status is merged in UI or refreshed via list+status; trigger list if needed
                    let rows = parse_mcp_servers_list(&val);
                    if !rows.is_empty() {
                        let _ = ev_tx.send(BackendEvent::McpServersLoaded(rows)).await;
                    }
                    let _ = apply_mcp_servers_status;
                }
                PendingRpc::McpAction { refresh_list } => {
                    let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(true);
                    let message = val
                        .get("error")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            if let Some(tools) = val.get("tools").and_then(|v| v.as_array()) {
                                format!("OK ({} tools)", tools.len())
                            } else {
                                "OK".to_string()
                            }
                        });
                    let _ = ev_tx
                        .send(BackendEvent::McpActionResult { message, ok })
                        .await;
                    if refresh_list {
                        let req1 = build_mcp_servers_list(&next_id("mcplist"));
                        let line1 = req1.to_json_line();
                        pending.insert(req1.id, PendingRpc::McpServersList);
                        let _ = out_tx.send(line1);
                        let req2 = build_mcp_servers_status(&next_id("mcpstat"));
                        let line2 = req2.to_json_line();
                        pending.insert(req2.id, PendingRpc::McpServersStatus);
                        let _ = out_tx.send(line2);
                    }
                }
                PendingRpc::PluginsList => {
                    let rows = parse_plugins_list(&val);
                    let _ = ev_tx.send(BackendEvent::PluginsLoaded(rows)).await;
                }
                PendingRpc::PluginsToggle => {
                    let req = build_plugins_list(&next_id("pluglist"));
                    let line = req.to_json_line();
                    pending.insert(req.id, PendingRpc::PluginsList);
                    let _ = out_tx.send(line);
                }
            }
        }
        IncomingFrame::ServerRequest { id: _, request } => match request {
            ServerRequest::Prompt(p) => {
                let _ = ev_tx.send(BackendEvent::Request(p)).await;
            }
            ServerRequest::Other { .. } => {}
        },
        IncomingFrame::Event(ev) => {
            let mapped = match ev {
                GatewayEvent::GatewayReady { canonical } => desktop
                    .filter(|api| api.note_gateway_ready(canonical))
                    .map(|api| BackendEvent::CanonicalGatewayReady(api.clone())),
                GatewayEvent::Generation {
                    session_id,
                    generation,
                } => Some(BackendEvent::ExecutionGeneration {
                    session_id,
                    generation,
                }),
                GatewayEvent::Prompt(p) => Some(BackendEvent::Request(p)),
                GatewayEvent::SessionsChanged => Some(BackendEvent::SessionsChanged),
                GatewayEvent::SessionUpdated { session_id, data } => {
                    Some(BackendEvent::SessionInfo { session_id, data })
                }
                GatewayEvent::Subagent {
                    session_id,
                    kind,
                    data,
                } => Some(BackendEvent::Subagent {
                    session_id,
                    kind,
                    data,
                }),
                GatewayEvent::MessageStart {
                    session_id,
                    turn,
                    notice,
                } => Some(BackendEvent::MessageStart {
                    session_id,
                    turn,
                    notice,
                }),
                GatewayEvent::MessageDelta {
                    session_id,
                    turn,
                    text,
                } => Some(BackendEvent::MessageDelta {
                    session_id,
                    turn,
                    text,
                }),
                GatewayEvent::ReasoningDelta {
                    session_id,
                    turn,
                    text,
                } => Some(BackendEvent::ReasoningDelta {
                    session_id,
                    turn,
                    text,
                }),
                GatewayEvent::MessageInterim {
                    session_id,
                    turn,
                    text,
                    already_streamed,
                } => Some(BackendEvent::MessageInterim {
                    session_id,
                    turn,
                    text,
                    already_streamed,
                }),
                GatewayEvent::MessageComplete {
                    session_id,
                    turn,
                    text,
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
                        turn,
                        text,
                        error,
                    })
                }
                GatewayEvent::SessionUsage { session_id, usage } => {
                    Some(BackendEvent::UsageUpdated { session_id, usage })
                }
                GatewayEvent::SessionReplayGap { session_id, order } => {
                    Some(BackendEvent::SessionReplayGap { session_id, order })
                }
                GatewayEvent::ToolGenerating {
                    session_id,
                    turn,
                    name,
                } => Some(BackendEvent::ToolGenerating {
                    session_id,
                    turn,
                    name,
                }),
                GatewayEvent::Tool {
                    session_id,
                    turn,
                    update,
                } => Some(BackendEvent::Tool {
                    session_id,
                    turn,
                    update,
                }),
                GatewayEvent::StatusUpdate {
                    session_id,
                    turn,
                    kind,
                    text,
                } => Some(BackendEvent::StatusUpdate {
                    session_id,
                    turn,
                    kind,
                    text,
                }),
                GatewayEvent::SessionTitle { session_id, title } => {
                    Some(BackendEvent::SessionTitleUpdated { session_id, title })
                }
                GatewayEvent::RequestCancel {
                    session_id,
                    generation,
                    request_id,
                } => Some(BackendEvent::RequestCancelled {
                    session_id,
                    generation,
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
async fn send_session_info(
    tx: &async_channel::Sender<BackendEvent>,
    sid: &str,
    v: &serde_json::Value,
) {
    let mut data = v["info"].as_object().cloned().unwrap_or_default();
    for field in [
        "prompts",
        "open_requests",
        "pending",
        "pending_submissions",
        "execution_generation",
        "todo_state",
        "revision",
        "last_sequence",
        "replay_epoch",
    ] {
        if let Some(value) = v.get(field) {
            data.insert(field.into(), value.clone());
        }
    }
    let _ = tx
        .send(BackendEvent::SessionInfo {
            session_id: sid.into(),
            data: data.into(),
        })
        .await;
}

fn dispatch_session_edit(
    api: &crate::desktop_api::Api,
    cmd: &UiCommand,
    tx: &async_channel::Sender<BackendEvent>,
) -> bool {
    let (sid, op, payload) = match cmd {
        UiCommand::RenameSession { session_id, title } => {
            (session_id, "rename", json!({"title":title}))
        }
        UiCommand::DeleteSession { stored_id, .. } => (stored_id, "delete", json!({})),
        UiCommand::CompressSession { live_session_id } => (live_session_id, "compress", json!({})),
        _ => return false,
    };
    let api = api.clone();
    let tx = tx.clone();
    let sid = sid.clone();
    tokio::spawn(async move {
        let reply = api.edit_session(&sid, op, payload.clone()).await;
        if !api.is_active() {
            return;
        }
        let event = match reply {
            Err(e) => BackendEvent::ManagementError(e),
            Ok(_) if op == "delete" => BackendEvent::SessionDeleted { stored_id: sid },
            Ok(_) if op == "rename" => BackendEvent::SessionTitleUpdated {
                session_id: sid,
                title: payload["title"].as_str().unwrap_or_default().into(),
            },
            Ok(data) => BackendEvent::SessionInfo {
                session_id: sid,
                data,
            },
        };
        let _ = tx.send(event).await;
    });
    true
}

#[cfg(test)]
mod tests;
