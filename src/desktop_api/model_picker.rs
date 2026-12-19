//! An explicit next-model choice, never a global configuration edit.
use super::{enc, Api};
use crate::protocol::model_picker::Choice;
use serde_json::{json, Value};

/// A create/resume on one socket cannot authorize model picks on a later
/// socket, even for the same host, profile and textual session ID.
#[derive(Clone, Debug)]
pub struct ConnectionProof {
    socket: std::sync::Weak<super::Connection>,
    profile: String,
}

impl ConnectionProof {
    pub fn matches(&self, api: &Api) -> bool {
        self.profile == api.profile && self.socket.ptr_eq(&std::sync::Arc::downgrade(&api.inner))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fence {
    pub revision: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickError {
    Read,
    Changed,
    Failed,
    Deferred,
    Confirmation,
    Preset,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Receipt {
    pub fence: Fence,
    pub choice: Choice,
}

/// Keep unusual inventory IDs displayable, but do not pass command-like
/// words, extra flags or the server's reserved reset word to a picker write.
pub fn selectable(choice: &Choice) -> bool {
    let token = |value: &str| {
        value.len() <= 512
            && value
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && value.bytes().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, b'.' | b'_' | b':' | b'/' | b'@' | b'+' | b'-')
            })
    };
    token(&choice.model) && token(&choice.provider) && !choice.model.eq_ignore_ascii_case("reset")
}

impl Api {
    /// Never issue config.set without a verified live session: a missing
    /// session can otherwise be interpreted as a profile-wide change.
    pub async fn apply_model_preset(
        &self,
        session: &str,
        preset: &crate::config::models::Preset,
        permit: Option<&super::first_submit::Permit>,
        current: impl Fn() -> bool,
    ) -> Result<(), PickError> {
        if !preset.valid() || !super::saved_history::valid_id(session) || self.profile.is_empty() {
            return Err(PickError::Preset);
        }
        for (key, value) in preset.settings() {
            if !self.is_active() || !current() {
                return Err(PickError::Changed);
            }
            let mut params =
                json!({"session_id":session,"profile":self.profile,"key":key,"value":value});
            if key == "reasoning" {
                params["scope"] = json!("session");
            }
            let result = self
                .rpc_wire("config.set", params, permit.map(|p| p.preparation()))
                .await
                .map_err(|_| PickError::Preset)?;
            if !setting_confirmed(&result, session, &self.profile, key, value) {
                return Err(PickError::Preset);
            }
        }
        Ok(())
    }

    pub fn model_connection_proof(&self) -> ConnectionProof {
        ConnectionProof {
            socket: std::sync::Arc::downgrade(&self.inner),
            profile: self.profile.clone(),
        }
    }

    /// This route reads the session's persistence record, not provider
    /// inventory or agent initialization (exact Hermes dashboard contract).
    pub async fn model_pick_fence(&self, session: &str) -> Result<Fence, PickError> {
        if !super::saved_history::valid_id(session) || self.profile.trim().is_empty() {
            return Err(PickError::Changed);
        }
        let bytes = self
            .bytes(
                &format!("/api/sessions/{}/mutation-snapshot", enc(session)),
                16_384,
            )
            .await
            .map_err(|_| PickError::Read)?;
        let value = serde_json::from_slice(&bytes).map_err(|_| PickError::Read)?;
        snapshot(session, &self.profile, &value)
    }

