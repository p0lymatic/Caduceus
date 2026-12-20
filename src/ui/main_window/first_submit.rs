use super::*;
use crate::{
    desktop_api::{
        first_submit::{selectable_initial, Admission, Attached, CreateFailure, Created, Permit},
        Api,
    },
    i18n::ResolvedLang as Lang,
    protocol::model_picker::Choice,
};

struct Visit {
    draft: DraftOwner,
    selected: Option<String>,
    chat: bool,
    hermes: bool,
    api: Option<Api>,
}

impl Visit {
    fn same(&self, other: &Self) -> bool {
        self.draft == other.draft
            && self.selected == other.selected
            && self.chat == other.chat
            && match (&self.api, &other.api) {
                (Some(a), Some(b)) => a.same_connection(b) && a.profile == b.profile,
                (None, None) => true,
                _ => false,
            }
    }
}

struct Packet {
    raw: String,
    text: String,
    files: Vec<Attachment>,
    open_for_command: bool,
    model: Option<Choice>,
}

#[derive(Clone)]
struct Attempt {
    serial: u64,
    draft: DraftOwner,
    api: Api,
    id: String,
    permit: Permit,
    staged: Rc<RefCell<Option<(String, String)>>>,
    packet: Rc<Packet>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Notice {
    Creating,
    Attaching,
    Confirming,
    CreateUnconfirmed,
    ModelUnconfirmed,
    PresetUnconfirmed,
    NotSent,
    FileRefused,
    Rejected,
    Unknown,
}

impl Notice {
    fn text(self, l: Lang) -> &'static str {
        match self {
            Self::Creating => l.t("Открываю новый чат…","Opening a new chat…","Neuer Chat wird geöffnet…"),
            Self::Attaching => l.t("Готовлю вложения…","Preparing attachments…","Anhänge werden vorbereitet…"),
            Self::Confirming => l.t("Жду подтверждения первого сообщения…","Waiting for first-message confirmation…","Bestätigung für die erste Nachricht steht aus…"),
            Self::CreateUnconfirmed => l.t(
                "Не удалось подтвердить создание чата. Сообщение не отправлено, черновик сохранён.",
                "Could not verify the new chat. The message was not sent, and the draft was kept.",
                "Der neue Chat wurde nicht bestätigt. Die Nachricht blieb ungesendet und der Entwurf erhalten."),
            Self::PresetUnconfirmed => l.t(
                "Hermes не подтвердил пресет. Измените настройки модели или выберите другую. Черновик сохранён.",
                "Hermes did not confirm the preset. Edit the preset or select another model. Your draft was kept.",
                "Hermes hat die Vorgabe nicht bestätigt. Passe sie an oder wähle ein anderes Modell. Der Entwurf bleibt erhalten.",
            ),
            Self::ModelUnconfirmed => l.t(
                "Hermes не подтвердил модель нового чата. Сообщение и вложения не отправлены.",
                "Hermes did not confirm the requested model. Message and attachments were not sent.",
                "Hermes hat das gewünschte Modell nicht bestätigt. Nachricht und Anhänge blieben ungesendet.",
            ),
            Self::NotSent => l.t("Сообщение не отправлено. Черновик сохранён.",
                "Message not sent. Draft kept.","Nachricht nicht gesendet. Entwurf erhalten."),
            Self::FileRefused => l.t(
                "Hermes не подтвердил вложение. Сообщение не отправлено, черновик сохранён.",
                "Hermes did not confirm an attachment. The message was not sent, and the draft was kept.",
                "Hermes hat einen Anhang nicht bestätigt. Die Nachricht blieb ungesendet und der Entwurf erhalten."),
            Self::Rejected => l.t(
                "Hermes не принял сообщение. Черновик сохранён.",
                "Hermes did not accept the message. Draft kept.",
                "Hermes hat die Nachricht nicht angenommen. Entwurf erhalten."),
            Self::Unknown => l.t(
                "Hermes мог получить предыдущее сообщение. Черновик сохранён. Проверьте историю, прежде чем отправлять его снова.",
                "Hermes may have received the previous message. Draft kept. Check history before sending it again.",
                "Hermes könnte die vorherige Nachricht erhalten haben. Entwurf erhalten. Prüfe vor einem erneuten Senden den Verlauf."),
        }
    }
}

