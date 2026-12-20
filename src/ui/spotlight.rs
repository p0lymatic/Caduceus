mod capture;
mod chooser;
mod design;
mod editor;
use crate::config::spotlight::{Look, SpotlightConfig, BUILTINS};
mod motion;
mod placement;
pub(super) mod session;
use crate::i18n::{resolve_lang, tr};
use crate::state::{
    AgentStatus, AppState, Attachment, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    UiCommand,
};
use crate::ui::main_window::MainWindow;
use crate::ui::markdown::render_markdown_with_genui;
use crate::ui::widgets::{
    attachment_thumbnail, build_thinking_card_with_label, build_tool_card, collapse_focused_tool,
    new_expanded_cards, ExpandedCards, ToolFocus, ToolSource, ToolSurface,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(super) fn window_width_row(l: crate::i18n::ResolvedLang, width: i32) -> adw::SpinRow {
    use libadwaita::prelude::*;
    let row = adw::SpinRow::with_range(420., 1600., 10.);
    row.set_title(tr(l, "window_width"));
    row.set_value(width as f64);
    row
}

pub(super) fn launch_rise_row(l: crate::i18n::ResolvedLang, rise: i32) -> adw::SpinRow {
    use libadwaita::prelude::*;
    let row = adw::SpinRow::with_range(0., crate::config::spotlight::MAX_RISE as f64, 10.);
    row.set_title(tr(l, "spotlight_rise"));
    row.set_subtitle(tr(l, "spotlight_rise_hint"));
    row.set_value(rise as f64);
    row
}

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
    hidden_session: RefCell<Option<session::HiddenSession>>,
    elapsed: gtk4::Label,
    started: Cell<Option<std::time::Instant>>,
    stream_scheduled: Cell<bool>,
    follow: Cell<bool>,
    status_dot: gtk4::Button,
    skin: design::Skin,
    look: RefCell<Look>,
    input_row: gtk4::Box,
    chooser: glib::WeakRef<gtk4::Popover>,
    editing: Cell<bool>,
    editor: glib::WeakRef<adw::Window>,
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
    genui_windows: super::genui::surfaces::GenUiWindowManager,
    prompts: super::prompts::Cards,
    last_answer: RefCell<Option<String>>,
    on_open_in_main: RefCell<Option<Rc<dyn Fn()>>>,
    pub(super) history: RefCell<crate::ui::main_window::input_history::BrowseState>,
    applying_history: Cell<bool>,
}

