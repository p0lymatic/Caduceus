//! Only the scalar preferences that the GTK client actually displays may
//! outlive a request. A full profile can also contain credentials.
pub(crate) mod fields;

use super::{Api, Result};
use crate::config::{AgentKind, Config};
use fields::{HermesKind, HERMES_SPECS};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;
use tokio::time::timeout;

pub(crate) type Values = BTreeMap<&'static str, Value>;

pub(crate) enum Edit {
    Field(&'static str, Value),
    Model { provider: String, model: String },
}

impl Edit {
    pub(crate) fn key(&self) -> &'static str {
        match self {
            Self::Field(key, _) => key,
            Self::Model { .. } => "model",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refresh {
    Idle,
    Updating,
    Stale,
}

#[derive(Default)]
pub(crate) enum Settings {
    #[default]
    Disconnected,
    Loading,
    Failed,
    Ready {
        values: Values,
        refresh: Refresh,
        saving: HashSet<&'static str>,
        failed: Option<&'static str>,
    },
}

fn path<'a>(root: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(root, |v, part| v.get(part))
}

/// The dashboard fills defaults, but flattens model.default and drops its
/// provider. The gateway preserves the profile's model object and overrides.
fn project(saved: &Value, effective: &Value) -> Values {
    let saved = saved.get("config").unwrap_or(saved);
    let effective = effective.get("config").unwrap_or(effective);
    let get = |key| path(saved, key).or_else(|| path(effective, key));
    let mut values = Values::new();
    for (key, paths) in [
        ("provider", &["model.provider", "provider"][..]),
        ("model", &["model.default", "model.name", "model"][..]),
        ("approval_mode", &["approvals.mode", "approval_mode"][..]),
        (
            "thinking_mode",
            &["display.thinking_mode", "thinking_mode"][..],
        ),
        ("cwd", &["terminal.cwd", "cwd"][..]),
    ] {
        if let Some(text) = [saved, effective].iter().find_map(|source| {
            paths
                .iter()
                .find_map(|p| path(source, p)?.as_str().filter(|s| !s.trim().is_empty()))
        }) {
            values.insert(key, json!(text));
        }
    }
    if let Some(reasoning) = get("agent.reasoning_effort").or_else(|| get("reasoning")) {
        let effort = if reasoning.get("enabled") == Some(&Value::Bool(false)) {
            Some("none")
        } else {
            reasoning
                .as_str()
                .or_else(|| reasoning.get("effort")?.as_str())
        };
        if let Some(effort) = effort {
            values.insert("reasoning", json!(effort));
        }
    }
    if let Some(fast) = get("agent.fast").and_then(Value::as_bool).or_else(|| {
        get("agent.service_tier")?
            .as_str()
            .map(|s| matches!(s, "priority" | "ultrafast" | "fast"))
    }) {
        values.insert("fast", json!(fast));
    }
    for field in HERMES_SPECS {
        if let Some(v) = get(field.key) {
            let valid = match field.kind {
                HermesKind::Bool => v.is_boolean(),
                HermesKind::Number => {
                    v.is_number()
                        || v.as_str()
                            .is_some_and(|s| s.parse::<f64>().is_ok_and(f64::is_finite))
                }
                HermesKind::Choice => v.as_str().is_some_and(|s| field.choices.contains(&s)),
            };
            if valid {
                values.insert(field.key, v.clone());
            }
        }
    }
    values
}

fn scoped(reply: &Value, profile: &str) -> bool {
    reply.is_object()
        && ["profile", "profile_name"].iter().all(|field| {
            reply
                .get(*field)
                .is_none_or(|value| value.as_str() == Some(profile))
        })
}

impl Api {
    pub(crate) fn matches_settings(&self, config: &Config) -> bool {
        let active = config.active_instance();
        let profile = if active.profile.is_empty() {
            "default"
        } else {
            &active.profile
        };
        self.is_active()
            && active.kind == AgentKind::Hermes
            && self.profile == profile
            && self.is_first_route(
                &super::first_submit::DraftOwner::from_config(config),
                &active.ws_url,
                &active.auth_token,
            )
    }