struct Signature {
    text: String,
    files: Vec<String>,
}

impl Signature {
    fn of(packet: &Packet) -> Self {
        Self {
            text: packet.text.clone(),
            files: packet.files.iter().map(|file| file.id.clone()).collect(),
        }
    }

    fn same(&self, text: &str, files: &[Attachment]) -> bool {
        if self.text.is_empty() {
            text.trim().is_empty() && files.iter().any(|f| self.files.contains(&f.id))
        } else {
            self.text == text.trim()
        }
    }
}

#[derive(Default)]
struct Memo {
    notice: Option<Notice>,
    uncertain: Vec<Signature>,
    model: Option<Choice>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DraftModelMode {
    Choose,
    Unverified,
    Command,
    Pending,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct DraftModel {
    pub serial: u64,
    pub choice: Option<Choice>,
    pub mode: DraftModelMode,
}

pub(super) fn model_default(l: Lang) -> &'static str {
    l.t("По умолчанию", "Default", "Standard")
}

pub(super) fn model_unverified(l: Lang) -> &'static str {
    l.t(
        "Шлюз не подтвердил выбор модели. Верните модель по умолчанию или переподключитесь к совместимому Hermes.",
        "The gateway has not verified model selection. Use the default or reconnect to a compatible Hermes gateway.",
        "Das Gateway hat die Modellauswahl nicht bestätigt. Verwende den Standard oder verbinde dich erneut mit einem kompatiblen Hermes-Gateway.",
    )
}

pub(super) fn model_command(l: Lang) -> &'static str {
    l.t(
        "Для открытия чата командой верните модель по умолчанию.",
        "Use the default model to open a chat with a slash command.",
        "Nutze zum Öffnen per Slash-Befehl das Standardmodell.",
    )
}

fn model_not_offered(l: Lang) -> &'static str {
    l.t(
        "Эта модель больше не подтверждена каталогом. Выберите другую или верните модель по умолчанию.",
        "The catalogue does not confirm this model. Choose another or use the default.",
        "Der Katalog bestätigt dieses Modell nicht. Wähle ein anderes oder nutze den Standard.",
    )
}

pub(super) struct FirstSubmit {
    pub banner: adw::Banner,
    scope: RefCell<Option<Visit>>,
    serial: std::cell::Cell<u64>,
    active: RefCell<Option<Attempt>>,
    phase: std::cell::Cell<Notice>,
    memos: RefCell<HashMap<DraftOwner, Memo>>,
}

impl FirstSubmit {
    pub fn new() -> Self {
        let banner = adw::Banner::builder()
            .revealed(false)
            .use_markup(false)
            .build();
        banner.add_css_class("first-submit-status");
        Self {
            banner,
            scope: Default::default(),
            serial: Default::default(),
            active: Default::default(),
            phase: std::cell::Cell::new(Notice::Creating),
            memos: Default::default(),
        }
    }

    pub fn bind(&self, mw: &MainWindow) {
        let inner = Rc::downgrade(&mw.inner);
        let win = mw.window.downgrade();
        self.banner.connect_button_clicked(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) {
                let mw = MainWindow { inner, window };
                mw.retire_first_submit();
                mw.refresh_first_submit();
                mw.refresh_model_selector();
                mw.update_send_button(mw.is_current_generating());
            }
        });
        let inner = Rc::downgrade(&mw.inner);
        let win = mw.window.downgrade();
        mw.inner.page_stack.connect_visible_child_notify(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) {
                let mw = MainWindow { inner, window };
                mw.refresh_first_submit();
                mw.update_send_button(mw.is_current_generating());
            }
        });
    }

    fn next_serial(&self) -> u64 {
        let n = self
            .serial
            .get()
            .checked_add(1)
            .expect("first submit serial exhausted");
        self.serial.set(n);
        n
    }

    fn notice(&self, attempt: &Attempt, note: Notice) {
        let mut records = self.memos.borrow_mut();
        let memo = records.entry(attempt.draft.clone()).or_default();
        memo.notice = Some(note);
        if note == Notice::Unknown {
            // Keep enough to block an unchanged draft without retaining a
            // second copy of its attachment bytes after the attempt retires.
            if memo.uncertain.len() == 16 {
                memo.uncertain.remove(0);
            }
            memo.uncertain.push(Signature::of(&attempt.packet));
        }
    }
}

