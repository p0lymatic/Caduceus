use crate::state::{
    ChatMessage, ContextUsage, FrameOrder, McpServerRow, MessageRole, PluginRow, SessionSummary,
    SkillCategory, SkillSearchHit, SlashCommand, ToolCallItem, ToolRunScope, ToolUpdate, TurnStamp,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub mod model_picker;
mod tool_status;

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
        well_formed: bool,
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
    pub data: Option<Value>,
}

#[derive(Debug, Clone)]
pub enum ServerRequest {
    Prompt(Box<crate::prompts::Prompt>),
    Other { method: String },
}

#[derive(Debug, Clone)]
pub enum GatewayEvent {
    Prompt(Box<crate::prompts::Prompt>),
    Generation {
        session_id: String,
        generation: u64,
    },
    Subagent {
        session_id: String,
        kind: String,
        data: Value,
    },
    GatewayReady {
        canonical: bool,
    },
    SessionsChanged,
    SessionUpdated {
        session_id: String,
        data: Value,
    },
    MessageStart {
        session_id: String,
        turn: TurnStamp,
        notice: Option<ChatMessage>,
    },
    MessageDelta {
        session_id: String,
        turn: TurnStamp,
        text: Option<String>,
    },
    ReasoningDelta {
        session_id: String,
        turn: TurnStamp,
        text: String,
    },
    MessageInterim {
        session_id: String,
        turn: TurnStamp,
        text: String,
        already_streamed: bool,
    },
    MessageComplete {
        session_id: String,
        turn: TurnStamp,
        text: String,
        error: Option<String>,
        error_surface: Option<Box<crate::error_surface::ErrorSurface>>,
        usage: Option<ContextUsage>,
    },
    SessionUsage {
        session_id: String,
        usage: ContextUsage,
    },
    SessionReplayGap {
        session_id: String,
        order: FrameOrder,
    },
    ToolGenerating {
        session_id: String,
        turn: TurnStamp,
        name: String,
    },
    Tool {
        session_id: String,
        turn: TurnStamp,
        update: ToolUpdate,
    },
    TodoUpdated {
        session_id: String,
        payload: Value,
    },
    StatusUpdate {
        session_id: String,
        turn: TurnStamp,
        kind: String,
        text: String,
    },
    SessionTitle {
        session_id: String,
        title: String,
    },
    RequestCancel {
        session_id: String,
        generation: Option<u64>,
        request_id: String,
    },
    Error {
        session_id: Option<String>,
        message: String,
        error_surface: Option<Box<crate::error_surface::ErrorSurface>>,
    },
}

pub fn parse_coalesced_frames(raw_text: &str) -> Vec<IncomingFrame> {
    parse_connection_frames(raw_text, &mut Default::default())
}

