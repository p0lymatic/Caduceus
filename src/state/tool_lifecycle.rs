//! Track the tool receipts of the current response, not globally by tool id.
use super::{
    AgentStatus, ChatMessage, MessageRole, SessionState, StreamLoss, ToolCallItem, ToolRunScope,
    ToolStatus,
};
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct TurnStamp {
    /// Namespaced admission id (canonical) or turn id (standalone/ACP).
    pub id: Option<String>,
    pub generation: Option<u64>,
    pub authority_epoch: Option<String>,
}

impl TurnStamp {
    fn conflicts(&self, other: &Self) -> bool {
        self.id
            .as_ref()
            .zip(other.id.as_ref())
            .is_some_and(|(a, b)| a != b)
            || self
                .generation
                .zip(other.generation)
                .is_some_and(|(a, b)| a != b)
            || self
                .authority_epoch
                .as_ref()
                .zip(other.authority_epoch.as_ref())
                .is_some_and(|(a, b)| a != b)
    }

    fn confirms(&self, other: &Self) -> bool {
        !self.conflicts(other)
            && (self
                .id
                .as_ref()
                .is_some_and(|id| other.id.as_ref() == Some(id))
                || self.generation.is_some_and(|n| other.generation == Some(n)))
    }

    fn requires_confirmation(&self) -> bool {
        self.generation.is_some()
            || self
                .id
                .as_deref()
                .is_some_and(|id| !id.starts_with("turn:"))
    }

    fn enrich(&mut self, other: Self) {
        self.id = self.id.take().or(other.id);
        self.generation = self.generation.or(other.generation);
        self.authority_epoch = self.authority_epoch.take().or(other.authority_epoch);
    }
}

#[derive(Clone, Debug)]
pub struct FrameOrder {
    pub epoch: String,
    pub seq: u64,
}

#[derive(Clone, Debug)]
pub struct ToolUpdate {
    pub id: String,
    pub name: Option<String>,
    pub args: Option<String>,
    pub phase: ToolPhase,
}

#[derive(Clone, Debug)]
pub enum ToolPhase {
    Started,
    Completed {
        status: ToolStatus,
        receipt: Option<String>,
        duration_s: Option<f64>,
        order: Option<FrameOrder>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Awaiting,
    Active,
    Closed,
    Lost,
}

#[derive(Debug, Default)]
pub struct ToolTurn {
    stamp: TurnStamp,
    phase: Phase,
    response_id: Option<String>,
    receipts: ReceiptOrder,
}

#[derive(Debug, Default)]
struct ReceiptOrder {
    epoch: Option<String>,
    retired: VecDeque<String>,
    orders: HashMap<String, u64>,
}

impl ReceiptOrder {
    fn observe_epoch(&mut self, epoch: &str) -> bool {
        if self.epoch.as_deref() == Some(epoch) {
            return true;
        }
        if self.retired.iter().any(|old| old == epoch) {
            return false;
        }
        if let Some(old) = self.epoch.replace(epoch.to_owned()) {
            self.retired.push_back(old);
            if self.retired.len() > 16 {
                self.retired.pop_front();
            }
            self.orders.clear();
        }
        true
    }

    fn accept(&mut self, id: &str, order: &FrameOrder) -> bool {
        if !self.observe_epoch(&order.epoch)
            || self.orders.get(id).is_some_and(|seq| *seq >= order.seq)
        {
            return false;
        }
        self.orders.insert(id.to_owned(), order.seq);
        true
    }

    fn gap(&mut self, order: &FrameOrder) -> bool {
        self.observe_epoch(&order.epoch) && self.orders.values().all(|seq| *seq <= order.seq)
    }
}

impl SessionState {
    fn current_generation(&self, stamp: &TurnStamp) -> bool {
        stamp
            .generation
            .is_none_or(|n| n == self.execution_generation)
    }

    fn seen_start(&self, stamp: &TurnStamp) -> bool {
        stamp
            .id
            .as_ref()
            .is_some_and(|id| self.start_ids.contains(id))
    }

    /// Optimistic submit means waiting for a turn, not proof that its tools ran.
    pub fn await_local_turn(&mut self) {
        self.tool_turn = ToolTurn::default();
        self.is_generating = true;
        self.agent_status = AgentStatus::Thinking;
        self.turn_started_at = Some(Instant::now());
    }