    pub async fn pick_model(
        &self,
        session: &str,
        fence: Fence,
        choice: &Choice,
    ) -> Result<Receipt, PickError> {
        if !super::saved_history::valid_id(session)
            || self.profile.trim().is_empty()
            || !selectable(choice)
        {
            return Err(PickError::Changed);
        }
        let value = self
            .rpc(
                "session.mutate",
                json!({
                    "session_id":session,
                    "profile":self.profile,
                    "request_id":uuid::Uuid::new_v4().to_string(),
                    "expected_revision":fence.revision,
                    "expected_generation":fence.generation,
                    "operation":"model",
                    "payload":{"model":choice.model,"provider":choice.provider},
                }),
            )
            .await
            .map_err(|_| PickError::Failed)?;
        committed(session, &self.profile, fence, choice, &value)
    }
}

fn setting_confirmed(reply: &Value, session: &str, profile: &str, key: &str, value: &str) -> bool {
    reply["key"] == key
        && reply["value"] == value
        && reply.get("error").is_none_or(Value::is_null)
        && reply.get("ok").is_none_or(|v| v == true)
        && [
            ("scope", "session"),
            ("session_id", session),
            ("profile", profile),
            ("profile_name", profile),
        ]
        .iter()
        .all(|(k, expected)| reply.get(*k).is_none_or(|v| v == *expected))
}

fn scoped(value: &Value, id: &str, profile: &str) -> bool {
    value["session_id"].as_str() == Some(id)
        && ["profile", "profile_name"]
            .iter()
            .all(|key| value.get(key).is_none_or(|v| v.as_str() == Some(profile)))
        && value.get("ok").is_none_or(|v| v.as_bool() == Some(true))
}

fn snapshot(id: &str, profile: &str, v: &Value) -> Result<Fence, PickError> {
    if !scoped(v, id, profile)
        || v["exists"] != true
        || v.get("busy").is_some_and(|v| v.as_bool() != Some(false))
        || v.get("running").is_some_and(|v| v.as_bool() != Some(false))
    {
        return Err(PickError::Changed);
    }
    Ok(Fence {
        revision: v["runtime_revision"].as_u64().ok_or(PickError::Read)?,
        generation: v["runtime_generation"].as_u64().ok_or(PickError::Read)?,
    })
}

fn committed(
    id: &str,
    profile: &str,
    fence: Fence,
    choice: &Choice,
    v: &Value,
) -> Result<Receipt, PickError> {
    if !scoped(v, id, profile) || v["operation"] != "model" {
        return Err(PickError::Failed);
    }
    match v.get("status") {
        Some(s) if s == "confirmation_required" => return Err(PickError::Confirmation),
        Some(s) if s == "deferred" => return Err(PickError::Deferred),
        Some(_) => return Err(PickError::Failed),
        None => (),
    }
    if v.get("confirm_required")
        .is_some_and(|v| v.as_bool() != Some(false))
    {
        return Err(PickError::Failed);
    }
    let revision = v["revision"]
        .as_u64()
        .filter(|n| *n > fence.revision)
        .ok_or(PickError::Failed)?;
    let generation = v["execution_generation"]
        .as_u64()
        .filter(|n| *n > fence.generation)
        .ok_or(PickError::Failed)?;
    if v["model"].as_str() != Some(&choice.model)
        || v["provider"].as_str() != Some(&choice.provider)
    {
        return Err(PickError::Failed);
    }
    Ok(Receipt {
        fence: Fence {
            revision,
            generation,
        },
        choice: choice.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> Choice {
        Choice {
            model: "family/new-v1:free".into(),
            provider: "custom:two".into(),
        }
    }

    #[tokio::test]
    async fn created_or_attached_identity_is_not_valid_on_a_replacement_socket() {
        let (sender, _rx) = tokio::sync::mpsc::channel(2);
        let create = || {
            Api::new(
                "ws://127.0.0.1:9/api/ws",
                false,
                None,
                "default",
                sender.clone(),
            )
            .unwrap()
        };
        let initial = create();
        let proof = initial.model_connection_proof();
        assert!(proof.matches(&initial.clone()));
        assert!(!proof.matches(&create()));
        assert!(!proof.matches(&initial.for_profile("another")));
    }

    #[test]
    fn exact_owner_and_live_fence_required_before_the_write() {
        let v =
            json!({"session_id":"only","exists":true,"runtime_generation":7,"runtime_revision":10});
        assert_eq!(
            snapshot("only", "default", &v),
            Ok(Fence {
                revision: 10,
                generation: 7
            })
        );
        for (field, bad) in [
            ("session_id", json!("different")),
            ("profile", json!("different")),
            ("exists", json!(false)),
            ("runtime_generation", json!("7")),
            ("runtime_revision", json!(-1)),
            ("running", json!(true)),
            ("busy", json!("unknown")),
        ] {
            let mut other = v.clone();
            other[field] = bad;
            assert!(snapshot("only", "default", &other).is_err());
        }
        assert!(selectable(&target()));
        for value in ["reset", "x --session", "--provider", "two\nwords"] {
            assert!(!selectable(&Choice {
                model: value.into(),
                ..target()
            }));
        }
    }

    #[test]
    fn only_a_committed_local_receipt_matches_model_and_provider() {
        let before = Fence {
            revision: 10,
            generation: 7,
        };
        let pick = target();
        let reply = json!({"session_id":"only","operation":"model","model":pick.model,"provider":pick.provider,
                           "revision":11,"execution_generation":8});
        assert_eq!(
            committed("only", "default", before, &pick, &reply),
            Ok(Receipt {
                fence: Fence {
                    revision: 11,
                    generation: 8
                },
                choice: pick.clone()
            })
        );
        for (field, bad, expected) in [
            ("status", json!("deferred"), PickError::Deferred),
            (
                "status",
                json!("confirmation_required"),
                PickError::Confirmation,
            ),
            ("status", json!("noop"), PickError::Failed),
            ("status", json!(null), PickError::Failed),
            (
                "model",
                json!("same-provider-other-model"),
                PickError::Failed,
            ),
            (
                "provider",
                json!("duplicate-model-other-provider"),
                PickError::Failed,
            ),
            ("session_id", json!("unrelated"), PickError::Failed),
            ("operation", json!("branch"), PickError::Failed),
            ("profile_name", json!("foreign"), PickError::Failed),
            ("ok", json!(false), PickError::Failed),
            ("confirm_required", json!(true), PickError::Failed),
            ("revision", json!(10), PickError::Failed),
            ("execution_generation", json!(7), PickError::Failed),
        ] {
            let mut other = reply.clone();
            other[field] = bad;
            assert_eq!(
                committed("only", "default", before, &pick, &other).unwrap_err(),
                expected
            );
        }
    }
}
