use crate::i18n::{resolve_lang, tr};
use crate::state::{
    AgentStatus, AppState, Attachment, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    UiCommand,
};
use crate::ui::main_window::MainWindow;
use crate::ui::markdown::render_markdown_into;
use crate::ui::widgets::{
    attachment_thumbnail, build_thinking_card, build_tool_card, new_expanded_cards,
    ExpandedCards,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct SpotlightWindow {
    window: gtk4::Window,
    inner: Rc<SpotlightInner>,
}

struct SpotlightInner {
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    card: gtk4::Box,
    status_dot: gtk4::Box,
    entry: gtk4::Entry,
    send_btn: gtk4::Button,
    screenshot_toggle: gtk4::ToggleButton,
    copy_btn: gtk4::Button,
    open_main_btn: gtk4::Button,
    status_revealer: gtk4::Revealer,
    spinner: gtk4::Spinner,
    status_lbl: gtk4::Label,
    response_revealer: gtk4::Revealer,
    response_scroll: gtk4::ScrolledWindow,
    response_box: gtk4::Box,
    pending_prompt_on_capture: RefCell<Option<String>>,
    capturing_screenshot: RefCell<bool>,
    expanded_cards: ExpandedCards,
    last_answer: RefCell<Option<String>>,
    on_open_in_main: RefCell<Option<Rc<dyn Fn()>>>,
}

impl SpotlightWindow {
    pub fn new(
        app: &adw::Application,
        state: Rc<RefCell<AppState>>,
        ui_tx: async_channel::Sender<UiCommand>,
    ) -> Self {
        let lang = resolve_lang(&state.borrow().config.language);
        let (width, max_height) = {
            let st = state.borrow();
            (st.config.spotlight.width, st.config.spotlight.max_height)
        };

        let window = gtk4::Window::builder()
            .application(app)
            .title("Caduceus Spotlight")
            .decorated(false)
            .resizable(false)
            .default_width(width)
            .css_classes(["transparent-window"])
            .build();

        let outer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Start)
            .halign(gtk4::Align::Fill)
            .build();

        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Start)
            .halign(gtk4::Align::Fill)
            .css_classes(["spotlight-card"])
            .build();

        // Top input row
        let input_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["spotlight-input-row"])
            .build();

        let status_dot = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["status-dot", "status-disconnected"])
            .build();

        let entry = gtk4::Entry::builder()
            .placeholder_text(tr(lang, "message_placeholder"))
            .hexpand(true)
            .has_frame(false)
            .css_classes(["spotlight-entry"])
            .build();

        let send_btn = gtk4::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(tr(lang, "send_enter"))
            .css_classes(["flat", "circular", "spotlight-send-btn"])
            .sensitive(false)
            .build();

        let screenshot_toggle = gtk4::ToggleButton::builder()
            .icon_name("camera-photo-symbolic")
            .tooltip_text(tr(lang, "screenshot"))
            .css_classes(["flat", "circular"])
            .build();

        let copy_btn = gtk4::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(tr(lang, "copy_answer"))
            .css_classes(["flat", "circular"])
            .visible(false)
            .build();

        let open_main_btn = gtk4::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text(tr(lang, "open_in_window"))
            .css_classes(["flat", "circular"])
            .visible(false)
            .build();

        input_row.append(&status_dot);
        input_row.append(&entry);
        input_row.append(&send_btn);
        input_row.append(&screenshot_toggle);
        input_row.append(&copy_btn);
        input_row.append(&open_main_btn);
        card.append(&input_row);

        // Status row (animated revealer)
        let status_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["spotlight-status-row"])
            .build();
        let spinner = gtk4::Spinner::new();
        let status_lbl = gtk4::Label::builder().label("").xalign(0.0).build();
        status_row.append(&spinner);
        status_row.append(&status_lbl);
        let status_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(200)
            .reveal_child(false)
            .child(&status_row)
            .build();
        card.append(&status_revealer);

        // Response area (animated revealer)
        let response_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .build();
        let response_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height((max_height - 110).max(200))
            .css_classes(["spotlight-response-area"])
            .child(&response_box)
            .build();
        let response_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(220)
            .reveal_child(false)
            .child(&response_scroll)
            .build();
        card.append(&response_revealer);

        outer.append(&card);
        window.set_child(Some(&outer));

        let inner = Rc::new(SpotlightInner {
            state,
            ui_tx,
            card: card.clone(),
            status_dot,
            entry,
            send_btn,
            screenshot_toggle,
            copy_btn,
            open_main_btn,
            status_revealer,
            spinner,
            status_lbl,
            response_revealer,
            response_scroll,
            response_box,
            pending_prompt_on_capture: RefCell::new(None),
            capturing_screenshot: RefCell::new(false),
            expanded_cards: new_expanded_cards(),
            last_answer: RefCell::new(None),
            on_open_in_main: RefCell::new(None),
        });

        let sp = Self {
            window,
            inner: inner.clone(),
        };
        sp.connect_signals();
        sp.update_send_button();

        let weak_inner = Rc::downgrade(&inner);
        let weak_window = sp.window.downgrade();
        crate::i18n::register_retranslator(Rc::new(move || {
            if let (Some(inner), Some(window)) = (weak_inner.upgrade(), weak_window.upgrade()) {
                let sp = SpotlightWindow { window, inner };
                sp.retranslate();
            }
        }));

        sp
    }

    pub fn retranslate(&self) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        self.inner
            .entry
            .set_placeholder_text(Some(tr(lang, "message_placeholder")));
        self.inner
            .screenshot_toggle
            .set_tooltip_text(Some(tr(lang, "screenshot")));
        self.inner
            .copy_btn
            .set_tooltip_text(Some(tr(lang, "copy_answer")));
        self.inner
            .open_main_btn
            .set_tooltip_text(Some(tr(lang, "open_in_window")));
        self.refresh_connection();
        self.refresh_response();
    }

    pub fn set_open_in_main_handler(&self, main_win: MainWindow) {
        let sp = self.clone();
        *self.inner.on_open_in_main.borrow_mut() = Some(Rc::new(move || {
            sp.transfer_to_main(&main_win);
        }));
    }

    pub fn toggle(&self) {
        if self.window.is_visible() {
            self.window.set_visible(false);
        } else {
            self.refresh_connection();
            self.refresh_response();
            self.window.present();
            self.inner.entry.grab_focus();
        }
    }

    pub fn present(&self) {
        self.window.present();
        self.inner.entry.grab_focus();
    }

    fn connect_signals(&self) {
        let sp_enter = self.clone();
        self.inner.entry.connect_activate(move |_| {
            sp_enter.submit_prompt();
        });

        let sp_changed = self.clone();
        self.inner.entry.connect_changed(move |_| {
            sp_changed.update_send_button();
        });

        let sp_send = self.clone();
        self.inner.send_btn.connect_clicked(move |_| {
            sp_send.submit_prompt();
        });

        let sp_toggle = self.clone();
        self.inner.screenshot_toggle.connect_toggled(move |btn| {
            if btn.is_active() {
                btn.add_css_class("suggested-action");
            } else {
                btn.remove_css_class("suggested-action");
            }
            sp_toggle.inner.entry.grab_focus();
        });

        let sp_copy = self.clone();
        self.inner.copy_btn.connect_clicked(move |btn| {
            let lang = resolve_lang(&sp_copy.inner.state.borrow().config.language);
            let text = sp_copy.inner.last_answer.borrow().clone();
            if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(&text);
                }
                btn.set_icon_name("emblem-ok-symbolic");
                btn.set_tooltip_text(Some(tr(lang, "copied")));
                let btn_reset = btn.clone();
                glib::timeout_add_seconds_local_once(2, move || {
                    btn_reset.set_icon_name("edit-copy-symbolic");
                    btn_reset.set_tooltip_text(Some(tr(lang, "copy_answer")));
                });
            }
        });

        let sp_open = self.clone();
        self.inner.open_main_btn.connect_clicked(move |_| {
            if let Some(cb) = sp_open.inner.on_open_in_main.borrow().as_ref() {
                cb();
            }
        });

        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let sp_key = self.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if key == gdk::Key::Escape {
                if sp_key.is_generating() {
                    sp_key.interrupt();
                } else {
                    sp_key.window.set_visible(false);
                }
                return glib::Propagation::Stop;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                if key == gdk::Key::s || key == gdk::Key::S {
                    let active = sp_key.inner.screenshot_toggle.is_active();
                    sp_key.inner.screenshot_toggle.set_active(!active);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::l || key == gdk::Key::L {
                    sp_key.reset_session();
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::o || key == gdk::Key::O {
                    if let Some(cb) = sp_key.inner.on_open_in_main.borrow().as_ref() {
                        cb();
                    }
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(key_ctrl);

        let sp_focus = self.clone();
        self.window.connect_is_active_notify(move |win| {
            if !win.is_active() {
                let hide = sp_focus
                    .inner
                    .state
                    .borrow()
                    .config
                    .spotlight
                    .hide_on_focus_lost;
                let capturing = *sp_focus.inner.capturing_screenshot.borrow();
                if hide && !capturing && !sp_focus.is_generating() {
                    win.set_visible(false);
                }
            }
        });
    }

    fn is_generating(&self) -> bool {
        if *self.inner.capturing_screenshot.borrow()
            || self.inner.pending_prompt_on_capture.borrow().is_some()
        {
            return true;
        }
        let st = self.inner.state.borrow();
        if st.pending_spotlight_user_msg.is_some() {
            return true;
        }
        if let Some(sid) = &st.spotlight_session_id {
            if let Some(sess) = st.live_sessions.get(sid) {
                return sess.is_generating;
            }
        }
        false
    }

    fn interrupt(&self) {
        let st = self.inner.state.borrow();
        let sid = st.spotlight_session_id.clone();
        if let Some(live_id) = sid {
            let generation = st
                .live_sessions
                .get(&live_id)
                .map(|s| s.execution_generation)
                .unwrap_or(0);
            drop(st);
            let _ = self.inner.ui_tx.send_blocking(UiCommand::Interrupt {
                live_session_id: live_id,
                execution_generation: generation,
            });
        }
    }

    fn reset_session(&self) {
        self.inner.state.borrow_mut().spotlight_session_id = None;
        self.inner.entry.set_text("");
        self.refresh_response();
    }

    fn transfer_to_main(&self, main_win: &MainWindow) {
        {
            let mut st = self.inner.state.borrow_mut();
            if let Some(sid) = st.spotlight_session_id.clone() {
                st.main_session_id = Some(sid);
            }
        }
        self.window.set_visible(false);
        main_win.refresh_sessions();
        main_win.refresh_chat();
        main_win.present();
    }

    fn update_send_button(&self) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        let generating = self.is_generating();
        let has_text = !self.inner.entry.text().trim().is_empty();
        let btn = &self.inner.send_btn;
        btn.remove_css_class("suggested-action");
        btn.remove_css_class("destructive-action");
        if generating && has_text {
            btn.set_icon_name("go-up-symbolic");
            btn.set_tooltip_text(Some(tr(lang, "steer_send")));
            btn.add_css_class("suggested-action");
            btn.set_sensitive(true);
        } else if generating {
            btn.set_icon_name("media-playback-stop-symbolic");
            btn.set_tooltip_text(Some(tr(lang, "stop")));
            btn.add_css_class("destructive-action");
            btn.set_sensitive(true);
        } else {
            btn.set_icon_name("go-up-symbolic");
            btn.set_tooltip_text(Some(tr(lang, "send_enter")));
            if has_text {
                btn.add_css_class("suggested-action");
            }
            btn.set_sensitive(has_text);
        }
    }

    fn submit_prompt(&self) {
        let text = self.inner.entry.text().to_string();
        if text.trim().is_empty() {
            if self.is_generating() {
                self.interrupt();
            }
            return;
        }
        if self.is_generating() {
            // Mid-turn input steers the running answer, just like the main
            // composer. Only available once the spotlight session exists.
            let sid = self.inner.state.borrow().spotlight_session_id.clone();
            let Some(live_id) = sid else {
                return;
            };
            self.inner.entry.set_text("");
            {
                let mut st = self.inner.state.borrow_mut();
                if let Some(sess) = st.live_sessions.get_mut(&live_id) {
                    sess.messages.push(ChatMessage {
                        id: uuid::Uuid::new_v4().to_string(),
                        role: MessageRole::User,
                        text: text.clone(),
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: Vec::new(),
                        attachments: Vec::new(),
                        approvals: Vec::new(),
                        is_streaming: false,
                    });
                }
            }
            self.refresh_response();
            let generation = self
                .inner
                .state
                .borrow()
                .live_sessions
                .get(&live_id)
                .map(|s| s.execution_generation)
                .unwrap_or(0);
            let _ = self.inner.ui_tx.send_blocking(UiCommand::SteerSession {
                live_session_id: live_id,
                text,
                execution_generation: generation,
            });
            return;
        }

        let with_shot = self.inner.screenshot_toggle.is_active();
        if with_shot {
            *self.inner.pending_prompt_on_capture.borrow_mut() = Some(text);
            *self.inner.capturing_screenshot.borrow_mut() = true;
            self.inner.entry.set_sensitive(false);
            self.inner.send_btn.set_sensitive(false);
            let (max_w, quality, hide) = {
                let st = self.inner.state.borrow();
                (
                    st.config.screenshot.max_width,
                    st.config.screenshot.jpeg_quality,
                    st.config.screenshot.hide_window_during_capture,
                )
            };
            if hide {
                self.window.set_visible(false);
                let tx = self.inner.ui_tx.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
                    let _ = tx.send_blocking(UiCommand::CaptureScreenshot {
                        target: CaptureTarget::Spotlight,
                        max_width: max_w,
                        jpeg_quality: quality,
                    });
                });
            } else {
                let _ = self
                    .inner
                    .ui_tx
                    .send_blocking(UiCommand::CaptureScreenshot {
                        target: CaptureTarget::Spotlight,
                        max_width: max_w,
                        jpeg_quality: quality,
                    });
            }
            return;
        }

        self.dispatch_prompt(text, Vec::new());
    }

    pub fn complete_captured_prompt(&self, att: Option<Attachment>) {
        // Keep the `capturing` guard active until after we present and start
        // the turn, otherwise the focus change can hide the window and the
        // user only sees Spotlight blink away instead of the Thinking state.
        self.window.present();
        self.inner.entry.set_sensitive(true);
        self.inner.entry.grab_focus();
        if let Some(text) = self.inner.pending_prompt_on_capture.borrow_mut().take() {
            let atts = att.into_iter().collect();
            self.dispatch_prompt(text, atts);
        }
        *self.inner.capturing_screenshot.borrow_mut() = false;
        self.update_send_button();
    }

    fn dispatch_prompt(&self, text: String, atts: Vec<Attachment>) {
        self.inner.entry.set_text("");

        let live_id = {
            let mut st = self.inner.state.borrow_mut();
            let lid = st.spotlight_session_id.clone();
            let user_msg = ChatMessage {
                id: uuid::Uuid::new_v4().to_string(),
                role: MessageRole::User,
                text: text.clone(),
                thinking: String::new(),
                thinking_duration_s: None,
                tools: Vec::new(),
                attachments: atts.clone(),
                approvals: Vec::new(),
                is_streaming: false,
            };
            if let Some(ref id) = lid {
                if let Some(sess) = st.live_sessions.get_mut(id) {
                    sess.messages.push(user_msg);
                    sess.is_generating = true;
                    sess.agent_status = AgentStatus::Thinking;
                    sess.turn_started_at = Some(std::time::Instant::now());
                }
            } else {
                // New spotlight session: seed the bubble so SessionCreated
                // can show it immediately while Hermes starts the turn.
                st.pending_spotlight_user_msg = Some(user_msg);
            }
            lid
        };

        self.refresh_response();
        let _ = self.inner.ui_tx.send_blocking(UiCommand::SubmitPrompt {
            live_session_id: live_id,
            for_spotlight: true,
            text,
            attachments: atts,
        });
    }

    pub fn refresh_connection(&self) {
        let st = self.inner.state.borrow();
        let lang = resolve_lang(&st.config.language);
        let dot = &self.inner.status_dot;
        dot.remove_css_class("status-connected");
        dot.remove_css_class("status-connecting");
        dot.remove_css_class("status-disconnected");
        let note = st.connection_note.trim();
        let tip = match &st.connection {
            ConnectionStatus::Connected => {
                if note.is_empty() {
                    tr(lang, "connected").to_string()
                } else {
                    format!("{} · {note}", tr(lang, "connected"))
                }
            }
            ConnectionStatus::Connecting => tr(lang, "connecting").to_string(),
            ConnectionStatus::Disconnected => {
                if note.is_empty() {
                    tr(lang, "no_connection").to_string()
                } else {
                    format!("{} · {note}", tr(lang, "no_link"))
                }
            }
            ConnectionStatus::Error(e) => format!("{}: {e}", tr(lang, "connection_error")),
        };
        dot.set_tooltip_text(Some(&tip));
        match &st.connection {
            ConnectionStatus::Connected => dot.add_css_class("status-connected"),
            ConnectionStatus::Connecting => dot.add_css_class("status-connecting"),
            ConnectionStatus::Disconnected | ConnectionStatus::Error(_) => {
                dot.add_css_class("status-disconnected");
            }
        }
    }

    pub fn refresh_status_only(&self) {
        let st = self.inner.state.borrow();
        let lang = resolve_lang(&st.config.language);
        let Some(sid) = &st.spotlight_session_id else {
            // A new spotlight turn is still waiting for `session.create`;
            // show the Thinking state right away so sending a screenshot
            // transitions into the answer instead of blinking shut.
            if st.pending_spotlight_user_msg.is_some() {
                self.inner.status_lbl.set_label(tr(lang, "thinking_status"));
                self.inner.status_lbl.add_css_class("thinking-pulse");
                self.inner.card.add_css_class("spotlight-generating");
                self.inner.status_revealer.set_reveal_child(true);
                self.inner.spinner.start();
            } else {
                self.inner.status_revealer.set_reveal_child(false);
                self.inner.spinner.stop();
                self.inner.status_lbl.remove_css_class("thinking-pulse");
                self.inner.card.remove_css_class("spotlight-generating");
            }
            drop(st);
            self.update_send_button();
            return;
        };
        let Some(sess) = st.live_sessions.get(sid) else {
            self.inner.status_revealer.set_reveal_child(false);
            self.inner.spinner.stop();
            drop(st);
            self.update_send_button();
            return;
        };

        match &sess.agent_status {
            AgentStatus::Idle => {
                self.inner.status_revealer.set_reveal_child(false);
                self.inner.spinner.stop();
                self.inner.status_lbl.remove_css_class("thinking-pulse");
                self.inner.card.remove_css_class("spotlight-generating");
            }
            AgentStatus::Thinking => {
                self.inner.status_lbl.set_label(tr(lang, "thinking_status"));
                self.inner.status_lbl.add_css_class("thinking-pulse");
                self.inner.card.add_css_class("spotlight-generating");
                self.inner.status_revealer.set_reveal_child(true);
                self.inner.spinner.start();
            }
            AgentStatus::Tool(name) => {
                self.inner
                    .status_lbl
                    .set_label(&format!("{}: {name}", tr(lang, "using_tool")));
                self.inner.status_lbl.add_css_class("thinking-pulse");
                self.inner.card.add_css_class("spotlight-generating");
                self.inner.status_revealer.set_reveal_child(true);
                self.inner.spinner.start();
            }
        }
        drop(st);
        self.update_send_button();
    }

    fn append_user_bubble(&self, user_msg: &ChatMessage) {
        let bubble = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .halign(gtk4::Align::End)
            .css_classes(["user-bubble", "spotlight-user-bubble"])
            .build();
        if !user_msg.attachments.is_empty() {
            let att_row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(6)
                .build();
            for att in &user_msg.attachments {
                if att.is_image {
                    if let Some(thumb) = attachment_thumbnail(&att.id, &att.raw_bytes, 96, 72) {
                        att_row.append(&thumb);
                    }
                } else {
                    att_row.append(&gtk4::Label::new(Some(&att.name)));
                }
            }
            bubble.append(&att_row);
        }
        if !user_msg.text.trim().is_empty() {
            bubble.append(
                &gtk4::Label::builder()
                    .label(&user_msg.text)
                    .wrap(true)
                    .wrap_mode(gtk4::pango::WrapMode::WordChar)
                    .selectable(true)
                    .xalign(0.0)
                    .build(),
            );
        }
        self.inner.response_box.append(&bubble);
    }

    pub fn refresh_response(&self) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        self.refresh_status_only();

        let box_ref = &self.inner.response_box;
        while let Some(c) = box_ref.first_child() {
            box_ref.remove(&c);
        }

        let st = self.inner.state.borrow();
        let Some(sid) = st.spotlight_session_id.clone() else {
            // Optimistically render the pending user bubble while the
            // spotlight session is being created.
            if let Some(pending) = st.pending_spotlight_user_msg.as_ref() {
                self.inner.open_main_btn.set_visible(false);
                self.inner.copy_btn.set_visible(false);
                *self.inner.last_answer.borrow_mut() = None;
                self.inner.response_revealer.set_reveal_child(true);
                self.append_user_bubble(pending);
            } else {
                self.inner.response_revealer.set_reveal_child(false);
                self.inner.open_main_btn.set_visible(false);
                self.inner.copy_btn.set_visible(false);
                *self.inner.last_answer.borrow_mut() = None;
            }
            return;
        };
        let Some(sess) = st.live_sessions.get(&sid) else {
            self.inner.response_revealer.set_reveal_child(false);
            self.inner.open_main_btn.set_visible(false);
            self.inner.copy_btn.set_visible(false);
            *self.inner.last_answer.borrow_mut() = None;
            return;
        };

        let has_content = !sess.messages.is_empty();
        self.inner.open_main_btn.set_visible(has_content);
        self.inner.response_revealer.set_reveal_child(has_content);

        let last_user_idx = sess
            .messages
            .iter()
            .rposition(|m| m.role == MessageRole::User);

        if let Some(ui) = last_user_idx {
            self.append_user_bubble(&sess.messages[ui]);
        }

        let last_assistant = match last_user_idx {
            Some(ui) => sess.messages[ui + 1..]
                .iter()
                .rev()
                .find(|m| m.role == MessageRole::Assistant),
            None => sess
                .messages
                .iter()
                .rev()
                .find(|m| m.role == MessageRole::Assistant),
        };

        let answer_text = last_assistant
            .map(|m| m.text.trim().to_string())
            .filter(|t| !t.is_empty());
        self.inner.copy_btn.set_visible(answer_text.is_some());
        *self.inner.last_answer.borrow_mut() = answer_text;

        if let Some(last_assistant) = last_assistant {
            let msg_key = format!("{sid}:{}", last_assistant.id);
            if !last_assistant.thinking.trim().is_empty() {
                let think_key = format!("{msg_key}:thinking");
                box_ref.append(&build_thinking_card(
                    &last_assistant.thinking,
                    lang,
                    last_assistant.thinking_duration_s,
                    &think_key,
                    &self.inner.expanded_cards,
                ));
            }
            for tool in &last_assistant.tools {
                let tool_key = format!("{msg_key}:tool:{}", tool.tool_id);
                box_ref.append(&build_tool_card(
                    tool,
                    lang,
                    &tool_key,
                    &self.inner.expanded_cards,
                ));
            }

            for appr in &last_assistant.approvals {
                if appr.resolved.is_none() {
                    let card = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .spacing(6)
                        .css_classes(["approval-card"])
                        .build();
                    let cmd = if !appr.command.is_empty() {
                        &appr.command
                    } else {
                        &appr.description
                    };
                    card.append(
                        &gtk4::Label::builder()
                            .label(cmd)
                            .wrap(true)
                            .xalign(0.0)
                            .css_classes(["code-content"])
                            .build(),
                    );
                    let btn_row = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Horizontal)
                        .spacing(8)
                        .halign(gtk4::Align::End)
                        .build();
                    let deny_btn = gtk4::Button::builder()
                        .label(tr(lang, "deny"))
                        .css_classes(["destructive-action"])
                        .build();
                    let allow_btn = gtk4::Button::builder()
                        .label(tr(lang, "allow"))
                        .css_classes(["suggested-action"])
                        .build();

                    let tx_a = self.inner.ui_tx.clone();
                    let lid_a = sid.clone();
                    let srq_a = appr.server_rpc_id.clone();
                    let rid_a = appr.request_id.clone();
                    allow_btn.connect_clicked(move |_| {
                        let _ = tx_a.send_blocking(UiCommand::RespondApproval {
                            live_session_id: lid_a.clone(),
                            server_rpc_id: srq_a.clone(),
                            request_id: rid_a.clone(),
                            allow: true,
                        });
                    });

                    let tx_d = self.inner.ui_tx.clone();
                    let lid_d = sid.clone();
                    let srq_d = appr.server_rpc_id.clone();
                    let rid_d = appr.request_id.clone();
                    deny_btn.connect_clicked(move |_| {
                        let _ = tx_d.send_blocking(UiCommand::RespondApproval {
                            live_session_id: lid_d.clone(),
                            server_rpc_id: srq_d.clone(),
                            request_id: rid_d.clone(),
                            allow: false,
                        });
                    });

                    btn_row.append(&deny_btn);
                    btn_row.append(&allow_btn);
                    card.append(&btn_row);
                    box_ref.append(&card);
                }
            }

            if !last_assistant.text.trim().is_empty() {
                let md_box = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .spacing(6)
                    .css_classes(["assistant-text-body", "spotlight-assistant"])
                    .build();
                render_markdown_into(&md_box, &last_assistant.text, lang);
                box_ref.append(&md_box);
            }
        }

        let scroll = self.inner.response_scroll.clone();
        glib::idle_add_local_once(move || {
            let vadj = scroll.vadjustment();
            vadj.set_value((vadj.upper() - vadj.page_size()).max(0.0));
        });
    }
}