    pub fn restore_turn(&mut self, running: bool) {
        self.tool_turn = ToolTurn {
            stamp: TurnStamp {
                generation: (self.execution_generation > 0).then_some(self.execution_generation),
                ..Default::default()
            },
            phase: if running {
                Phase::Active
            } else {
                Phase::Closed
            },
            response_id: if running {
                self.messages
                    .last()
                    .filter(|m| m.is_streaming)
                    .map(|m| m.id.clone())
            } else {
                None
            },
            ..Default::default()
        };
        self.is_generating = running;
        self.agent_status = if running {
            AgentStatus::Thinking
        } else {
            AgentStatus::Idle
        };
    }

    pub fn start_turn(&mut self, stamp: TurnStamp, notice: Option<ChatMessage>) -> bool {
        if !self.current_generation(&stamp) || self.seen_start(&stamp) {
            return false;
        }
        let active = self.tool_turn.phase == Phase::Active;
        let own = &self.tool_turn.stamp;
        if active && own.requires_confirmation() && !own.confirms(&stamp) {
            // A new canonical execution first crosses the generation fence.
            // An untagged/foreign start cannot replace this proven owner.
            return false;
        }
        let same = active && !own.conflicts(&stamp);
        if active && !same {
            self.lose_turn();
        }
        let previous_tail = notice
            .as_ref()
            .and_then(|_| self.messages.last().map(|m| m.id.clone()));
        if !crate::transcript::start(self, stamp.id.clone(), notice) {
            return false;
        }
        // A late standalone notice belongs before the already-open response.
        // Keep that response's identity so the pending tool receipts still land there.
        if same
            && previous_tail.is_some()
            && self.messages.last().is_some_and(|m| {
                Some(&m.id) != previous_tail.as_ref() && matches!(m.role, MessageRole::Notice(_))
            })
        {
            if let Some(at) = self.response_index() {
                let notice = self.messages.pop().expect("notice just appended");
                self.messages[at].is_streaming = true;
                self.messages.insert(at, notice);
            }
        }
        if same {
            self.tool_turn.stamp.enrich(stamp);
        } else {
            self.tool_turn = ToolTurn {
                stamp,
                phase: Phase::Active,
                ..Default::default()
            };
        }
        self.is_generating = true;
        if !matches!(self.agent_status, AgentStatus::Tool(_)) {
            self.agent_status = AgentStatus::Thinking;
        }
        self.turn_started_at.get_or_insert_with(Instant::now);
        self.turn_response();
        true
    }

    fn matches_active(&self, stamp: &TurnStamp) -> bool {
        let own = &self.tool_turn.stamp;
        !own.conflicts(stamp)
            && (!own.requires_confirmation() || own.confirms(stamp))
            && (!self.seen_start(stamp) || own.confirms(stamp))
    }

    /// A frame without a start can open an unseen turn on older gateways.
    /// Once the observed turn ends or the link is lost, it cannot reopen it.
    pub fn accept_activity(&mut self, stamp: TurnStamp) -> bool {
        if !self.current_generation(&stamp) || !self.matches_active(&stamp) {
            return false;
        }
        match self.tool_turn.phase {
            Phase::Awaiting => {
                if stamp.requires_confirmation() && stamp.generation.is_none() {
                    return false;
                }
                self.tool_turn.phase = Phase::Active;
                self.agent_status = AgentStatus::Thinking;
            }
            Phase::Active => {}
            Phase::Closed | Phase::Lost => return false,
        }
        self.tool_turn.stamp.enrich(stamp);
        self.is_generating = true;
        self.turn_started_at.get_or_insert_with(Instant::now);
        true
    }

    pub fn accepts_status(&self, stamp: &TurnStamp) -> bool {
        self.is_generating && self.current_generation(stamp) && self.matches_active(stamp)
    }

    fn response_index(&self) -> Option<usize> {
        let id = self.tool_turn.response_id.as_deref()?;
        self.messages.iter().rposition(|msg| msg.id == id)
    }

