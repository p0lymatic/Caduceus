use crate::state::BackendEvent;
use axum::extract::State;
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::net::IpAddr;

#[derive(Clone)]
struct McpState {
    ev_tx: async_channel::Sender<BackendEvent>,
    auth_token: Option<String>,
}

pub async fn run_server(
    bind: String,
    auth_token: String,
    ev_tx: async_channel::Sender<BackendEvent>,
) {
    let token = auth_token.trim().to_string();
    if token.is_empty() && !bind_is_loopback(&bind) {
        tracing::error!(
            "Refusing to bind MCP overlay on non-loopback address {bind} without \
             [overlay].mcp_auth_token configured"
        );
        return;
    }

    let auth_required = !token.is_empty();
    let app = build_router(ev_tx, if auth_required { Some(token) } else { None });
    match tokio::net::TcpListener::bind(&bind).await {
        Ok(listener) => {
            if !auth_required {
                tracing::info!(
                    "MCP overlay server listening on http://{bind}/mcp (loopback, no auth)"
                );
            } else {
                tracing::info!(
                    "MCP overlay server listening on http://{bind}/mcp (Bearer auth required)"
                );
            }
            if let Err(err) = axum::serve(listener, app).await {
                tracing::error!("MCP overlay server error: {err}");
            }
        }
        Err(err) => {
            tracing::error!("Failed to bind MCP overlay server on {bind}: {err}");
        }
    }
}

fn build_router(ev_tx: async_channel::Sender<BackendEvent>, auth_token: Option<String>) -> Router {
    let st = McpState { ev_tx, auth_token };
    Router::new()
        .route("/health", get(health_handler))
        .route("/mcp", post(mcp_handler))
        .with_state(st)
}

fn bind_is_loopback(bind: &str) -> bool {
    let host = if let Some(rest) = bind.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else if let Some((h, _port)) = bind.rsplit_once(':') {
        h
    } else {
        bind
    };
    let host = host.trim();
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

fn is_authorized(configured_token: Option<&str>, auth_header: Option<&str>) -> bool {
    let Some(token) = configured_token else {
        return true;
    };
    auth_header
        .map(|h| h.trim() == format!("Bearer {token}"))
        .unwrap_or(false)
}

async fn health_handler() -> impl IntoResponse {
    (StatusCode::OK, Json(json!({ "status": "ok" })))
}

async fn mcp_handler(
    State(state): State<McpState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> impl IntoResponse {
    let auth_header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    if !is_authorized(state.auth_token.as_deref(), auth_header) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized: expected Authorization: Bearer <overlay.mcp_auth_token>" })),
        )
            .into_response();
    }

    let (status, body) = handle_mcp_json(&state.ev_tx, req).await;
    match body {
        Some(val) => (status, Json(val)).into_response(),
        None => status.into_response(),
    }
}

