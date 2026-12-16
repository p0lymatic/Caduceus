use crate::state::{
    ApprovalItem, ChatMessage, ContextUsage, MessageRole, SessionSummary, SkillCategory,
    SkillSearchHit, ToolCallItem, ToolStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: String,
    pub method: String,
    pub params: Value,
}

impl JsonRpcRequest {
    pub fn new(id: impl Into<String>, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id: id.into(),
            method: method.into(),
            params,
        }
    }

    pub fn to_json_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

#[derive(Debug, Clone)]
pub enum IncomingFrame {
    Response {
        id: String,
        result: Option<Value>,
        error: Option<RpcError>,
    },
    Event(GatewayEvent),
    ServerRequest {
        id: String,
        request: ServerRequest,
    },
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RpcError {
    pub code: Option<i64>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum ServerRequest {
    Approval(ApprovalItem),
    Other { method: String },
}

#[derive(Debug, Clone)]
pub enum GatewayEvent {
    GatewayReady,
    MessageStart {
        session_id: String,
    },
    MessageDelta {
        session_id: String,
        text: Option<String>,
    },
    ReasoningDelta {
        session_id: String,
        text: String,
    },
    MessageInterim {
        session_id: String,
        text: String,
        already_streamed: bool,
    },
    MessageComplete {
        session_id: String,
        text: String,
        status: String,
        error: Option<String>,
        usage: Option<ContextUsage>,
    },
    SessionUsage {
        session_id: String,
        usage: ContextUsage,
    },
    SessionInfo {
        session_id: String,
        model: String,
        tools: Vec<(String, Vec<String>)>,
    },
    ToolGenerating {
        session_id: String,
        name: String,
    },
    ToolStart {
        session_id: String,
        tool_id: String,
        name: String,
        args_text: String,
    },
    ToolComplete {
        session_id: String,
        tool_id: String,
        name: String,
        result_text: String,
        is_error: bool,
        duration_s: Option<f64>,
    },
    StatusUpdate {
        session_id: String,
        kind: String,
        text: String,
    },
    SessionTitle {
        session_id: String,
        title: String,
    },
    RequestCancel {
        session_id: String,
        request_id: String,
    },
    Error {
        session_id: Option<String>,
        message: String,
    },
}

pub fn parse_coalesced_frames(raw_text: &str) -> Vec<IncomingFrame> {
    let mut frames = Vec::new();
    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            frames.push(parse_frame_value(val));
        }
    }
    frames
}

pub fn parse_frame_value(val: Value) -> IncomingFrame {
    let has_method = val.get("method").and_then(|v| v.as_str()).is_some();
    let id_val = val.get("id").and_then(|v| {
        if let Some(s) = v.as_str() {
            Some(s.to_string())
        } else {
            v.as_i64().map(|n| n.to_string())
        }
    });

    if let (Some(id), true) = (&id_val, has_method) {
        let method = val
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let params = val.get("params").cloned().unwrap_or(Value::Null);
        if method == "approval" {
            let approval = parse_approval_item(Some(id.clone()), &params);
            return IncomingFrame::ServerRequest {
                id: id.clone(),
                request: ServerRequest::Approval(approval),
            };
        }
        return IncomingFrame::ServerRequest {
            id: id.clone(),
            request: ServerRequest::Other {
                method: method.to_string(),
            },
        };
    }

    if let Some(id) = id_val {
        let result = val.get("result").cloned();
        let error = val
            .get("error")
            .cloned()
            .and_then(|e| serde_json::from_value::<RpcError>(e).ok());
        return IncomingFrame::Response { id, result, error };
    }

    if has_method {
        let method = val
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if method == "event" {
            let params = val.get("params").cloned().unwrap_or(Value::Null);
            if let Some(ev) = parse_gateway_event(&params) {
                return IncomingFrame::Event(ev);
            }
        }
    }

    IncomingFrame::Unknown
}