    /// Only create an assistant row if the currently accepted frame needs one.
    pub fn turn_response(&mut self) -> &mut ChatMessage {
        let at = self.response_index().unwrap_or_else(|| {
            if !self
                .messages
                .last()
                .is_some_and(|msg| msg.role == MessageRole::Assistant && msg.is_streaming)
            {
                let mut msg = ChatMessage::plain(
                    uuid::Uuid::new_v4().to_string(),
                    MessageRole::Assistant,
                    String::new(),
                );
                msg.is_streaming = true;
                msg.timestamp = Some(chrono::Utc::now().timestamp() as f64);
                self.messages.push(msg);
            }
            let at = self.messages.len() - 1;
            self.tool_turn.response_id = Some(self.messages[at].id.clone());
            at
        });
        &mut self.messages[at]
    }

    pub fn update_tool(&mut self, stamp: TurnStamp, update: ToolUpdate) -> bool {
        let active = matches!(self.tool_turn.phase, Phase::Awaiting | Phase::Active);
        if active {
            if !self.accept_activity(stamp) {
                return false;
            }
            self.turn_response();
        } else {
            // A late receipt can amend a known call in a finished *identified*
            // response, but doesn't create an orphan row or re-open busy.
            if !self.current_generation(&stamp)
                || !self.tool_turn.stamp.confirms(&stamp)
                || !matches!(update.phase, ToolPhase::Completed { .. })
                || update.id.is_empty()
            {
                return false;
            }
        }
        let Some(at) = self.response_index() else {
            return false;
        };
        let row = &mut self.messages[at];
        let found = (!update.id.is_empty())
            .then(|| row.tools.iter_mut().find(|t| t.tool_id == update.id))
            .flatten();

        if let ToolPhase::Completed {
            order: Some(order), ..
        } = &update.phase
        {
            if !update.id.is_empty()
                && (active || found.is_some())
                && !self.tool_turn.receipts.accept(&update.id, order)
            {
                return false;
            }
        }

        let tool = if let Some(tool) = found {
            tool
        } else {
            if !active {
                return false;
            }
            row.tools.push(ToolCallItem {
                tool_id: update.id,
                run_scope: ToolRunScope::Live,
                name: String::new(),
                args_text: String::new(),
                result_text: None,
                status: ToolStatus::Running,
                duration_s: None,
            });
            row.tools.last_mut().expect("tool just appended")
        };
        if let Some(name) = update.name {
            if tool.name.is_empty() {
                tool.name = name;
            }
        }
        if let Some(args) = update.args {
            if tool.args_text.is_empty() {
                tool.args_text = args;
            }
        }
        if let ToolPhase::Completed {
            status,
            receipt,
            duration_s,
            ..
        } = update.phase
        {
            tool.status = settled_status(tool.status, status);
            if let Some(text) = receipt {
                tool.result_text = Some(text);
            }
            if duration_s.is_some() {
                tool.duration_s = duration_s;
            }
        }
        if active {
            self.agent_status = row
                .tools
                .iter()
                .rev()
                .find(|t| t.status == ToolStatus::Running)
                .map(|t| AgentStatus::Tool(t.name.clone()))
                .unwrap_or(AgentStatus::Thinking);
        }
        true
    }

    pub fn finish_turn(
        &mut self,
        stamp: TurnStamp,
        text: String,
        error: Option<String>,
        error_prefix: &str,
    ) -> bool {
        let known_end = match self.tool_turn.phase {
            Phase::Active => true,
            Phase::Awaiting => {
                !stamp.requires_confirmation()
                    && (self.is_generating
                        || !text.trim().is_empty()
                        || error.as_deref().is_some_and(|s| !s.is_empty()))
            }
            Phase::Lost => self.tool_turn.stamp.confirms(&stamp),
            Phase::Closed => false,
        };
        if !known_end || !self.current_generation(&stamp) || !self.matches_active(&stamp) {
            return false;
        }
        self.tool_turn.stamp.enrich(stamp);
        let msg = self.turn_response();
        if msg.text.trim().is_empty() && !text.trim().is_empty() {
            msg.text = text;
        }
        if let Some(err) = error.filter(|s| !s.is_empty()) {
            if !msg.text.is_empty() {
                msg.text.push_str("\n\n");
            }
            msg.text.push_str(&format!("**{error_prefix}:** {err}"));
        }
        self.close_tools(Phase::Closed, ToolStatus::Unverified);
        if let Some(t0) = self.turn_started_at.take() {
            self.last_turn_duration_s = Some(t0.elapsed().as_secs_f64());
        }
        true
    }

