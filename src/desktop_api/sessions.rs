//! Server-side compare-and-swap and idempotent retry for Desktop session edits.
use super::{enc, Api, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use tokio::sync::Mutex;
use uuid::Uuid;

/// The already-loaded sidebar inventory and an explicit Quick Switch
/// selection must stay on the same configured route and actual socket.
#[derive(Clone, Debug)]
pub struct ChatRoute {
    pub api: Api,
    draft: super::first_submit::DraftOwner,
}

impl ChatRoute {
    pub fn capture(api: &Api, config: &crate::config::Config) -> Option<Self> {
        let active = config.active_instance();
        let draft = super::first_submit::DraftOwner::from_config(config);
        let profile = if active.profile.is_empty() {
            "default"
        } else {
            &active.profile
        };
        (active.kind == crate::config::AgentKind::Hermes
            && api.is_active()
            && api.profile == profile
            && api.is_first_route(&draft, &active.ws_url, &active.auth_token))
        .then(|| Self {
            api: api.clone(),
            draft,
        })
    }

    pub fn same(&self, other: &Self) -> bool {
        self.api.same_connection(&other.api)
            && self.api.profile == other.api.profile
            && self.draft == other.draft
    }

    pub fn matches(&self, api: &Api, config: &crate::config::Config) -> bool {
        Self::capture(api, config).is_some_and(|route| self.same(&route))
    }
}

/// Cancellation is shared with the existing worker queue. No guard is
/// attached to the original sidebar/History paths.
#[derive(Clone, Debug)]
pub struct ResumeGuard {
    route: ChatRoute,
    active: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl ResumeGuard {
    pub fn new(route: ChatRoute) -> Self {
        Self {
            route,
            active: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        }
    }

    pub fn allows(&self, api: &Api, config: &crate::config::Config) -> bool {
        self.active.load(std::sync::atomic::Ordering::Acquire) && self.route.matches(api, config)
    }

    pub fn retire(&self) {
        self.active
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

type Key = (String, String, String, String);
#[derive(Default)]
pub(super) struct Edits(Mutex<HashMap<Key, Value>>);

fn identity(session: &str, snapshot: &Value, import: bool) -> Result<Value> {
    let absent = snapshot["exists"] == false;
    if snapshot["session_id"] != session
        || !(snapshot["exists"] == true || (import && absent))
        || !snapshot["runtime_revision"].is_u64()
        || (!absent && !snapshot["runtime_generation"].is_u64())
    {
        return Err(
            "Hermes did not return this session’s revision. Refresh the session list.".into(),
        );
    }
    let mut id = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":snapshot["runtime_revision"]});
    if !absent {
        id["expected_generation"] = snapshot["runtime_generation"].clone()
    }
    Ok(id)
}

impl Api {
    /// Archive, pin and rename share the HTTP endpoint with the official sidebar.
    /// The remaining policy and history operations belong to the live authority.
    pub async fn edit_session(&self, sid: &str, op: &str, payload: Value) -> Result<Value> {
        if sid.trim().is_empty() || !payload.is_object() {
            return Err("Invalid session edit".into());
        }
        let path = format!("/api/sessions/{}", enc(sid));
        let key = (
            self.profile.clone(),
            sid.to_owned(),
            op.to_owned(),
            payload.to_string(),
        );
        let identity = {
            let mut retained = self.inner.edits.0.lock().await;
            if let Some(id) = retained.get(&key) {
                id.clone()
            } else {
                let snap = self.get(&format!("{path}/mutation-snapshot")).await;
                let id = match snap {
                    Ok(snapshot) => identity(sid, &snapshot, op == "import")?,
                    // Only a genuinely absent route selects a legacy write, before any mutation.
                    Err(e) if !self.native() && e == "404 Not Found · Not Found" => json!({}),
                    Err(e) => return Err(e),
                };
                retained.insert(key.clone(), id.clone());
                id
            }
        };
        let res = self.dispatch_edit(sid, &path, op, payload, identity).await;
        let mut pending = self.inner.edits.0.lock().await;
        match &res {
            Ok(_) => pending.retain(|k, _| k.0 != key.0 || k.1 != key.1),
            Err(e)
                if e.starts_with("4")
                    || [
                        "revision_conflict",
                        "stale_generation",
                        "permission_denied",
                        "profile_mismatch",
                        "invalid_params",
                        "admission_conflict",
                        "session_busy",
                        "retained_receipts",
                        "runtime_coordination_required",
                        "unknown_execution",
                        "not_found",
                        "mutation_identity_required",
                        "not_supported",
                    ]
                    .iter()
                    .any(|k| e.contains(k)) =>
            {
                pending.remove(&key);
            }
            _ => {}
        }
        res
    }
    /// Never address a branch by a GTK index: tool folds, hidden rows and
    /// duplicate text make it different from the owner's history offset.
    pub async fn branch_at(&self, source: &str, row: u64) -> Result<String> {
        if row == 0 {
            return Err("Missing durable message ID".into());
        }
        let result = self
            .edit_session(source, "branch", json!({"through_message_id":row}))
            .await?;
        branch_child(source, &result).map(str::to_owned)
    }
    async fn dispatch_edit(
        &self,
        sid: &str,
        path: &str,
        op: &str,
        mut payload: Value,
        mut identity: Value,
    ) -> Result<Value> {
        match op {
            "delete" => {
                let mut url = path.to_string();
                if let Some(id) = identity["request_id"].as_str() {
                    url += &format!(
                        "?request_id={id}&expected_revision={}&expected_generation={}",
                        identity["expected_revision"], identity["expected_generation"]
                    );
                }
                self.delete(&url).await
            }
            "rename" | "archive" | "pin" | "read" | "import" => {
                payload
                    .as_object_mut()
                    .unwrap()
                    .extend(identity.as_object().unwrap().clone());
                payload["profile"] = json!(self.profile);
                if op == "import" {
                    self.post("/api/sessions/import", payload).await
                } else {
                    self.patch(path, payload).await
                }
            }
            _ if self.native() || identity["request_id"].is_string() => {
                identity["session_id"] = json!(sid);
                identity["operation"] = json!(op);
                identity["payload"] = payload;
                self.rpc("session.mutate", identity).await
            }
            "branch" if payload.get("through_message_id").is_some() => Err(
                "not_supported: This older gateway cannot branch at a verified message ID".into(),
            ),
            _ => {
                let method = match op {
                    "branch" => "session.branch",
                    "rewind" => "session.rewind",
                    "compress" => "session.compress",
                    "model" => "session.model",
                    "workspace" => "session.cwd.set",
                    _ => return Err(format!("Unsupported operation on this gateway · {op}")),
                };
                payload["session_id"] = json!(sid);
                self.rpc(method, payload).await
            }
        }
    }
}

fn branch_child<'a>(parent: &str, result: &'a Value) -> Result<&'a str> {
    if result["operation"]
        .as_str()
        .is_some_and(|op| op != "branch")
        || result["session_id"].as_str().is_some_and(|id| id != parent)
    {
        return Err("Hermes returned a different branch receipt".into());
    }
    result["branched_session_id"]
        .as_str()
        .or_else(|| result["child_session_id"].as_str())
        .filter(|s| !s.trim().is_empty() && *s != parent)
        .ok_or_else(|| "Hermes did not confirm a new child session".into())
}
#[test]
fn branch_receipt_must_name_a_new_session() {
    for value in [
        json!({"ok":true}),
        json!({"branched_session_id":""}),
        json!({"child_session_id":"parent"}),
        json!({"branched_session_id":17}),
    ] {
        assert!(branch_child("parent", &value).is_err());
    }
    for value in [
        json!({"branched_session_id":"child"}),
        json!({"child_session_id":"child"}),
    ] {
        assert_eq!(branch_child("parent", &value).unwrap(), "child");
    }
}
#[test]
fn validate_mutation_identity_before_any_write() {
    let mut snapshot =
        json!({"session_id":"x","exists":false,"runtime_revision":0,"runtime_generation":null});
    assert!(identity("x", &snapshot, false).is_err());
    assert!(identity("y", &snapshot, true).is_err());
    assert!(identity("x", &snapshot, true)
        .unwrap()
        .get("expected_generation")
        .is_none());
    snapshot["exists"] = json!(true);
    assert!(identity("x", &snapshot, false).is_err());
    snapshot["runtime_generation"] = json!(6);
    assert_eq!(
        identity("x", &snapshot, false).unwrap()["expected_generation"],
        6
    );
}

/// Import text into a new local conversation. Never adopt an untrusted
/// workspace, system prompt, command history or model from an external file.
pub fn conversation_text(messages: &Value) -> Vec<Value> {
    copy_text(messages, false)
}
pub fn copy_text(messages: &Value, from_hermes: bool) -> Vec<Value> {
    messages
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let role = match m["role"].as_str()? {
                "user" | "human" => "user",
                "assistant" => "assistant",
                _ => return None,
            };
            // Only visible text is seedable. Do not copy nested tool payloads,
            // reasoning, or attachment references out of a foreign content part.
            let field = m
                .get("display_content")
                .or_else(|| m.get("content"))
                .or_else(|| m.get("text"))?;
            let text: String = match field {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter(|part| {
                        matches!(
                            part["type"].as_str(),
                            Some("text" | "input_text" | "output_text")
                        )
                    })
                    .filter_map(|part| part["text"].as_str())
                    .collect(),
                _ => return None,
            };
            if text.trim().is_empty()
                || !matches!(
                    crate::transcript::project_with_source(m, role, &text, from_hermes),
                    crate::transcript::Projection::Conversation
                )
            {
                return None;
            }
            Some(json!({"role":role,"content":text}))
        })
        .collect()
}
impl Api {
    pub async fn import_transcript(
        &self,
        id: &str,
        title: &str,
        model: &str,
        messages: &Value,
    ) -> Result<()> {
        let text = conversation_text(messages);
        if text.is_empty() {
            return Err("No conversation text to import".into());
        }
        let mut row = json!({"id":id,"source":"gui","messages":text});
        if !model.trim().is_empty() {
            row["model"] = json!(model)
        }
        if !title.trim().is_empty() {
            row["title"] = json!(format!(
                "{} · {}",
                title
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(105)
                    .collect::<String>(),
                id.get(id.len().saturating_sub(6)..).unwrap_or(id)
            ));
        }
        let receipt = self
            .edit_session(id, "import", json!({"sessions":[row]}))
            .await?;
        if !receipt["imported_ids"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|a| a == id))
            && receipt["imported"] != 1
        {
            return Err("Hermes did not confirm the import".into());
        }
        Ok(())
    }
}
#[test]
fn import_skips_inactive_rows_and_privileged_fields() {
    let messages = json!([
        {"role":"system","content":"system prompt"},
        {"role":"assistant","content":"text","reasoning":"private","tool_calls":[{}]},
        {"role":"user","content":"old","active":0},
        {"role":"tool","content":"output"}
    ]);
    assert_eq!(
        conversation_text(&messages),
        vec![json!({"role":"assistant","content":"text"})]
    );
}
