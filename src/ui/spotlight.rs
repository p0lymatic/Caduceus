mod capture;
mod motion;
use crate::i18n::{resolve_lang, tr};
use crate::state::{
    AgentStatus, AppState, Attachment, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    UiCommand,
};
use crate::ui::main_window::MainWindow;
use crate::ui::markdown::render_markdown_into;
use crate::ui::widgets::{
    attachment_thumbnail, build_thinking_card_with_label, build_tool_card, new_expanded_cards,
    ExpandedCards,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub struct SpotlightWindow {
    window: gtk4::Window,
    inner: Rc<SpotlightInner>,
}

struct StreamView {
    key: String,
    body: gtk4::Box,
    reasoning: Option<gtk4::Label>,
}

struct SpotlightInner {
    stream: RefCell<Option<StreamView>>,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    card: gtk4::Box,
    motion: motion::Motion,
    reset: gtk4::Button,
    screen_label: gtk4::Label,
    screen_reveal: gtk4::Revealer,
    opening: Cell<u64>,
    closing: Cell<bool>,
    elapsed: gtk4::Label,
    started: Cell<Option<std::time::Instant>>,
    stream_scheduled: Cell<bool>,
    follow: Cell<bool>,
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
    capture: RefCell<Option<capture::Capture>>,
    capture_sequence: Cell<u64>,
    notice: RefCell<Option<String>>,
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
            .hide_on_close(true)
            .css_classes(["transparent-window", "caduceus-spotlight"])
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
            .overflow(gtk4::Overflow::Hidden)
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
            .width_request(36)
            .height_request(36)
            .css_classes(["spotlight-orb"])
            .build();

        let entry = gtk4::Entry::builder()
            .placeholder_text(lang.t("Спросить Caduceus…", "Ask Caduceus…", "Caduceus fragen…"))
            .hexpand(true)
            .has_frame(false)
            .css_classes(["spotlight-entry"])
            .build();

        let send_btn = gtk4::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(tr(lang, "send_enter"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "circular", "spotlight-send-btn"])
            .sensitive(false)
            .build();

        let screen_label = gtk4::Label::new(Some(lang.t("Экран", "Screen", "Bildschirm")));
        let screen_reveal = gtk4::Revealer::builder()
            .child(&screen_label)
            .transition_type(gtk4::RevealerTransitionType::SlideRight)
            .transition_duration(190)
            .build();
        let screen_content = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        screen_content.append(&gtk4::Image::from_icon_name("video-display-symbolic"));
        screen_content.append(&screen_reveal);
        let screenshot_toggle = gtk4::ToggleButton::builder()
            .child(&screen_content)
            .tooltip_text(format!("{}  Ctrl+S", tr(lang, "screenshot")))
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "spotlight-screen"])
            .build();
        let reset = gtk4::Button::builder()
            .icon_name("document-new-symbolic")
            .tooltip_text(format!("{}  Ctrl+L", tr(lang, "new_chat")))
            .visible(false)
            .css_classes(["flat", "circular"])
            .build();

        let copy_btn = gtk4::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(tr(lang, "copy_answer"))
            .css_classes(["flat", "circular"])
            .visible(false)
            .build();

        let open_main_btn = gtk4::Button::builder()
            .icon_name("view-fullscreen-symbolic")
            .tooltip_text(tr(lang, "open_in_window"))
            .css_classes(["flat", "circular"])
            .visible(false)
            .build();

        input_row.append(&status_dot);
        input_row.append(&entry);
        input_row.append(&screenshot_toggle);
        input_row.append(&send_btn);
        let motion = motion::Motion::new(&input_row);
        card.append(&motion.root);

        // Status row (animated revealer)
        let status_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["spotlight-status-row"])
            .build();
        let spinner = gtk4::Spinner::new();
        let status_lbl = gtk4::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let elapsed = gtk4::Label::builder()
            .css_classes(["caption", "dim-label", "spotlight-elapsed"])
            .visible(false)
            .build();
        status_row.append(&spinner);
        status_row.append(&status_lbl);
        status_row.append(&elapsed);
        status_row.append(&reset);
        status_row.append(&copy_btn);
        status_row.append(&open_main_btn);
        let status_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(200)
            .reveal_child(false)
            .child(&status_row)
            .build();

        // Response area (animated revealer)
        let response_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .build();
        let response_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height((max_height - 170).max(120))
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
        card.append(&status_revealer);

        outer.append(&card);
        window.set_child(Some(&outer));

        let inner = Rc::new(SpotlightInner {
            stream: Default::default(),
            state,
            ui_tx,
            card: card.clone(),
            reset,
            motion,
            screen_label,
            screen_reveal,
            elapsed,
            started: Cell::new(None),
            opening: Cell::new(0),
            closing: Cell::new(false),
            stream_scheduled: Cell::new(false),
            follow: Cell::new(true),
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
            capture: Default::default(),
            capture_sequence: Default::default(),
            notice: Default::default(),
            expanded_cards: new_expanded_cards(),
            last_answer: RefCell::new(None),
            on_open_in_main: RefCell::new(None),
        });

        let sp = Self {
            window,
            inner: inner.clone(),
        };
        sp.connect_signals();
        sp.sync_preferences();
        sp.refresh_connection();
        let weak = sp.window.downgrade();
        let theme = adw::StyleManager::default();
        let apply_theme = move |theme: &adw::StyleManager| {
            if let Some(window) = weak.upgrade() {
                if theme.is_dark() {
                    window.add_css_class("dark-spotlight")
                } else {
                    window.remove_css_class("dark-spotlight")
                }
            }
        };
        apply_theme(&theme);
        theme.connect_dark_notify(apply_theme);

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
        self.sync_preferences();
        self.inner.entry.set_placeholder_text(Some(lang.t(
            "Спросить Caduceus…",
            "Ask Caduceus…",
            "Caduceus fragen…",
        )));
        self.inner
            .screen_label
            .set_label(lang.t("Экран", "Screen", "Bildschirm"));
        self.inner
            .reset
            .set_tooltip_text(Some(&format!("{}  Ctrl+L", tr(lang, "new_chat"))));
        self.inner
            .screenshot_toggle
            .set_tooltip_text(Some(&format!("{}  Ctrl+S", tr(lang, "screenshot"))));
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
        if self.capturing() {
            self.cancel_capture();
            return;
        }
        if self.window.is_visible() && !self.inner.closing.get() {
            self.dismiss();
        } else {
            self.present();
        }
    }

    fn sync_preferences(&self) {
        let enabled = self.motion();
        let st = self.inner.state.borrow();
        self.window
            .set_default_size(st.config.spotlight.width.clamp(480, 1600), -1);
        self.inner
            .response_scroll
            .set_max_content_height((st.config.spotlight.max_height - 170).max(120));
        if enabled {
            self.inner.card.remove_css_class("no-motion")
        } else {
            self.inner.card.add_css_class("no-motion")
        }
        self.inner
            .status_revealer
            .set_transition_duration(if enabled { 190 } else { 0 });
        self.inner
            .response_revealer
            .set_transition_duration(if enabled { 270 } else { 0 });
        self.inner
            .screen_reveal
            .set_transition_duration(if enabled { 175 } else { 0 });
    }

    fn dismiss(&self) {
        if self.inner.closing.replace(true) {
            return;
        }
        self.inner.card.remove_css_class("spotlight-open");
        let sp = self.clone();
        let token = self.inner.opening.get();
        let close = move || {
            if sp.inner.opening.get() == token && sp.inner.closing.get() {
                sp.window.set_visible(false);
                sp.inner.card.remove_css_class("spotlight-closing");
                sp.inner.closing.set(false)
            }
        };
        if self.motion() {
            self.inner.card.add_css_class("spotlight-closing");
            glib::timeout_add_local_once(std::time::Duration::from_millis(145), close);
        } else {
            close()
        }
    }

    pub fn present(&self) {
        self.inner
            .opening
            .set(self.inner.opening.get().wrapping_add(1));
        self.inner.closing.set(false);
        self.inner.card.remove_css_class("spotlight-closing");
        self.sync_preferences();
        self.refresh_connection();
        self.refresh_response();
        self.window.present();
        self.inner.entry.grab_focus_without_selecting();
        if self.motion() {
            self.inner.card.add_css_class("spotlight-open")
        }
        self.inner.motion.pulse();
    }

    fn connect_signals(&self) {
        let sp = self.clone();
        self.inner.reset.connect_clicked(move |_| {
            sp.reset_session();
            sp.inner.entry.grab_focus_without_selecting();
        });
        let weak = Rc::downgrade(&self.inner);
        self.inner
            .response_scroll
            .vadjustment()
            .connect_value_changed(move |a| {
                if let Some(inner) = weak.upgrade() {
                    inner
                        .follow
                        .set(a.value() + a.page_size() >= a.upper() - 20.);
                }
            });
        let weak = Rc::downgrade(&self.inner);
        self.inner
            .response_scroll
            .vadjustment()
            .connect_changed(move |a| {
                if let Some(inner) = weak.upgrade() {
                    if inner.follow.get() {
                        a.set_value((a.upper() - a.page_size()).max(0.))
                    }
                }
            });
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
            sp_toggle
                .inner
                .screen_reveal
                .set_reveal_child(btn.is_active());
            sp_toggle.inner.notice.take();
            sp_toggle.refresh_status_only();
            sp_toggle.inner.entry.grab_focus_without_selecting();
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
                    sp_key.dismiss();
                }
                return glib::Propagation::Stop;
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                if key == gdk::Key::s || key == gdk::Key::S {
                    if !sp_key.inner.screenshot_toggle.is_sensitive() {
                        return glib::Propagation::Stop;
                    }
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
                let capturing = sp_focus.capturing();
                if hide && !capturing && !sp_focus.is_generating() {
                    sp_focus.dismiss();
                }
            }
        });
    }

    fn is_generating(&self) -> bool {
        if self.capturing() {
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
        if self.capturing() {
            self.cancel_capture();
            return;
        }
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
        if self.is_generating() {
            return;
        }
        self.inner.notice.take();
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
        self.dismiss();
        main_win.refresh_sessions();
        main_win.refresh_chat();
        main_win.present();
    }

    fn update_send_button(&self) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        let generating = self.is_generating();
        let has_text = !self.inner.entry.text().trim().is_empty() && !self.capturing();
        let st = self.inner.state.borrow();
        self.inner.screenshot_toggle.set_sensitive(!generating);
        if st.connection != ConnectionStatus::Connected || st.pending_spotlight_user_msg.is_some() {
            self.inner.send_btn.set_sensitive(false);
            return;
        }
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
        if self.capturing() {
            self.cancel_capture();
            return;
        }
        let st = self.inner.state.borrow();
        if st.connection != ConnectionStatus::Connected || st.pending_spotlight_user_msg.is_some() {
            return;
        }
        drop(st);
        self.inner.notice.take();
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

        if self.inner.screenshot_toggle.is_active() {
            self.begin_capture(text);
        } else {
            self.dispatch_prompt(text, Vec::new());
        }
    }

    fn motion(&self) -> bool {
        self.inner
            .state
            .borrow()
            .config
            .appearance
            .animations_enabled
            && self.window.settings().is_gtk_enable_animations()
    }

    fn dispatch_prompt(&self, text: String, atts: Vec<Attachment>) {
        self.inner.follow.set(true);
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
        if self.inner.state.borrow().connection != ConnectionStatus::Connected {
            if self.capturing() {
                self.cancel_capture()
            }
            if self
                .inner
                .state
                .borrow()
                .pending_spotlight_user_msg
                .is_some()
            {
                let lang = resolve_lang(&self.inner.state.borrow().config.language);
                self.failed_to_start(tr(lang, "no_connection"));
            }
        }
        let st = self.inner.state.borrow();
        let lang = resolve_lang(&st.config.language);
        let dot = &self.inner.status_dot;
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
        drop(st);
        self.refresh_status_only();
    }

    pub fn refresh_status_only(&self) {
        let st = self.inner.state.borrow();
        let l = resolve_lang(&st.config.language);
        let sess = st
            .spotlight_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id));
        let busy = self.is_generating() && st.connection == ConnectionStatus::Connected;
        let text = if self.capturing() {
            l.t("Снимаю экран…", "Capturing screen…", "Bildschirmaufnahme…")
                .to_string()
        } else if st.connection != ConnectionStatus::Connected {
            tr(
                l,
                if st.connection == ConnectionStatus::Connecting {
                    "connecting"
                } else {
                    "no_connection"
                },
            )
            .to_string()
        } else if let Some(note) = self.inner.notice.borrow().as_ref() {
            note.clone()
        } else if let Some(AgentStatus::Tool(name)) = sess.map(|s| &s.agent_status) {
            format!("{} · {name}", tr(l, "using_tool"))
        } else if busy {
            tr(l, "thinking_status").into()
        } else {
            String::new()
        };
        let has_content = sess.is_some_and(|s| !s.messages.is_empty());
        let text = if text.is_empty() && has_content {
            if st.current_model.is_empty() {
                "Caduceus".into()
            } else {
                st.current_model.clone()
            }
        } else {
            text
        };
        self.inner.status_lbl.set_label(&text);
        self.inner.status_lbl.set_tooltip_text(Some(&text));
        self.inner
            .status_revealer
            .set_reveal_child(!text.is_empty());
        self.inner.reset.set_visible(has_content && !busy);
        self.inner.motion.update(
            &st.connection,
            busy,
            self.inner.screenshot_toggle.is_active(),
            self.motion(),
        );
        self.update_elapsed(busy);
        self.inner.spinner.set_spinning(busy);
        self.inner.spinner.set_visible(busy);
        if busy {
            self.inner.card.add_css_class("spotlight-generating")
        } else {
            self.inner.card.remove_css_class("spotlight-generating")
        }
        drop(st);
        self.update_send_button();
    }

    fn update_elapsed(&self, busy: bool) {
        if !busy {
            self.inner.started.set(None);
            self.inner.elapsed.set_visible(false);
            return;
        }
        if self.inner.started.get().is_some() {
            return;
        }
        let began = std::time::Instant::now();
        self.inner.started.set(Some(began));
        self.inner.elapsed.set_visible(false);
        let weak = Rc::downgrade(&self.inner);
        glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            let Some(inner) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if inner.started.get() != Some(began) {
                return glib::ControlFlow::Break;
            }
            let secs = began.elapsed().as_secs();
            inner
                .elapsed
                .set_label(&format!("{}:{:02}", secs / 60, secs % 60));
            inner.elapsed.set_visible(true);
            glib::ControlFlow::Continue
        });
    }

    pub fn queue_stream_update(&self) {
        if !self.window.is_visible() || self.inner.stream_scheduled.replace(true) {
            return;
        }
        let sp = self.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(48), move || {
            sp.inner.stream_scheduled.set(false);
            if sp.window.is_visible() && sp.is_generating() {
                if !sp.update_stream() {
                    sp.refresh_response()
                }
            }
        });
    }

    // Only the two streaming labels change between structural gateway events.
    // Preserve the question, thumbnail, expanded tools and the user's scroll.
    fn update_stream(&self) -> bool {
        let st = self.inner.state.borrow();
        let Some(id) = st.spotlight_session_id.as_ref() else {
            return false;
        };
        let Some(msg) = st
            .live_sessions
            .get(id)
            .and_then(|s| s.messages.last())
            .filter(|m| m.role == MessageRole::Assistant)
        else {
            return false;
        };
        let view = self.inner.stream.borrow();
        let Some(view) = view
            .as_ref()
            .filter(|v| v.key == format!("{id}:{}", msg.id))
        else {
            return false;
        };
        if let Some(reasoning) = view.reasoning.as_ref() {
            if reasoning.text() != msg.thinking {
                reasoning.set_label(&msg.thinking)
            }
        } else if !msg.thinking.trim().is_empty() {
            return false;
        }
        let mut last = self.inner.last_answer.borrow_mut();
        let text = msg.text.trim();
        if last.as_deref().unwrap_or_default() != text {
            let lang = resolve_lang(&st.config.language);
            render_markdown_into(&view.body, &msg.text, lang);
            view.body.set_visible(!text.is_empty());
            self.inner.copy_btn.set_visible(!text.is_empty());
            *last = (!text.is_empty()).then(|| text.to_owned());
        }
        true
    }

    fn append_user_bubble(&self, user_msg: &ChatMessage) {
        let bubble = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .halign(gtk4::Align::Fill)
            .css_classes(["spotlight-user-bubble"])
            .build();
        if !user_msg.attachments.is_empty() {
            let att_row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(6)
                .build();
            for att in &user_msg.attachments {
                if att.is_image {
                    if let Some(thumb) = attachment_thumbnail(&att.id, &att.raw_bytes, 52, 36) {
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
                    .hexpand(true)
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

        self.inner.stream.take();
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
            let mut reasoning = None;
            if !last_assistant.thinking.trim().is_empty() {
                let think_key = format!("{msg_key}:thinking");
                let (card, label) = build_thinking_card_with_label(
                    &last_assistant.thinking,
                    lang,
                    last_assistant.thinking_duration_s,
                    &think_key,
                    &self.inner.expanded_cards,
                );
                box_ref.append(&card);
                reasoning = Some(label);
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

            if sess.is_generating || !last_assistant.text.trim().is_empty() {
                let md_box = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .spacing(6)
                    .css_classes(["assistant-text-body", "spotlight-assistant"])
                    .build();
                render_markdown_into(&md_box, &last_assistant.text, lang);
                md_box.set_visible(!last_assistant.text.trim().is_empty());
                box_ref.append(&md_box);
                if sess.is_generating {
                    self.inner.stream.replace(Some(StreamView {
                        key: msg_key,
                        body: md_box,
                        reasoning,
                    }));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