    fn close_tools(&mut self, phase: Phase, status: ToolStatus) {
        if let Some(at) = self.response_index() {
            let msg = &mut self.messages[at];
            for tool in &mut msg.tools {
                if tool.status == ToolStatus::Running
                    || (phase == Phase::Closed && tool.status == ToolStatus::Unknown)
                {
                    tool.status = status;
                }
            }
            msg.is_streaming = false;
        }
        self.tool_turn.phase = phase;
        self.is_generating = false;
        self.agent_status = AgentStatus::Idle;
    }

    pub fn lose_subscription(&mut self, order: FrameOrder) -> bool {
        if !self.tool_turn.receipts.gap(&order) {
            return false;
        }
        let was_running = self.is_generating;
        if was_running {
            self.lose_turn();
        }
        let changed =
            self.stream_loss.replace(StreamLoss::Subscription) != Some(StreamLoss::Subscription);
        was_running || changed
    }

    pub fn lose_turn(&mut self) {
        if self.tool_turn.phase != Phase::Closed {
            self.close_tools(Phase::Lost, ToolStatus::Unknown);
        }
        self.turn_started_at = None;
    }

    pub fn advance_tool_turn(&mut self) {
        // An optimistic prompt is still awaiting its first confirmed frame.
        // Advancing the generation doesn't prove the prior calls succeeded.
        if self.tool_turn.phase != Phase::Awaiting {
            self.lose_turn();
            self.tool_turn = ToolTurn::default();
        }
    }

    pub fn reject_optimistic_turn(&mut self) {
        if self.tool_turn.phase == Phase::Awaiting && self.is_generating {
            self.lose_turn();
        }
    }
}

fn settled_status(prior: ToolStatus, next: ToolStatus) -> ToolStatus {
    match (prior, next) {
        // Replayed partial/legacy receipts do not retract an explicit verdict.
        (ToolStatus::Done | ToolStatus::Error, _) => prior,
        (ToolStatus::LegacyError, ToolStatus::Unverified) => prior,
        _ => next,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(g: u64, id: &str) -> TurnStamp {
        TurnStamp {
            id: Some(format!("admission:{id}")),
            generation: Some(g),
            authority_epoch: Some("owner-fixture".into()),
        }
    }

    fn legacy(id: &str) -> TurnStamp {
        TurnStamp {
            id: Some(format!("turn:{id}")),
            ..Default::default()
        }
    }

    fn tool(id: &str, phase: ToolPhase) -> ToolUpdate {
        ToolUpdate {
            id: id.into(),
            name: Some(id.into()),
            args: None,
            phase,
        }
    }

    fn result(status: ToolStatus, receipt: Option<&str>, sequence: Option<u64>) -> ToolPhase {
        ToolPhase::Completed {
            status,
            receipt: receipt.map(str::to_owned),
            duration_s: receipt.map(|_| 0.25),
            order: sequence.map(|seq| FrameOrder {
                epoch: "socket-epoch".into(),
                seq,
            }),
        }
    }

    fn finish(s: &mut SessionState, stamp: TurnStamp) -> bool {
        s.finish_turn(stamp, String::new(), None, "Error")
    }

    #[test]
    fn partial_replay_is_monotonic_and_keeps_received_text_and_verdict() {
        let mut s = SessionState {
            execution_generation: 4,
            ..Default::default()
        };
        let t = stamp(4, "A");
        assert!(s.start_turn(t.clone(), None));
        assert!(s.update_tool(t.clone(), tool("one", ToolPhase::Started)));
        assert!(s.update_tool(t.clone(), tool("one", ToolPhase::Started)));
        assert!(s.update_tool(t.clone(), tool("two", ToolPhase::Started)));
        assert_eq!(s.messages[0].tools.len(), 2);
        assert!(s.update_tool(
            t.clone(),
            tool(
                "two",
                result(ToolStatus::LegacyError, Some("legacy"), Some(20))
            )
        ));
        assert_eq!(s.agent_status, AgentStatus::Tool("one".into()));
        assert!(s.update_tool(
            t.clone(),
            tool("two", result(ToolStatus::Done, Some("corrected"), Some(21)))
        ));
        assert!(s.update_tool(
            t.clone(),
            tool("two", result(ToolStatus::Unverified, None, Some(22)))
        ));
        assert!(!s.update_tool(
            t.clone(),
            tool("two", result(ToolStatus::Error, Some("old"), Some(20)))
        ));
        assert!(!s.update_tool(
            t.clone(),
            tool(
                "two",
                result(ToolStatus::Error, Some("duplicate"), Some(22))
            )
        ));
        assert!(s.update_tool(t.clone(), tool("two", ToolPhase::Started)));
        let item = &s.messages[0].tools[1];
        assert_eq!(item.status, ToolStatus::Done);
        assert_eq!(item.result_text.as_deref(), Some("corrected"));
        assert_eq!(item.duration_s, Some(0.25));
        assert!(s.is_generating);
        assert!(finish(&mut s, t.clone()));
        assert!(!s.is_generating && !s.messages[0].is_streaming);
        assert_eq!(s.agent_status, AgentStatus::Idle);
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unverified);
        assert_eq!(s.messages[0].tools[0].result_text, None);
        assert!(!s.start_turn(t.clone(), None));
        assert!(!s.update_tool(t.clone(), tool("one", ToolPhase::Started)));
        assert!(!s.update_tool(
            t.clone(),
            tool("unknown", result(ToolStatus::Done, Some("no owner"), None))
        ));
        assert!(s.update_tool(
            t.clone(),
            tool(
                "one",
                result(ToolStatus::Error, Some("late exact"), Some(23))
            )
        ));
        assert!(!finish(&mut s, t));
        assert_eq!(s.messages.len(), 1);
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Error);
        assert!(!s.is_generating);
    }

