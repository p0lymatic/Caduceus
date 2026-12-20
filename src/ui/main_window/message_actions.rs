//! Local copy and draft reuse, plus a revision-checked fork. No prompt submission.
use super::*;
use crate::{desktop_api::Api, i18n::ResolvedLang, state::SessionState};
use std::cell::Cell;

// Reuse does not turn a visible message into a slash command. Unusually
// long or control-bearing messages can still use the existing Copy action.
const REUSE_BYTES: usize = 128 * 1024;

#[derive(Default)]
pub(super) struct DraftReuse {
    pub mounted: RefCell<Option<Rc<Target>>>,
    pub inserting: Cell<bool>,
    pub edit: Cell<u64>,
    selection_blocked: Cell<bool>,
    buttons: RefCell<Vec<glib::WeakRef<gtk4::Button>>>,
}

impl DraftReuse {
    pub fn clear_rows(&self) {
        self.mounted.take();
        self.buttons.borrow_mut().clear();
    }
}

pub(super) struct Target {
    api: Api,
    key: DraftKey,
    live: String,
    generation: u64,
}

impl Target {
    pub fn from_state(st: &AppState, session: &SessionState) -> Option<Self> {
        let active = st.config.active_instance();
        let owner = DraftOwner::from_config(&st.config);
        let api = st.desktop_api.as_ref()?;
        let profile = if active.profile.is_empty() {
            "default"
        } else {
            &active.profile
        };
        // Same displayed IDs on another socket or a settings edit ahead of
        // reconnect cannot prove that the rendered chat owns this draft.
        if active.kind != AgentKind::Hermes
            || st.connection != ConnectionStatus::Connected
            || !api.is_active()
            || api.profile != profile
            || !api.is_first_route(&owner, &active.ws_url, &active.auth_token)
            || !session
                .model_connection
                .as_ref()
                .is_some_and(|p| p.matches(api))
            || session.stream_loss.is_some()
            || !crate::desktop_api::saved_history::valid_id(&session.live_id)
            || !crate::desktop_api::saved_history::valid_id(&session.stored_id)
            || st.main_session_id.as_ref() != Some(&session.live_id)
        {
            return None;
        }
        Some(Self {
            api: api.clone(),
            key: (owner, Some(session.stored_id.clone())),
            live: session.live_id.clone(),
            generation: session.execution_generation,
        })
    }

    pub fn same(&self, other: &Self) -> bool {
        self.api.same_connection(&other.api)
            && self.api.profile == other.api.profile
            && self.key == other.key
            && self.live == other.live
            && self.generation == other.generation
    }
}

fn slash(text: &str) -> bool {
    text.trim_start().starts_with('/')
}