/// Drop delayed frames belonging to superseded executions before they can
/// append text, settle a card or turn off the stop button on a later turn.
pub fn parse_connection_frames(
    raw: &str,
    generations: &mut std::collections::HashMap<String, u64>,
) -> Vec<IncomingFrame> {
    let mut frames = Vec::new();
    for val in raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let scope = if val["method"] == "event" {
            let v = &val["params"];
            v["session_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .and_then(|sid| {
                    tool_status::turn_stamp(v, &v["payload"])?
                        .generation
                        .map(|n| (sid.to_owned(), n))
                })
        } else {
            None
        };
        let frame = parse_frame_value(val);
        if let Some((sid, n)) = scope {
            let previous = generations.get(&sid).copied();
            if previous.is_some_and(|g| g > n) {
                continue;
            }
            // Only confirmed activity advances the fence. A generic RPC
            // ACK, a transient status, or a terminal frame for some other
            // admission cannot themselves replace the currently owned turn.
            if previous.is_none_or(|g| g < n)
                && matches!(
                    &frame,
                    IncomingFrame::Event(
                        GatewayEvent::MessageStart { .. }
                            | GatewayEvent::MessageDelta { .. }
                            | GatewayEvent::ReasoningDelta { .. }
                            | GatewayEvent::MessageInterim { .. }
                            | GatewayEvent::Tool {
                                update: ToolUpdate {
                                    phase: crate::state::ToolPhase::Started,
                                    ..
                                },
                                ..
                            }
                            | GatewayEvent::Prompt(_)
                            | GatewayEvent::SessionUpdated { .. }
                    )
                )
            {
                generations.insert(sid.clone(), n);
                frames.push(IncomingFrame::Event(GatewayEvent::Generation {
                    session_id: sid,
                    generation: n,
                }));
            }
        }
        frames.push(frame);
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
        let sid = params["session_id"]
            .as_str()
            .or_else(|| params["gateway_session_id"].as_str())
            .unwrap_or_default();
        if let Some(prompt) =
            crate::prompts::Prompt::parse(sid, method, &params, Some(val["id"].clone()), None)
        {
            return IncomingFrame::ServerRequest {
                id: id.clone(),
                request: ServerRequest::Prompt(Box::new(prompt)),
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
        let well_formed = val["jsonrpc"] == "2.0"
            && ((result.is_some() && val.get("error").is_none())
                || (result.is_none() && error.as_ref().is_some_and(|e| e.code.is_some())));
        return IncomingFrame::Response {
            id,
            result,
            error,
            well_formed,
        };
    }

    if has_method {
        let method = val
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if method == "event" {
            let params = val.get("params").cloned().unwrap_or(Value::Null);
            if let Some(ev) = parse_gateway_event(&params) {
                if matches!(ev, GatewayEvent::GatewayReady { .. })
                    && (val["jsonrpc"] != "2.0"
                        || val.get("id").is_some()
                        || val.get("result").is_some()
                        || val.get("error").is_some())
                {
                    return IncomingFrame::Unknown;
                }
                return IncomingFrame::Event(ev);
            }
        }
    }

    IncomingFrame::Unknown
}