pub async fn handle_mcp_json(
    ev_tx: &async_channel::Sender<BackendEvent>,
    req: Value,
) -> (StatusCode, Option<Value>) {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let resp = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "caduceus-overlay",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            });
            (StatusCode::OK, Some(resp))
        }
        "notifications/initialized" => (StatusCode::ACCEPTED, None),
        "tools/list" => {
            let resp = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {
                            "name": "point_at",
                            "description": "Show a click-through pointer overlay at screen coordinates (0.0..1.0 or 0..1000).",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "x": { "type": "number" },
                                    "y": { "type": "number" },
                                    "label": { "type": "string" },
                                    "duration_sec": { "type": "integer", "minimum": 1 }
                                },
                                "required": ["x", "y"]
                            }
                        },
                        {
                            "name": "clear_pointer",
                            "description": "Hide the active pointer overlay.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {}
                            }
                        },
                        {
                            "name": "validate_ui",
                            "description": "Validate safe declarative caduceus-ui markup (with scoped CSS and inline SVG) without displaying it.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "markup": { "type": "string" }
                                },
                                "required": ["markup"]
                            }
                        },
                        {
                            "name": "show_ui",
                            "description": "Validate and render a safe native GTK4/libadwaita caduceus-ui interface in a side panel, standalone window, or composer dock.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "id": { "type": "string" },
                                    "markup": { "type": "string" },
                                    "surface": { "type": "string", "enum": ["panel", "window", "dock"] }
                                },
                                "required": ["markup"]
                            }
                        },
                        {
                            "name": "patch_ui",
                            "description": "Incrementally update an open caduceus-ui dock/window/panel by element id without re-sending the whole document.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "id": { "type": "string" },
                                    "ops": { "type": "array" }
                                },
                                "required": ["ops"]
                            }
                        },
                        {
                            "name": "close_ui",
                            "description": "Close an open caduceus-ui window/panel by id (or all MCP windows if id is omitted).",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "id": { "type": "string" }
                                }
                            }
                        }
                    ]
                }
            });
            (StatusCode::OK, Some(resp))
        }
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            match name {
                "point_at" => {
                    let Some(x) = args.get("x").and_then(|v| v.as_f64()) else {
                        return (
                            StatusCode::OK,
                            Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": -32602, "message": "Missing numeric 'x'" }
                            })),
                        );
                    };
                    let Some(y) = args.get("y").and_then(|v| v.as_f64()) else {
                        return (
                            StatusCode::OK,
                            Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": -32602, "message": "Missing numeric 'y'" }
                            })),
                        );
                    };
                    let label = args
                        .get("label")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let duration_sec = args.get("duration_sec").and_then(|v| v.as_u64());

                    let _ = ev_tx
                        .send(BackendEvent::ShowPointer {
                            x,
                            y,
                            label,
                            duration_sec,
                        })
                        .await;

                    (
                        StatusCode::OK,
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": "ok" }]
                            }
                        })),
                    )
                }
                "clear_pointer" => {
                    let _ = ev_tx.send(BackendEvent::ClearPointer).await;
                    (
                        StatusCode::OK,
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": "ok" }]
                            }
                        })),
                    )
                }
                "validate_ui" => {
                    let Some(markup) = args.get("markup").and_then(|v| v.as_str()) else {
                        return (
                            StatusCode::OK,
                            Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": -32602, "message": "Missing string 'markup'" }
                            })),
                        );
                    };
                    let report = crate::genui::validate(markup);
                    let body = json!({
                        "ok": report.ok,
                        "title": report.title,
                        "warnings": report.warnings,
                        "errors": report.errors,
                    });
                    (
                        StatusCode::OK,
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "isError": !report.ok,
                                "content": [{ "type": "text", "text": body.to_string() }]
                            }
                        })),
                    )
                }
                "show_ui" => {
                    let Some(markup) = args.get("markup").and_then(|v| v.as_str()) else {
                        return (
                            StatusCode::OK,
                            Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": { "code": -32602, "message": "Missing string 'markup'" }
                            })),
                        );
                    };
                    let report = crate::genui::validate(markup);
                    if !report.ok {
                        let body = json!({
                            "ok": false,
                            "errors": report.errors,
                        });
                        return (
                            StatusCode::OK,
                            Some(json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "isError": true,
                                    "content": [{ "type": "text", "text": body.to_string() }]
                                }
                            })),
                        );
                    }
                    let ui_id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("mcp-default")
                        .to_string();
                    let surface = match args.get("surface").and_then(|v| v.as_str()) {
                        Some("panel") => crate::state::GenUiSurface::Panel,
                        Some("dock") | Some("composer") | Some("pinned") => {
                            crate::state::GenUiSurface::Dock
                        }
                        _ => crate::state::GenUiSurface::Window,
                    };
                    let _ = ev_tx
                        .send(BackendEvent::ShowGenUi {
                            id: ui_id.clone(),
                            source: markup.to_string(),
                            surface,
                        })
                        .await;
                    let body = json!({
                        "ok": true,
                        "id": ui_id,
                        "warnings": report.warnings,
                    });
                    (
                        StatusCode::OK,
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": body.to_string() }]
                            }
                        })),
                    )
                }
                "patch_ui" => {
                    let raw = args.to_string();
                    let patch = match crate::genui::parse_patch_json(&raw) {
                        Ok(p) => p,
                        Err(err) => {
                            let body = json!({ "ok": false, "errors": [err] });
                            return (
                                StatusCode::OK,
                                Some(json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "isError": true,
                                        "content": [{ "type": "text", "text": body.to_string() }]
                                    }
                                })),
                            );
                        }
                    };
                    let ui_id = patch
                        .id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let ops_count = patch.ops.len();
                    let _ = ev_tx
                        .send(BackendEvent::PatchGenUi { id: ui_id, patch })
                        .await;
                    let body = json!({ "ok": true, "ops": ops_count });
                    (
                        StatusCode::OK,
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": body.to_string() }]
                            }
                        })),
                    )
                }
                "close_ui" => {
                    let ui_id = args
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let _ = ev_tx.send(BackendEvent::CloseGenUi { id: ui_id }).await;
                    (
                        StatusCode::OK,
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": r#"{"ok":true}"# }]
                            }
                        })),
                    )
                }
                _ => (
                    StatusCode::OK,
                    Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": format!("Unknown tool: {name}") }
                    })),
                ),
            }
        }
        _ => (
            StatusCode::OK,
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            })),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_mcp_initialize_list_and_call() {
        let (tx, rx) = async_channel::unbounded::<BackendEvent>();

        let (st, resp) = handle_mcp_json(
            &tx,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            resp.unwrap()["result"]["serverInfo"]["name"],
            "caduceus-overlay"
        );

        let (st, resp) = handle_mcp_json(
            &tx,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let tools = resp.unwrap()["result"]["tools"].as_array().unwrap().clone();
        assert_eq!(tools.len(), 6);

        let (st, _) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "point_at",
                    "arguments": { "x": 0.5, "y": 0.4, "label": "Click", "duration_sec": 5 }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let ev1 = rx.recv().await.unwrap();
        assert!(matches!(
            ev1,
            BackendEvent::ShowPointer { x, y, label: Some(l), duration_sec: Some(5) }
            if (x - 0.5).abs() < 1e-6 && (y - 0.4).abs() < 1e-6 && l == "Click"
        ));

        let (st, _) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "clear_pointer", "arguments": {} }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let ev2 = rx.recv().await.unwrap();
        assert!(matches!(ev2, BackendEvent::ClearPointer));
    }

    #[test]
    fn test_bind_is_loopback() {
        assert!(bind_is_loopback("127.0.0.1:9741"));
        assert!(bind_is_loopback("localhost:9741"));
        assert!(bind_is_loopback("[::1]:9741"));
        assert!(!bind_is_loopback("0.0.0.0:9741"));
        assert!(!bind_is_loopback("192.168.1.10:9741"));
        assert!(!bind_is_loopback("[::]:9741"));
    }

    #[tokio::test]
    async fn test_mcp_genui_tools() {
        let (tx, rx) = async_channel::unbounded::<BackendEvent>();

        let valid = r#"<ui title="Demo"><text>Hello</text></ui>"#;
        let invalid = r#"<ui><script>alert(1)</script></ui>"#;

        let (st, resp) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": { "name": "validate_ui", "arguments": { "markup": valid } }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let r = resp.unwrap();
        assert_eq!(r["result"]["isError"], false);

        let (st, resp) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": { "name": "show_ui", "arguments": { "markup": invalid } }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let r = resp.unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(rx.is_empty());

        let (st, _) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "show_ui",
                    "arguments": { "id": "dash", "markup": valid, "surface": "panel" }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(matches!(
            rx.recv().await.unwrap(),
            BackendEvent::ShowGenUi {
                id,
                surface: crate::state::GenUiSurface::Panel,
                ..
            } if id == "dash"
        ));

        let (st, _) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 14,
                "method": "tools/call",
                "params": {
                    "name": "show_ui",
                    "arguments": { "id": "tasks", "markup": valid, "surface": "dock" }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(matches!(
            rx.recv().await.unwrap(),
            BackendEvent::ShowGenUi {
                id,
                surface: crate::state::GenUiSurface::Dock,
                ..
            } if id == "tasks"
        ));

        let (st, resp) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 15,
                "method": "tools/call",
                "params": {
                    "name": "patch_ui",
                    "arguments": {
                        "id": "tasks",
                        "ops": [{ "op": "set_text", "target": "t1", "text": "Done" }]
                    }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(resp.unwrap()["result"]["isError"].is_null());
        assert!(matches!(
            rx.recv().await.unwrap(),
            BackendEvent::PatchGenUi { id: Some(id), .. } if id == "tasks"
        ));

        let (st, resp) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 16,
                "method": "tools/call",
                "params": {
                    "name": "patch_ui",
                    "arguments": {
                        "id": "tasks",
                        "ops": [{ "op": "append", "target": "t1", "markup": "<script>x</script>" }]
                    }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(resp.unwrap()["result"]["isError"], true);
        assert!(rx.is_empty());

        let (st, _) = handle_mcp_json(
            &tx,
            json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": { "name": "close_ui", "arguments": { "id": "dash" } }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(matches!(
            rx.recv().await.unwrap(),
            BackendEvent::CloseGenUi { id: Some(id) } if id == "dash"
        ));
    }

    #[test]
    fn test_overlay_auth() {
        assert!(is_authorized(None, None));
        assert!(is_authorized(Some("s3cret"), Some("Bearer s3cret")));
        assert!(!is_authorized(Some("s3cret"), Some("Bearer wrong")));
        assert!(!is_authorized(Some("s3cret"), None));
        assert!(!is_authorized(Some("s3cret"), Some("Basic s3cret")));
    }
}
