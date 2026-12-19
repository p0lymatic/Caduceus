//! A small, per-window reading cache for explicitly reselected local chats.
use super::*;
use crate::{
    desktop_api::{saved_history::valid_id, sessions::ChatRoute},
    state::AppState,
};
use std::collections::VecDeque;

const LIMIT: usize = 16;

#[derive(Clone, PartialEq, Eq)]
struct Chat {
    live: String,
    stored: String,
}

struct Lease {
    route: ChatRoute,
    opening: u64,
}

#[derive(Clone)]
pub(super) struct Bookmark {
    pub id: String,
    pub inset: f64,
}

#[derive(Default)]
pub(super) struct Bookmarks {
    lease: Option<Lease>,
    recent: VecDeque<(Chat, Bookmark)>,
    pending: Option<Chat>,
}

impl Bookmarks {
    fn sync(&mut self, st: &AppState, opening: u64) -> bool {
        let api = st
            .desktop_api
            .as_ref()
            .filter(|_| st.connection == ConnectionStatus::Connected);
        if self.lease.as_ref().is_some_and(|old| {
            old.opening == opening && api.is_some_and(|a| old.route.matches(a, &st.config))
        }) {
            return false;
        }
        let route = api.and_then(|a| ChatRoute::capture(a, &st.config));
        let changed = self.lease.is_some() || route.is_some();
        self.lease = route.map(|route| Lease { route, opening });
        self.recent.clear();
        self.pending.take();
        changed
    }

    fn current(&self, st: &AppState) -> Option<Chat> {
        let lease = self.lease.as_ref()?;
        let live = st.main_session_id.as_ref()?;
        let session = st.live_sessions.get(live)?;
        if session.live_id != *live
            || !valid_id(live)
            || !valid_id(&session.stored_id)
            || session.stream_loss.is_some()
            || !loaded_start::restored(st, session)
            || session.info.get("profile_name").is_some_and(|v| {
                v.as_str()
                    .is_none_or(|p| !p.is_empty() && p != lease.route.api.profile)
            })
            || !session
                .model_connection
                .as_ref()
                .is_some_and(|proof| proof.matches(&lease.route.api))
            || st
                .live_sessions
                .iter()
                .any(|(id, other)| id != live && other.stored_id == session.stored_id)
        {
            return None;
        }
        Some(Chat {
            live: live.clone(),
            stored: session.stored_id.clone(),
        })
    }

    fn remember(&mut self, chat: Chat, mark: Option<Bookmark>) {
        // A fast switch can leave a provisional layout before it has ever
        // painted the remembered row. Do not record that intermediate view.
        if self.pending.as_ref() == Some(&chat) {
            return;
        }
        self.recent.retain(|(old, _)| old != &chat);
        if let Some(mark) = mark {
            if self.recent.len() == LIMIT {
                self.recent.pop_front();
            }
            self.recent.push_back((chat, mark));
        }
    }

    fn plan(&mut self, chat: Option<Chat>) {
        self.pending = chat.filter(|now| self.recent.iter().any(|(old, _)| old == now));
    }

    pub(super) fn prepared(&self) -> Option<&Bookmark> {
        let current = self.pending.as_ref()?;
        self.recent
            .iter()
            .find_map(|(chat, mark)| (chat == current).then_some(mark))
    }

    pub(super) fn consume(&mut self) -> bool {
        let Some(chat) = self.pending.take() else {
            return false;
        };
        self.recent.retain(|(old, _)| old != &chat);
        true
    }
}

impl MainWindow {
    fn is_chat_page(&self) -> bool {
        self.inner.root_stack.visible_child_name().as_deref() == Some("main")
            && self.inner.page_stack.visible_child_name().as_deref() == Some("chat")
    }

    pub(super) fn sync_reading_bookmarks(&self) {
        let s = &self.inner.latest_scroll;
        let st = self.state().borrow();
        let mut book = s.bookmarks.borrow_mut();
        if book.sync(&st, self.inner.opening_serial.get()) {
            s.manual_read.set(false);
        }
        if book.pending.is_some()
            && (!self.is_chat_page() || book.current(&st).as_ref() != book.pending.as_ref())
        {
            // A different local selection can still return to this visit.
            // Retire only the plan; a changed socket/opening cleared the cache above.
            book.pending.take();
        }
    }