fn parse_approval_item(server_rpc_id: Option<String>, params: &Value) -> ApprovalItem {
    let request_id = params
        .get("request_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let session_id = params
        .get("session_id")
        .or_else(|| params.get("gateway_session_id"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let kind = params.get("kind").and_then(|v| v.as_str()).unwrap_or("command");
    let command = match kind {
        "access" => params
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        "network" => params
            .get("host")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        _ => params
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
    };
    let description = params
        .get("description")
        .or_else(|| params.get("risk"))
        .or_else(|| params.get("label"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let tool_name = params
        .get("tool_name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    ApprovalItem {
        server_rpc_id,
        request_id,
        session_id,
        command,
        description,
        tool_name,
        resolved: None,
    }
}

fn parse_gateway_event(params: &Value) -> Option<GatewayEvent> {
    let ev_type = params.get("type")?.as_str()?;
    let sid = params
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let payload = params.get("payload").cloned().unwrap_or(Value::Null);

    match ev_type {
        "gateway.ready" => Some(GatewayEvent::GatewayReady),
        "message.start" => Some(GatewayEvent::MessageStart { session_id: sid }),
        "message.delta" => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            Some(GatewayEvent::MessageDelta {
                session_id: sid,
                text,
            })
        }
        "reasoning.delta" | "reasoning.available" | "thinking.delta" => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Some(GatewayEvent::ReasoningDelta {
                session_id: sid,
                text,
            })
        }
        "message.interim" => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let already_streamed = payload
                .get("already_streamed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            Some(GatewayEvent::MessageInterim {
                session_id: sid,
                text,
                already_streamed,
            })
        }
        "message.complete" => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let status = payload
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("complete")
                .to_string();
            let error = payload
                .get("error")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let usage = payload.get("usage").and_then(parse_context_usage);
            Some(GatewayEvent::MessageComplete {
                session_id: sid,
                text,
                status,
                error,
                usage,
            })
        }
        "session.usage" => {
            let usage = payload
                .get("usage")
                .and_then(parse_context_usage)
                .or_else(|| parse_context_usage(&payload))?;
            Some(GatewayEvent::SessionUsage {
                session_id: sid,
                usage,
            })
        }
        "session.info" => {
            let model = payload
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let tools = parse_tools_map(payload.get("tools"));
            Some(GatewayEvent::SessionInfo {
                session_id: sid,
                model,
                tools,
            })
        }
        "tool.generating" => {
            let name = payload
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Some(GatewayEvent::ToolGenerating {
                session_id: sid,
                name,
            })
        }
        "tool.start" => {
            let tool_id = payload
                .get("tool_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let name = payload
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let args_text = if let Some(s) = payload.get("args_text").and_then(|v| v.as_str()) {
                s.to_string()
            } else if let Some(args) = payload.get("args") {
                serde_json::to_string_pretty(args).unwrap_or_default()
            } else if let Some(ctx) = payload.get("context").and_then(|v| v.as_str()) {
                ctx.to_string()
            } else {
                String::new()
            };
            Some(GatewayEvent::ToolStart {
                session_id: sid,
                tool_id,
                name,
                args_text,
            })
        }
        "tool.complete" => {
            let tool_id = payload
                .get("tool_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let name = payload
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let result_text = if let Some(s) = payload.get("result_text").and_then(|v| v.as_str())
            {
                s.to_string()
            } else if let Some(s) = payload.get("summary").and_then(|v| v.as_str()) {
                s.to_string()
            } else if let Some(res) = payload.get("result") {
                if let Some(s) = res.as_str() {
                    s.to_string()
                } else {
                    serde_json::to_string_pretty(res).unwrap_or_default()
                }
            } else {
                String::new()
            };
            let is_error = payload
                .get("result")
                .and_then(|r| r.get("error"))
                .is_some_and(|e| !e.is_null())
                || result_text.starts_with("Error:");
            let duration_s = payload.get("duration_s").and_then(|v| v.as_f64());
            Some(GatewayEvent::ToolComplete {
                session_id: sid,
                tool_id,
                name,
                result_text,
                is_error,
                duration_s,
            })
        }
        "status.update" => {
            let kind = payload
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Some(GatewayEvent::StatusUpdate {
                session_id: sid,
                kind,
                text,
            })
        }
        "session.title" => {
            let target_sid = payload
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or(&sid)
                .to_string();
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Some(GatewayEvent::SessionTitle {
                session_id: target_sid,
                title,
            })
        }
        "request.cancel" => {
            let request_id = payload
                .get("id")
                .or_else(|| payload.get("request_id"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            Some(GatewayEvent::RequestCancel {
                session_id: sid,
                request_id,
            })
        }
        "error" => {
            let message = payload
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown error")
                .to_string();
            Some(GatewayEvent::Error {
                session_id: if sid.is_empty() { None } else { Some(sid) },
                message,
            })
        }
        _ => None,
    }
}

pub fn parse_session_list(result: &Value) -> Vec<SessionSummary> {
    let Some(arr) = result.get("sessions").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|row| {
            let id = row.get("id")?.as_str()?.to_string();
            let title = row
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let preview = row
                .get("preview")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let display_title = if !title.is_empty() {
                title
            } else if !preview.is_empty() {
                preview.chars().take(48).collect()
            } else {
                id.chars().take(12).collect()
            };
            let started_at = row.get("started_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let message_count = row
                .get("message_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            Some(SessionSummary {
                stored_id: id,
                title: display_title,
                preview,
                started_at,
                message_count,
            })
        })
        .collect()
}

pub fn parse_transcript_messages(result: &Value) -> Vec<ChatMessage> {
    let Some(arr) = result.get("messages").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<ChatMessage> = Vec::new();
    for (idx, row) in arr.iter().enumerate() {
        let display_kind = row.get("display_kind").and_then(|v| v.as_str());
        if display_kind == Some("hidden") {
            continue;
        }
        let role_str = row.get("role").and_then(|v| v.as_str()).unwrap_or("assistant");
        let text = row
            .get("text")
            .or_else(|| row.get("content"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let reasoning = row
            .get("reasoning")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        match role_str {
            "user" => {
                out.push(ChatMessage {
                    id: format!("hist-{idx}"),
                    role: MessageRole::User,
                    text,
                    thinking: String::new(),
                    thinking_duration_s: None,
                    tools: Vec::new(),
                    attachments: Vec::new(),
                    approvals: Vec::new(),
                    is_streaming: false,
                });
            }
            "tool" => {
                let tool_id = row
                    .get("tool_call_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let name = row
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let args_text = row
                    .get("args")
                    .map(|a| serde_json::to_string_pretty(a).unwrap_or_default())
                    .unwrap_or_default();
                let tc = ToolCallItem {
                    tool_id,
                    name,
                    args_text,
                    result_text: Some(text),
                    status: ToolStatus::Done,
                    duration_s: None,
                };
                if let Some(last) = out.last_mut().filter(|m| m.role == MessageRole::Assistant) {
                    last.tools.push(tc);
                } else {
                    out.push(ChatMessage {
                        id: format!("hist-{idx}"),
                        role: MessageRole::Assistant,
                        text: String::new(),
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: vec![tc],
                        attachments: Vec::new(),
                        approvals: Vec::new(),
                        is_streaming: false,
                    });
                }
            }
            _ => {
                if text.is_empty() && reasoning.is_empty() {
                    continue;
                }
                out.push(ChatMessage {
                    id: format!("hist-{idx}"),
                    role: MessageRole::Assistant,
                    text,
                    thinking: reasoning,
                    thinking_duration_s: None,
                    tools: Vec::new(),
                    attachments: Vec::new(),
                    approvals: Vec::new(),
                    is_streaming: false,
                });
            }
        }
    }
    out
}

pub fn build_client_capabilities(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "client.capabilities",
        json!({
            "server_requests": true,
            "client": {
                "name": "caduceus",
                "version": env!("CARGO_PKG_VERSION"),
                "kind": "desktop"
            }
        }),
    )
}

pub fn build_ping(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "gateway.ping", json!({}))
}

pub fn build_session_list(id: &str, limit: usize) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "session.list", json!({ "limit": limit }))
}

pub fn build_session_create(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "session.create",
        json!({
            "source": "caduceus"
        }),
    )
}

pub fn build_session_resume(id: &str, stored_id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "session.resume",
        json!({
            "session_id": stored_id,
            "source": "caduceus"
        }),
    )
}

