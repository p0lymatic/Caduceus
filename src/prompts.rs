//! A pending question belongs to an execution, even when two views share a chat.
//! The live event and the reconnect snapshot use the same parser.
use crate::state::SessionState;
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub session: String,
    pub id: String,
    pub generation: Option<u64>,
    pub rpc: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub choices: Vec<String>,
    pub multiple: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Approval {
        action: String,
        detail: String,
        scope: String,
        choices: Vec<String>,
        edit: String,
    },
    Clarify {
        questions: Vec<Question>,
        locked: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Prompt {
    pub key: Key,
    pub kind: Kind,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Reply {
    pub key: Key,
    pub method: &'static str,
    pub params: Value,
}

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn choices(v: &Value) -> Vec<String> {
    v["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .collect()
}
fn id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
impl Prompt {
    pub fn parse(
        session: &str,
        method: &str,
        data: &Value,
        rpc: Option<Value>,
        generation: Option<u64>,
    ) -> Option<Self> {
        if session.is_empty() {
            return None;
        }
        let generation = if rpc.is_some() {
            None
        } else {
            Some(data["execution_generation"].as_u64().or(generation)?)
        };
        let key = Key {
            session: session.to_owned(),
            id: id(&data["prompt_id"])
                .or_else(|| id(&data["request_id"]))
                .or_else(|| id(rpc.as_ref()?))?,
            generation,
            rpc,
        };
        let kind = match method {
            "approval" => {
                let (action, scope) = match field(data, "kind") {
                    "access" => (
                        field(data, "path"),
                        if field(data, "access") == "read" {
                            "read"
                        } else {
                            "read_write"
                        },
                    ),
                    "network" => (field(data, "host"), "network"),
                    _ => (field(data, "command"), field(data, "tool_name")),
                };
                let detail = ["description", "risk", "label"]
                    .iter()
                    .map(|k| field(data, k))
                    .find(|s| !s.is_empty() && *s != action)
                    .unwrap_or_default()
                    .into();
                let mut options = choices(data);
                if options.is_empty() && key.rpc.is_some() {
                    options = vec!["once".into(), "deny".into()];
                    if data["allow_session"] == true {
                        options.push("session".into())
                    }
                    if data["allow_permanent"] == true {
                        options.push("always".into())
                    }
                }
                let edit = match &data["edit"] {
                    Value::Null => String::new(),
                    Value::String(p) => p.clone(),
                    e => ["diff", "patch", "preview"]
                        .iter()
                        .find_map(|k| e[k].as_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| serde_json::to_string_pretty(e).unwrap_or_default()),
                };
                options.retain(|c| match c.as_str() {
                    "once" => !action.trim().is_empty() || !edit.is_empty(),
                    "deny" => true,
                    "session" | "always" => {
                        !action.trim().is_empty()
                            && edit.is_empty()
                            && data["smart_denied"] != true
                            && data[if c == "session" {
                                "allow_session"
                            } else {
                                "allow_permanent"
                            }] != false
                    }
                    _ => false,
                });
                if options.is_empty() {
                    return None;
                }
                Kind::Approval {
                    action: action.into(),
                    scope: scope.into(),
                    choices: options,
                    detail,
                    edit,
                }
            }
            "clarify" => {
                let locked = data["answers"].clone();
                let batch = data["questions"].as_array();
                let mut questions = Vec::new();
                for q in batch
                    .map(|a| a.as_slice())
                    .unwrap_or_else(|| std::slice::from_ref(data))
                {
                    let qid = id(&q["qid"]).or_else(|| batch.is_none().then(|| key.id.clone()))?;
                    if locked.get(&qid).is_some() {
                        continue;
                    }
                    let text = field(q, "question").trim();
                    if text.is_empty() {
                        return None;
                    }
                    let choices = choices(q);
                    let multiple = q["multi_select"] == true && !choices.is_empty();
                    questions.push(Question {
                        id: qid,
                        text: text.into(),
                        choices,
                        multiple,
                    });
                }
                if questions.is_empty() || (key.rpc.is_none() && questions.len() > 1) {
                    return None;
                }
                Kind::Clarify { questions, locked }
            }
            _ => return None,
        };
        Some(Self {
            key,
            kind,
            busy: false,
            error: None,
        })
    }

    pub fn reply(&self, answers: &[String]) -> Option<Reply> {
        if self.busy || answers.iter().any(|a| a.chars().count() > 16384) {
            return None;
        }
        let (method, mut params) = match &self.kind {
            Kind::Approval { choices, .. }
                if answers.len() == 1 && choices.contains(&answers[0]) =>
            {
                ("approval.respond", json!({"choice":answers[0]}))
            }
            Kind::Clarify { questions, locked } if questions.len() == answers.len() => {
                let value = if self.key.rpc.is_some() {
                    let mut map = locked.as_object().cloned().unwrap_or_default();
                    for (q, a) in questions.iter().zip(answers) {
                        map.insert(
                            q.id.clone(),
                            if a.is_empty() { Value::Null } else { json!(a) },
                        );
                    }
                    json!({"answers":map,"outcome":"submitted"})
                } else {
                    json!({"answer":answers[0]})
                };
                ("clarify.respond", value)
            }
            _ => return None,
        };
        if let Some(g) = self.key.generation {
            params["session_id"] = json!(self.key.session);
            params["execution_generation"] = json!(g);
            params["prompt_id"] = json!(self.key.id);
        }
        Some(Reply {
            key: self.key.clone(),
            method,
            params,
        })
    }
}

impl SessionState {
    pub fn advance(&mut self, n: u64) -> bool {
        if n <= self.execution_generation {
            return false;
        }
        self.execution_generation = n;
        let was_running = self.is_generating;
        self.advance_tool_turn();
        let changed = !self.prompts.is_empty() || (was_running && !self.is_generating);
        self.prompts.clear();
        changed
    }
    pub fn request(&mut self, p: Prompt) -> bool {
        if self.live_id != p.key.session
            || p.key
                .generation
                .is_some_and(|g| g < self.execution_generation)
        {
            return false;
        }
        if let Some(g) = p.key.generation {
            self.advance(g);
        }
        if let Some(prev) = self.prompts.iter_mut().find(|r| r.key == p.key) {
            if prev.kind == p.kind {
                return false;
            }
            *prev = p;
        } else {
            self.prompts.push(p);
        }
        true
    }
    pub fn restore_prompts(&mut self, v: &Value) -> bool {
        let canonical = v["prompts"].as_array();
        let legacy = v["open_requests"].as_array();
        if canonical.is_none() && legacy.is_none() {
            return false;
        }
        let mut pending = Vec::new();
        for p in canonical.into_iter().flatten() {
            if let Some(p) = Prompt::parse(
                &self.live_id,
                field(p, "kind"),
                p,
                None,
                Some(self.execution_generation),
            ) {
                pending.push(p);
            }
        }
        for r in legacy.into_iter().flatten() {
            if r["id"].is_null()
                || r["params"]["session_id"]
                    .as_str()
                    .is_some_and(|sid| sid != self.live_id)
            {
                continue;
            }
            if let Some(p) = Prompt::parse(
                &self.live_id,
                field(r, "method"),
                &r["params"],
                Some(r["id"].clone()),
                None,
            ) {
                pending.push(p);
            }
        }
        let len = self.prompts.len();
        self.prompts.retain(|r| {
            (if r.key.rpc.is_some() {
                legacy.is_none()
            } else {
                canonical.is_none()
            }) || pending.iter().any(|p| p.key == r.key)
        });
        let mut changed = len != self.prompts.len();
        for p in pending {
            changed |= self.request(p)
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{parse_connection_frames, GatewayEvent, IncomingFrame};

    fn session() -> SessionState {
        SessionState {
            live_id: "room".into(),
            execution_generation: 7,
            ..Default::default()
        }
    }
    #[test]
    fn replay_preserves_answer_in_flight_and_rejects_stale_clicks() {
        let mut s = session();
        let data = json!({"prompts":[{"kind":"approval","command":"apply", "prompt_id":"r1",
            "execution_generation":7,"choices":["once","deny","session","always"],"edit":{"diff":"+ hello"}}]});
        assert!(s.restore_prompts(&data));
        let p = s.prompts[0].clone();
        assert!(p.reply(&["always".into()]).is_none());
        assert_eq!(
            p.reply(&["once".into()]).unwrap().params,
            json!({
            "choice":"once","execution_generation":7,"session_id":"room","prompt_id":"r1"})
        );
        s.prompts[0].busy = true;
        assert!(!s.restore_prompts(&data));
        assert!(s.prompts[0].reply(&["once".into()]).is_none());
        assert!(s.advance(8));
        assert!(!s.request(p));
        assert!(s.prompts.is_empty());
    }
    #[test]
    fn live_clarification_matches_snapshot_and_skips_with_empty_answer() {
        let mut s = session();
        let payload = json!({"kind":"clarify","prompt_id":"q","question":"Which?", "choices":["A","B"],"multi_select":true});
        let event = json!({"method":"event","params":{"session_id":"room","type":"clarify.request","execution_generation":7,"payload":payload}});
        let mut generations = Default::default();
        let mut frames = parse_connection_frames(&event.to_string(), &mut generations);
        let Some(IncomingFrame::Event(GatewayEvent::Prompt(p))) = frames.pop() else {
            panic!()
        };
        assert!(s.request(*p));
        assert!(!s.restore_prompts(&json!({"prompts":[payload]})));
        let reply = s.prompts[0].reply(&[String::new()]).unwrap();
        assert_eq!(reply.method, "clarify.respond");
        assert_eq!(
            reply.params,
            json!({"answer":"","execution_generation":7,"session_id":"room","prompt_id":"q"})
        );
        let old = json!({"method":"event","params":{"session_id":"room","type":"clarify.settled","payload":{"execution_generation":6,"prompt_id":"q"}}});
        assert!(parse_connection_frames(&old.to_string(), &mut generations).is_empty());
        assert!(s.restore_prompts(&json!({"prompts":[]})));
        assert!(s.prompts.is_empty());
    }
    #[test]
    fn server_request_preserves_numeric_id_and_locked_answers() {
        let mut s = session();
        let data = json!({"open_requests":[{"id":42, "method":"clarify", "params":{"session_id":"room",
            "questions":[{"qid":"1","question":"A?"},{"qid":"2","question":"B?"}],
            "answers":{"1":"locked"}}}]});
        assert!(s.restore_prompts(&data));
        let reply = s.prompts[0].reply(&["Yes".into()]).unwrap();
        assert_eq!(reply.key.rpc, Some(json!(42)));
        assert_eq!(
            reply.params,
            json!({"answers":{"1":"locked","2":"Yes"},"outcome":"submitted"})
        );
    }
}