impl SpotlightWindow {
    pub fn new(
        app: &adw::Application,
        state: Rc<RefCell<AppState>>,
        ui_tx: async_channel::Sender<UiCommand>,
    ) -> Self {
        let lang = resolve_lang(&state.borrow().config.language);
        state.borrow_mut().config.spotlight.normalize();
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

        let design::Strip {
            input_row,
            motion,
            entry,
            status_dot,
            send_btn,
            screenshot_toggle,
            screen_label,
            screen_reveal,
        } = design::Strip::new(lang);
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
        placement::bind(&window, &outer);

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
            hidden_session: Default::default(),
            stream_scheduled: Cell::new(false),
            follow: Cell::new(true),
            status_dot,
            skin: design::Skin::new(&card),
            look: Default::default(),
            input_row,
            chooser: Default::default(),
            editing: Cell::new(false),
            editor: Default::default(),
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
            genui_windows: super::genui::surfaces::GenUiWindowManager::default(),
            prompts: Default::default(),
            last_answer: RefCell::new(None),
            on_open_in_main: RefCell::new(None),
            history: Default::default(),
            applying_history: Default::default(),
        });

        let sp = Self {
            window,
            inner: inner.clone(),
        };
        sp.connect_signals();
        sp.sync_preferences();
        sp.refresh_connection();
        let weak_inner = Rc::downgrade(&inner);
        let weak = sp.window.downgrade();
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let (Some(inner), Some(window)) = (weak_inner.upgrade(), weak.upgrade()) {
                let view = SpotlightWindow { inner, window };
                view.sync_preferences();
                view.refresh_status_only();
            }
        });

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
        if let Some(editor) = self.inner.editor.upgrade() {
            editor.present();
            return;
        }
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
        let st = self.inner.state.borrow();
        super::keep_above::sync(&self.window, &st.config);
        let dir = super::main_window::gtk_text_direction(st.config.appearance.text_direction);
        self.inner.entry.set_direction(dir);
        self.inner.response_box.set_direction(dir);
        let cfg = &st.config.spotlight;
        let l = resolve_lang(&st.config.language);
        let look = cfg.look();
        self.inner.look.replace(look.clone());
        let enabled = self.motion();
        let colors = self.inner.skin.apply(&look, enabled);
        self.inner.motion.configure(&look, &colors);
        let width = cfg.width.clamp(420, 1600);
        self.window.set_default_size(width, -1);
        // Keep the frame and the entire action bar inside the configured height.
        let header = look.controls_size.max(look.input_size * 3 / 2) + 2 * look.padding;
        let overhead = 39 + header + 2 * look.border + 24 + 42;
        self.inner
            .response_scroll
            .set_max_content_height((cfg.max_height - overhead).max(85));
        self.inner.status_dot.set_visible(look.mark != "none");
        self.inner.input_row.set_spacing(look.gap);
        self.inner
            .entry
            .set_placeholder_text(Some(design::placeholder(&look, l)));
        if look.placement == "bottom" {
            self.inner
                .card
                .reorder_child_after(&self.inner.motion.root, Some(&self.inner.status_revealer));
        } else {
            self.inner
                .card
                .reorder_child_after(&self.inner.motion.root, gtk4::Widget::NONE);
        }
        if enabled {
            self.inner.card.remove_css_class("no-motion")
        } else {
            self.inner.card.add_css_class("no-motion")
        }
        let speed = if enabled { look.duration as u32 } else { 0 };
        self.inner
            .status_revealer
            .set_transition_duration(speed * 2 / 3);
        self.inner.response_revealer.set_transition_duration(speed);
        self.inner
            .screen_reveal
            .set_transition_duration(speed * 3 / 5);
        // A crossfade revealer reserves its child's full height when hidden.
        // Collapse the vertical reveals even for the window's fade animation.
        let transition = if look.placement == "bottom" {
            gtk4::RevealerTransitionType::SlideUp
        } else {
            gtk4::RevealerTransitionType::SlideDown
        };
        self.inner.response_revealer.set_transition_type(transition);
        self.inner.status_revealer.set_transition_type(transition);
        drop(st);
        self.sync_camera();
        self.update_send_button();
    }

    fn sync_camera(&self) {
        let look = self.inner.look.borrow();
        let active = self.inner.screenshot_toggle.is_active();
        let width = self.inner.state.borrow().config.spotlight.width;
        // An armed capture is always visible, including with a keyboard-only toggle.
        self.inner
            .screenshot_toggle
            .set_visible(active || look.camera != "hidden");
        let labels = look.camera == "label" || (active && look.camera == "auto");
        self.inner
            .screen_reveal
            .set_reveal_child(labels && width >= 520);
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
            let ms = design::close_time(&self.inner.look.borrow());
            glib::timeout_add_local_once(std::time::Duration::from_millis(ms + 5), close);
        } else {
            close()
        }
    }

    /// Test-only hooks for the private marketing snapshot flow.
    #[cfg(test)]
    pub(crate) fn window_for_test(&self) -> &gtk4::Window {
        &self.window
    }

    #[cfg(test)]
    pub(crate) fn set_text_for_test(&self, text: &str) {
        self.inner.entry.set_text(text);
    }

    #[cfg(test)]
    pub(crate) fn select_design_for_test(&self, id: &str) {
        self.select_design(id);
    }

    pub fn present(&self) {
        if let Some(editor) = self.inner.editor.upgrade() {
            editor.present();
            return;
        }
        self.inner
            .opening
            .set(self.inner.opening.get().wrapping_add(1));
        self.inner.closing.set(false);
        self.inner.card.remove_css_class("spotlight-closing");
        self.resume_session();
        self.sync_preferences();
        self.refresh_connection();
        self.refresh_response();
        {
            let st = self.inner.state.borrow();
            let cfg = &st.config.spotlight;
            placement::prepare(
                &self.window,
                cfg.launch_rise,
                cfg.width,
                &[
                    self.inner.response_revealer.upcast_ref(),
                    self.inner.status_revealer.upcast_ref(),
                ],
            );
        }
        self.window.present();
        self.inner.entry.grab_focus_without_selecting();
        if self.motion() {
            self.inner.card.add_css_class("spotlight-open")
        }
        self.inner.motion.pulse();
    }

    fn connect_signals(&self) {
        let sp = self.clone();
        self.window.connect_hide(move |_| sp.session_hidden());
        let sp = self.clone();
        self.inner
            .status_dot
            .connect_clicked(move |_| sp.choose_design());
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
            if !sp_changed.inner.applying_history.get() {
                sp_changed.inner.history.borrow_mut().reset();
            }
            sp_changed.update_send_button();
        });

        let sp_send = self.clone();
        self.inner.send_btn.connect_clicked(move |_| {
            sp_send.submit_prompt();
        });

        let sp_toggle = self.clone();
        self.inner.screenshot_toggle.connect_toggled(move |_| {
            sp_toggle.sync_camera();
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
                btn.set_icon_name("object-select-symbolic");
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
            if sp_key
                .inner
                .chooser
                .upgrade()
                .is_some_and(|p| p.is_visible())
            {
                return glib::Propagation::Proceed;
            }
            if mods.contains(gdk::ModifierType::ALT_MASK) {
                if let Some(i) = key
                    .to_unicode()
                    .and_then(|c| c.to_digit(10))
                    .and_then(|i| i.checked_sub(1))
                {
                    if let Some(id) = BUILTINS.get(i as usize) {
                        sp_key.select_design(id);
                        return glib::Propagation::Stop;
                    }
                }
            }
            if mods.contains(gdk::ModifierType::CONTROL_MASK) && key == gdk::Key::comma {
                sp_key.choose_design();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape {
                if collapse_focused_tool(&sp_key.inner.response_box) {
                    return glib::Propagation::Stop;
                }
                if sp_key.is_generating() {
                    sp_key.interrupt();
                } else {
                    sp_key.dismiss();
                }
                return glib::Propagation::Stop;
            }
            if (key == gdk::Key::Up || key == gdk::Key::Down)
                && !mods.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SHIFT_MASK
                        | gdk::ModifierType::SUPER_MASK,
                )
                && !sp_key.capturing()
                && gtk4::prelude::GtkWindowExt::focus(&sp_key.window).is_some_and(|w| {
                    w == *sp_key.inner.entry.upcast_ref::<gtk4::Widget>()
                        || w.is_ancestor(&sp_key.inner.entry)
                })
                && sp_key.inner.entry.selection_bounds().is_none()
            {
                let history = {
                    let st = sp_key.inner.state.borrow();
                    st.spotlight_session_id
                        .as_ref()
                        .and_then(|id| st.live_sessions.get(id))
                        .map(|s| {
                            crate::ui::main_window::input_history::derive_user_history(&s.messages)
                        })
                        .unwrap_or_default()
                };
                let current = sp_key.inner.entry.text().to_string();
                let next_text = if key == gdk::Key::Up {
                    if !current.trim().is_empty() && !sp_key.inner.history.borrow().is_browsing() {
                        None
                    } else {
                        sp_key
                            .inner
                            .history
                            .borrow_mut()
                            .step_backward(&current, &history)
                    }
                } else if sp_key.inner.history.borrow().is_browsing() {
                    sp_key
                        .inner
                        .history
                        .borrow_mut()
                        .step_forward(&history)
                        .map(|(text, _)| text)
                } else {
                    None
                };
                if let Some(text) = next_text {
                    sp_key.inner.applying_history.set(true);
                    sp_key.inner.entry.set_text(&text);
                    sp_key.inner.entry.set_position(-1);
                    sp_key.inner.applying_history.set(false);
                    return glib::Propagation::Stop;
                }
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
            if !win.is_active()
                && !sp_focus.inner.editing.get()
                && !sp_focus
                    .inner
                    .chooser
                    .upgrade()
                    .is_some_and(|p| p.is_visible())
            {
                let hide = {
                    let st = sp_focus.inner.state.borrow();
                    let cfg = &st.config.spotlight;
                    cfg.hide_on_focus_lost && !cfg.always_on_top
                };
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
        self.detach_session();
        self.inner.entry.set_text("");
        self.refresh_response();
    }

    fn transfer_to_main(&self, main_win: &MainWindow) {
        {
            let mut st = self.inner.state.borrow_mut();
            if let Some(sid) = st.spotlight_session_id.clone() {
                let stored = st.live_sessions.get(&sid).map(|s| s.stored_id.clone());
                st.unread_finished.remove(&sid);
                if let Some(stored) = stored {
                    st.unread_finished.remove(&stored);
                }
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
        let look = self.inner.look.borrow();
        self.inner
            .send_btn
            .set_visible(generating || look.send == "show" || (look.send == "auto" && has_text));
        self.inner.status_dot.set_sensitive(!self.capturing());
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
        let text = crate::ui::input_sanitize::sanitize_composer_input(&self.inner.entry.text());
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
            self.inner.history.borrow_mut().reset();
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
                        is_streaming: false,
                        timestamp: Some(chrono::Utc::now().timestamp() as f64),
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
            && self.inner.look.borrow().animation != "none"
            && self.window.settings().is_gtk_enable_animations()
    }

    fn dispatch_prompt(&self, text: String, atts: Vec<Attachment>) {
        self.inner.follow.set(true);
        self.inner.history.borrow_mut().reset();
        self.inner.entry.set_text("");
        if !atts.is_empty()
            && self
                .inner
                .state
                .borrow()
                .config
                .spotlight
                .clear_screen_after_send
        {
            self.inner.screenshot_toggle.set_active(false);
        }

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
                attachments: atts.iter().cloned().map(Into::into).collect(),
                is_streaming: false,
                timestamp: Some(chrono::Utc::now().timestamp() as f64),
            };
            if let Some(ref id) = lid {
                if let Some(sess) = st.live_sessions.get_mut(id) {
                    sess.messages.push(user_msg);
                    sess.await_local_turn();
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
        let customize = lang.t(
            "Оформление Spotlight",
            "Spotlight design",
            "Spotlight-Design",
        );
        dot.set_tooltip_text(Some(&format!("{customize}  Ctrl+,\n{tip}")));
        dot.update_property(&[gtk4::accessible::Property::Label(customize)]);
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
        let compacting =
            sess.is_some_and(|s| s.compacting) && st.connection == ConnectionStatus::Connected;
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
        } else if compacting {
            l.t(
                "Сжатие контекста…",
                "Compacting context…",
                "Kontext wird komprimiert…",
            )
            .to_string()
        } else if let Some(AgentStatus::Tool(name)) = sess.map(|s| &s.agent_status) {
            let name = super::widgets::status_tool_name(name, l);
            format!("{} · {name}", tr(l, "using_tool"))
        } else if busy {
            tr(l, "thinking_status").into()
        } else {
            String::new()
        };
        let look = self.inner.look.borrow();
        let has_content = sess.is_some_and(|s| !s.messages.is_empty() || !s.prompts.is_empty());
        let text = if text.is_empty() && has_content && look.show_model {
            sess.and_then(|s| s.info["model"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(if st.current_model.is_empty() {
                    "Caduceus"
                } else {
                    &st.current_model
                })
                .to_owned()
        } else {
            text
        };
        self.inner.status_lbl.set_label(&text);
        self.inner.status_lbl.set_tooltip_text(Some(&text));
        let actions =
            has_content && (look.show_open || look.show_copy || (!busy && look.show_reset));
        self.inner
            .status_revealer
            .set_reveal_child(!text.is_empty() || actions);
        self.inner
            .reset
            .set_visible(look.show_reset && has_content && !busy);
        self.inner.motion.update(
            &st.connection,
            busy,
            self.inner.screenshot_toggle.is_active(),
            self.motion(),
        );
        self.update_elapsed(busy);
        self.inner
            .spinner
            .set_spinning((busy || compacting) && look.show_spinner && self.motion());
        self.inner
            .spinner
            .set_visible((busy || compacting) && look.show_spinner && self.motion());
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
        if !self.inner.look.borrow().show_timer {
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
            if sp.window.is_visible() && sp.is_generating() && !sp.update_stream() {
                sp.refresh_response()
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
        } else if self.inner.look.borrow().show_reasoning && !msg.thinking.trim().is_empty() {
            return false;
        }
        let mut last = self.inner.last_answer.borrow_mut();
        let text = msg.text.trim();
        if last.as_deref().unwrap_or_default() != text {
            let lang = resolve_lang(&st.config.language);
            let host = self.genui_host(lang);
            render_markdown_with_genui(
                &view.body,
                &msg.text,
                lang,
                Some(&host),
                |_| false,
                |_, _| {},
                |_| {},
            );
            view.body.set_visible(!text.is_empty());
            if !text.is_empty() {
                self.inner.response_revealer.set_reveal_child(true);
            }
            self.inner
                .copy_btn
                .set_visible(self.inner.look.borrow().show_copy && !text.is_empty());
            *last = (!text.is_empty()).then(|| text.to_owned());
        }
        true
    }

    fn genui_host(&self, lang: crate::i18n::ResolvedLang) -> crate::ui::genui::GenUiHost {
        let sp_draft = self.clone();
        let sp_send = self.clone();
        let sp_win = self.clone();
        crate::ui::genui::GenUiHost {
            on_draft: Rc::new(move |text| {
                sp_draft.inner.entry.set_text(&text);
                sp_draft.inner.entry.grab_focus();
            }),
            on_send: Rc::new(move |text| {
                sp_send.inner.entry.set_text(&text);
                sp_send.submit_prompt();
            }),
            on_open_panel: None,
            on_pin_dock: None,
            on_open_window: Rc::new(move |title, source| {
                let host = sp_win.genui_host(lang);
                let id = format!("spotlight-{title}");
                sp_win.inner.genui_windows.open_or_update(
                    Some(&sp_win.window),
                    &id,
                    Some(&title),
                    &source,
                    lang,
                    host,
                );
            }),
            on_toggle_collapsed: None,
            compact: true,
        }
    }

    fn append_user_bubble(&self, user_msg: &ChatMessage) {
        let look = self.inner.look.borrow();
        if look.question == "hidden" {
            return;
        }
        let bubble = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .halign(gtk4::Align::Fill)
            .css_classes(["spotlight-user-bubble"])
            .build();
        if !user_msg.attachments.is_empty() && look.show_thumbnails {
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
        let tool_focus =
            ToolFocus::park(box_ref, || self.inner.entry.grab_focus_without_selecting());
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
                self.inner
                    .response_revealer
                    .set_reveal_child(self.inner.look.borrow().question != "hidden");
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

        let has_content = !sess.messages.is_empty() || !sess.prompts.is_empty();
        let look = self.inner.look.borrow();
        self.inner
            .open_main_btn
            .set_visible(look.show_open && has_content);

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

        // A background wake is not a new Spotlight question. Show it as an
        // inert notice beside the active exchange, never as the copyable answer.
        let slice = &sess.messages[last_user_idx.map_or(0, |i| i + 1)..];
        let mut has_notice = false;
        for msg in slice {
            if let MessageRole::Notice(n) = &msg.role {
                box_ref.append(&super::widgets::notice_card(n, &msg.text, lang));
                has_notice = true;
            }
        }
        let visible = has_notice
            || !sess.prompts.is_empty()
            || (look.question != "hidden" && last_user_idx.is_some())
            || last_assistant.is_some_and(|m| {
                !m.text.trim().is_empty()
                    || (look.show_reasoning && !m.thinking.trim().is_empty())
                    || (look.show_tools && !m.tools.is_empty())
            });
        self.inner.response_revealer.set_reveal_child(visible);
        let answer_text = last_assistant
            .map(|m| m.text.trim().to_string())
            .filter(|t| !t.is_empty());
        self.inner
            .copy_btn
            .set_visible(look.show_copy && answer_text.is_some());
        *self.inner.last_answer.borrow_mut() = answer_text;

        if let Some(last_assistant) = last_assistant {
            let msg_key = format!("{sid}:{}", last_assistant.id);
            let mut reasoning = None;
            if look.show_reasoning && !last_assistant.thinking.trim().is_empty() {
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
            for (index, tool) in last_assistant
                .tools
                .iter()
                .enumerate()
                .filter(|_| look.show_tools)
            {
                let source = ToolSource::new(
                    &self.inner.state,
                    ToolSurface::Spotlight,
                    &sid,
                    &last_assistant.id,
                    index,
                    &tool.tool_id,
                );
                box_ref.append(&build_tool_card(
                    tool,
                    lang,
                    source,
                    &self.inner.expanded_cards,
                ));
            }

            if sess.is_generating || !last_assistant.text.trim().is_empty() {
                let md_box = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .spacing(6)
                    .css_classes(["spotlight-assistant"])
                    .build();
                let host = self.genui_host(lang);
                render_markdown_with_genui(
                    &md_box,
                    &last_assistant.text,
                    lang,
                    Some(&host),
                    |_| false,
                    |_, _| {},
                    |_| {},
                );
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
        self.inner.prompts.append(
            box_ref,
            &sess.prompts,
            lang,
            &self.inner.state,
            &self.inner.ui_tx,
        );
        drop(st);
        if let Some(focus) = tool_focus {
            focus.restore(box_ref);
        }
    }
}

#[cfg(test)]
mod tests;
