use crate::state::{
    AgentStatus, AppState, Attachment, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    ToolStatus, UiCommand,
};
use crate::ui::markdown::render_markdown_into;
use crate::ui::preferences;
use base64::Engine;
use chrono::{DateTime, Local, TimeZone};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct MainWindow {
    window: adw::ApplicationWindow,
    inner: Rc<MainWindowInner>,
}

struct MainWindowInner {
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    split_view: adw::NavigationSplitView,
    session_list: gtk4::ListBox,
    search_entry: gtk4::SearchEntry,
    status_dot: gtk4::Box,
    status_host_lbl: gtk4::Label,
    chat_title_lbl: gtk4::Label,
    agent_activity_box: gtk4::Box,
    agent_spinner: gtk4::Spinner,
    agent_status_lbl: gtk4::Label,
    messages_box: gtk4::Box,
    messages_scroll: gtk4::ScrolledWindow,
    auto_scroll: RefCell<bool>,
    attachments_strip: gtk4::Box,
    pending_attachments: RefCell<Vec<Attachment>>,
    input_view: gtk4::TextView,
    input_placeholder: gtk4::Label,
    send_btn: gtk4::Button,
    last_rendered_session: RefCell<Option<String>>,
    streaming_body_box: RefCell<Option<gtk4::Box>>,
}

impl MainWindow {
    pub fn new(
        app: &adw::Application,
        state: Rc<RefCell<AppState>>,
        ui_tx: async_channel::Sender<UiCommand>,
    ) -> Self {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Caduceus")
            .default_width(1100)
            .default_height(740)
            .build();

        let split_view = adw::NavigationSplitView::new();

        // ── Sidebar ──────────────────────────────────────────────────────────
        let sidebar_toolbar = adw::ToolbarView::new();
        let sidebar_header = adw::HeaderBar::new();
        sidebar_header.set_show_title(false);

        let new_session_btn = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("Новая сессия")
            .build();
        let search_toggle_btn = gtk4::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Поиск")
            .build();
        sidebar_header.pack_start(&new_session_btn);
        sidebar_header.pack_end(&search_toggle_btn);
        sidebar_toolbar.add_top_bar(&sidebar_header);

        let sidebar_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

        let search_entry = gtk4::SearchEntry::builder()
            .placeholder_text("Поиск...")
            .hexpand(true)
            .build();
        let search_bar = gtk4::SearchBar::builder()
            .child(&search_entry)
            .search_mode_enabled(false)
            .build();
        search_bar.connect_entry(&search_entry);
        search_toggle_btn
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();
        sidebar_vbox.append(&search_bar);

        let session_list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .build();
        let session_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&session_list)
            .build();
        sidebar_vbox.append(&session_scroll);