pub fn build_session_title(id: &str, session_id: &str, title: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "session.title",
        json!({
            "session_id": session_id,
            "title": title
        }),
    )
}

pub fn build_session_close(id: &str, live_id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "session.close", json!({ "session_id": live_id }))
}

pub fn build_session_delete(id: &str, stored_id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "session.delete", json!({ "session_id": stored_id }))
}

pub fn build_image_attach_bytes(
    id: &str,
    live_id: &str,
    base64_data: &str,
    filename: &str,
    ext: &str,
) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "image.attach_bytes",
        json!({
            "session_id": live_id,
            "content_base64": base64_data,
            "filename": filename,
            "ext": ext
        }),
    )
}

pub fn build_file_attach(
    id: &str,
    live_id: &str,
    data_url: &str,
    name: &str,
) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "file.attach",
        json!({
            "session_id": live_id,
            "data_url": data_url,
            "name": name
        }),
    )
}

pub fn build_prompt_submit(id: &str, live_id: &str, text: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "prompt.submit",
        json!({
            "session_id": live_id,
            "text": text
        }),
    )
}

pub fn build_session_interrupt(id: &str, live_id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "session.interrupt", json!({ "session_id": live_id }))
}

pub fn build_approval_respond(
    id: &str,
    live_id: &str,
    request_id: &str,
    allow: bool,
) -> JsonRpcRequest {
    let choice = if allow { "once" } else { "deny" };
    JsonRpcRequest::new(
        id,
        "approval.respond",
        json!({
            "session_id": live_id,
            "request_id": request_id,
            "choice": choice
        }),
    )
}