    /// Called only on the existing local cached selection path, before its
    /// sidebar or destination state changes.
    pub(in crate::ui::main_window) fn remember_cached_reading(&self) {
        self.sync_reading_bookmarks();
        let s = &self.inner.latest_scroll;
        let (chat, view) = {
            let st = self.state().borrow();
            let Some(chat) = s.bookmarks.borrow().current(&st) else {
                return;
            };
            (chat, TranscriptScope::from_state(&st))
        };
        let mark = (|| {
            if !self.is_chat_page()
                || !self.inner.messages_scroll.is_mapped()
                || self.inner.opening.get().is_some()
                || (self.window.visible_dialog().is_some() && !self.accepting_quick_chat())
                || self.inner.chat_find.active()
                || self.inner.chat_outline.active()
                || !s.manual_read.get()
                || s.follow.get()
                || s.explicit.get()
            {
                return None;
            }
            // The narrow sidebar may now cover the chat, but the same mounted
            // transcript must still own its genuine scroll position.
            let m = s.mounted.borrow();
            if m.scope.is_none()
                || m.scope != view
                || m.scope != *s.owner.borrow()
                || !Geometry::read(&self.inner.messages_scroll.vadjustment())
                    .is_some_and(|g| g.gap() > SHOW_GAP)
            {
                return None;
            }
            drop(m);
            if !s.reflow.get() {
                self.remember_latest_reading();
            }
            let reading = s.reading.borrow();
            let key = reading.as_ref()?.row.as_ref()?;
            (valid_id(&key.id)
                && key.inset.is_finite()
                && s.mounted.borrow().unique(&key.id).is_some())
            .then(|| Bookmark {
                id: key.id.clone(),
                inset: key.inset,
            })
        })();
        s.bookmarks.borrow_mut().remember(chat, mark);
    }

    /// The caller has just selected a cached chat, but has not remounted it.
    pub(in crate::ui::main_window) fn prepare_cached_reading(&self) {
        self.sync_reading_bookmarks();
        let s = &self.inner.latest_scroll;
        let mut book = s.bookmarks.borrow_mut();
        let chat = book.current(&self.state().borrow());
        book.plan(chat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(n: usize) -> Chat {
        Chat {
            live: format!("live:{n}"),
            stored: format!("stored:{n}"),
        }
    }

    #[test]
    fn remembered_row_key_never_assumes_ordinal_or_matches_two_widgets() {
        let row = |id: &str| Row {
            id: id.into(),
            widget: Default::default(),
        };
        let mut mounted = Mounted {
            scope: None,
            rows: vec![row("first"), row("anchor"), row("last")],
        };
        assert_eq!(mounted.unique("anchor"), Some(1));
        mounted.rows.insert(0, row("new"));
        assert_eq!(mounted.unique("anchor"), Some(2));
        mounted.rows.push(row("anchor"));
        assert_eq!(mounted.unique("anchor"), None);
        mounted.rows.retain(|row| row.id != "anchor");
        assert_eq!(mounted.unique("anchor"), None);
    }

    #[test]
    fn bounded_bookmarks_survive_only_unapplied_reselection() {
        let mut book = Bookmarks::default();
        for n in 0..=LIMIT {
            book.remember(
                chat(n),
                Some(Bookmark {
                    id: format!("row:{n}"),
                    inset: 3.,
                }),
            );
        }
        assert_eq!(book.recent.len(), LIMIT);
        book.plan(Some(chat(0)));
        assert!(book.prepared().is_none());
        book.plan(Some(chat(1)));
        assert_eq!(book.prepared().map(|b| b.id.as_str()), Some("row:1"));
        book.remember(chat(1), None); // provisional placement is not a new bookmark
        book.plan(Some(chat(2)));
        book.plan(Some(chat(1)));
        assert!(book.consume());
        assert!(!book.consume());
        book.plan(Some(chat(1)));
        assert!(book.prepared().is_none());
    }
}