fn reusable(m: &ChatMessage) -> bool {
    matches!(m.role, MessageRole::User)
        && !m.is_streaming
        && m.text.len() <= REUSE_BYTES
        && !m.text.trim().is_empty()
        && !slash(&m.text)
        && !m
            .text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

fn selection_blocks(buffer: &gtk4::TextBuffer) -> bool {
    buffer
        .selection_bounds()
        .is_some_and(|(_, end)| end.offset() == buffer.end_iter().offset())
}

fn configure_append_button(button: &gtk4::Button, l: ResolvedLang, blocked: bool) {
    let title = l.t(
        "Добавить текст в черновик",
        "Add text to draft",
        "Text zum Entwurf hinzufügen",
    );
    let reason = blocked.then(|| {
        l.t(
            "Снимите выделение в конце черновика, чтобы добавить текст",
            "Clear the selection at the end of the draft to add text",
            "Hebe die Auswahl am Ende des Entwurfs auf, um Text hinzuzufügen",
        )
    });
    button.set_tooltip_text(Some(reason.unwrap_or(title)));
    button.set_sensitive(!blocked);
    button.update_property(&[
        gtk4::accessible::Property::Label(title),
        gtk4::accessible::Property::Description(reason.unwrap_or_default()),
    ]);
}

fn separator(last: Option<char>, source: &str) -> &'static str {
    if last.is_none_or(|c| matches!(c, '\n' | '\r')) || source.starts_with(['\n', '\r']) {
        ""
    } else {
        "\n"
    }
}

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
        show_timestamps: bool,
        reuse: Option<(&gtk4::Label, usize, &Rc<Target>)>,
    ) {
        if !eligible(message) {
            return;
        }
        let strip = gtk4::Box::builder()
            .halign(gtk4::Align::End)
            .spacing(2)
            .css_classes(["message-actions"])
            .build();
        if show_timestamps {
            if let Some((short, full)) = message.timestamp.and_then(format_message_time) {
                strip.append(
                    &gtk4::Label::builder()
                        .label(&short)
                        .tooltip_text(&full)
                        .use_markup(false)
                        .selectable(false)
                        .valign(gtk4::Align::Center)
                        .margin_end(4)
                        .css_classes(["caption", "dim-label", "message-timestamp"])
                        .build(),
                );
            }
        }
        let copy_label = l.t("Копировать сообщение", "Copy message", "Nachricht kopieren");
        let copy = action("edit-copy-symbolic", copy_label);
        copy.update_property(&[gtk4::accessible::Property::Label(copy_label)]);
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
                mw.write_main_copy(&m.text);
                drop(state);
                mw.show_copy_feedback();
            }
        });
        strip.append(&copy);
        if let Some((body, index, target)) = reuse.filter(|_| reusable(message)) {
            let button = gtk4::Button::builder()
                .icon_name("insert-text-symbolic")
                .has_frame(false)
                .focus_on_click(false)
                .css_classes(["message-to-draft"])
                .build();
            let reuse = &self.inner.draft_reuse;
            configure_append_button(&button, l, reuse.selection_blocked.get());
            reuse.buttons.borrow_mut().push(button.downgrade());
            let inner = Rc::downgrade(&self.inner);
            let window = self.window.downgrade();
            let body = body.downgrade();
            let row = row.downgrade();
            let target = target.clone();
            let key = message.id.clone();
            let used = Cell::new(None);
            button.connect_clicked(move |button| {
                let (Some(inner), Some(window), Some(body), Some(row)) = (
                    inner.upgrade(),
                    window.upgrade(),
                    body.upgrade(),
                    row.upgrade(),
                ) else {
                    return;
                };
                if !button.is_sensitive()
                    || !button.is_mapped()
                    || !body.is_mapped()
                    || !body.is_ancestor(&row)
                    || !button.is_ancestor(&row)
                    || !row.is_ancestor(&inner.messages_box)
                    || used.get() == Some(inner.draft_reuse.edit.get())
                {
                    return;
                }
                let mw = MainWindow { inner, window };
                let text = body.text();
                if mw.append_message_text(&target, index, &key, &text) {
                    used.set(Some(mw.inner.draft_reuse.edit.get()));
                }
            });
            strip.append(&button);
        }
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

    pub(in crate::ui) fn has_draft_reuse_rows(&self) -> bool {
        !self.inner.draft_reuse.buttons.borrow().is_empty()
    }

    pub(super) fn refresh_draft_reuse_selection(&self, buffer: &gtk4::TextBuffer) {
        let reuse = &self.inner.draft_reuse;
        if reuse.inserting.get() {
            return;
        }
        let blocked = selection_blocks(buffer);
        if reuse.selection_blocked.replace(blocked) == blocked {
            return;
        }
        let l = self.lang();
        let buttons = reuse.buttons.borrow().clone();
        for button in buttons.iter().filter_map(glib::WeakRef::upgrade) {
            configure_append_button(&button, l, blocked);
        }
    }

    fn append_message_text(
        &self,
        target: &Rc<Target>,
        index: usize,
        key: &str,
        displayed: &str,
    ) -> bool {
        let reuse = &self.inner.draft_reuse;
        if reuse.inserting.get()
            || self.first_submit_pending()
            || !self.inner.input_view.is_editable()
            || self.window.visible_dialog().is_some()
            || self.transcript_view_context().is_none()
            || self.inner.draft_key.borrow().as_ref() != Some(&target.key)
            || !reuse
                .mounted
                .borrow()
                .as_ref()
                .is_some_and(|mounted| Rc::ptr_eq(mounted, target))
        {
            return false;
        }
        {
            let st = self.state().borrow();
            let Some(session) = st.live_sessions.get(&target.live) else {
                return false;
            };
            if !Target::from_state(&st, session).is_some_and(|now| now.same(target))
                || !session
                    .messages
                    .get(index)
                    .is_some_and(|m| m.id == key && reusable(m) && m.text == displayed)
            {
                return false;
            }
        }

        let buffer = self.inner.input_view.buffer();
        if selection_blocks(&buffer) {
            // GtkTextBuffer may expand an end selection while inserting.
            // Leave both editor and GTK PRIMARY alone instead of restoring it
            // after it was temporarily changed.
            return false;
        }
        let l = self.lang();
        let mut start = buffer.start_iter();
        while !start.is_end() && start.char().is_whitespace() {
            start.forward_char();
        }
        if !start.is_end() && start.char() == '/' {
            // Don't rewrite or submit somebody's already-entered command.
            self.show_backend_notice(l.t(
                "Сначала закончите или очистите команду в черновике",
                "Finish or clear the slash command in the draft first",
                "Schließe zuerst den Slash-Befehl ab oder lösche ihn aus dem Entwurf",
            ));
            return true; // One explanation per unchanged draft, even with held Return.
        }
        let mut end = buffer.end_iter();
        let mut prior = buffer.end_iter();
        let last = prior.backward_char().then(|| prior.char());
        let lead = separator(last, displayed);
        let text = if lead.is_empty() {
            std::borrow::Cow::Borrowed(displayed)
        } else {
            std::borrow::Cow::Owned(format!("{lead}{displayed}"))
        };

        // One GTK undo item; explicitly insert at the end, never replace a
        // selection. GtkTextBuffer.changed may update Send/placeholder, but
        // must not open slash suggestions or ask the gateway for a catalogue.
        reuse.inserting.set(true);
        buffer.begin_user_action();
        buffer.insert(&mut end, &text);
        buffer.end_user_action();
        reuse.inserting.set(false);
        self.refresh_draft_reuse_selection(&buffer);
        self.inner.notices.add_toast(
            adw::Toast::builder()
                .title(l.t(
                    "Текст добавлен в черновик",
                    "Text added to draft",
                    "Text zum Entwurf hinzugefügt",
                ))
                .use_markup(false)
                .timeout(2)
                .build(),
        );
        true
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

#[cfg(test)]
mod tests;
