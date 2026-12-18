//! Reconcile scoped gateway snapshots with the live progress stream.
use serde_json::{json, Value};
use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct Agent {
    pub id: String,
    pub data: Value,
    pub log: VecDeque<String>,
    revision: u64,
}

impl Agent {
    pub fn active(&self) -> bool {
        matches!(self.data["status"].as_str(), Some("running" | "queued"))
    }
    fn push(&mut self, text: &str) {
        let s: String = text.trim().chars().take(2000).collect();
        if s.is_empty() || self.log.back() == Some(&s) {
            return;
        }
        if self.log.len() >= 80 {
            self.log.pop_front();
        }
        self.log.push_back(s)
    }
}

#[derive(Default, Debug)]
pub struct Roster {
    pub agents: VecDeque<Agent>,
    pub revision: u64,
}

fn id(v: &Value) -> String {
    v["subagent_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "{}:{}:{}",
                v["delegation_id"], v["parent_id"], v["task_index"]
            )
        })
}

impl Roster {
    pub fn update(&mut self, event: &str, v: &Value) {
        let Some(fields) = v.as_object() else { return };
        let id = id(v);
        let idx = self
            .agents
            .iter()
            .position(|a| a.id == id)
            .unwrap_or_else(|| {
                if self.agents.len() >= 128 {
                    let retired = self
                        .agents
                        .iter()
                        .position(|a| !a.active())
                        .unwrap_or_default();
                    self.agents.remove(retired);
                }
                self.agents.push_back(Agent {
                    id,
                    data: json!({"status":"running"}),
                    log: VecDeque::new(),
                    revision: 0,
                });
                self.agents.len() - 1
            });
        let a = &mut self.agents[idx];
        if !a.active() {
            return;
        }
        let status = match v["status"].as_str().unwrap_or("") {
            "completed" | "done" => "completed",
            "failed" | "timeout" | "error" => "failed",
            "interrupted" | "cancelled" | "canceled" => "interrupted",
            _ if event == "subagent.complete" => "failed",
            "queued" => "queued",
            _ => "running",
        };
        for (k, v) in fields {
            if !v.is_null()
                && v.as_str() != Some("")
                && !matches!(k.as_str(), "status" | "output_tail" | "text")
            {
                a.data[k] = v.clone()
            }
        }
        a.data["status"] = json!(status);
        for line in v["output_tail"].as_array().into_iter().flatten() {
            a.push(&format!(
                "{} {}",
                line["tool"].as_str().unwrap_or(""),
                line["preview"].as_str().unwrap_or("")
            ))
        }
        for k in ["tool_name", "text", "summary", "error"] {
            if let Some(t) = v[k].as_str() {
                a.push(t)
            }
        }
        self.revision += 1;
        a.revision = self.revision;
    }
    pub fn reconcile(&mut self, expected: u64, v: &Value) {
        let Some(rows) = v["subagents"].as_array() else {
            return;
        };
        self.agents
            .retain(|a| !a.active() || a.revision > expected || rows.iter().any(|r| id(r) == a.id));
        for row in rows {
            if !self
                .agents
                .iter()
                .any(|a| a.id == id(row) && a.revision > expected)
            {
                self.update("snapshot", row)
            }
        }
        for row in v["delegations"].as_array().into_iter().flatten() {
            if row["status"] == "failed"
                && !self.agents.iter().any(|a| {
                    a.data["delegation_id"] == row["delegation_id"]
                        && a.data["task_index"] == row["task_index"]
                })
            {
                self.update("subagent.complete", row)
            }
        }
        self.revision += 1;
    }
}

#[test]
fn old_roster_cannot_erase_progress_or_resurrect_a_child() {
    let mut r = Roster::default();
    let active = json!({"subagent_id":"x","goal":"check","status":"running"});
    r.update("subagent.start", &active);
    r.reconcile(0, &json!({"subagents":[]}));
    assert!(r.agents[0].active());
    r.update(
        "subagent.complete",
        &json!({"subagent_id":"x","summary":"ok","status":"completed"}),
    );
    r.reconcile(r.revision, &json!({"subagents":[active]}));
    assert!(!r.agents[0].active());
    assert_eq!(r.agents[0].data["goal"], "check");
    assert_eq!(r.agents[0].log.back().unwrap(), "ok");
}