        // Sidebar bottom bar: status dot + host + settings
        let status_bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["sidebar-status-bar"])
            .build();
        let status_dot = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["status-dot", "status-disconnected"])
            .build();
        let host = extract_host(&state.borrow().config.hermes.ws_url);
        let status_host_lbl = gtk4::Label::builder()
            .label(&host)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let prefs_btn = gtk4::Button::builder()
            .icon_name("preferences-system-symbolic")
            .tooltip_text("Настройки")
            .css_classes(["flat"])
            .build();
        status_bar.append(&status_dot);
        status_bar.append(&status_host_lbl);
        status_bar.append(&prefs_btn);
        sidebar_vbox.append(&status_bar);

        sidebar_toolbar.set_content(Some(&sidebar_vbox));
        let sidebar_page = adw::NavigationPage::builder()
            .title("Сессии")
            .child(&sidebar_toolbar)
            .build();

        // ── Content (Chat) ───────────────────────────────────────────────────
        let content_toolbar = adw::ToolbarView::new();
        let content_header = adw::HeaderBar::new();

        let toggle_sidebar_btn = gtk4::Button::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Панель")
            .build();
        content_header.pack_start(&toggle_sidebar_btn);

        let chat_title_lbl = gtk4::Label::builder()
            .label("Caduceus")
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        content_header.set_title_widget(Some(&chat_title_lbl));

        let agent_activity_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .build();
        let agent_spinner = gtk4::Spinner::new();
        let agent_status_lbl = gtk4::Label::builder().label("").build();
        agent_activity_box.append(&agent_spinner);
        agent_activity_box.append(&agent_status_lbl);
        content_header.pack_end(&agent_activity_box);

        content_toolbar.add_top_bar(&content_header);

        let content_vbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .build();

        let messages_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .margin_start(18)
            .margin_end(18)
            .margin_top(14)
            .margin_bottom(14)
            .build();

        let messages_clamp = adw::Clamp::builder()
            .maximum_size(860)
            .child(&messages_box)
            .build();

        let messages_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&messages_clamp)
            .build();
        content_vbox.append(&messages_scroll);

        // ── Composer ─────────────────────────────────────────────────────────
        let composer_outer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .margin_start(16)
            .margin_end(16)
            .margin_top(6)
            .margin_bottom(12)
            .build();

        let attachments_strip = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .build();
        let attachments_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .child(&attachments_strip)
            .build();
        composer_outer.append(&attachments_scroll);

        let composer_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .valign(gtk4::Align::End)
            .css_classes(["composer-box"])
            .build();

        let attach_btn = gtk4::Button::builder()
            .icon_name("mail-attachment-symbolic")
            .tooltip_text("Прикрепить")
            .valign(gtk4::Align::End)
            .css_classes(["flat"])
            .build();
        let screenshot_btn = gtk4::Button::builder()
            .icon_name("camera-photo-symbolic")
            .tooltip_text("Скриншот")
            .valign(gtk4::Align::End)
            .css_classes(["flat"])
            .build();

        let input_view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .accepts_tab(false)
            .hexpand(true)
            .top_margin(6)
            .bottom_margin(6)
            .left_margin(4)
            .right_margin(4)
            .build();
        let input_placeholder = gtk4::Label::builder()
            .label("Сообщение...")
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Center)
            .margin_start(6)
            .css_classes(["dim-label"])
            .can_target(false)
            .build();
        let input_overlay = gtk4::Overlay::new();
        input_overlay.set_child(Some(&input_view));
        input_overlay.add_overlay(&input_placeholder);

        let input_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .min_content_height(34)
            .max_content_height(180)
            .hexpand(true)
            .child(&input_overlay)
            .build();

        let send_btn = gtk4::Button::builder()
            .icon_name("mail-send-symbolic")
            .tooltip_text("Отправить")
            .valign(gtk4::Align::End)
            .css_classes(["suggested-action", "circular"])
            .build();

        composer_box.append(&attach_btn);
        composer_box.append(&screenshot_btn);
        composer_box.append(&input_scroll);
        composer_box.append(&send_btn);
        composer_outer.append(&composer_box);

        let composer_clamp = adw::Clamp::builder()
            .maximum_size(860)
            .child(&composer_outer)
            .build();
        content_vbox.append(&composer_clamp);

        content_toolbar.set_content(Some(&content_vbox));
        let content_page = adw::NavigationPage::builder()
            .title("Caduceus")
            .child(&content_toolbar)
            .build();

        split_view.set_sidebar(Some(&sidebar_page));
        split_view.set_content(Some(&content_page));
        window.set_content(Some(&split_view));

        let inner = Rc::new(MainWindowInner {
            state,
            ui_tx,
            split_view: split_view.clone(),
            session_list,
            search_entry,
            status_dot,
            status_host_lbl,
            chat_title_lbl,
            agent_activity_box,
            agent_spinner,
            agent_status_lbl,
            messages_box,
            messages_scroll,
            auto_scroll: RefCell::new(true),
            attachments_strip,
            pending_attachments: RefCell::new(Vec::new()),
            input_view,
            input_placeholder,
            send_btn,
            last_rendered_session: RefCell::new(None),
            streaming_body_box: RefCell::new(None),
        });

        let mw = Self {
            window,
            inner: inner.clone(),
        };

        mw.connect_signals(
            &new_session_btn,
            &toggle_sidebar_btn,
            &prefs_btn,
            &attach_btn,
            &screenshot_btn,
        );
        mw
    }

    pub fn present(&self) {
        self.window.present();
        self.inner.input_view.grab_focus();
    }

    pub fn set_visible(&self, visible: bool) {
        self.window.set_visible(visible);
    }

    pub fn set_daemon_mode(&self, daemon: bool) {
        self.window.set_hide_on_close(daemon);
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.window
    }

    fn connect_signals(
        &self,
        new_session_btn: &gtk4::Button,
        toggle_sidebar_btn: &gtk4::Button,
        prefs_btn: &gtk4::Button,
        attach_btn: &gtk4::Button,
        screenshot_btn: &gtk4::Button,
    ) {
        let split = self.inner.split_view.clone();
        toggle_sidebar_btn.connect_clicked(move |_| {
            split.set_collapsed(!split.is_collapsed());
        });

        let tx_new = self.inner.ui_tx.clone();
        new_session_btn.connect_clicked(move |_| {
            let _ = tx_new.send_blocking(UiCommand::CreateSession {
                for_spotlight: false,
            });
        });

        let mw_prefs = self.clone();
        prefs_btn.connect_clicked(move |_| {
            preferences::open_preferences(
                &mw_prefs.window,
                mw_prefs.inner.state.clone(),
                mw_prefs.inner.ui_tx.clone(),
            );
        });

        // Search filter
        let mw_search = self.clone();
        self.inner.search_entry.connect_search_changed(move |_| {
            mw_search.refresh_sessions();
        });

        // Session list selection
        let mw_sel = self.clone();
        self.inner.session_list.connect_row_activated(move |_, row| {
            let stored_id = row.widget_name().to_string();
            if stored_id.is_empty() {
                return;
            }
            let already_loaded = {
                let st = mw_sel.inner.state.borrow();
                st.live_sessions
                    .values()
                    .find(|s| s.stored_id == stored_id)
                    .map(|s| s.live_id.clone())
            };
            if let Some(lid) = already_loaded {
                mw_sel.inner.state.borrow_mut().main_session_id = Some(lid);
                mw_sel.refresh_chat();
            } else {
                let _ = mw_sel.inner.ui_tx.send_blocking(UiCommand::ResumeSession {
                    stored_id,
                    for_spotlight: false,
                });
            }
        });

        // Track manual scroll to pause auto-scroll
        let vadj = self.inner.messages_scroll.vadjustment();
        let inner_scroll = self.inner.clone();
        vadj.connect_value_changed(move |adj| {
            let at_bottom = adj.value() + adj.page_size() >= adj.upper() - 24.0;
            *inner_scroll.auto_scroll.borrow_mut() = at_bottom;
        });

        // Placeholder visibility
        let buf = self.inner.input_view.buffer();
        let ph = self.inner.input_placeholder.clone();
        buf.connect_changed(move |b| {
            ph.set_visible(b.char_count() == 0);
        });

        // Keyboard controller for composer (Enter send, Shift+Enter newline, Esc interrupt, Ctrl+V image)
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let mw_key = self.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
                if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                    return glib::Propagation::Proceed;
                }
                mw_key.send_or_stop();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape {
                let is_gen = mw_key.is_current_generating();
                if is_gen {
                    mw_key.interrupt_current();
                    return glib::Propagation::Stop;
                }
            }
            if (key == gdk::Key::v || key == gdk::Key::V)
                && mods.contains(gdk::ModifierType::CONTROL_MASK)
            {
                let mw_paste = mw_key.clone();
                let clipboard = gtk4::prelude::WidgetExt::display(&mw_key.window).clipboard();
                let formats = clipboard.formats();
                if formats.contain_mime_type("image/png")
                    || formats.contain_mime_type("image/jpeg")
                    || formats.contain_mime_type("image/webp")
                {
                    clipboard.read_texture_async(
                        None::<&gio::Cancellable>,
                        move |res| {
                            if let Ok(Some(tex)) = res {
                                let png_bytes = tex.save_to_png_bytes();
                                let slice = png_bytes.as_ref();
                                let b64 =
                                    base64::engine::general_purpose::STANDARD.encode(slice);
                                let att = Attachment {
                                    id: uuid::Uuid::new_v4().to_string(),
                                    name: "clipboard.png".to_string(),
                                    is_image: true,
                                    mime: "image/png".to_string(),
                                    base64_data: b64,
                                    raw_bytes: slice.to_vec(),
                                };
                                mw_paste.add_attachment(att);
                            }
                        },
                    );
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        self.inner.input_view.add_controller(key_ctrl);

        // Drag and Drop support on composer
        let drop_target = gtk4::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        let mw_drop = self.clone();
        drop_target.connect_drop(move |_, val, _, _| {
            if let Ok(file) = val.get::<gio::File>() {
                if let Some(path) = file.path() {
                    mw_drop.attach_path(&path);
                    return true;
                }
            }
            false
        });
        self.inner.input_view.add_controller(drop_target);

        // Send/Stop button
        let mw_send = self.clone();
        self.inner.send_btn.connect_clicked(move |_| {
            mw_send.send_or_stop();
        });

        // Attach file dialog
        let mw_attach = self.clone();
        attach_btn.connect_clicked(move |_| {
            let dialog = gtk4::FileDialog::builder().title("Прикрепить файл").build();
            let mw_cb = mw_attach.clone();
            dialog.open(Some(&mw_attach.window), None::<&gio::Cancellable>, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        mw_cb.attach_path(&path);
                    }
                }
            });
        });

        // Screenshot button
        let mw_shot = self.clone();
        screenshot_btn.connect_clicked(move |_| {
            let (max_w, quality, hide) = {
                let st = mw_shot.inner.state.borrow();
                (
                    st.config.screenshot.max_width,
                    st.config.screenshot.jpeg_quality,
                    st.config.screenshot.hide_window_during_capture,
                )
            };
            if hide {
                mw_shot.window.set_visible(false);
                let tx = mw_shot.inner.ui_tx.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
                    let _ = tx.send_blocking(UiCommand::CaptureScreenshot {
                        target: CaptureTarget::MainWindow,
                        max_width: max_w,
                        jpeg_quality: quality,
                    });
                });
            } else {
                let _ = mw_shot.inner.ui_tx.send_blocking(UiCommand::CaptureScreenshot {
                    target: CaptureTarget::MainWindow,
                    max_width: max_w,
                    jpeg_quality: quality,
                });
            }
        });
    }

    fn attach_path(&self, path: &std::path::Path) {
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let (is_image, mime) = match ext.as_str() {
            "png" => (true, "image/png"),
            "jpg" | "jpeg" => (true, "image/jpeg"),
            "webp" => (true, "image/webp"),
            "pdf" => (false, "application/pdf"),
            "txt" | "md" | "rs" | "py" | "json" | "toml" => (false, "text/plain"),
            _ => (false, "application/octet-stream"),
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        self.add_attachment(Attachment {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            is_image,
            mime: mime.to_string(),
            base64_data: b64,
            raw_bytes: bytes,
        });
    }

    pub fn add_attachment(&self, att: Attachment) {
        self.inner.pending_attachments.borrow_mut().push(att);
        self.refresh_attachments_strip();
    }

    fn refresh_attachments_strip(&self) {
        let strip = &self.inner.attachments_strip;
        while let Some(c) = strip.first_child() {
            strip.remove(&c);
        }
        let atts = self.inner.pending_attachments.borrow().clone();
        strip.set_visible(!atts.is_empty());

        for att in atts {
            let chip = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(6)
                .css_classes(["attachment-chip"])
                .build();

            if att.is_image {
                let gbytes = glib::Bytes::from(&att.raw_bytes);
                if let Ok(tex) = gdk::Texture::from_bytes(&gbytes) {
                    let pic = gtk4::Picture::for_paintable(&tex);
                    pic.set_size_request(36, 36);
                    pic.set_can_shrink(true);
                    chip.append(&pic);
                }
            } else {
                let icon = gtk4::Image::from_icon_name("text-x-generic-symbolic");
                chip.append(&icon);
            }

            let lbl = gtk4::Label::builder()
                .label(&att.name)
                .max_width_chars(18)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .build();
            chip.append(&lbl);

            let rm_btn = gtk4::Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text("Удалить")
                .css_classes(["flat", "circular"])
                .build();
            let mw_rm = self.clone();
            let att_id = att.id.clone();
            rm_btn.connect_clicked(move |_| {
                mw_rm
                    .inner
                    .pending_attachments
                    .borrow_mut()
                    .retain(|a| a.id != att_id);
                mw_rm.refresh_attachments_strip();
            });
            chip.append(&rm_btn);
            strip.append(&chip);
        }
    }

    fn is_current_generating(&self) -> bool {
        let st = self.inner.state.borrow();
        if let Some(sid) = &st.main_session_id {
            if let Some(sess) = st.live_sessions.get(sid) {
                return sess.is_generating;
            }
        }
        false
    }

    fn interrupt_current(&self) {
        let live_id = self.inner.state.borrow().main_session_id.clone();
        if let Some(lid) = live_id {
            let _ = self
                .inner
                .ui_tx
                .send_blocking(UiCommand::Interrupt { live_session_id: lid });
        }
    }

    fn send_or_stop(&self) {
        if self.is_current_generating() {
            self.interrupt_current();
            return;
        }

        let buf = self.inner.input_view.buffer();
        let text = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let atts = self.inner.pending_attachments.borrow().clone();
        if text.trim().is_empty() && atts.is_empty() {
            return;
        }

        buf.set_text("");
        self.inner.pending_attachments.borrow_mut().clear();
        self.refresh_attachments_strip();
        *self.inner.auto_scroll.borrow_mut() = true;

        let live_id = {
            let mut st = self.inner.state.borrow_mut();
            let lid = st.main_session_id.clone();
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

        if live_id.is_some() {
            self.refresh_chat();
        }

        let _ = self.inner.ui_tx.send_blocking(UiCommand::SubmitPrompt {
            live_session_id: live_id,
            for_spotlight: false,
            text,
            attachments: atts,
        });
    }

    pub fn refresh_connection(&self) {
        let st = self.inner.state.borrow();
        let host = extract_host(&st.config.hermes.ws_url);
        self.inner.status_host_lbl.set_label(&host);

        let dot = &self.inner.status_dot;
        dot.remove_css_class("status-connected");
        dot.remove_css_class("status-connecting");
        dot.remove_css_class("status-disconnected");
        match &st.connection {
            ConnectionStatus::Connected => dot.add_css_class("status-connected"),
            ConnectionStatus::Connecting => dot.add_css_class("status-connecting"),
            ConnectionStatus::Disconnected | ConnectionStatus::Error(_) => {
                dot.add_css_class("status-disconnected");
            }
        }
    }

    pub fn refresh_sessions(&self) {
        let list = &self.inner.session_list;
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }

        let query = self.inner.search_entry.text().to_string().to_lowercase();
        let st = self.inner.state.borrow();
        let active_stored_id = st
            .main_session_id
            .as_ref()
            .and_then(|lid| st.live_sessions.get(lid))
            .map(|s| s.stored_id.clone());

        for sess in &st.sessions {
            if !query.is_empty()
                && !sess.title.to_lowercase().contains(&query)
                && !sess.preview.to_lowercase().contains(&query)
            {
                continue;
            }

            let row = gtk4::ListBoxRow::new();
            row.set_widget_name(&sess.stored_id);

            let vbox = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(2)
                .margin_start(8)
                .margin_end(8)
                .margin_top(6)
                .margin_bottom(6)
                .build();

            let title_lbl = gtk4::Label::builder()
                .label(&sess.title)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();
            let time_str = format_timestamp(sess.started_at);
            let time_lbl = gtk4::Label::builder()
                .label(&time_str)
                .xalign(0.0)
                .css_classes(["dim-label", "caption"])
                .build();

            vbox.append(&title_lbl);
            vbox.append(&time_lbl);
            row.set_child(Some(&vbox));

            // Right-click context menu
            let gesture = gtk4::GestureClick::builder().button(3).build();
            let stored_id = sess.stored_id.clone();
            let current_title = sess.title.clone();
            let mw_ctx = self.clone();
            let row_weak = row.downgrade();
            gesture.connect_pressed(move |_, _, x, y| {
                let Some(row_ref) = row_weak.upgrade() else {
                    return;
                };
                let pop = gtk4::Popover::new();
                pop.set_parent(&row_ref);
                pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));

                let menu_box = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .spacing(4)
                    .margin_start(4)
                    .margin_end(4)
                    .margin_top(4)
                    .margin_bottom(4)
                    .build();

                let rename_btn = gtk4::Button::builder()
                    .label("Переименовать")
                    .css_classes(["flat"])
                    .build();
                let del_btn = gtk4::Button::builder()
                    .label("Удалить")
                    .css_classes(["flat", "destructive-action"])
                    .build();

                let pop_r = pop.clone();
                let mw_r = mw_ctx.clone();
                let sid_r = stored_id.clone();
                let title_r = current_title.clone();
                rename_btn.connect_clicked(move |_| {
                    pop_r.popdown();
                    mw_r.open_rename_dialog(&sid_r, &title_r);
                });

                let pop_d = pop.clone();
                let mw_d = mw_ctx.clone();
                let sid_d = stored_id.clone();
                del_btn.connect_clicked(move |_| {
                    pop_d.popdown();
                    let live_id = mw_d
                        .inner
                        .state
                        .borrow()
                        .live_sessions
                        .values()
                        .find(|s| s.stored_id == sid_d)
                        .map(|s| s.live_id.clone());
                    let _ = mw_d.inner.ui_tx.send_blocking(UiCommand::DeleteSession {
                        stored_id: sid_d.clone(),
                        live_id,
                    });
                });

                menu_box.append(&rename_btn);
                menu_box.append(&del_btn);
                pop.set_child(Some(&menu_box));
                pop.popup();
            });
            row.add_controller(gesture);

            list.append(&row);
            if active_stored_id.as_deref() == Some(&sess.stored_id) {
                list.select_row(Some(&row));
            }
        }
    }

    fn open_rename_dialog(&self, session_id: &str, current_title: &str) {
        let dialog = gtk4::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title("Переименовать")
            .default_width(340)
            .resizable(false)
            .build();

        let vbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .margin_start(16)
            .margin_end(16)
            .margin_top(16)
            .margin_bottom(16)
            .build();

        let entry = gtk4::Entry::builder().text(current_title).build();
        let hbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk4::Align::End)
            .build();
        let cancel_btn = gtk4::Button::with_label("Отмена");
        let save_btn = gtk4::Button::builder()
            .label("Сохранить")
            .css_classes(["suggested-action"])
            .build();

        let dlg_c = dialog.clone();
        cancel_btn.connect_clicked(move |_| dlg_c.close());

        let dlg_s = dialog.clone();
        let tx = self.inner.ui_tx.clone();
        let sid = session_id.to_string();
        let entry_s = entry.clone();
        save_btn.connect_clicked(move |_| {
            let new_title = entry_s.text().trim().to_string();
            if !new_title.is_empty() {
                let _ = tx.send_blocking(UiCommand::RenameSession {
                    session_id: sid.clone(),
                    title: new_title,
                });
            }
            dlg_s.close();
        });

        let save_enter = save_btn.clone();
        entry.connect_activate(move |_| save_enter.emit_clicked());

        hbox.append(&cancel_btn);
        hbox.append(&save_btn);
        vbox.append(&entry);
        vbox.append(&hbox);
        dialog.set_child(Some(&vbox));
        dialog.present();
    }

    pub fn refresh_status_only(&self) {
        let st = self.inner.state.borrow();
        let Some(sid) = &st.main_session_id else {
            self.inner.agent_activity_box.set_visible(false);
            self.inner.agent_spinner.stop();
            self.update_send_button(false);
            return;
        };
        let Some(sess) = st.live_sessions.get(sid) else {
            self.inner.agent_activity_box.set_visible(false);
            self.inner.agent_spinner.stop();
            self.update_send_button(false);
            return;
        };

        self.inner.chat_title_lbl.set_label(if sess.title.is_empty() {
            "Caduceus"
        } else {
            &sess.title
        });

        self.update_send_button(sess.is_generating);
        match &sess.agent_status {
            AgentStatus::Idle => {
                self.inner.agent_activity_box.set_visible(false);
                self.inner.agent_spinner.stop();
            }
            AgentStatus::Thinking => {
                self.inner.agent_status_lbl.set_label("Thinking");
                self.inner.agent_activity_box.set_visible(true);
                self.inner.agent_spinner.start();
            }
            AgentStatus::Tool(name) => {
                self.inner
                    .agent_status_lbl
                    .set_label(&format!("Tool: {name}"));
                self.inner.agent_activity_box.set_visible(true);
                self.inner.agent_spinner.start();
            }
        }
    }

    fn update_send_button(&self, generating: bool) {
        if generating {
            self.inner
                .send_btn
                .set_icon_name("media-playback-stop-symbolic");
            self.inner.send_btn.set_tooltip_text(Some("Стоп"));
            self.inner.send_btn.remove_css_class("suggested-action");
            self.inner.send_btn.add_css_class("destructive-action");
        } else {
            self.inner.send_btn.set_icon_name("mail-send-symbolic");
            self.inner.send_btn.set_tooltip_text(Some("Отправить"));
            self.inner.send_btn.remove_css_class("destructive-action");
            self.inner.send_btn.add_css_class("suggested-action");
        }
    }

    pub fn update_streaming_delta(&self) {
        let text_opt = {
            let st = self.inner.state.borrow();
            st.main_session_id
                .as_ref()
                .and_then(|sid| st.live_sessions.get(sid))
                .and_then(|s| s.messages.last())
                .filter(|m| m.role == MessageRole::Assistant)
                .map(|m| m.text.clone())
        };
        if let (Some(text), Some(body_box)) =
            (text_opt, self.inner.streaming_body_box.borrow().as_ref())
        {
            render_markdown_into(body_box, &text);
            self.scroll_to_bottom_if_enabled();
            return;
        }
        self.refresh_chat();
    }

    pub fn refresh_chat(&self) {
        self.refresh_status_only();

        let container = &self.inner.messages_box;
        while let Some(c) = container.first_child() {
            container.remove(&c);
        }
        *self.inner.streaming_body_box.borrow_mut() = None;

        let st = self.inner.state.borrow();
        let Some(sid) = st.main_session_id.clone() else {
            *self.inner.last_rendered_session.borrow_mut() = None;
            return;
        };
        *self.inner.last_rendered_session.borrow_mut() = Some(sid.clone());

        let Some(sess) = st.live_sessions.get(&sid) else {
            return;
        };

        let msg_count = sess.messages.len();
        for (idx, msg) in sess.messages.iter().enumerate() {
            let is_last = idx + 1 == msg_count;
            match msg.role {
                MessageRole::User => {
                    let row = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .halign(gtk4::Align::End)
                        .spacing(6)
                        .css_classes(["user-bubble"])
                        .build();

                    if !msg.attachments.is_empty() {
                        let att_row = gtk4::Box::builder()
                            .orientation(gtk4::Orientation::Horizontal)
                            .spacing(6)
                            .build();
                        for att in &msg.attachments {
                            if att.is_image {
                                let gbytes = glib::Bytes::from(&att.raw_bytes);
                                if let Ok(tex) = gdk::Texture::from_bytes(&gbytes) {
                                    let pic = gtk4::Picture::for_paintable(&tex);
                                    pic.set_size_request(96, 72);
                                    pic.set_can_shrink(true);
                                    att_row.append(&pic);
                                }
                            } else {
                                let lbl = gtk4::Label::new(Some(&att.name));
                                att_row.append(&lbl);
                            }
                        }
                        row.append(&att_row);
                    }

                    if !msg.text.trim().is_empty() {
                        let lbl = gtk4::Label::builder()
                            .label(&msg.text)
                            .wrap(true)
                            .wrap_mode(gtk4::pango::WrapMode::WordChar)
                            .selectable(true)
                            .xalign(0.0)
                            .build();
                        row.append(&lbl);
                    }
                    container.append(&row);
                }
                MessageRole::Assistant => {
                    let row = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .halign(gtk4::Align::Fill)
                        .spacing(8)
                        .css_classes(["assistant-bubble"])
                        .build();

                    if !msg.thinking.trim().is_empty() {
                        let exp_title = match msg.thinking_duration_s {
                            Some(d) => format!("Thinking · {d:.1} с"),
                            None => "Thinking".to_string(),
                        };
                        let exp = gtk4::Expander::builder()
                            .label(&exp_title)
                            .expanded(false)
                            .css_classes(["thinking-expander"])
                            .build();
                        let t_lbl = gtk4::Label::builder()
                            .label(&msg.thinking)
                            .wrap(true)
                            .wrap_mode(gtk4::pango::WrapMode::WordChar)
                            .selectable(true)
                            .xalign(0.0)
                            .margin_top(6)
                            .css_classes(["dim-label"])
                            .build();
                        exp.set_child(Some(&t_lbl));
                        row.append(&exp);
                    }

                    for tool in &msg.tools {
                        let status_str = match tool.status {
                            ToolStatus::Running => "выполняется",
                            ToolStatus::Done => "ок",
                            ToolStatus::Error => "ошибка",
                        };
                        let title = if let Some(d) = tool.duration_s {
                            format!("{} · {} · {:.1} с", tool.name, status_str, d)
                        } else {
                            format!("{} · {}", tool.name, status_str)
                        };
                        let exp = gtk4::Expander::builder()
                            .label(&title)
                            .expanded(false)
                            .css_classes(["tool-expander"])
                            .build();
                        let details = gtk4::Box::builder()
                            .orientation(gtk4::Orientation::Vertical)
                            .spacing(6)
                            .margin_top(6)
                            .build();
                        if !tool.args_text.trim().is_empty() {
                            let args_lbl = gtk4::Label::builder()
                                .label(&tool.args_text)
                                .wrap(true)
                                .selectable(true)
                                .xalign(0.0)
                                .css_classes(["code-content"])
                                .build();
                            details.append(&args_lbl);
                        }
                        if let Some(res) = &tool.result_text {
                            if !res.trim().is_empty() {
                                let res_lbl = gtk4::Label::builder()
                                    .label(res)
                                    .wrap(true)
                                    .selectable(true)
                                    .xalign(0.0)
                                    .css_classes(["code-content"])
                                    .build();
                                details.append(&res_lbl);
                            }
                        }
                        exp.set_child(Some(&details));
                        row.append(&exp);
                    }

                    for appr in &msg.approvals {
                        let card = gtk4::Box::builder()
                            .orientation(gtk4::Orientation::Vertical)
                            .spacing(8)
                            .css_classes(["approval-card"])
                            .build();
                        let cmd_text = if !appr.command.is_empty() {
                            &appr.command
                        } else {
                            &appr.description
                        };
                        let cmd_lbl = gtk4::Label::builder()
                            .label(cmd_text)
                            .wrap(true)
                            .selectable(true)
                            .xalign(0.0)
                            .css_classes(["code-content"])
                            .build();
                        card.append(&cmd_lbl);

                        if appr.resolved.is_none() {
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
                        } else {
                            let status = if appr.resolved == Some(true) {
                                "Разрешено"
                            } else {
                                "Отклонено"
                            };
                            let st_lbl = gtk4::Label::builder()
                                .label(status)
                                .xalign(1.0)
                                .css_classes(["dim-label"])
                                .build();
                            card.append(&st_lbl);
                        }
                        row.append(&card);
                    }

                    let body_box = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .spacing(8)
                        .build();
                    render_markdown_into(&body_box, &msg.text);
                    if is_last && msg.is_streaming {
                        *self.inner.streaming_body_box.borrow_mut() = Some(body_box.clone());
                    }
                    row.append(&body_box);
                    container.append(&row);
                }
            }
        }

        drop(st);
        self.scroll_to_bottom_if_enabled();
    }

    fn scroll_to_bottom_if_enabled(&self) {
        if !*self.inner.auto_scroll.borrow() {
            return;
        }
        let scroll = self.inner.messages_scroll.clone();
        glib::idle_add_local_once(move || {
            let vadj = scroll.vadjustment();
            vadj.set_value((vadj.upper() - vadj.page_size()).max(0.0));
        });
    }
}

fn extract_host(ws_url: &str) -> String {
    ws_url
        .strip_prefix("ws://")
        .or_else(|| ws_url.strip_prefix("wss://"))
        .unwrap_or(ws_url)
        .split('/')
        .next()
        .unwrap_or(ws_url)
        .to_string()
}

fn format_timestamp(ts: f64) -> String {
    if ts <= 0.0 {
        return String::new();
    }
    let secs = ts as i64;
    let dt: Option<DateTime<Local>> = Local.timestamp_opt(secs, 0).single();
    match dt {
        Some(d) => d.format("%d.%m %H:%M").to_string(),
        None => String::new(),
    }
}