    #[test]
    fn scope_boundaries_allow_reused_tool_id_and_block_old_or_foreign_turns() {
        let mut s = SessionState {
            execution_generation: 4,
            ..Default::default()
        };
        let old = stamp(4, "A");
        let new = stamp(5, "B");
        assert!(s.start_turn(old.clone(), None));
        assert!(s.update_tool(old.clone(), tool("reused", ToolPhase::Started)));
        assert!(s.advance(5));
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unknown);
        assert!(s.start_turn(new.clone(), None));
        for other in [old.clone(), stamp(5, "foreign"), TurnStamp::default()] {
            assert!(!s.start_turn(other.clone(), None));
            assert!(!s.update_tool(
                other.clone(),
                tool("reused", result(ToolStatus::Done, Some("foreign"), None))
            ));
            assert!(!finish(&mut s, other));
        }
        assert!(s.update_tool(new.clone(), tool("reused", ToolPhase::Started)));
        assert_eq!(s.messages.len(), 2);
        assert_eq!(s.messages[1].tools[0].status, ToolStatus::Running);
        // An ordinary waiting-room cancellation carries a different admission
        // without any generation. It cannot settle the turn ahead of it.
        assert!(!finish(
            &mut s,
            TurnStamp {
                id: Some("admission:never-ran".into()),
                ..Default::default()
            }
        ));
        assert!(s.is_generating);
        assert!(finish(&mut s, new));
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unknown);
        assert_eq!(s.messages[1].tools[0].status, ToolStatus::Unverified);
    }

    #[test]
    fn offline_is_unknown_until_a_definite_related_end_or_receipt() {
        let mut s = SessionState {
            execution_generation: 4,
            ..Default::default()
        };
        let t = stamp(4, "A");
        assert!(s.start_turn(t.clone(), None));
        assert!(s.update_tool(t.clone(), tool("no-receipt", ToolPhase::Started)));
        assert!(s.update_tool(
            t.clone(),
            tool(
                "with-receipt",
                result(ToolStatus::Done, Some("original"), None)
            )
        ));
        s.lose_turn();
        s.lose_turn();
        assert!(!s.is_generating && !s.messages[0].is_streaming);
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unknown);
        assert_eq!(s.messages[0].tools[1].status, ToolStatus::Done);
        assert!(!s.accepts_status(&t));
        assert!(!s.accept_activity(t.clone()));
        assert!(!s.start_turn(t.clone(), None));
        assert!(!finish(&mut s, TurnStamp::default()));
        assert!(!finish(&mut s, stamp(4, "not-A")));
        let mut retired_origin = t.clone();
        retired_origin.authority_epoch = Some("different-authority".into());
        assert!(!s.update_tool(
            retired_origin.clone(),
            tool(
                "no-receipt",
                result(ToolStatus::Done, Some("from the new authority"), Some(100))
            )
        ));
        assert!(!finish(&mut s, retired_origin));
        assert!(finish(&mut s, t));
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unverified);
        assert_eq!(
            s.messages[0].tools[1].result_text.as_deref(),
            Some("original")
        );
    }

    #[test]
    fn retired_receipt_epoch_cannot_overwrite_and_a_live_gap_only_marks_unknown() {
        let mut s = SessionState {
            execution_generation: 4,
            ..Default::default()
        };
        let t = stamp(4, "A");
        assert!(s.start_turn(t.clone(), None));
        assert!(s.update_tool(t.clone(), tool("pending", ToolPhase::Started)));
        let received = |epoch: &str, seq, value: &str| {
            tool(
                "result",
                ToolPhase::Completed {
                    status: ToolStatus::Unverified,
                    receipt: Some(value.into()),
                    duration_s: None,
                    order: Some(FrameOrder {
                        epoch: epoch.into(),
                        seq,
                    }),
                },
            )
        };
        assert!(s.update_tool(t.clone(), received("A", 20, "first")));
        assert!(s.update_tool(t.clone(), received("B", 2, "current")));
        // The earlier epoch may deliver a frame with a number we never
        // saw; neither that nor a stale gap can supersede the latest epoch.
        assert!(!s.update_tool(t.clone(), received("A", 21, "retired")));
        assert!(!s.lose_subscription(FrameOrder {
            epoch: "A".into(),
            seq: 25
        }));
        assert!(!s.lose_subscription(FrameOrder {
            epoch: "B".into(),
            seq: 1
        }));
        assert!(s.is_generating);
        assert!(s.lose_subscription(FrameOrder {
            epoch: "B".into(),
            seq: 3
        }));
        assert!(!s.is_generating);
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unknown);
        assert_eq!(
            s.messages[0].tools[1].result_text.as_deref(),
            Some("current")
        );
        assert!(!s.update_tool(t.clone(), tool("pending", ToolPhase::Started)));
        assert!(finish(&mut s, t));
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unverified);
    }

    #[test]
    fn standalone_unstamped_callbacks_follow_their_only_active_turn() {
        let mut s = SessionState::default();
        assert!(s.start_turn(legacy("legacy-a"), None));
        let unstamped = TurnStamp::default();
        assert!(s.update_tool(unstamped.clone(), tool("one", ToolPhase::Started)));
        assert!(finish(&mut s, unstamped.clone()));
        assert!(!s.update_tool(unstamped.clone(), tool("one", ToolPhase::Started)));
        assert!(!s.start_turn(legacy("legacy-a"), None));
        assert!(s.start_turn(legacy("legacy-b"), None));
        assert!(!finish(&mut s, legacy("legacy-a")));
        assert!(s.update_tool(
            unstamped.clone(),
            tool("one", result(ToolStatus::Unverified, Some(""), None))
        ));
        assert_eq!(s.messages[1].tools[0].result_text.as_deref(), Some(""));
        assert!(finish(&mut s, unstamped));
        assert_eq!(s.messages[0].tools[0].result_text, None);
    }

    #[test]
    fn snapshot_and_submission_rejection_do_not_erase_a_confirmed_running_tool() {
        let mut snap = ChatMessage::plain(
            "saved-stream".into(),
            MessageRole::Assistant,
            "prefix".into(),
        );
        snap.is_streaming = true;
        let mut s = SessionState {
            messages: vec![snap],
            execution_generation: 4,
            ..Default::default()
        };
        s.restore_turn(true);
        assert!(s.start_turn(stamp(4, "restored"), None));
        assert!(s.update_tool(stamp(4, "restored"), tool("one", ToolPhase::Started)));
        s.reject_optimistic_turn();
        assert!(s.is_generating);
        assert_eq!(s.messages.len(), 1);
        assert_eq!(s.messages[0].text, "prefix");
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Running);
        assert!(finish(&mut s, stamp(4, "restored")));
        s.await_local_turn();
        s.reject_optimistic_turn();
        assert!(!s.is_generating);
        assert_eq!(s.messages[0].tools[0].status, ToolStatus::Unverified);
    }
}