pub fn parse_context_usage(val: &Value) -> Option<ContextUsage> {
    let used = val
        .get("context_used")
        .or_else(|| val.get("context_tokens"))
        .or_else(|| val.get("total"))
        .and_then(|v| v.as_u64())?;
    let max = val
        .get("context_max")
        .or_else(|| val.get("context_length"))
        .and_then(|v| v.as_u64())
        .unwrap_or(128_000);
    let pct = val
        .get("context_percent")
        .and_then(|v| v.as_u64())
        .unwrap_or_else(|| {
            if max > 0 {
                ((used as f64 / max as f64) * 100.0).round() as u64
            } else {
                0
            }
        });
    Some(ContextUsage {
        used_tokens: used,
        max_tokens: max,
        percent: pct.min(100) as u8,
    })
}

pub fn parse_skills_list(val: &Value) -> Vec<SkillCategory> {
    let mut out = Vec::new();
    if let Some(obj) = val.get("skills").and_then(|v| v.as_object()) {
        for (cat, arr) in obj {
            let skills = arr
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !skills.is_empty() {
                out.push(SkillCategory {
                    category: cat.clone(),
                    skills,
                });
            }
        }
    }
    out.sort_by(|a, b| a.category.cmp(&b.category));
    out
}

pub fn parse_skills_search(val: &Value) -> Vec<SkillSearchHit> {
    val.get("results")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|row| {
                    Some(SkillSearchHit {
                        name: row.get("name")?.as_str()?.to_string(),
                        description: row
                            .get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_tools_map(val: Option<&Value>) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let Some(obj) = val.and_then(|v| v.as_object()) else {
        return out;
    };
    for (cat, arr) in obj {
        let items = arr
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !items.is_empty() {
            out.push((cat.clone(), items));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn parse_model_options(val: &Value) -> (String, Vec<String>) {
    let current = val
        .get("current")
        .or_else(|| val.get("current_model"))
        .or_else(|| val.get("model"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut models: Vec<String> = Vec::new();
    let mut push_unique = |m: &str| {
        let trimmed = m.trim();
        if !trimmed.is_empty() && !models.iter().any(|x| x == trimmed) {
            models.push(trimmed.to_string());
        }
    };

    if !current.is_empty() {
        push_unique(&current);
    }

    if let Some(providers) = val.get("providers").and_then(|v| v.as_array()) {
        for p in providers {
            if let Some(feat) = p.get("featured_models").and_then(|v| v.as_array()) {
                for m in feat {
                    if let Some(s) = m.as_str() {
                        push_unique(s);
                    }
                }
            }
            if let Some(arr) = p.get("models").and_then(|v| v.as_array()) {
                for m in arr.iter().take(40) {
                    if let Some(s) = m.as_str() {
                        push_unique(s);
                    }
                }
            }
        }
    }

    (current, models)
}

pub fn build_model_options(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "model.options", json!({}))
}

pub fn build_session_active_list(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "session.active_list", json!({}))
}

pub fn build_skills_manage(id: &str, action: &str, query: Option<&str>) -> JsonRpcRequest {
    let mut params = json!({ "action": action });
    if let Some(q) = query {
        params["query"] = json!(q);
    }
    JsonRpcRequest::new(id, "skills.manage", params)
}

pub fn build_skills_reload(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "skills.reload", json!({}))
}

pub fn build_config_get(id: &str, key: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "config.get", json!({ "key": key }))
}

pub fn build_config_set(id: &str, key: &str, value: Value) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "config.set", json!({ "key": key, "value": value }))
}

pub fn build_server_request_reply(srq_id: &str, result: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": srq_id,
        "result": result
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_coalesced_events_and_requests() {
        let batch = concat!(
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"gateway.ready\",\"payload\":{\"heartbeat\":true}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"message.delta\",\"session_id\":\"s1\",\"payload\":{\"text\":\"Hello\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"reasoning.delta\",\"session_id\":\"s1\",\"payload\":{\"text\":\"Thinking...\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"tool.start\",\"session_id\":\"s1\",\"payload\":{\"tool_id\":\"t1\",\"name\":\"bash\",\"args\":{\"command\":\"ls\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"tool.complete\",\"session_id\":\"s1\",\"payload\":{\"tool_id\":\"t1\",\"name\":\"bash\",\"result_text\":\"ok\",\"duration_s\":0.2}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":\"srq-1\",\"method\":\"approval\",\"params\":{\"request_id\":\"r1\",\"command\":\"rm -rf /tmp/x\",\"description\":\"Delete\",\"gateway_session_id\":\"s1\"}}\n"
        );
        let frames = parse_coalesced_frames(batch);
        assert_eq!(frames.len(), 6);
        assert!(matches!(frames[0], IncomingFrame::Event(GatewayEvent::GatewayReady)));
        assert!(matches!(
            &frames[1],
            IncomingFrame::Event(GatewayEvent::MessageDelta { session_id, text: Some(t) })
            if session_id == "s1" && t == "Hello"
        ));
        assert!(matches!(
            &frames[2],
            IncomingFrame::Event(GatewayEvent::ReasoningDelta { session_id, text })
            if session_id == "s1" && text == "Thinking..."
        ));
        assert!(matches!(
            &frames[3],
            IncomingFrame::Event(GatewayEvent::ToolStart { tool_id, name, .. })
            if tool_id == "t1" && name == "bash"
        ));
        assert!(matches!(
            &frames[4],
            IncomingFrame::Event(GatewayEvent::ToolComplete { tool_id, result_text, .. })
            if tool_id == "t1" && result_text == "ok"
        ));
        assert!(matches!(
            &frames[5],
            IncomingFrame::ServerRequest { id, request: ServerRequest::Approval(a) }
            if id == "srq-1" && a.request_id == "r1" && a.command == "rm -rf /tmp/x"
        ));
    }
}