fn parse_gateway_event(params: &Value) -> Option<GatewayEvent> {
    let ev_type = params.get("type")?.as_str()?;
    let sid = params
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let payload = params.get("payload").cloned().unwrap_or(Value::Null);
    let stamp = || tool_status::turn_stamp(params, &payload);

    match ev_type {
        kind if kind.starts_with("subagent.") && !sid.is_empty() => Some(GatewayEvent::Subagent {
            session_id: sid,
            kind: kind.into(),
            data: payload,
        }),
        "sessions.changed" => Some(GatewayEvent::SessionsChanged),
        "session.updated" | "session.info" => Some(GatewayEvent::SessionUpdated {
            session_id: sid,
            data: payload,
        }),
        "approval.request" | "clarify.request" => {
            let method = ev_type.strip_suffix(".request")?;
            let p = crate::prompts::Prompt::parse(
                &sid,
                method,
                &payload,
                None,
                params["execution_generation"].as_u64(),
            )?;
            Some(GatewayEvent::Prompt(Box::new(p)))
        }
        "approval.settled" | "clarify.settled" => Some(GatewayEvent::RequestCancel {
            session_id: sid,
            generation: stamp()?.generation,
            request_id: payload["prompt_id"].as_str()?.to_owned(),
        }),
        "session.replay_gap" if !sid.is_empty() => {
            let epoch = payload["replay_epoch"]
                .as_str()
                .filter(|s| !s.is_empty())?
                .to_owned();
            let seq = payload["latest_seq"].as_u64()?;
            Some(GatewayEvent::SessionReplayGap {
                session_id: sid,
                order: FrameOrder { epoch, seq },
            })
        }
        "gateway.ready"
            if ["session_id", "profile", "profile_name", "profile_id"]
                .iter()
                .all(|key| params.get(key).is_none() && payload.get(key).is_none()) =>
        {
            Some(GatewayEvent::GatewayReady {
                canonical: payload["session_authority"] == true,
            })
        }
        "message.start" if !sid.is_empty() && (payload.is_null() || payload.is_object()) => {
            let turn = stamp()?;
            let id = format!(
                "notice-{}",
                turn.id
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
            );
            let notice = crate::transcript::notice_message(
                &payload,
                payload["text"].as_str().unwrap_or(""),
                id,
            );
            Some(GatewayEvent::MessageStart {
                session_id: sid,
                turn,
                notice,
            })
        }
        "message.delta" if !sid.is_empty() => {
            let text = match payload.get("text")? {
                Value::String(s) => Some(s.clone()),
                Value::Null => None,
                _ => return None,
            };
            let turn = stamp()?;
            Some(GatewayEvent::MessageDelta {
                session_id: sid,
                turn,
                text,
            })
        }
        "reasoning.delta" | "reasoning.available" | "thinking.delta" if !sid.is_empty() => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let turn = stamp()?;
            Some(GatewayEvent::ReasoningDelta {
                session_id: sid,
                turn,
                text,
            })
        }
        "message.interim" if !sid.is_empty() => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let already_streamed = payload
                .get("already_streamed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let turn = stamp()?;
            Some(GatewayEvent::MessageInterim {
                session_id: sid,
                turn,
                text,
                already_streamed,
            })
        }
        "message.complete" if !sid.is_empty() && tool_status::terminal_message(&payload) => {
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let error = payload
                .get("error")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let error_surface = payload
                .get("error_surface")
                .and_then(crate::error_surface::parse_error_surface)
                .map(Box::new);
            let usage = payload.get("usage").and_then(parse_context_usage);
            Some(GatewayEvent::MessageComplete {
                session_id: sid,
                turn: stamp()?,
                text,
                error,
                error_surface,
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
        "tool.generating" if !sid.is_empty() => {
            let name = payload
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let turn = stamp()?;
            Some(GatewayEvent::ToolGenerating {
                session_id: sid,
                turn,
                name,
            })
        }
        "tool.start" | "tool.complete" if !sid.is_empty() => {
            let update = tool_status::parse_update(ev_type, params, &payload)?;
            Some(GatewayEvent::Tool {
                session_id: sid,
                turn: stamp()?,
                update,
            })
        }
        "todo.updated" if !sid.is_empty() => Some(GatewayEvent::TodoUpdated {
            session_id: sid,
            payload,
        }),
        "status.update" if !sid.is_empty() => {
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
            let turn = stamp()?;
            Some(GatewayEvent::StatusUpdate {
                session_id: sid,
                turn,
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
                generation: stamp()?.generation,
                request_id,
            })
        }
        "error" => {
            let message = payload
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown error")
                .to_string();
            let error_surface = payload
                .get("error_surface")
                .and_then(crate::error_surface::parse_error_surface)
                .map(Box::new);
            Some(GatewayEvent::Error {
                session_id: if sid.is_empty() { None } else { Some(sid) },
                message,
                error_surface,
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
                String::new()
            };
            let started_at = row
                .get("started_at")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let message_count = row
                .get("message_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let field = |key: &str| row[key].as_str().unwrap_or("").to_string();
            let flag = |key: &str| row[key] == true || row[key] == 1;
            Some(SessionSummary {
                source: field("source"),
                model: field("model"),
                cwd: field("cwd"),
                parent_id: field("parent_session_id"),
                archived: flag("archived"),
                unread: flag("unread"),
                pinned: flag("pinned"),
                running: flag("running"),
                last_active: row["last_active"]
                    .as_f64()
                    .or_else(|| row["last_activity_at"].as_f64())
                    .unwrap_or(started_at),
                stored_id: id,
                title: display_title,
                preview,
                started_at,
                message_count,
            })
        })
        .collect()
}

/// Extract plain text from a transcript row. Hermes may store message
/// content either as a plain string or as an array of content parts
/// (`[{"type":"text","text":"..."}]`); the latter used to parse to an
/// empty string, which made user messages render as empty bubbles.
fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => {
            let mut out = String::new();
            for part in parts {
                out.push_str(&value_text(part));
            }
            out
        }
        Value::Object(_) => {
            for key in ["text", "content", "value"] {
                if let Some(inner) = v.get(key) {
                    let t = value_text(inner);
                    if !t.is_empty() {
                        return t;
                    }
                }
            }
            String::new()
        }
        _ => String::new(),
    }
}

pub fn extract_content_text(row: &Value) -> String {
    // Even an empty display projection is authoritative.
    row.get("display_content")
        .map(value_text)
        .unwrap_or_else(|| raw_content_text(row))
}
pub(super) fn raw_content_text(row: &Value) -> String {
    for key in ["text", "content", "message"] {
        if let Some(v) = row.get(key) {
            let t = value_text(v);
            if !t.is_empty() {
                return t;
            }
        }
    }
    String::new()
}

pub fn parse_message_timestamp(row: &Value) -> Option<f64> {
    let raw = row.get("timestamp").or_else(|| row.get("created_at"))?;
    match raw {
        Value::Number(n) => {
            let v = n.as_f64()?;
            if !v.is_finite() || v <= 0.0 {
                return None;
            }
            Some(if v >= 10_000_000_000.0 { v / 1000.0 } else { v })
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
                let secs = dt.timestamp() as f64;
                return (secs.is_finite() && secs > 0.0).then_some(secs);
            }
            let v = trimmed.parse::<f64>().ok()?;
            if !v.is_finite() || v <= 0.0 {
                return None;
            }
            Some(if v >= 10_000_000_000.0 { v / 1000.0 } else { v })
        }
        _ => None,
    }
}

pub fn parse_transcript_messages(result: &Value) -> Vec<ChatMessage> {
    let Some(arr) = result.get("messages").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<ChatMessage> = Vec::new();
    let mut declared_calls = None;
    for (idx, row) in arr.iter().enumerate() {
        let wire_role = row["role"].as_str();
        match wire_role {
            // Record the raw Assistant row's declarations even if its text
            // is blank/hidden and the projection has no separate bubble.
            Some("assistant") => {
                declared_calls = row["tool_calls"].as_array().map(|calls| (idx, calls))
            }
            Some("tool") => {}
            _ => declared_calls = None,
        }
        let role_str = wire_role.unwrap_or("assistant");
        let timestamp = parse_message_timestamp(row);
        let text = extract_content_text(row);
        let reasoning = row
            .get("display_reasoning")
            .or_else(|| row.get("reasoning"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        // A message UID or a display index is never a database row. Only
        // the authority's row_id (WS) or id (REST) can name a rewind cut.
        let message_key = row["row_id"]
            .as_u64()
            .or_else(|| row["id"].as_u64())
            .filter(|n| *n > 0)
            .map(|id| format!("message-{id}"))
            .unwrap_or_else(|| format!("hist-{idx}"));
        match crate::transcript::project(row, role_str, &text) {
            crate::transcript::Projection::Hidden => continue,
            crate::transcript::Projection::Notice(n, body) => {
                let mut msg = ChatMessage::plain(message_key, MessageRole::Notice(n), body);
                msg.timestamp = timestamp;
                out.push(msg);
                continue;
            }
            crate::transcript::Projection::Conversation => {}
        }
        match role_str {
            "user" | "human" => {
                if text.is_empty() {
                    continue;
                }
                out.push(ChatMessage {
                    id: message_key,
                    role: MessageRole::User,
                    text,
                    thinking: String::new(),
                    thinking_duration_s: None,
                    tools: Vec::new(),
                    attachments: Vec::new(),
                    is_streaming: false,
                    timestamp,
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
                    .and_then(Value::as_str)
                    .or_else(|| row["tool_name"].as_str())
                    .unwrap_or("tool")
                    .to_string();
                let args_text = row
                    .get("args")
                    .map(|a| serde_json::to_string_pretty(a).unwrap_or_default())
                    .unwrap_or_default();
                let receipt = tool_status::history_receipt(row, text);
                let run_scope = declared_calls
                    .filter(|(_, calls)| {
                        !tool_id.is_empty()
                            && calls
                                .iter()
                                .any(|call| call["id"].as_str() == Some(tool_id.as_str()))
                    })
                    .map_or(ToolRunScope::Unbound, |(idx, _)| {
                        ToolRunScope::HistoryAssistant(idx)
                    });
                let tc = ToolCallItem {
                    tool_id,
                    run_scope,
                    name,
                    args_text,
                    status: tool_status::reported_status(row, receipt.as_deref()),
                    result_text: receipt,
                    duration_s: tool_status::duration(row),
                };
                if let Some(last) = out.last_mut().filter(|m| m.role == MessageRole::Assistant) {
                    last.tools.push(tc);
                } else {
                    out.push(ChatMessage {
                        id: message_key,
                        role: MessageRole::Assistant,
                        text: String::new(),
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: vec![tc],
                        attachments: Vec::new(),
                        is_streaming: false,
                        timestamp,
                    });
                }
            }
            _ => {
                if text.is_empty() && reasoning.is_empty() {
                    continue;
                }
                out.push(ChatMessage {
                    id: message_key,
                    role: MessageRole::Assistant,
                    text,
                    thinking: reasoning,
                    thinking_duration_s: None,
                    tools: Vec::new(),
                    attachments: Vec::new(),
                    is_streaming: false,
                    timestamp,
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
    // The Hermes gateway validates `source` against its surface vocabulary
    // (`cli`, `tui`, `gui`, `acp`, `tool`, `oneshot`). `gui` is the desktop
    // surface and maps to the `desktop` platform on the server.
    JsonRpcRequest::new(
        id,
        "session.create",
        json!({
            "source": "gui"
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

pub fn build_file_attach(id: &str, live_id: &str, data_url: &str, name: &str) -> JsonRpcRequest {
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
    build_prompt_submit_with_attachments(id, live_id, text, &[])
}

pub fn build_prompt_submit_with_attachments(
    id: &str,
    live_id: &str,
    text: &str,
    attachments: &[(String, String)],
) -> JsonRpcRequest {
    // The gateway requires a per-admission `submission_id` for idempotent
    // prompt admission; without it the request is refused as invalid_params.
    // Images staged via `image.attach_bytes` must be referenced here as
    // `{path, mime}` or the agent never receives them.
    let mut params = json!({
        "session_id": live_id,
        "text": text,
        "submission_id": uuid::Uuid::new_v4().to_string()
    });
    if !attachments.is_empty() {
        let rows: Vec<Value> = attachments
            .iter()
            .map(|(path, mime)| json!({ "path": path, "mime": mime }))
            .collect();
        params["attachments"] = Value::Array(rows);
    }
    JsonRpcRequest::new(id, "prompt.submit", params)
}

pub fn build_session_interrupt(
    id: &str,
    live_id: &str,
    execution_generation: u64,
) -> JsonRpcRequest {
    // The gateway fences Stop to the exact running execution generation; a
    // missing/stale generation is refused as `stale_generation`.
    JsonRpcRequest::new(
        id,
        "session.interrupt",
        json!({
            "session_id": live_id,
            "execution_generation": execution_generation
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

pub fn build_model_options(id: &str, profile: Option<&str>) -> JsonRpcRequest {
    let params = profile
        .map(|p| json!({"profile":p}))
        .unwrap_or_else(|| json!({}));
    JsonRpcRequest::new(id, "model.options", params)
}

pub fn build_session_compress(id: &str, session_id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "session.compress", json!({ "session_id": session_id }))
}

pub fn build_session_steer(
    id: &str,
    session_id: &str,
    text: &str,
    execution_generation: u64,
) -> JsonRpcRequest {
    // `session.steer` requires the integer generation of the running turn.
    JsonRpcRequest::new(
        id,
        "session.steer",
        json!({
            "session_id": session_id,
            "text": text,
            "execution_generation": execution_generation
        }),
    )
}

pub fn build_commands_catalog(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "commands.catalog", json!({}))
}

pub fn parse_commands_catalog(val: &Value) -> Vec<SlashCommand> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    if let Some(cats) = val.get("categories").and_then(|v| v.as_array()) {
        for cat in cats {
            let cat_name = cat
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("general")
                .to_string();
            if let Some(pairs) = cat.get("pairs").and_then(|v| v.as_array()) {
                for pair in pairs {
                    if let Some(arr) = pair.as_array() {
                        let name = arr
                            .first()
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim_start_matches('/')
                            .to_string();
                        let desc = arr
                            .get(1)
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if !name.is_empty() && seen.insert(name.clone()) {
                            out.push(SlashCommand {
                                name,
                                description: desc,
                                category: cat_name.clone(),
                            });
                        }
                    }
                }
            }
        }
    }

    if let Some(cmds) = val.get("commands").and_then(|v| v.as_object()) {
        for (raw_name, meta) in cmds {
            let name = raw_name.trim_start_matches('/').to_string();
            if !name.is_empty() && seen.insert(name.clone()) {
                let desc = meta
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let cat = meta
                    .get("category")
                    .and_then(|v| v.as_str())
                    .unwrap_or("general")
                    .to_string();
                out.push(SlashCommand {
                    name,
                    description: desc,
                    category: cat,
                });
            }
        }
    }

    out
}

pub fn build_slash_exec(id: &str, session_id: &str, command: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "slash.exec",
        json!({ "session_id": session_id, "command": command }),
    )
}

pub fn build_mcp_servers_list(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "mcp.servers.list", json!({}))
}

pub fn build_mcp_servers_status(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "mcp.servers.status", json!({}))
}

pub fn build_mcp_servers_test(id: &str, name: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "mcp.servers.test", json!({ "name": name }))
}

pub fn build_mcp_servers_add(id: &str, name: &str, config: Value) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "mcp.servers.add",
        json!({ "name": name, "config": config }),
    )
}

pub fn build_mcp_servers_remove(id: &str, name: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "mcp.servers.remove", json!({ "name": name }))
}

pub fn build_reload_mcp(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "reload.mcp", json!({}))
}

pub fn parse_mcp_servers_list(val: &Value) -> Vec<McpServerRow> {
    val.get("servers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let name = s.get("name")?.as_str()?.to_string();
                    let transport = s
                        .get("transport")
                        .and_then(|v| v.as_str())
                        .unwrap_or("stdio")
                        .to_string();
                    let url = s.get("url").and_then(|v| v.as_str()).map(|x| x.to_string());
                    let command = s
                        .get("command")
                        .and_then(|v| v.as_str())
                        .map(|x| x.to_string());
                    let enabled = s.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                    let source = s
                        .get("source")
                        .and_then(|v| v.as_str())
                        .unwrap_or("config")
                        .to_string();
                    let tools_count = s
                        .get("tools")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    Some(McpServerRow {
                        name,
                        transport,
                        url,
                        command,
                        enabled,
                        status: if enabled {
                            "configured".to_string()
                        } else {
                            "disabled".to_string()
                        },
                        tools_count,
                        source,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn apply_mcp_servers_status(rows: &mut [McpServerRow], val: &Value) {
    let Some(arr) = val.get("servers").and_then(|v| v.as_array()) else {
        return;
    };
    for st in arr {
        let Some(name) = st.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(row) = rows.iter_mut().find(|r| r.name == name) {
            if let Some(s) = st.get("status").and_then(|v| v.as_str()) {
                row.status = s.to_string();
            }
            if let Some(t) = st.get("tools").and_then(|v| v.as_u64()) {
                row.tools_count = t as usize;
            }
            if let Some(d) = st.get("disabled").and_then(|v| v.as_bool()) {
                row.enabled = !d;
            }
        }
    }
}

pub fn build_plugins_list(id: &str) -> JsonRpcRequest {
    JsonRpcRequest::new(id, "plugins.list", json!({}))
}

pub fn build_plugins_manage_toggle(id: &str, key: &str, enable: bool) -> JsonRpcRequest {
    JsonRpcRequest::new(
        id,
        "plugins.manage",
        json!({ "action": "toggle", "key": key, "enable": enable }),
    )
}

pub fn parse_plugins_list(val: &Value) -> Vec<PluginRow> {
    val.get("plugins")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let name = p.get("name")?.as_str()?.to_string();
                    let key = p
                        .get("key")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&name)
                        .to_string();
                    let version = p
                        .get("version")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
                    let description = p
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    Some(PluginRow {
                        name,
                        key,
                        version,
                        enabled,
                        description,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_only_accepts_durable_row_ids() {
        let v = json!({"messages":[
            {"row_id":43,"id":2,"role":"user","content":"first"},
            {"message_id":44,"role":"assistant","content":"second"},
            {"id":45,"role":"user","content":"third"}
        ]});
        let ids: Vec<_> = parse_transcript_messages(&v)
            .iter()
            .map(ChatMessage::saved_row)
            .collect();
        assert_eq!(ids, [Some(43), None, Some(45)]);
    }

    #[test]
    fn canonical_ready_is_a_strict_socket_advertisement() {
        let wire = |params: Value| json!({"jsonrpc":"2.0","method":"event","params":params});
        let ready = wire(json!({"type":"gateway.ready","payload":{"session_authority":true}}));
        assert!(matches!(
            parse_frame_value(ready.clone()),
            IncomingFrame::Event(GatewayEvent::GatewayReady { canonical: true })
        ));
        for advertised in [json!(false), json!("true"), json!(1), Value::Null] {
            let frame =
                wire(json!({"type":"gateway.ready","payload":{"session_authority":advertised}}));
            assert!(matches!(
                parse_frame_value(frame),
                IncomingFrame::Event(GatewayEvent::GatewayReady { canonical: false })
            ));
        }
        let mut malformed = ready.clone();
        malformed["jsonrpc"] = json!("1.0");
        assert!(matches!(
            parse_frame_value(malformed.clone()),
            IncomingFrame::Unknown
        ));
        malformed = ready.clone();
        malformed["id"] = Value::Null;
        assert!(matches!(
            parse_frame_value(malformed.clone()),
            IncomingFrame::Unknown
        ));
        malformed = ready;
        malformed["params"]["session_id"] = json!("some-other-chat");
        assert!(matches!(
            parse_frame_value(malformed),
            IncomingFrame::Unknown
        ));
        let scoped = wire(json!({"type":"gateway.ready","payload":{
            "session_authority":true,"profile_name":"foreign"
        }}));
        assert!(matches!(parse_frame_value(scoped), IncomingFrame::Unknown));
    }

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
        assert!(matches!(
            frames[0],
            IncomingFrame::Event(GatewayEvent::GatewayReady { canonical: false })
        ));
        assert!(matches!(
            &frames[1],
            IncomingFrame::Event(GatewayEvent::MessageDelta { session_id, text: Some(t), .. })
            if session_id == "s1" && t == "Hello"
        ));
        assert!(matches!(
            &frames[2],
            IncomingFrame::Event(GatewayEvent::ReasoningDelta { session_id, text, .. })
            if session_id == "s1" && text == "Thinking..."
        ));
        assert!(matches!(
            &frames[3],
            IncomingFrame::Event(GatewayEvent::Tool { update, .. })
            if update.id == "t1" && update.name.as_deref() == Some("bash")
                && matches!(update.phase, crate::state::ToolPhase::Started)
        ));
        assert!(matches!(
            &frames[4],
            IncomingFrame::Event(GatewayEvent::Tool { update, .. })
            if update.id == "t1" && matches!(&update.phase,
                crate::state::ToolPhase::Completed { receipt: Some(text), .. } if text == "ok")
        ));
        assert!(matches!(
            &frames[5],
            IncomingFrame::ServerRequest { id, request: ServerRequest::Prompt(a) }
            if id == "srq-1" && a.key.id == "r1" && matches!(&a.kind, crate::prompts::Kind::Approval {action,..} if action == "rm -rf /tmp/x")
        ));
    }

    #[test]
    fn test_transcript_user_content_parts() {
        let val = json!({
            "messages": [
                {"role": "user", "content": [{"type": "text", "text": "привет"}]},
                {"role": "human", "text": "ещё"},
                {"role": "user", "content": ""},
                {"role": "assistant", "content": [{"type": "text", "text": "ответ"}]}
            ]
        });
        let msgs = parse_transcript_messages(&val);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].role, MessageRole::User);
        assert_eq!(msgs[0].text, "привет");
        assert_eq!(msgs[1].role, MessageRole::User);
        assert_eq!(msgs[1].text, "ещё");
        assert_eq!(msgs[2].role, MessageRole::Assistant);
        assert_eq!(msgs[2].text, "ответ");
    }

    #[test]
    fn test_parse_todo_updated_event() {
        let frames = parse_coalesced_frames(
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"todo.updated\",\"session_id\":\"s1\",\"payload\":{\"revision\":2,\"todos\":[{\"id\":\"1\",\"content\":\"Fix bug\",\"status\":\"in_progress\"}]}}}\n",
        );
        assert_eq!(frames.len(), 1);
        assert!(matches!(
            &frames[0],
            IncomingFrame::Event(GatewayEvent::TodoUpdated { session_id, payload })
            if session_id == "s1" && payload["revision"] == 2
        ));
    }

    #[test]
    fn test_parse_message_timestamp_variants() {
        assert_eq!(
            parse_message_timestamp(&json!({"timestamp": 1_700_000_000})),
            Some(1_700_000_000.0)
        );
        assert_eq!(
            parse_message_timestamp(&json!({"timestamp": 1_700_000_000_000_i64})),
            Some(1_700_000_000.0)
        );
        assert_eq!(
            parse_message_timestamp(&json!({"created_at": "2023-11-14T22:13:20Z"})),
            Some(1_700_000_000.0)
        );
        assert_eq!(
            parse_message_timestamp(&json!({"timestamp": "1700000000"})),
            Some(1_700_000_000.0)
        );
        assert_eq!(parse_message_timestamp(&json!({"timestamp": 0})), None);
        assert_eq!(parse_message_timestamp(&json!({"timestamp": -5})), None);
        assert_eq!(
            parse_message_timestamp(&json!({"timestamp": "not-a-date"})),
            None
        );
        assert_eq!(parse_message_timestamp(&json!({})), None);
    }

    #[test]
    fn test_parse_error_surface_on_complete_and_error_events() {
        let complete = parse_coalesced_frames(
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"message.complete\",\"session_id\":\"s1\",\"payload\":{\"text\":\"\",\"error\":\"fail\",\"error_surface\":{\"layer\":\"provider\",\"code\":\"rate_limit\",\"provider_label\":\"OpenRouter\"}}}}\n",
        );
        assert!(matches!(
            &complete[0],
            IncomingFrame::Event(GatewayEvent::MessageComplete { error_surface: Some(s), .. })
            if s.layer == "provider" && s.code == "rate_limit"
        ));

        let err = parse_coalesced_frames(
            "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"type\":\"error\",\"session_id\":\"s1\",\"payload\":{\"message\":\"boom\"}}}\n",
        );
        assert!(matches!(
            &err[0],
            IncomingFrame::Event(GatewayEvent::Error { error_surface: None, message, .. })
            if message == "boom"
        ));
    }
}
