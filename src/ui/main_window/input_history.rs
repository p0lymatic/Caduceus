//! Per-draft sent message history browsing with Up and Down arrow keys.
//! Derives the ring directly from the active session's settled user messages
//! and preserves any in-progress draft while browsing.
use super::*;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct BrowseState {
    cursor: Option<usize>,
    draft_snapshot: String,
}

impl BrowseState {
    pub fn is_browsing(&self) -> bool {
        self.cursor.is_some()
    }

    pub fn reset(&mut self) {
        self.cursor = None;
        self.draft_snapshot.clear();
    }

    pub fn step_backward(&mut self, current_draft: &str, history: &[String]) -> Option<String> {
        browse_backward(self, current_draft, history)
    }

    pub fn step_forward(&mut self, history: &[String]) -> Option<(String, bool)> {
        browse_forward(self, history)
    }
}

#[derive(Default)]
pub(super) struct InputHistory {
    browse: RefCell<HashMap<DraftKey, BrowseState>>,
    applying: Cell<bool>,
}

pub(in crate::ui) fn derive_user_history(messages: &[ChatMessage]) -> Vec<String> {
    messages
        .iter()
        .rev()
        .filter(|m| matches!(m.role, MessageRole::User) && !m.is_streaming)
        .filter_map(|m| {
            let trimmed = m.text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
        .collect()
}

fn browse_backward(
    state: &mut BrowseState,
    current_draft: &str,
    history: &[String],
) -> Option<String> {
    if history.is_empty() {
        return None;
    }
    match state.cursor {
        None => {
            state.draft_snapshot = current_draft.to_string();
            state.cursor = Some(0);
        }
        Some(c) if c + 1 < history.len() => {
            state.cursor = Some(c + 1);
        }
        Some(_) => return None,
    }
    let idx = state.cursor?;
    history.get(idx).cloned()
}

fn browse_forward(state: &mut BrowseState, history: &[String]) -> Option<(String, bool)> {
    let cursor = state.cursor?;
    if cursor > 0 {
        let next = cursor - 1;
        state.cursor = Some(next);
        history.get(next).cloned().map(|text| (text, false))
    } else {
        state.cursor = None;
        let draft = std::mem::take(&mut state.draft_snapshot);
        Some((draft, true))
    }
}

impl InputHistory {
    pub fn is_applying(&self) -> bool {
        self.applying.get()
    }

    pub fn is_browsing(&self, key: &DraftKey) -> bool {
        self.browse
            .borrow()
            .get(key)
            .is_some_and(|s| s.cursor.is_some())
    }

    pub fn reset(&self, key: &DraftKey) {
        self.browse.borrow_mut().remove(key);
    }

    pub fn step_backward(
        &self,
        key: &DraftKey,
        current_draft: &str,
        history: &[String],
    ) -> Option<String> {
        let mut map = self.browse.borrow_mut();
        let entry = map.entry(key.clone()).or_default();
        browse_backward(entry, current_draft, history)
    }

    pub fn step_forward(&self, key: &DraftKey, history: &[String]) -> Option<(String, bool)> {
        let mut map = self.browse.borrow_mut();
        let entry = map.get_mut(key)?;
        let result = browse_forward(entry, history);
        if entry.cursor.is_none() {
            map.remove(key);
        }
        result
    }
}

impl MainWindow {
    pub(super) fn handle_input_history_key(&self, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        if key != gdk::Key::Up && key != gdk::Key::Down {
            return false;
        }
        if mods.intersects(
            gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::SUPER_MASK,
        ) {
            return false;
        }
        if self.slash_popover_visible() || !self.inner.input_view.is_editable() {
            return false;
        }
        let buf = self.inner.input_view.buffer();
        if buf.has_selection() {
            return false;
        }
        let current = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let (draft_key, history) = {
            let st = self.inner.state.borrow();
            let draft_key = draft_key_for(&st);
            let history = st
                .main_session_id
                .as_ref()
                .and_then(|id| st.live_sessions.get(id))
                .map(|s| derive_user_history(&s.messages))
                .unwrap_or_default();
            (draft_key, history)
        };
        let next_text = if key == gdk::Key::Up {
            if !current.trim().is_empty() && !self.inner.input_history.is_browsing(&draft_key) {
                return false;
            }
            self.inner
                .input_history
                .step_backward(&draft_key, &current, &history)
        } else {
            if !self.inner.input_history.is_browsing(&draft_key) {
                return false;
            }
            self.inner
                .input_history
                .step_forward(&draft_key, &history)
                .map(|(text, _)| text)
        };
        let Some(text) = next_text else {
            return false;
        };
        self.inner.input_history.applying.set(true);
        buf.set_text(&text);
        buf.place_cursor(&buf.end_iter());
        self.inner.input_history.applying.set(false);
        true
    }

    pub(super) fn reset_input_history(&self) {
        if self.inner.input_history.is_applying() {
            return;
        }
        let key = draft_key_for(&self.inner.state.borrow());
        self.inner.input_history.reset(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{Kind as NoticeKind, Notice};

    fn msg(role: MessageRole, text: &str, streaming: bool) -> ChatMessage {
        ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            role,
            text: text.into(),
            thinking: String::new(),
            thinking_duration_s: None,
            tools: Vec::new(),
            attachments: Vec::new(),
            is_streaming: streaming,
            timestamp: None,
        }
    }

    fn key(id: &str) -> DraftKey {
        (
            DraftOwner::from_config(&crate::config::Config::default()),
            Some(id.to_string()),
        )
    }

    #[test]
    fn derive_user_history_keeps_only_settled_trimmed_user_messages_newest_first() {
        let notice = Notice {
            kind: NoticeKind::Process,
            title: "bg".into(),
            process_id: None,
        };
        let messages = vec![
            msg(MessageRole::User, "  first  ", false),
            msg(MessageRole::Assistant, "reply one", false),
            msg(MessageRole::User, "   \n\t  ", false),
            msg(MessageRole::Notice(notice), "system note", false),
            msg(MessageRole::User, "second", false),
            msg(MessageRole::User, "in flight", true),
            msg(MessageRole::Assistant, "reply two", true),
        ];
        assert_eq!(derive_user_history(&messages), vec!["second", "first"]);
    }

    #[test]
    fn browse_backward_and_forward_preserve_draft_and_clamp_at_oldest() {
        let history = vec![
            "third".to_string(),
            "second".to_string(),
            "first".to_string(),
        ];
        let mut st = BrowseState::default();

        assert_eq!(browse_backward(&mut st, "draft", &[]), None);
        assert_eq!(browse_forward(&mut st, &history), None);

        assert_eq!(
            browse_backward(&mut st, "unsent draft", &history),
            Some("third".into())
        );
        assert_eq!(
            browse_backward(&mut st, "third", &history),
            Some("second".into())
        );
        assert_eq!(
            browse_backward(&mut st, "second", &history),
            Some("first".into())
        );
        assert_eq!(browse_backward(&mut st, "first", &history), None);

        assert_eq!(
            browse_forward(&mut st, &history),
            Some(("second".into(), false))
        );
        assert_eq!(
            browse_forward(&mut st, &history),
            Some(("third".into(), false))
        );
        assert_eq!(
            browse_forward(&mut st, &history),
            Some(("unsent draft".into(), true))
        );
        assert_eq!(st.cursor, None);
        assert!(st.draft_snapshot.is_empty());
        assert_eq!(browse_forward(&mut st, &history), None);
    }

    #[test]
    fn input_history_tracks_sessions_independently_and_reset_clears_state() {
        let hist = InputHistory::default();
        let a = key("session-a");
        let b = key("session-b");
        let history_a = vec!["a-new".to_string(), "a-old".to_string()];
        let history_b = vec!["b-new".to_string()];

        assert_eq!(
            hist.step_backward(&a, "draft-a", &history_a),
            Some("a-new".into())
        );
        assert_eq!(
            hist.step_backward(&a, "a-new", &history_a),
            Some("a-old".into())
        );
        assert!(hist.is_browsing(&a));
        assert!(!hist.is_browsing(&b));

        assert_eq!(
            hist.step_backward(&b, "draft-b", &history_b),
            Some("b-new".into())
        );
        assert!(hist.is_browsing(&b));

        hist.reset(&a);
        assert!(!hist.is_browsing(&a));
        assert_eq!(hist.step_forward(&a, &history_a), None);

        assert!(hist.is_browsing(&b));
        assert_eq!(
            hist.step_forward(&b, &history_b),
            Some(("draft-b".into(), true))
        );
        assert!(!hist.is_browsing(&b));
    }
}