impl MainWindow {
    fn first_visit(&self) -> Visit {
        let st = self.state().borrow();
        let active = st.config.active_instance();
        let profile = if active.profile.is_empty() {
            "default"
        } else {
            active.profile.as_str()
        };
        let draft = DraftOwner::from_config(&st.config);
        let api = st.desktop_api.as_ref().filter(|a| {
            st.connection == ConnectionStatus::Connected
                && active.kind == AgentKind::Hermes
                && a.is_active()
                && a.profile == profile
                && a.is_first_route(&draft, &active.ws_url, &active.auth_token)
        });
        Visit {
            draft,
            selected: st.main_session_id.clone(),
            chat: self.inner.page_stack.visible_child_name().as_deref() == Some("chat")
                && self.inner.opening.get().is_none(),
            hermes: active.kind == AgentKind::Hermes,
            api: api.cloned(),
        }
    }

    fn sync_first_visit(&self) -> Visit {
        let first = &self.inner.first_submit;
        let visit = self.first_visit();
        if first
            .scope
            .borrow()
            .as_ref()
            .is_none_or(|old| !old.same(&visit))
        {
            first.next_serial();
            self.retire_first_submit();
            // The serial is the A -> B -> A fence. Looking at just the
            // current text or session id again isn't enough.
            first.scope.replace(Some(Visit {
                draft: visit.draft.clone(),
                selected: visit.selected.clone(),
                chat: visit.chat,
                hermes: visit.hermes,
                api: visit.api.clone(),
            }));
        }
        visit
    }

    fn retire_first_submit(&self) {
        let first = &self.inner.first_submit;
        if let Some(attempt) = first.active.take() {
            let note = if attempt.permit.retire() {
                Notice::Unknown
            } else {
                Notice::NotSent
            };
            self.clear_staged_wait(&attempt);
            first.notice(&attempt, note);
        }
    }

    pub(in crate::ui) fn first_submit_pending(&self) -> bool {
        self.inner.first_submit.active.borrow().is_some()
    }

    pub(in crate::ui) fn keeps_local_first_draft(&self) -> bool {
        let visit = self.first_visit();
        if visit.selected.is_some() {
            return false;
        }
        let editor_is_this_draft = self
            .inner
            .draft_key
            .borrow()
            .as_ref()
            .is_some_and(|(owner, stored)| owner == &visit.draft && stored.is_none());
        let local_input = editor_is_this_draft
            && (self.inner.input_view.buffer().char_count() != 0
                || !self.inner.pending_attachments.borrow().is_empty());
        local_input
            || self.first_submit_pending()
            || self
                .inner
                .first_submit
                .memos
                .borrow()
                .get(&visit.draft)
                .is_some_and(|memo| {
                    memo.notice.is_some() || !memo.uncertain.is_empty() || memo.model.is_some()
                })
    }

    fn first_model_choice(&self, draft: &DraftOwner) -> Option<Choice> {
        self.inner
            .first_submit
            .memos
            .borrow()
            .get(draft)?
            .model
            .clone()
    }

    pub(super) fn draft_model_label(&self) -> Option<Option<Choice>> {
        let st = self.state().borrow();
        if st.main_session_id.is_some() || st.config.active_instance().kind != AgentKind::Hermes {
            return None;
        }
        let draft = DraftOwner::from_config(&st.config);
        drop(st);
        Some(self.first_model_choice(&draft))
    }