    pub(crate) async fn load_settings(&self) -> Option<Values> {
        let api = self.clone();
        self.inner
            .runtime
            .spawn(async move {
                let limit = Duration::from_secs(10);
                let (saved, effective) = tokio::join!(
                    timeout(
                        limit,
                        api.rpc("config.get", json!({"key":"full","profile":api.profile}))
                    ),
                    timeout(limit, api.get("/api/config"))
                );
                let checked = |result: std::result::Result<Result<Value>, _>| {
                    result
                        .ok()
                        .and_then(Result::ok)
                        .filter(|reply| scoped(reply, &api.profile))
                        .unwrap_or_default()
                };
                let mut values = project(&checked(saved), &checked(effective));
                // Some gateways disable full config.get. The dashboard flattens
                // the model, so consult its scoped model metadata in that case.
                if !values.is_empty() && !values.contains_key("provider") {
                    let info =
                        checked(timeout(Duration::from_secs(5), api.get("/api/model/info")).await);
                    if let Some(provider) = info["provider"].as_str().filter(|s| !s.is_empty()) {
                        if values
                            .get("model")
                            .is_none_or(|model| *model == info["model"])
                        {
                            values.insert("provider", json!(provider));
                        }
                    }
                }
                (!values.is_empty()).then_some(values)
            })
            .await
            .ok()
            .flatten()
    }

    pub(crate) async fn save_setting(&self, edit: Edit) -> Result<Values> {
        match edit {
            // config.set model requires a live chat. Profile assignments are
            // validated as one pair and can return normalized identifiers.
            Edit::Model { provider, model } => {
                let reply = self
                    .post(
                        "/api/model/set",
                        json!({"scope":"main", "provider":provider, "model":model}),
                    )
                    .await?;
                assignment(&reply, &self.profile)
            }
            Edit::Field(key, value) => {
                self.save_field(key, &value).await?;
                Ok(Values::from([(key, value)]))
            }
        }
    }

