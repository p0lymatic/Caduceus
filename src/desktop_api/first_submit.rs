//! Wire guards for the first foreground message. An attachment receipt is
//! not a prompt receipt, and an unconfirmed prompt is never retried.
use super::{Api, WireError};
use crate::{
    protocol::{self, model_picker::Choice},
    state::Attachment,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DraftOwner {
    instance: String,
    profile: String,
    kind: &'static str,
    local: bool,
    gateway: Option<String>,
}

impl DraftOwner {
    pub(crate) fn from_config(config: &crate::config::Config) -> Self {
        let active = config.active_instance();
        // Keep the configured route, not a reconnect's ephemeral local
        // socket, and do not retain/embed any gateway credentials or token.
        let gateway = reqwest::Url::parse(&active.ws_url)
            .ok()
            .and_then(|mut url| {
                url.set_username("").ok()?;
                url.set_password(None).ok()?;
                url.set_query(None);
                url.set_fragment(None);
                Some(url.to_string())
            });
        Self {
            instance: config.hermes.active_instance_id.clone(),
            profile: if active.profile.is_empty() {
                "default".into()
            } else {
                active.profile
            },
            kind: active.kind.label(),
            local: active.is_local,
            gateway,
        }
    }
}

pub(crate) struct RoutePin {
    owner: DraftOwner,
    configured_url: String,
    credential: String,
}

impl Api {
    /// Stamp the intended route at connect time, rather than comparing
    /// an ephemeral native URL to settings. Raw configured authentication
    /// never becomes part of a draft key, log, or display field.
    pub(crate) fn pin_first_route(mut self, config: &crate::config::Config) -> Self {
        let active = config.active_instance();
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.first_route = Some(RoutePin {
                owner: DraftOwner::from_config(config),
                configured_url: active.ws_url,
                credential: active.auth_token,
            });
        }
        self
    }

    pub(crate) fn note_first_protocol(&self, inventory: &Value) {
        if inventory["sessions"].is_array()
            && matches!(inventory["scope"].as_str(), Some("stored" | "live"))
        {
            self.inner.first_canonical.store(true, Ordering::Release);
        }
    }

    /// Only the peer's explicit connection-wide gateway.ready advertisement
    /// allows requested create options. Ticket auth and a session.list shape
    /// are not feature negotiation.
    pub(crate) fn note_gateway_ready(&self, canonical: bool) -> bool {
        // The first valid ready notification settles negotiation for this
        // socket; a duplicate cannot upgrade an already legacy connection.
        self.inner
            .canonical_ready
            .compare_exchange(
                0,
                if canonical { 2 } else { 1 },
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
            && canonical
    }

    pub(crate) fn can_request_first_model(&self) -> bool {
        self.is_active() && self.inner.canonical_ready.load(Ordering::Acquire) == 2
    }

    fn expects_canonical_first(&self) -> bool {
        self.native()
            || self.inner.canonical_ready.load(Ordering::Acquire) == 2
            || self.inner.first_canonical.load(Ordering::Acquire)
    }

    pub(crate) fn is_first_route(
        &self,
        owner: &DraftOwner,
        configured_url: &str,
        credential: &str,
    ) -> bool {
        self.inner.first_route.as_ref().is_some_and(|pin| {
            &pin.owner == owner
                && pin.configured_url == configured_url
                && pin.credential == credential
        })
    }
}

pub(crate) fn selectable_initial(choice: &Choice) -> bool {
    super::model_picker::selectable(choice) && !choice.provider.eq_ignore_ascii_case("auto")
}

const CREATE_REQUESTED: u8 = 1;
const CREATE_VERIFIED: u8 = 2;
const READY: u8 = CREATE_REQUESTED | CREATE_VERIFIED;
const PROMPT_POSSIBLE: u8 = 4;
const RETIRED: u8 = 8;

#[derive(Clone, Copy)]
enum Step {
    Create,
    Prepare,
    Prompt,
}

#[derive(Clone, Debug, Default)]
pub struct Permit(Arc<AtomicU8>);

impl Permit {
    /// Linearizes retirement against the writer's last check. False means
    /// no prompt was authorized for transmission; uploads/create may exist.
    pub fn retire(&self) -> bool {
        self.0.fetch_or(RETIRED, Ordering::AcqRel) & PROMPT_POSSIBLE != 0
    }

    pub fn may_have_sent(&self) -> bool {
        self.0.load(Ordering::Acquire) & PROMPT_POSSIBLE != 0
    }

    /// The caller validates the create reply and the current visit before
    /// turning a create lease into permission to address the new chat.
    pub fn confirm_created(&self) -> bool {
        self.0
            .compare_exchange(CREATE_REQUESTED, READY, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) fn preparation(&self) -> Transmission {
        self.step(Step::Prepare)
    }

    fn step(&self, step: Step) -> Transmission {
        Transmission {
            permit: self.clone(),
            step,
        }
    }
}

pub struct Transmission {
    permit: Permit,
    step: Step,
}

impl Transmission {
    pub fn dispatch(&self) -> bool {
        let state = &self.permit.0;
        match self.step {
            Step::Create => state
                .compare_exchange(0, CREATE_REQUESTED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok(),
            Step::Prepare => state.load(Ordering::Acquire) == READY,
            Step::Prompt => state
                .compare_exchange(
                    READY,
                    READY | PROMPT_POSSIBLE,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Created {
    pub live: String,
    pub stored: String,
    pub title: String,
    pub generation: u64,
    pub info: Value,
    authority: Option<Authority>,
}

#[derive(Clone, Debug)]
struct Authority {
    epoch: u64,
    profile_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateFailure {
    Unconfirmed,
    ModelUnconfirmed,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Accepted { terminal: bool },
    Refused,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attached {
    Image { path: String, mime: String },
    File(String),
}

fn id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| super::saved_history::valid_id(s))
}

fn field_match(value: &Value, field: &str, expected: &str) -> bool {
    value
        .get(field)
        .is_none_or(|v| v.as_str() == Some(expected))
}

fn success(v: &Value) -> bool {
    v.is_object()
        && v.get("ok").is_none_or(|ok| ok.as_bool() == Some(true))
        && v.get("error").is_none_or(Value::is_null)
}

fn owns_profile(v: &Value, profile: &str) -> bool {
    field_match(v, "profile", profile) && field_match(v, "profile_name", profile)
}

fn created(v: Value, profile: &str, canonical: bool) -> Option<Created> {
    if !success(&v)
        || !owns_profile(&v, profile)
        || v.get("running").is_some_and(|r| r.as_bool() != Some(false))
        || v["messages"].as_array().is_none_or(|m| !m.is_empty())
        || v["message_count"].as_u64() != Some(0)
    {
        return None;
    }
    let live = id(&v["session_id"])?.to_owned();
    let stored = id(&v["stored_session_id"])?.to_owned();
    let mut info = v["info"].as_object()?.clone();
    if info.get("profile_name")?.as_str()? != profile {
        return None;
    }
    let mut generation = 0;
    let authority = match info.get("desktop_protocol") {
        Some(marker) if marker == "hermes-gateway-v1" => {
            if live != stored
                || !matches!(info.get("source")?.as_str()?, "gui" | "desktop")
                || v["running"] != false
                || v["pending"].as_array().is_none_or(|p| !p.is_empty())
                || v["prompts"].as_array().is_none_or(|p| !p.is_empty())
                || id(&v["subscription_id"]).is_none()
                || id(&v["replay_epoch"]).is_none()
                || !v["last_sequence"].is_u64()
            {
                return None;
            }
            generation = v["execution_generation"].as_u64()?;
            info.insert("revision".into(), json!(v["revision"].as_u64()?));
            info.insert("execution_generation".into(), json!(generation));
            Some(Authority {
                epoch: v["authority_epoch"].as_u64()?,
                profile_id: id(info.get("profile_id")?)?.to_owned(),
            })
        }
        None if !canonical
            && info
                .get("desktop_contract")
                .and_then(Value::as_u64)
                .is_some_and(|n| n > 0) =>
        {
            if v.get("execution_generation").is_some() {
                return None;
            }
            None
        }
        _ => return None,
    };
    Some(Created {
        live,
        stored,
        title: info
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        generation,
        info: Value::Object(info),
        authority,
    })
}

fn concrete_route(v: &Value) -> bool {
    ["base_url", "model_requested", "route_derived", "api_key"]
        .iter()
        .all(|field| v.get(field).is_none())
}

fn confirmed_initial(session: &Created, choice: &Choice) -> bool {
    // The local owner projects the actual route and the launch policy.
    // A request echo alone is insufficient; an alias/fallback that the
    // gateway resolved to a different pair never launches a first prompt.
    let info = &session.info;
    let launch = &info["launch_request"];
    let pair = |v: &Value| {
        v["provider"].as_str() == Some(&choice.provider)
            && v["model"].as_str() == Some(&choice.model)
    };
    session.authority.is_some()
        && launch["source"] == "gui"
        && pair(launch)
        && pair(info)
        // The owner can expand a direct alias to another endpoint even
        // while keeping the explicit provider label and the same model id.
        && concrete_route(launch)
        && concrete_route(info)
}

fn attachment(v: &Value, session: &Created, profile: &str, image: bool) -> Option<Attached> {
    if !success(v)
        || v["attached"] != true
        || !field_match(v, "session_id", &session.live)
        || !owns_profile(v, profile)
    {
        return None;
    }
    let path = id(&v["path"])?;
    if image {
        let mime = v["mime"]
            .as_str()
            .filter(|s| matches!(*s, "image/png" | "image/jpeg" | "image/gif" | "image/webp"))?;
        Some(Attached::Image {
            path: path.into(),
            mime: mime.into(),
        })
    } else {
        let path = id(&v["ref_path"])?;
        let text = v["ref_text"].as_str()?.strip_prefix("@file:")?;
        let quoted = ['\x60', '"', '\''].into_iter().any(|q| {
            !path.contains(q) && text.strip_prefix(q).and_then(|s| s.strip_suffix(q)) == Some(path)
        });
        let bare = !path
            .chars()
            .any(|c| c.is_whitespace() || "()[]{}<>\"'`".contains(c));
        ((text == path && bare) || quoted)
            .then(|| Attached::File(v["ref_text"].as_str().unwrap().into()))
    }
}

fn refused(err: &WireError) -> bool {
    // These canonical dispatcher/authorization refusals happen before
    // admission. Timed out writes, generic server/runtime errors and
    // malformed replies do not prove that the message was not received.
    let WireError::Remote(error) = err else {
        return false;
    };
    let reason = error.data.as_ref().and_then(|v| v["reason"].as_str());
    match (error.code, reason) {
        (Some(-32601), Some("unknown_method")) => true,
        (
            Some(4001),
            Some(
                r @ ("invalid_params" | "permission_denied" | "profile_mismatch"
                | "runtime_draining"),
            ),
        ) => error.message == r,
        _ => false,
    }
}

fn admission(v: &Value, session: &Created, profile: &str) -> Admission {
    if !success(v) || !field_match(v, "session_id", &session.live) || !owns_profile(v, profile) {
        return Admission::Unknown;
    }
    if v["voice_stopped"] == true && v.as_object().is_some_and(|o| o.len() == 1) {
        return Admission::Refused; // Explicitly consumed as a voice stop, not admitted as a message.
    }
    let status = v["status"].as_str();
    if let Some(auth) = &session.authority {
        if id(&v["admission_id"]).is_none()
            || v["ref"]["session_id"].as_str() != Some(&session.live)
            || v["ref"]["profile_id"].as_str() != Some(&auth.profile_id)
            || v["authority_epoch"].as_u64() != Some(auth.epoch)
            || v["sequence"].as_u64().is_none_or(|n| n == 0)
            || v.get("execution_generation").is_none()
        {
            return Admission::Unknown;
        }
        let unclaimed = v["execution_generation"].is_null();
        let pending_outcome = v.get("outcome").is_some_and(Value::is_null);
        // The freshly seeded session's first claim advances its generation
        // once. The normal admission ACK is still queued and has no claim.
        let first_claim = session
            .generation
            .checked_add(1)
            .is_some_and(|generation| v["execution_generation"].as_u64() == Some(generation));
        match status {
            Some("queued") if unclaimed && pending_outcome => {
                Admission::Accepted { terminal: false }
            }
            Some("started") if first_claim && pending_outcome => {
                Admission::Accepted { terminal: false }
            }
            Some("terminal") if (unclaimed || first_claim) && id(&v["outcome"]).is_some() => {
                Admission::Accepted { terminal: true }
            }
            _ => Admission::Unknown,
        }
    } else if matches!(status, Some("streaming" | "queued")) {
        Admission::Accepted { terminal: false }
    } else {
        Admission::Unknown
    }
}

impl Api {
    pub async fn first_create(
        &self,
        key: &str,
        choice: Option<&Choice>,
        permit: &Permit,
    ) -> Result<Created, CreateFailure> {
        if choice.is_some_and(|c| !selectable_initial(c) || !self.can_request_first_model()) {
            return Err(CreateFailure::ModelUnconfirmed);
        }
        let mut params = protocol::build_session_create("").params;
        params["profile"] = json!(self.profile);
        // Keep legacy sidecar requests compatible: request_id is canonical,
        // but is optional when not negotiated on a remote socket.
        if self.native() || self.can_request_first_model() {
            params["request_id"] = json!(key);
        }
        if let Some(c) = choice {
            params["model"] = json!(c.model);
            params["provider"] = json!(c.provider);
        }
        match self
            .rpc_wire("session.create", params, Some(permit.step(Step::Create)))
            .await
        {
            Ok(reply) => {
                if choice.is_some() && !concrete_route(&reply) {
                    return Err(CreateFailure::ModelUnconfirmed);
                }
                let session = created(reply, &self.profile, self.expects_canonical_first())
                    .ok_or(CreateFailure::Unconfirmed)?;
                if choice.is_some_and(|c| !confirmed_initial(&session, c)) {
                    return Err(CreateFailure::ModelUnconfirmed);
                }
                Ok(session)
            }
            Err(error) if refused(&error) => Err(CreateFailure::Refused),
            Err(_) => Err(CreateFailure::Unconfirmed),
        }
    }

    pub async fn first_attach(
        &self,
        session: &Created,
        file: &Attachment,
        permit: &Permit,
    ) -> Option<Attached> {
        let request = if file.is_image {
            let ext = file.name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
            protocol::build_image_attach_bytes(
                "",
                &session.live,
                &file.base64_data,
                &file.name,
                ext,
            )
        } else {
            let url = format!("data:{};base64,{}", file.mime, file.base64_data);
            protocol::build_file_attach("", &session.live, &url, &file.name)
        };
        let mut params = request.params;
        params["profile"] = json!(self.profile);
        let method = if file.is_image {
            "image.attach_bytes"
        } else {
            "file.attach"
        };
        let reply = self
            .rpc_wire(method, params, Some(permit.preparation()))
            .await
            .ok()?;
        attachment(&reply, session, &self.profile, file.is_image)
    }

    pub async fn first_admit(
        &self,
        session: &Created,
        key: &str,
        text: &str,
        images: &[(String, String)],
        permit: &Permit,
    ) -> Admission {
        let mut params =
            protocol::build_prompt_submit_with_attachments("", &session.live, text, images).params;
        params["submission_id"] = json!(key);
        params["profile"] = json!(self.profile);
        match self
            .rpc_wire("prompt.submit", params, Some(permit.step(Step::Prompt)))
            .await
        {
            Ok(reply) => admission(&reply, session, &self.profile),
            Err(error) if refused(&error) => Admission::Refused,
            Err(_) => Admission::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn fresh() -> Value {
        json!({"session_id":"fixture","stored_session_id":"fixture","running":false,
          "message_count":0,"messages":[],"pending":[],"prompts":[],"authority_epoch":4,
          "execution_generation":0,"revision":0,"last_sequence":0,"replay_epoch":"e","subscription_id":"s",
          "info":{"desktop_protocol":"hermes-gateway-v1","source":"gui","profile_name":"default",
                  "profile_id":"opaque-profile", "title":"fixture"}})
    }

    #[test]
    fn retired_owner_never_gets_a_later_wire_step_and_prompts_are_once_only() {
        let p = Permit::default();
        assert!(!p.step(Step::Prepare).dispatch());
        assert!(!p.step(Step::Prompt).dispatch());
        assert!(p.step(Step::Create).dispatch());
        assert!(!p.step(Step::Create).dispatch());
        assert!(!p.step(Step::Prepare).dispatch());
        assert!(!p.retire());
        assert!(!p.confirm_created());
        assert!(!p.step(Step::Prompt).dispatch());

        let p = Permit::default();
        assert!(p.step(Step::Create).dispatch());
        assert!(p.confirm_created());
        assert!(p.step(Step::Prepare).dispatch());
        assert!(p.step(Step::Prompt).dispatch());
        assert!(p.may_have_sent());
        assert!(!p.step(Step::Prompt).dispatch());
        assert!(p.retire());
        assert!(!p.step(Step::Prepare).dispatch());
    }

    #[test]
    fn fresh_scope_and_admission_are_two_separate_proofs() {
        let session = created(fresh(), "default", true).unwrap();
        for (field, bad) in [
            ("session_id", json!("")),
            ("stored_session_id", json!("different")),
            ("running", json!(true)),
            ("authority_epoch", json!("4")),
            ("messages", json!([{}])),
            ("profile", json!("foreign")),
            ("prompts", json!([{}])),
            ("revision", json!(-1)),
        ] {
            let mut v = fresh();
            v[field] = bad;
            assert!(created(v, "default", true).is_none());
        }
        let v = json!({"status":"started","sequence":1,"admission_id":"a",
            "ref":{"session_id":"fixture","profile_id":"opaque-profile"},
            "outcome":null,"execution_generation":1,"authority_epoch":4});
        assert_eq!(
            admission(&v, &session, "default"),
            Admission::Accepted { terminal: false }
        );
        let mut queued = v.clone();
        queued["status"] = json!("queued");
        queued["execution_generation"] = Value::Null;
        assert_eq!(
            admission(&queued, &session, "default"),
            Admission::Accepted { terminal: false }
        );
        for (field, bad) in [
            ("status", json!("unknown")),
            ("execution_generation", json!(0)),
            ("authority_epoch", json!(5)),
            ("execution_generation", json!(3)),
            ("admission_id", json!("")),
            ("ref", json!({"session_id":"fixture","profile_id":"other"})),
            ("sequence", json!(null)),
            ("sequence", json!(0)),
        ] {
            let mut reply = v.clone();
            reply[field] = bad;
            assert_eq!(admission(&reply, &session, "default"), Admission::Unknown);
        }
        let mut incomplete = queued.clone();
        incomplete.as_object_mut().unwrap().remove("outcome");
        assert_eq!(
            admission(&incomplete, &session, "default"),
            Admission::Unknown
        );
        assert_eq!(
            admission(&json!({"ok":true}), &session, "default"),
            Admission::Unknown
        );
        assert_eq!(
            admission(&json!({"voice_stopped":true}), &session, "default"),
            Admission::Refused
        );
        let legacy = json!({"session_id":"live-old","stored_session_id":"stored-old","messages":[],"message_count":0,
            "info":{"desktop_contract":8,"profile_name":"default"}});
        assert!(created(legacy.clone(), "default", true).is_none());
        let old = created(legacy, "default", false).unwrap();
        assert_eq!(
            admission(&json!({"status":"streaming"}), &old, "default"),
            Admission::Accepted { terminal: false }
        );
    }

    #[test]
    fn launch_projection_requires_the_concrete_pair_and_no_route_alias() {
        let choice = Choice {
            model: "vendor/model".into(),
            provider: "provider-two".into(),
        };
        let mut reply = fresh();
        reply["info"]["model"] = json!(choice.model);
        reply["info"]["provider"] = json!(choice.provider);
        reply["info"]["launch_request"] =
            json!({"source":"gui","model":choice.model,"provider":choice.provider});
        let proof = |v| confirmed_initial(&created(v, "default", true).unwrap(), &choice);
        assert!(proof(reply.clone()));
        for (field, wrong) in [
            ("model", json!("fallback-variant")),
            ("provider", Value::Null),
            (
                "launch_request",
                json!({"source":"gui","model":choice.model,"provider":"fallback"}),
            ),
            ("launch_request", Value::Null),
        ] {
            let mut mutated = reply.clone();
            mutated["info"][field] = wrong;
            assert!(!proof(mutated));
        }
        for (field, wrong) in [
            (
                "base_url",
                json!("https://example.invalid/synthetic-fallback"),
            ),
            ("route_derived", json!(["base_url"])),
            ("model_requested", json!("vendor/model")),
            ("api_key", Value::Null),
        ] {
            let mut mutated = reply.clone();
            mutated["info"]["launch_request"][field] = wrong.clone();
            assert!(!proof(mutated));
            let mut mutated = reply.clone();
            mutated["info"][field] = wrong;
            assert!(!proof(mutated));
        }
        assert!(!selectable_initial(&Choice {
            provider: "AUTO".into(),
            ..choice
        }));
    }

    #[tokio::test]
    async fn transport_auth_and_inventory_do_not_enable_a_manual_initial_route() {
        let (sender, mut wire) = tokio::sync::mpsc::channel(2);
        let create_api = |native| {
            Api::new(
                "ws://127.0.0.1:9/api/ws",
                native,
                None,
                "demo",
                sender.clone(),
            )
            .unwrap()
        };
        let choice = Choice {
            model: "specific".into(),
            provider: "known".into(),
        };
        let legacy = create_api(false);
        legacy.note_first_protocol(&json!({"scope":"stored","sessions":[]}));
        assert!(!legacy.can_request_first_model());
        assert!(!legacy.note_gateway_ready(false));
        assert!(
            !legacy.note_gateway_ready(true),
            "late advertisements cannot upgrade"
        );
        let ticket = create_api(true);
        assert!(!ticket.can_request_first_model());
        for api in [&legacy, &ticket] {
            assert!(matches!(
                api.first_create("must-not-write", Some(&choice), &Permit::default())
                    .await,
                Err(CreateFailure::ModelUnconfirmed)
            ));
        }
        assert!(wire.try_recv().is_err());
        let next = create_api(false);
        assert!(next.note_gateway_ready(true));
        assert!(!next.note_gateway_ready(false));
        assert!(next.can_request_first_model());
        assert!(!legacy.can_request_first_model() && !ticket.can_request_first_model());
    }

    #[test]
    fn every_attachment_requires_its_confirmed_exact_reference() {
        let session = created(fresh(), "default", true).unwrap();
        assert_eq!(
            attachment(
                &json!({"attached":true,"path":"/tmp/synthetic","mime":"image/png"}),
                &session,
                "default",
                true
            ),
            Some(Attached::Image {
                path: "/tmp/synthetic".into(),
                mime: "image/png".into()
            })
        );
        assert_eq!(
            attachment(
                &json!({"attached":true,"path":"/tmp/synthetic","ref_path":"two words.txt","ref_text":"@file:\u{60}two words.txt\u{60}"}),
                &session,
                "default",
                false
            ),
            Some(Attached::File("@file:\u{60}two words.txt\u{60}".into()))
        );
        for v in [
            json!({"attached":true,"path":"/tmp/new","ref_path":"new.txt"}),
            json!({"attached":true,"path":"/tmp/new","ref_path":"new.txt","ref_text":"@file:another.txt"}),
            json!({"attached":false,"path":"/tmp/new","ref_path":"new.txt","ref_text":"@file:new.txt"}),
            json!({"attached":true,"session_id":"foreign","path":"/tmp/new","ref_path":"new.txt","ref_text":"@file:new.txt"}),
        ] {
            assert!(attachment(&v, &session, "default", false).is_none());
        }
    }
}
