use crate::state::BackendEvent;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

#[derive(Clone)]
struct McpState {
    ev_tx: async_channel::Sender<BackendEvent>,
}

pub async fn run_server(bind: String, ev_tx: async_channel::Sender<BackendEvent>) {
    let app = build_router(ev_tx);
    match tokio::net::TcpListener::bind(&bind).await {
        Ok(listener) => {
            tracing::info!("MCP overlay server listening on http://{bind}/mcp");
            if let Err(err) = axum::serve(listener, app).await {
                tracing::error!("MCP overlay server error: {err}");
            }
        }
        Err(err) => {
            tracing::error!("Failed to bind MCP overlay server on {bind}: {err}");
        }
    }
}

fn build_router(ev_tx: async_channel::Sender<BackendEvent>) -> Router {
    let st = McpState { ev_tx };
    Router::new()
        .route("/health", get(health_handler))
        .route("/mcp", post(mcp_handler))
        .with_state(st)
}

async fn health_handler() -> impl IntoResponse {
    (StatusCode::OK, Json(json!({ "status": "ok" })))
}

async fn mcp_handler(
    State(state): State<McpState>,
    Json(req): Json<Value>,
) -> impl IntoResponse {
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

        let (st, resp) = handle_mcp_json(&tx, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}})).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(resp.unwrap()["result"]["serverInfo"]["name"], "caduceus-overlay");

        let (st, resp) = handle_mcp_json(&tx, json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})).await;
        assert_eq!(st, StatusCode::OK);
        let tools = resp.unwrap()["result"]["tools"].as_array().unwrap().clone();
        assert_eq!(tools.len(), 2);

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
}