    fn first_model_mode(&self, visit: &Visit) -> DraftModelMode {
        if self.first_submit_pending() {
            return DraftModelMode::Pending;
        }
        let buffer = self.inner.input_view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        if text.trim_start().starts_with('/') {
            DraftModelMode::Command
        } else if visit.api.as_ref().is_some_and(Api::can_request_first_model) {
            DraftModelMode::Choose
        } else {
            DraftModelMode::Unverified
        }
    }

    pub(super) fn draft_model(&self) -> Option<DraftModel> {
        let visit = self.sync_first_visit();
        (visit.hermes && visit.chat && visit.selected.is_none()).then(|| DraftModel {
            serial: self.inner.first_submit.serial.get(),
            choice: self.first_model_choice(&visit.draft),
            mode: self.first_model_mode(&visit),
        })
    }

    fn first_model_offered(&self, choice: &Choice) -> bool {
        selectable_initial(choice)
            && matches!(
                &self.state().borrow().model_catalogue,
                crate::state::ModelCatalogue::Ready(cat) if cat.offers(choice)
            )
    }

    pub(super) fn set_draft_model(&self, serial: u64, choice: Option<Choice>) {
        let visit = self.sync_first_visit();
        let first = &self.inner.first_submit;
        if !visit.hermes
            || !visit.chat
            || visit.selected.is_some()
            || first.serial.get() != serial
            || self.first_submit_pending()
            || choice.as_ref().is_some_and(|c| {
                self.first_model_mode(&visit) != DraftModelMode::Choose
                    || !self.first_model_offered(c)
            })
        {
            return;
        }
        let mut memos = first.memos.borrow_mut();
        let memo = memos.entry(visit.draft).or_default();
        if memo.model == choice {
            return;
        }
        memo.model = choice;
        if matches!(
            memo.notice,
            Some(Notice::ModelUnconfirmed | Notice::PresetUnconfirmed)
        ) {
            memo.notice = None;
        }
        drop(memos);
        self.refresh_first_submit();
        self.refresh_model_selector();
        self.update_send_button(false);
    }

    pub(in crate::ui) fn refresh_first_submit(&self) {
        let visit = self.sync_first_visit();
        let first = &self.inner.first_submit;
        let active = first.active.borrow();
        let l = self.lang();
        let notice = if !visit.chat || visit.selected.is_some() {
            None
        } else if active.is_some() {
            Some(first.phase.get())
        } else {
            first
                .memos
                .borrow()
                .get(&visit.draft)
                .and_then(|m| m.notice)
        };
        first.banner.set_button_label(
            active
                .as_ref()
                .is_some_and(|p| {
                    visit.chat
                        && !p.permit.may_have_sent()
                        && first.phase.get() != Notice::Confirming
                })
                .then_some(l.t("Отмена", "Cancel", "Abbrechen")),
        );
        first
            .banner
            .set_title(notice.map(|n| n.text(l)).unwrap_or_default());
        first.banner.set_revealed(notice.is_some());
    }

