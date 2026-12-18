use crate::state::{
    AgentStatus, AppState, Attachment, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    UiCommand,
};
use crate::ui::main_window::MainWindow;
use crate::ui::markdown::render_markdown_into;
use crate::ui::widgets::{
    build_thinking_card, build_tool_card, new_expanded_cards, ExpandedCards,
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
    status_dot: gtk4::Box,
    entry: gtk4::Entry,
    screenshot_toggle: gtk4::ToggleButton,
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
    on_open_in_main: RefCell<Option<Rc<dyn Fn()>>>,
}

impl SpotlightWindow {
    pub fn new(
        app: &adw::Application,
        state: Rc<RefCell<AppState>>,
        ui_tx: async_channel::Sender<UiCommand>,
    ) -> Self {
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
            .default_height(max_height)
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
            .placeholder_text("Сообщение...")
            .hexpand(true)
            .has_frame(false)
            .css_classes(["spotlight-entry"])
            .build();

        let screenshot_toggle = gtk4::ToggleButton::builder()
            .icon_name("camera-photo-symbolic")
            .tooltip_text("Скриншот")
            .css_classes(["flat", "circular"])
            .build();

        let open_main_btn = gtk4::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text("Открыть в окне")
            .css_classes(["flat", "circular"])
            .visible(false)
            .build();

        input_row.append(&status_dot);
        input_row.append(&entry);
        input_row.append(&screenshot_toggle);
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
            status_dot,
            entry,
            screenshot_toggle,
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
            on_open_in_main: RefCell::new(None),
        });

        let sp = Self {
            window,
            inner: inner.clone(),
        };
        sp.connect_signals();
        sp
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

        let sp_toggle = self.clone();
        self.inner.screenshot_toggle.connect_toggled(move |btn| {
            if btn.is_active() {
                btn.add_css_class("suggested-action");
            } else {
                btn.remove_css_class("suggested-action");
            }
            sp_toggle.inner.entry.grab_focus();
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
        let st = self.inner.state.borrow();
        if let Some(sid) = &st.spotlight_session_id {
            if let Some(sess) = st.live_sessions.get(sid) {
                return sess.is_generating;
            }
        }
        false
    }

    fn interrupt(&self) {
        let sid = self.inner.state.borrow().spotlight_session_id.clone();
        if let Some(live_id) = sid {
            let _ = self.inner.ui_tx.send_blocking(UiCommand::Interrupt {
                live_session_id: live_id,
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

    fn submit_prompt(&self) {
        let text = self.inner.entry.text().to_string();
        if text.trim().is_empty() {
            return;
        }

        let with_shot = self.inner.screenshot_toggle.is_active();
        if with_shot {
            *self.inner.pending_prompt_on_capture.borrow_mut() = Some(text);
            *self.inner.capturing_screenshot.borrow_mut() = true;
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
        *self.inner.capturing_screenshot.borrow_mut() = false;
        self.window.present();
        self.inner.entry.grab_focus();
        if let Some(text) = self.inner.pending_prompt_on_capture.borrow_mut().take() {
            let atts = att.into_iter().collect();
            self.dispatch_prompt(text, atts);
        }
    }

    fn dispatch_prompt(&self, text: String, atts: Vec<Attachment>) {
        self.inner.entry.set_text("");

        let live_id = {
            let mut st = self.inner.state.borrow_mut();
            let lid = st.spotlight_session_id.clone();
            if let Some(ref id) = lid {
                if let Some(sess) = st.live_sessions.get_mut(id) {
                    sess.messages.push(ChatMessage {
                        id: uuid::Uuid::new_v4().to_string(),
                        role: MessageRole::User,
                        text: text.clone(),
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: Vec::new(),
                        attachments: atts.clone(),
                        approvals: Vec::new(),
                        is_streaming: false,
                    });
                    sess.is_generating = true;
                    sess.agent_status = AgentStatus::Thinking;
                }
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
        let dot = &self.inner.status_dot;
        dot.remove_css_class("status-connected");
        dot.remove_css_class("status-connecting");
        dot.remove_css_class("status-disconnected");
        let note = st.connection_note.trim();
        let tip = match &st.connection {
            ConnectionStatus::Connected => {
                if note.is_empty() {
                    "Подключено".to_string()
                } else {
                    format!("Подключено · {note}")
                }
            }
            ConnectionStatus::Connecting => "Подключение…".to_string(),
            ConnectionStatus::Disconnected => {
                if note.is_empty() {
                    "Нет подключения".to_string()
                } else {
                    format!("Нет связи · {note}")
                }
            }
            ConnectionStatus::Error(e) => format!("Ошибка подключения: {e}"),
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
        let Some(sid) = &st.spotlight_session_id else {
            self.inner.status_revealer.set_reveal_child(false);
            self.inner.spinner.stop();
            return;
        };
        let Some(sess) = st.live_sessions.get(sid) else {
            self.inner.status_revealer.set_reveal_child(false);
            self.inner.spinner.stop();
            return;
        };

        match &sess.agent_status {
            AgentStatus::Idle => {
                self.inner.status_revealer.set_reveal_child(false);
                self.inner.spinner.stop();
            }
            AgentStatus::Thinking => {
                self.inner.status_lbl.set_label("Thinking");
                self.inner.status_revealer.set_reveal_child(true);
                self.inner.spinner.start();
            }
            AgentStatus::Tool(name) => {
                self.inner.status_lbl.set_label(&format!("Using: {name}"));
                self.inner.status_revealer.set_reveal_child(true);
                self.inner.spinner.start();
            }
        }
    }

    pub fn refresh_response(&self) {
        self.refresh_status_only();

        let box_ref = &self.inner.response_box;
        while let Some(c) = box_ref.first_child() {
            box_ref.remove(&c);
        }

        let st = self.inner.state.borrow();
        let Some(sid) = st.spotlight_session_id.clone() else {
            self.inner.response_revealer.set_reveal_child(false);
            self.inner.open_main_btn.set_visible(false);
            return;
        };
        let Some(sess) = st.live_sessions.get(&sid) else {
            self.inner.response_revealer.set_reveal_child(false);
            self.inner.open_main_btn.set_visible(false);
            return;
        };

        let has_content = !sess.messages.is_empty();
        self.inner.open_main_btn.set_visible(has_content);
        self.inner.response_revealer.set_reveal_child(has_content);

        if let Some(last_assistant) = sess
            .messages
            .iter()
            .rev()
            .find(|m| m.role == MessageRole::Assistant)
        {
            let msg_key = format!("{sid}:{}", last_assistant.id);
            if !last_assistant.thinking.trim().is_empty() {
                let think_key = format!("{msg_key}:thinking");
                box_ref.append(&build_thinking_card(
                    &last_assistant.thinking,
                    last_assistant.thinking_duration_s,
                    &think_key,
                    &self.inner.expanded_cards,
                ));
            }
            for tool in &last_assistant.tools {
                let tool_key = format!("{msg_key}:tool:{}", tool.tool_id);
                box_ref.append(&build_tool_card(
                    tool,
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
                        .label("Отклонить")
                        .css_classes(["destructive-action"])
                        .build();
                    let allow_btn = gtk4::Button::builder()
                        .label("Разрешить")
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

            let md_box = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(6)
                .css_classes(["assistant-text-body"])
                .build();
            render_markdown_into(&md_box, &last_assistant.text);
            box_ref.append(&md_box);
        }

        let scroll = self.inner.response_scroll.clone();
        glib::idle_add_local_once(move || {
            let vadj = scroll.vadjustment();
            vadj.set_value((vadj.upper() - vadj.page_size()).max(0.0));
        });
    }
}