    // Never submit a fetched document or materialize server defaults on disk.
    async fn save_field(&self, key: &'static str, value: &Value) -> Result<()> {
        let reply = if let Some(patch) = patch(key, value) {
            self.put(
                "/api/config?preserve_language=true",
                json!({"config":patch}),
            )
            .await?
        } else {
            let value = match (key, value.as_bool()) {
                ("fast", Some(on)) => json!(if on { "on" } else { "off" }),
                _ => value.clone(),
            };
            self.rpc(
                "config.set",
                json!({"key":key, "value":value, "profile":self.profile}),
            )
            .await?
        };
        if !scoped(&reply, &self.profile)
            || reply.get("ok") == Some(&Value::Bool(false))
            || reply.get("confirm_required") == Some(&Value::Bool(true))
            || reply.get("error").is_some_and(|v| !v.is_null())
        {
            return Err("Hermes rejected this setting".into());
        }
        Ok(())
    }
}

fn assignment(reply: &Value, profile: &str) -> Result<Values> {
    if !scoped(reply, profile)
        || reply["ok"] != true
        || reply["scope"] != "main"
        || reply["confirm_required"] == true
        || !reply["error"].is_null()
        || ["provider", "model"]
            .iter()
            .any(|key| reply[*key].as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return Err("Hermes did not confirm the profile model".into());
    }
    Ok(Values::from([
        ("provider", reply["provider"].clone()),
        ("model", reply["model"].clone()),
    ]))
}

fn patch(key: &str, value: &Value) -> Option<Value> {
    HERMES_SPECS.iter().find(|f| f.key == key)?;
    Some(match key.split_once('.') {
        Some((group, field)) => json!({ (group):{ (field):value } }),
        None => json!({(key):value}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_saved_model_defaults_and_boolean_false_without_secrets() {
        let v = project(
            &json!({"config":{
                "model":{"provider":"local","default":"Llama","api_key":"SECRET"},
                "approvals":{"mode":"smart"}, "agent":{"max_turns":0, "reasoning_effort":{"enabled":false,"effort":"high"}},
                "terminal":{"cwd":"/work"}, "display":{"timestamps":false}, "token":"SECRET"
            }}),
            &json!({"model":"default","agent":{"max_turns":90,"service_tier":"priority"},"compression":{"threshold":0.65},"display":{"timestamps":true}}),
        );
        assert_eq!(v["model"], "Llama");
        assert_eq!(v["provider"], "local");
        assert_eq!(v["approval_mode"], "smart");
        assert_eq!(v["agent.max_turns"], 0);
        assert_eq!(v["reasoning"], "none");
        assert_eq!(v["fast"], true);
        assert_eq!(v["cwd"], "/work");
        assert_eq!(v["compression.threshold"], 0.65);
        assert_eq!(v["display.timestamps"], false);
        assert!(!serde_json::to_string(&v).unwrap().contains("SECRET"));
    }
    #[test]
    fn handles_partial_replies_and_sends_only_one_edited_key() {
        assert!(project(&Value::Null, &json!({"error":"denied"})).is_empty());
        assert_eq!(project(&Value::Null, &json!({"model":"m"}))["model"], "m");
        assert!(!scoped(&json!({"profile":"work"}), "default"));
        assert_eq!(
            patch("compression.threshold", &json!(0.7)),
            Some(json!({"compression":{"threshold":0.7}}))
        );
        assert_eq!(patch("model", &json!("m")), None);
        assert_eq!(patch("provider", &json!("local")), None);
    }

    #[test]
    fn assigned_model_must_be_confirmed_and_belong_to_the_active_profile() {
        let mut reply = json!({"ok":true,"scope":"main","provider":"host","model":"small","profile":"work","base_url":"private"});
        let assigned = assignment(&reply, "work").unwrap();
        assert_eq!(assigned.len(), 2);
        assert_eq!(assigned["model"], "small");
        assert!(assignment(&reply, "default").is_err());
        reply["confirm_required"] = json!(true);
        assert!(assignment(&reply, "work").is_err());
        reply["confirm_required"] = json!(false);
        reply["scope"] = json!("auxiliary");
        assert!(assignment(&reply, "work").is_err());
    }
}

#[cfg(test)]
mod live {
    use super::*;
    use crate::state::{BackendEvent, ConnectionStatus};

    #[tokio::test]
    #[ignore = "read-only check against an installed local Hermes with a configured model"]
    async fn local_hermes_settings() {
        let config = Config::default();
        let (_commands, rx) = async_channel::unbounded();
        let (tx, events) = async_channel::unbounded();
        let backend = tokio::spawn(crate::ws::client::run_backend(
            config.clone(),
            false,
            rx,
            tx,
        ));
        let api = timeout(Duration::from_secs(30), async {
            let mut active = None;
            while let Ok(event) = events.recv().await {
                match event {
                    BackendEvent::DesktopApi(api) => active = Some(api),
                    BackendEvent::ConnectionChanged(ConnectionStatus::Connected) => break,
                    BackendEvent::ConnectionChanged(_) => active = None,
                    _ => {}
                }
            }
            active.expect("No local Hermes connection")
        })
        .await
        .unwrap();
        assert!(api.matches_settings(&config));
        let settings = api.load_settings().await.expect("Empty Hermes settings");
        eprintln!(
            "{} supported fields received, provider present = {}",
            settings.len(),
            settings.contains_key("provider")
        );
        assert!(settings.contains_key("provider"));
        assert!(settings.contains_key("model"));
        assert!(settings.contains_key("agent.max_turns"));
        backend.abort();
    }
}