    pub(super) fn first_submit_block(&self, text: &str) -> Option<&'static str> {
        let visit = self.first_visit();
        if visit.selected.is_some() {
            return None;
        }
        let first = &self.inner.first_submit;
        let l = self.lang();
        if first.active.borrow().is_some() {
            return Some(first.phase.get().text(l));
        }
        let files = self.inner.pending_attachments.borrow();
        if first
            .memos
            .borrow()
            .get(&visit.draft)
            .is_some_and(|m| m.uncertain.iter().any(|s| s.same(text, &files)))
        {
            return Some(Notice::Unknown.text(l));
        }
        if let Some(choice) = self.first_model_choice(&visit.draft) {
            if text.trim_start().starts_with('/') {
                return Some(model_command(l));
            }
            if !visit.api.as_ref().is_some_and(Api::can_request_first_model) {
                return Some(model_unverified(l));
            }
            if !self.first_model_offered(&choice) {
                return Some(model_not_offered(l));
            }
        }
        if visit.api.is_none() {
            return Some(l.t(
                "Переподключитесь к Hermes, чтобы отправить первый текст",
                "Reconnect to Hermes before sending a first message",
                "Vor der ersten Nachricht erneut mit Hermes verbinden",
            ));
        }
        None
    }

    pub(super) fn start_local_new_chat(&self) {
        self.cancel_opening();
        self.return_to_chat();
        {
            let mut s = self.state().borrow_mut();
            s.main_session_id = None;
            s.auto_resume_attempted = true;
            s.startup_session = None;
        }
        self.refresh_chat();
        self.refresh_sessions();
        if self.inner.shell.is_collapsed() {
            self.inner.shell.set_show_sidebar(false);
        }
        self.inner.input_view.grab_focus();
    }

    pub(super) fn submit_first(&self, raw: String, text: String, open_for_command: bool) {
        let visit = self.sync_first_visit();
        if !visit.chat || visit.selected.is_some() || self.first_submit_block(&raw).is_some() {
            return;
        }
        let Some(api) = visit.api else { return };
        let first = &self.inner.first_submit;
        let files = if open_for_command {
            Vec::new()
        } else {
            self.inner.pending_attachments.borrow().clone()
        };
        let model = self.first_model_choice(&visit.draft);
        // Caller and send guard agree: command bootstrap never uses a
        // locally planned model, and a manual plan is never dropped.
        if open_for_command && model.is_some() {
            return;
        }
        let preset = model.as_ref().and_then(|choice| self.model_preset(choice));
        let packet = Rc::new(Packet {
            raw,
            text,
            files,
            open_for_command,
            model,
        });
        let attempt = Attempt {
            serial: first.next_serial(),
            draft: visit.draft,
            api,
            id: uuid::Uuid::new_v4().to_string(),
            permit: Permit::default(),
            staged: Default::default(),
            packet,
        };
        let previous_ids = {
            let mut st = self.state().borrow_mut();
            st.auto_resume_attempted = true;
            st.startup_session = None;
            let mut ids = st
                .sessions
                .iter()
                .map(|s| s.stored_id.clone())
                .collect::<HashSet<_>>();
            for s in st.live_sessions.values() {
                ids.insert(s.live_id.clone());
                ids.insert(s.stored_id.clone());
            }
            ids
        };
        first.active.replace(Some(attempt.clone()));
        first.phase.set(Notice::Creating);
        self.hide_slash_popover();
        self.refresh_first_submit();
        self.refresh_model_selector();
        self.update_send_button(false);

        let inner = Rc::downgrade(&self.inner);
        let win = self.window.downgrade();
        glib::spawn_future_local(async move {
            let current = || {
                let mw = MainWindow {
                    inner: inner.upgrade()?,
                    window: win.upgrade()?,
                };
                let first = &mw.inner.first_submit;
                let visit = mw.sync_first_visit();
                (visit.chat
                    && visit.selected.is_none()
                    && first.serial.get() == attempt.serial
                    && first
                        .active
                        .borrow()
                        .as_ref()
                        .is_some_and(|a| a.id == attempt.id))
                .then_some(mw)
            };
            if current().is_none() {
                return;
            }
            let created = attempt
                .api
                .first_create(&attempt.id, attempt.packet.model.as_ref(), &attempt.permit)
                .await;
            let Some(mw) = current() else { return };
            let created = match created {
                Ok(created) if mw.stage_created(&attempt, &created, &previous_ids) => created,
                Err(CreateFailure::ModelUnconfirmed) => {
                    mw.finish_first_failure(&attempt, Notice::ModelUnconfirmed);
                    return;
                }
                Ok(_) | Err(CreateFailure::Unconfirmed) => {
                    mw.finish_first_failure(&attempt, Notice::CreateUnconfirmed);
                    return;
                }
                Err(CreateFailure::Refused) => {
                    mw.finish_first_failure(&attempt, Notice::Rejected);
                    return;
                }
            };
            if attempt.packet.open_for_command {
                // A slash command in a local draft is not model input.
                // Keep it in the verified empty chat for an explicit next
                // Send, which uses the existing live slash.exec path.
                mw.adopt_first(&attempt, &created, None);
                return;
            }
            if let Some(preset) = preset {
                let applied = attempt
                    .api
                    .apply_model_preset(&created.live, &preset, Some(&attempt.permit), || {
                        current().is_some()
                    })
                    .await;
                let Some(mw) = current() else { return };
                if applied.is_err() {
                    mw.finish_first_failure(&attempt, Notice::PresetUnconfirmed);
                    return;
                }
            }
            mw.first_phase(Notice::Attaching);
            drop(mw);
            let mut text = attempt.packet.text.clone();
            let mut images = Vec::new();
            for file in &attempt.packet.files {
                let Some(mw) = current() else { return };
                if !mw.staged_first_is_current(&attempt, &created) {
                    mw.finish_first_failure(&attempt, Notice::NotSent);
                    return;
                }
                drop(mw);
                let staged = attempt
                    .api
                    .first_attach(&created, file, &attempt.permit)
                    .await;
                let Some(mw) = current() else { return };
                match staged {
                    Some(Attached::Image { path, mime }) => images.push((path, mime)),
                    Some(Attached::File(reference)) => {
                        if !text.is_empty() {
                            text.push(' ');
                        }
                        text.push_str(&reference);
                    }
                    None => {
                        mw.finish_first_failure(&attempt, Notice::FileRefused);
                        return;
                    }
                }
            }
            let Some(mw) = current() else { return };
            if !mw.staged_first_is_current(&attempt, &created) {
                mw.finish_first_failure(&attempt, Notice::NotSent);
                return;
            }
            if text.trim().is_empty() && !images.is_empty() {
                text.push(' ');
            }
            let insert_at = {
                let mut st = mw.state().borrow_mut();
                let session = st
                    .live_sessions
                    .get_mut(&created.live)
                    .expect("guarded candidate");
                session.await_local_turn();
                session.messages.len()
            };
            mw.first_phase(Notice::Confirming);
            drop(mw);
            let reply = attempt
                .api
                .first_admit(&created, &attempt.id, &text, &images, &attempt.permit)
                .await;
            let Some(mw) = current() else { return };
            match reply {
                Admission::Accepted { terminal } if attempt.permit.may_have_sent() => {
                    mw.adopt_first(&attempt, &created, Some((insert_at, terminal)))
                }
                Admission::Refused => mw.finish_first_failure(&attempt, Notice::Rejected),
                _ if attempt.permit.may_have_sent() => {
                    mw.finish_first_failure(&attempt, Notice::Unknown)
                }
                _ => mw.finish_first_failure(&attempt, Notice::NotSent),
            }
        });
    }

    fn first_phase(&self, phase: Notice) {
        self.inner.first_submit.phase.set(phase);
        self.refresh_first_submit();
        self.update_send_button(false);
    }

    fn stage_created(
        &self,
        attempt: &Attempt,
        c: &Created,
        previous_ids: &HashSet<String>,
    ) -> bool {
        let mut st = self.state().borrow_mut();
        if previous_ids.contains(&c.live)
            || previous_ids.contains(&c.stored)
            || st
                .live_sessions
                .values()
                .any(|s| s.live_id == c.live || s.stored_id == c.stored)
        {
            return false;
        }
        // Subscribe the local event model before sending. A real gateway can
        // publish message.start, a delta or even completion before the RPC ack.
        if !attempt.permit.confirm_created() {
            return false;
        }
        st.live_sessions.insert(
            c.live.clone(),
            crate::state::SessionState {
                live_id: c.live.clone(),
                stored_id: c.stored.clone(),
                title: c.title.clone(),
                model_connection: Some(attempt.api.model_connection_proof()),
                execution_generation: c.generation,
                info: c.info.clone(),
                ..Default::default()
            },
        );
        attempt
            .staged
            .replace(Some((c.live.clone(), c.stored.clone())));
        true
    }

    fn staged_first_is_current(&self, attempt: &Attempt, c: &Created) -> bool {
        self.state()
            .borrow()
            .live_sessions
            .get(&c.live)
            .is_some_and(|s| {
                s.stored_id == c.stored
                    && s.execution_generation == c.generation
                    && s.stream_loss.is_none()
                    && !s.is_generating
                    && s.model_connection
                        .as_ref()
                        .is_some_and(|proof| proof.matches(&attempt.api))
            })
    }

    fn clear_staged_wait(&self, attempt: &Attempt) {
        let ids = attempt.staged.borrow();
        if let (Some((live, stored)), Ok(mut st)) = (ids.as_ref(), self.state().try_borrow_mut()) {
            if let Some(session) = st.live_sessions.get_mut(live).filter(|s| {
                s.stored_id == *stored
                    && s.model_connection
                        .as_ref()
                        .is_some_and(|p| p.matches(&attempt.api))
            }) {
                // Don't retain a phantom waiting bubble in a known unsent
                // chat, or overwrite any execution confirmed by real events.
                session.reject_optimistic_turn();
            }
        }
    }

    fn finish_first_failure(&self, attempt: &Attempt, notice: Notice) {
        let first = &self.inner.first_submit;
        first.active.take();
        attempt.permit.retire();
        self.clear_staged_wait(attempt);
        first.notice(attempt, notice);
        self.refresh_first_submit();
        self.refresh_model_selector();
        self.update_send_button(false);
    }

    fn adopt_first(&self, attempt: &Attempt, created: &Created, admitted: Option<(usize, bool)>) {
        let first = &self.inner.first_submit;
        let packet = &attempt.packet;
        {
            let mut st = self.state().borrow_mut();
            let Some(s) = st.live_sessions.get_mut(&created.live).filter(|s| {
                s.stored_id == created.stored
                    && s.model_connection
                        .as_ref()
                        .is_some_and(|p| p.matches(&attempt.api))
            }) else {
                drop(st);
                self.finish_first_failure(attempt, Notice::Unknown);
                return;
            };
            if let Some((index, terminal)) = admitted {
                s.messages.insert(
                    index.min(s.messages.len()),
                    ChatMessage {
                        id: attempt.id.clone(),
                        role: MessageRole::User,
                        text: packet.text.clone(),
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: Vec::new(),
                        attachments: packet.files.iter().cloned().map(Into::into).collect(),
                        is_streaming: false,
                        timestamp: Some(chrono::Utc::now().timestamp() as f64),
                    },
                );
                if terminal && s.is_generating {
                    // Receipt means admitted, not that any specific answer
                    // arrived. Don't reopen a turn which already settled.
                    s.lose_turn();
                }
            }
            st.main_session_id = Some(created.live.clone());
        }
        first.active.take();
        attempt.permit.retire();
        if let Some(memo) = first.memos.borrow_mut().get_mut(&attempt.draft) {
            memo.notice = None;
            memo.model = None; // A confirmed chat is not the next provisional draft.
        }
        // Keep typing, cursor and files that changed during delivery right
        // here in the newly opened chat. Only untouched sent content leaves.
        self.inner
            .draft_key
            .replace(Some((attempt.draft.clone(), Some(created.stored.clone()))));
        if admitted.is_some() {
            let buffer = self.inner.input_view.buffer();
            if buffer.text(&buffer.start_iter(), &buffer.end_iter(), false) == packet.raw {
                buffer.set_text("");
            }
            self.inner.pending_attachments.borrow_mut().retain(|file| {
                !packet.files.iter().any(|sent| {
                    sent.id == file.id
                        && sent.name == file.name
                        && sent.mime == file.mime
                        && sent.base64_data == file.base64_data
                })
            });
        }
        self.refresh_attachments_strip();
        self.refresh_chat();
        self.refresh_sessions();
        let _ = self.inner.ui_tx.try_send(UiCommand::FetchSessions);
        if admitted.is_none() {
            self.show_backend_notice(self.lang().t(
                "Чат открыт. Отправьте команду ещё раз, чтобы выполнить её.",
                "Chat opened. Send the command again to run it.",
                "Chat geöffnet. Sende den Befehl erneut, um ihn auszuführen.",
            ));
        }
    }
}

#[cfg(test)]
mod tests;
