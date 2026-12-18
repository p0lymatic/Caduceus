//! Local copy and a revision-checked, non-destructive fork. No prompt submission.
use super::*;
use crate::{desktop_api::Api, i18n::ResolvedLang, state::SessionState};

fn eligible(m: &ChatMessage) -> bool {
    !m.is_streaming
        && !m.text.trim().is_empty()
        && matches!(m.role, MessageRole::User | MessageRole::Assistant)
}

fn action(icon: &str, label: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .icon_name(icon)
        .has_frame(false)
        .tooltip_text(label)
        .build()
}

impl MainWindow {
    pub(super) fn message_actions(
        &self,
        row: &gtk4::Box,
        session: &SessionState,
        message: &ChatMessage,
        l: ResolvedLang,
    ) {
        if !eligible(message) {
            return;
        }
        let strip = gtk4::Box::builder()
            .halign(gtk4::Align::End)
            .spacing(2)
            .css_classes(["message-actions"])
            .build();
        let copy = action(
            "edit-copy-symbolic",
            l.t("Копировать сообщение", "Copy message", "Nachricht kopieren"),
        );
        let live = session.live_id.clone();
        let key = message.id.clone();
        let mw = self.clone();
        // Look up the current row on click instead of retaining a second copy of every reply.
        copy.connect_clicked(move |_| {
            let state = mw.state().borrow();
            if state.main_session_id.as_ref() != Some(&live) {
                return;
            }
            if let Some(m) = state
                .live_sessions
                .get(&live)
                .and_then(|s| s.messages.iter().find(|m| m.id == key && eligible(m)))
            {
                mw.window.clipboard().set_text(&m.text);
            }
        });
        strip.append(&copy);
        if let (Some(row_id), Some(api)) = (message.saved_row(), self.api()) {
            if !session.stored_id.is_empty() {
                let fork = action(
                    "view-paged-symbolic",
                    l.t(
                        "Создать ветку до этого сообщения включительно",
                        "Branch through this message",
                        "Bis einschließlich dieser Nachricht verzweigen",
                    ),
                );
                fork.set_sensitive(!session.is_generating);
                let live = session.live_id.clone();
                let source = session.stored_id.clone();
                let mw = self.clone();
                fork.connect_clicked(move |b| {
                    if !b.is_sensitive() || !mw.can_branch(&api, &live, &source, row_id) {
                        return;
                    }
                    b.set_sensitive(false);
                    let (mw, api, live, source, weak) = (
                        mw.clone(),
                        api.clone(),
                        live.clone(),
                        source.clone(),
                        b.downgrade(),
                    );
                    glib::spawn_future_local(async move {
                        let outcome = api.branch_at(&source, row_id).await;
                        if !mw.owns(&api) {
                            return;
                        }
                        if let Some(b) = weak.upgrade() {
                            b.set_sensitive(mw.can_branch(&api, &live, &source, row_id));
                        }
                        if outcome.is_ok() {
                            mw.reload_history();
                        }
                        // A completed request never moves a user away from a different chat/profile.
                        if !mw.can_branch(&api, &live, &source, row_id) {
                            return;
                        }
                        match outcome {
                            Ok(child) => {
                                mw.resume_from(&api, &child);
                            }
                            Err(e) => mw.show_error(&e),
                        }
                    });
                });
                strip.append(&fork);
            }
        }
        row.append(&strip);
    }

    fn can_branch(&self, api: &Api, live: &str, stored: &str, row: u64) -> bool {
        if !self.owns(api) {
            return false;
        }
        let state = self.state().borrow();
        state.main_session_id.as_deref() == Some(live)
            && state.live_sessions.get(live).is_some_and(|s| {
                s.stored_id == stored
                    && !s.is_generating
                    && s.messages
                        .iter()
                        .any(|m| eligible(m) && m.saved_row() == Some(row))
            })
    }
}
