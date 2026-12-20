use crate::config::{Config, HermesInstance};
use crate::state::{BackendEvent, ConnectionStatus, UiCommand};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

static OC_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_oc_id() -> String {
    format!("oc-{}", OC_SEQ.fetch_add(1, Ordering::Relaxed))
}

pub async fn run_openclaw_backend(
    instance: &HermesInstance,
    debug_ws: bool,
    ui_rx: &async_channel::Receiver<UiCommand>,
    ev_tx: &async_channel::Sender<BackendEvent>,
) -> Option<Config> {
    let url = if instance.ws_url.trim().is_empty() {
        "ws://127.0.0.1:18789".to_string()
    } else {
        instance.ws_url.trim().to_string()
    };

    let mut req = match url.as_str().into_client_request() {
        Ok(r) => r,
        Err(err) => {
            let _ = ev_tx
                .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                    format!("OpenClaw URL: {err}"),
                )))
                .await;
            return None;
        }
    };

    if !instance.auth_token.trim().is_empty() {
        let val = format!("Bearer {}", instance.auth_token.trim());
        if let Ok(hv) = HeaderValue::from_str(&val) {
            req.headers_mut().insert("Authorization", hv);
        }
    }

    let (ws_stream, resp) = match tokio_tungstenite::connect_async(req).await {
        Ok(pair) => pair,
        Err(err) => {
            let _ = ev_tx
                .send(BackendEvent::ConnectionChanged(ConnectionStatus::Error(
                    format!("{err}"),
                )))
                .await;
            return None;
        }
    };

    if debug_ws {
        eprintln!("[OpenClaw] Handshake HTTP {}", resp.status());
    }

    let (mut write, mut read) = ws_stream.split();

    let hello = json!({
        "type": "req",
        "id": next_oc_id(),
        "method": "connect",
        "params": {
            "minProtocol": 3,
            "maxProtocol": 3,
            "client": {
                "id": "caduceus",
                "version": env!("CARGO_PKG_VERSION"),
                "platform": "linux",
                "mode": "operator"
            },
            "auth": if instance.auth_token.trim().is_empty() {
                Value::Null
            } else {
                json!({ "token": instance.auth_token.trim() })
            }
        }
    });
    let _ = write.send(Message::Text(hello.to_string().into())).await;

    let _ = ev_tx
        .send(BackendEvent::ConnectionChanged(ConnectionStatus::Connected))
        .await;

    let session_key = "main".to_string();
    let _ = ev_tx
        .send(BackendEvent::SessionCreated {
            owner: None,
            live_id: session_key.clone(),
            stored_id: session_key.clone(),
            title: instance.name.clone(),
            for_spotlight: false,
            execution_generation: 0,
        })
        .await;

    loop {
        tokio::select! {
            ws_msg = read.next() => {
                match ws_msg {
                    Some(Ok(Message::Text(text))) => {
                        if debug_ws {
                            eprintln!("[OpenClaw <-] {}", text.as_str());
                        }
                        let Ok(val) = serde_json::from_str::<Value>(text.as_str()) else {
                            continue;
                        };
                        let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        if kind == "event" {
                            let ev_name = val.get("event").and_then(|v| v.as_str()).unwrap_or("");
                            let payload = val.get("payload").cloned().unwrap_or(Value::Null);
                            match ev_name {
                                "chat" | "agent" => {
                                    let state_str = payload.get("state").and_then(|v| v.as_str()).unwrap_or("");
                                    if let Some(delta) = payload.get("delta").or_else(|| payload.get("text")).and_then(|v| v.as_str()) {
                                        let _ = ev_tx.send(BackendEvent::MessageDelta {
                                            session_id: session_key.clone(),
                                            turn: Default::default(),
                                            text: Some(delta.to_string()),
                                        }).await;
                                    }
                                    if state_str == "final" || state_str == "done" {
                                        let final_text = payload.get("message").and_then(|m| m.get("content")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                                        let _ = ev_tx.send(BackendEvent::MessageComplete {
                                            session_id: session_key.clone(),
                                            text: final_text,
                                            turn: Default::default(),
                                            error: None,
                                            error_surface: None,
                                        }).await;
                                    } else if state_str == "error" {
                                        let err = payload.get("errorMessage").and_then(|v| v.as_str()).unwrap_or("OpenClaw error").to_string();
                                        let _ = ev_tx.send(BackendEvent::MessageComplete {
                                            session_id: session_key.clone(),
                                            turn: Default::default(),
                                            text: String::new(),
                                            error: Some(err),
                                            error_surface: None,
                                        }).await;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return None,
                    _ => {}
                }
            }
            cmd_res = ui_rx.recv() => {
                match cmd_res {
                    Ok(UiCommand::Reconnect(cfg)) => return Some(cfg),
                    Ok(UiCommand::SubmitPrompt { text, .. }) => {
                        let _ = ev_tx.send(BackendEvent::MessageStart { turn: Default::default(), notice: None, session_id: session_key.clone() }).await;
                        let req = json!({
                            "type": "req",
                            "id": next_oc_id(),
                            "method": "chat.send",
                            "params": {
                                "sessionKey": session_key,
                                "message": text,
                                "idempotencyKey": uuid::Uuid::new_v4().to_string()
                            }
                        });
                        let _ = write.send(Message::Text(req.to_string().into())).await;
                    }
                    Ok(UiCommand::Interrupt { .. }) => {
                        let req = json!({
                            "type": "req",
                            "id": next_oc_id(),
                            "method": "chat.abort",
                            "params": { "sessionKey": session_key }
                        });
                        let _ = write.send(Message::Text(req.to_string().into())).await;
                    }
                    Ok(_) => {}
                    Err(_) => return None,
                }
            }
        }
    }
}
