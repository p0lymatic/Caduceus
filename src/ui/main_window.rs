#[cfg(test)]
mod attachment_chip_tests;
mod attachment_clear;
mod attachment_ingress;
mod chat_find;
mod close_drafts;
mod code_wrap;
mod composer_focus;
#[cfg(test)]
mod composer_tests;
mod copy_feedback;
mod first_submit;
mod inline_image;
pub(super) mod input_history;
mod inspector;
mod latest_scroll;
mod loaded_start;
mod message_actions;
mod model_picker;
mod quick_switch;
mod saved_history;
mod session_menu;
mod shortcuts;
pub(super) mod sidebar;
#[cfg(test)]
mod steps_tests;
mod text_scale;
mod todo_panel;
#[cfg(test)]
mod tool_tests;
pub(super) mod workspace;
use super::desktop;
use crate::config::{normalize_ws_url, AgentKind, HermesInstance};
use crate::i18n::{resolve_lang, tr};
use crate::state::{
    AgentStatus, AppState, Attachment, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    UiCommand,
};
use crate::ui::icons::agent_icon;
use crate::ui::preferences;
use crate::ui::skills;
use crate::ui::tools;
use crate::ui::welcome;
use crate::ui::widgets::{
    attachment_thumbnail, build_thinking_card_with_default, collapse_focused_tool,
    new_expanded_cards, tool_fingerprint, tool_signature, ExpandedCards, StepDisclosures,
    ToolFocus, ToolSteps,
};
use base64::Engine;
use chrono::{DateTime, Local, TimeZone};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone)]
pub struct MainWindow {
    window: adw::ApplicationWindow,
    inner: Rc<MainWindowInner>,
}

// A sheet can finish closing inside libadwaita's breakpoint allocation when
// the parent crosses the narrow/wide threshold. Its host drops the last
// reference there. Keep the dialog (and its breakpoint bin) through that
// allocation, without delaying focus restoration or retaining the dialog.
fn defer_dialog_release(dialog: &adw::Dialog) {
    dialog.connect_unmap(|dialog| {
        let hold = dialog.clone();
        glib::idle_add_local_once(move || drop(hold));
    });
}

#[cfg(test)]
impl MainWindow {
    async fn restore_wide_window(&self) {
        self.window.set_default_size(1100, 740);
        self.retranslate();
        // Let the wide breakpoint reopen the sidebar. Forcing it open on the
        // old, narrow view would race the compositor with a drawer animation.
        for _ in 0..100 {
            if self.window.width() >= 1050
                && self.inner.root_stack.is_mapped()
                && !self.inner.shell.is_collapsed()
                && self.inner.shell.shows_sidebar()
            {
                return;
            }
            glib::timeout_future(std::time::Duration::from_millis(20)).await;
        }
        panic!("the expanded sidebar did not return after resizing");
    }

    // Attachment and dialog shortcuts can install other key controllers first.
    fn chat_keys(&self) -> gtk4::EventControllerKey {
        let controllers = self.window.observe_controllers();
        (0..controllers.n_items())
            .filter_map(|i| {
                controllers
                    .item(i)
                    .and_downcast::<gtk4::EventControllerKey>()
            })
            .find(|keys| keys.name().as_deref() == Some("main-chat-keys"))
            .expect("main chat key controller")
    }
}

#[derive(Default)]
struct Draft {
    text: String,
    cursor: i32,
    attachments: Vec<Attachment>,
}

use crate::desktop_api::first_submit::DraftOwner;

type DraftKey = (DraftOwner, Option<String>);

fn attachment_chip_labels(name: &str, lang: crate::i18n::ResolvedLang) -> (&str, String) {
    // The local picker already stores a basename. Keep presentation
    // path-free even if an attachment has a path-shaped display name.
    let basename = std::path::Path::new(name)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_else(|| lang.t("Файл", "File", "Datei"));
    let action = lang.t("Убрать вложение", "Remove attachment", "Anhang entfernen");
    (basename, format!("{action}: {basename}"))
}

fn composer_link_hint(
    lang: crate::i18n::ResolvedLang,
    status: &ConnectionStatus,
    has_draft: bool,
) -> Option<&'static str> {
    match (status, has_draft) {
        (ConnectionStatus::Connected, _) => None,
        (ConnectionStatus::Connecting, true) => Some(lang.t(
            "Подключаемся. Черновик остаётся здесь.",
            "Connecting. Your draft stays here.",
            "Verbindung wird aufgebaut. Dein Entwurf bleibt hier.",
        )),
        (ConnectionStatus::Disconnected | ConnectionStatus::Error(_), true) => Some(lang.t(
            "Нет соединения. Черновик остаётся здесь.",
            "Offline. Your draft stays here.",
            "Keine Verbindung. Dein Entwurf bleibt hier.",
        )),
        (ConnectionStatus::Connecting, false) => Some(tr(lang, "connecting")),
        (ConnectionStatus::Disconnected | ConnectionStatus::Error(_), false) => {
            Some(tr(lang, "no_connection"))
        }
    }
}

fn draft_key_for(st: &AppState) -> DraftKey {
    let stored = st
        .main_session_id
        .as_ref()
        .and_then(|id| st.live_sessions.get(id))
        .map(|session| session.stored_id.clone());
    (DraftOwner::from_config(&st.config), stored)
}

fn extract_latest_dock_and_patches(
    messages: &[crate::state::ChatMessage],
) -> Option<(String, String, Vec<crate::genui::UiPatch>)> {
    let mut latest: Option<(String, Option<String>, String, Vec<crate::genui::UiPatch>)> = None;
    for msg in messages
        .iter()
        .filter(|m| m.role == MessageRole::Assistant && !m.is_streaming)
    {
        let blocks = crate::ui::markdown::parse_markdown_blocks(&msg.text);
        for (ord, block) in blocks.into_iter().enumerate() {
            match block {
                crate::ui::markdown::MdBlock::GenUi {
                    source,
                    unclosed: false,
                } => {
                    if let Ok(doc) = crate::genui::parse_document(&source) {
                        if doc.meta.placement == crate::genui::UiPlacement::Dock {
                            let key = format!("msg:{}:{ord}:{}", msg.id, source.len());
                            latest = Some((key, doc.meta.id, source, Vec::new()));
                        }
                    }
                }
                crate::ui::markdown::MdBlock::GenUiPatch {
                    source,
                    unclosed: false,
                } => {
                    if let Some((_, ref dock_id, _, ref mut patches)) = latest {
                        if let Ok(patch) = crate::genui::parse_patch_json(&source) {
                            let id_ok = patch.id.is_none() || patch.id == *dock_id;
                            if id_ok {
                                patches.push(patch);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    latest.map(|(k, _, s, p)| (k, s, p))
}

struct MainWindowInner {
    history_serial: std::cell::Cell<u64>,
    opening_serial: std::cell::Cell<u64>,
    opening: std::cell::Cell<Option<u64>>,
    opening_guard: RefCell<Option<crate::desktop_api::sessions::ResumeGuard>>,
    quick_switch: quick_switch::Switch,
    opening_banner: adw::Banner,
    saved_history: saved_history::Strip,
    first_submit: first_submit::FirstSubmit,
    model_picker: model_picker::Picker,
    chat_find: chat_find::Find,
    chat_outline: chat_find::outline::Outline,
    code_wrap: code_wrap::Wraps,
    inline_image: inline_image::Viewer,
    draft_key: RefCell<Option<DraftKey>>,
    draft_serial: std::cell::Cell<u64>,
    attachment_feedback: glib::WeakRef<adw::Toast>,
    copy_feedback: glib::WeakRef<adw::Toast>,
    text_scale_feedback: glib::WeakRef<adw::Toast>,
    draft_reuse: message_actions::DraftReuse,
    input_history: input_history::InputHistory,
    drafts: RefCell<HashMap<DraftKey, Draft>>,
    close_drafts: close_drafts::Guard,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    root_stack: gtk4::Stack,
    notices: adw::ToastOverlay,
    welcome_view: welcome::WelcomeView,
    shell: adw::OverlaySplitView,
    page_stack: gtk4::Stack,
    chat_split: adw::OverlaySplitView,
    inspector: inspector::Inspector,
    todo_panel: todo_panel::TodoPanel,
    workspace_shortcuts: workspace::Strip,
    workspace_pane: RefCell<Option<workspace::Scope>>,
    workspace_dialogs: RefCell<Vec<(workspace::Scope, glib::WeakRef<adw::Dialog>)>>,
    inspector_btn: gtk4::Button,
    desktop_title: gtk4::Button,
    desktop_title_text: gtk4::Label,
    desktop_prefs: gtk4::Button,
    header_shortcuts: gtk4::Box,
    header_more: gtk4::MenuButton,
    header_items: Vec<(gtk4::Button, gtk4::Button)>,
    desktop_hide: gtk4::Button,
    desktop_search: gtk4::Button,
    classic_status: gtk4::Box,
    profiles_btn: gtk4::Button,
    artifacts_btn: gtk4::Button,
    status: desktop::StatusBar,
    desktop_nav: gtk4::Box,
    destination_route: std::cell::Cell<Option<desktop::Route>>,
    nav_entries: RefCell<Vec<(desktop::Route, gtk4::Button)>>,
    session_list: gtk4::ListBox,
    search_entry: gtk4::SearchEntry,
    status_dot: gtk4::Box,
    status_icon_slot: gtk4::Box,
    status_host_lbl: gtk4::Label,
    status_detail_lbl: gtk4::Label,
    instance_btn: gtk4::Button,
    prefs_btn: gtk4::Button,
    new_session_btn: gtk4::Button,
    skills_btn: gtk4::Button,
    tools_btn: gtk4::Button,
    search_toggle_btn: gtk4::ToggleButton,
    toggle_sidebar_btn: gtk4::Button,
    banner_btn: gtk4::Button,
    add_menu_btn: gtk4::Button,
    connection_banner: gtk4::Revealer,
    connection_banner_lbl: gtk4::Label,
    update_banner: gtk4::Revealer,
    update_label: gtk4::Label,
    update_btn: gtk4::Button,
    latest_release: RefCell<Option<crate::updates::Release>>,
    update_busy: Cell<bool>,
    chat_title_lbl: gtk4::Label,
    agent_activity_box: gtk4::Box,
    agent_spinner: gtk4::Spinner,
    agent_status_lbl: gtk4::Label,
    messages_box: gtk4::Box,
    messages_clamp: adw::Clamp,
    messages_scroll: gtk4::ScrolledWindow,
    latest_scroll: latest_scroll::Scroll,
    attachments_strip: gtk4::FlowBox,
    attachment_notice: gtk4::Label,
    attachment_disclosure: gtk4::Button,
    attachment_clear: attachment_clear::Clear,
    attachments_expanded: std::cell::Cell<bool>,
    attachments_scroll: gtk4::ScrolledWindow,
    pending_attachments: RefCell<Vec<Attachment>>,
    input_scroll: gtk4::ScrolledWindow,
    input_view: gtk4::TextView,
    input_placeholder: gtk4::Label,
    model_btn: gtk4::Button,
    model_lbl: gtk4::Label,
    turn_timer_lbl: gtk4::Label,
    context_ring: gtk4::DrawingArea,
    context_btn: gtk4::Button,
    send_btn: gtk4::Button,
    stop_btn: gtk4::Button,
    known_msg_keys: RefCell<HashSet<String>>,
    last_rendered_session: RefCell<Option<String>>,
    streaming_body_box: RefCell<Option<gtk4::Box>>,
    streaming_thinking_label: RefCell<Option<gtk4::Label>>,
    stream_render_at: RefCell<Option<std::time::Instant>>,
    timer_source: RefCell<Option<glib::SourceId>>,
    slash_popover: RefCell<Option<gtk4::Popover>>,
    slash_list: RefCell<Option<gtk4::ListBox>>,
    expanded_cards: ExpandedCards,
    step_disclosures: StepDisclosures,
    collapsed_genui: RefCell<HashSet<(String, usize)>>,
    genui_dock: super::genui::dock::GenUiDock,
    genui_windows: super::genui::surfaces::GenUiWindowManager,
    prompts: super::prompts::Cards,
    last_chat_sig: RefCell<String>,
    last_sessions_sig: RefCell<String>,
    context_anim_pct: RefCell<f64>,
    context_anim_source: RefCell<Option<glib::SourceId>>,
}

impl MainWindow {
    pub fn new(
        app: &adw::Application,
        state: Rc<RefCell<AppState>>,
        ui_tx: async_channel::Sender<UiCommand>,
    ) -> Self {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(crate::version::title())
            .width_request(410)
            .height_request(380)
            .default_width(1100)
            .default_height(740)
            .build();

        // ── Sidebar ──────────────────────────────────────────────────────────
        let sidebar_toolbar = adw::ToolbarView::new();
        let sidebar_header = adw::HeaderBar::new();
        sidebar_header.set_show_title(false);
        sidebar_header.set_show_end_title_buttons(false);

        let lang = resolve_lang(&state.borrow().config.language);

        let new_session_btn = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(tr(lang, "new_session"))
            .build();
        let skills_btn = gtk4::Button::builder()
            .icon_name("accessories-dictionary-symbolic")
            .tooltip_text(tr(lang, "skills"))
            .build();
        let tools_btn = gtk4::Button::builder()
            .icon_name("preferences-system-symbolic")
            .tooltip_text(tr(lang, "tools"))
            .build();
        let search_toggle_btn = gtk4::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text(tr(lang, "search"))
            .build();
        let desktop_hide = gtk4::Button::from_icon_name("sidebar-show-symbolic");
        let desktop_search = gtk4::Button::from_icon_name("system-search-symbolic");
        sidebar_header.pack_start(&desktop_hide);
        sidebar_header.pack_start(&desktop_search);
        sidebar_header.pack_start(&new_session_btn);
        sidebar_header.pack_end(&search_toggle_btn);
        sidebar_header.pack_end(&tools_btn);
        sidebar_header.pack_end(&skills_btn);
        sidebar_toolbar.add_top_bar(&sidebar_header);

        let sidebar_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

        let search_entry = gtk4::SearchEntry::builder()
            .placeholder_text(tr(lang, "search_placeholder"))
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

        let desktop_nav = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .css_classes(["desktop-navigation"])
            .build();
        sidebar_vbox.append(&desktop_nav);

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

        // Sidebar bottom bar: instance selector + settings
        let status_bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["sidebar-status-bar"])
            .build();
        let status_dot = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["status-dot", "status-disconnected"])
            .build();
        let active_inst = state.borrow().config.active_instance();
        let status_icon_slot = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .valign(gtk4::Align::Center)
            .build();
        status_icon_slot.append(&agent_icon(active_inst.kind, 18));

        let status_host_lbl = gtk4::Label::builder()
            .label(&active_inst.name)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let status_detail_lbl = gtk4::Label::builder()
            .label("")
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["dim-label", "connection-detail"])
            .build();
        let status_text_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .build();
        status_text_box.append(&status_host_lbl);
        status_text_box.append(&status_detail_lbl);
        let instance_chevron = gtk4::Image::from_icon_name("pan-down-symbolic");
        let instance_btn_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        instance_btn_box.append(&status_dot);
        instance_btn_box.append(&status_icon_slot);
        instance_btn_box.append(&status_text_box);
        instance_btn_box.append(&instance_chevron);

        let instance_btn = gtk4::Button::builder()
            .child(&instance_btn_box)
            .hexpand(true)
            .tooltip_text(tr(lang, "select_instance"))
            .css_classes(["flat", "instance-btn"])
            .build();

        let prefs_btn = gtk4::Button::builder()
            .icon_name("emblem-system-symbolic")
            .tooltip_text(tr(lang, "settings"))
            .css_classes(["flat"])
            .build();
        status_bar.append(&instance_btn);
        status_bar.append(&prefs_btn);
        sidebar_vbox.append(&status_bar);

        sidebar_toolbar.set_content(Some(&sidebar_vbox));
        sidebar_toolbar.set_vexpand(true);
        let sidebar_shell = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(false)
            .vexpand(true)
            .css_classes(["sidebar-shell"])
            .build();
        sidebar_shell.append(&sidebar_toolbar);
        // ── Content (Chat) ───────────────────────────────────────────────────
        let content_toolbar = adw::ToolbarView::new();
        let content_header = adw::HeaderBar::new();

        let toggle_sidebar_btn = gtk4::Button::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text(format!("{} (F9)", tr(lang, "sidebar")))
            .build();
        content_header.pack_start(&toggle_sidebar_btn);

        let chat_title_lbl = gtk4::Label::builder()
            .label(crate::version::title())
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        content_header.set_title_widget(Some(&chat_title_lbl));
        content_header.add_css_class("chat-header");
        let desktop_title_text = gtk4::Label::builder()
            .label(tr(lang, "new_session"))
            .xalign(0.)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(40)
            .build();
        let title_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        title_row.append(&desktop_title_text);
        title_row.append(&gtk4::Image::from_icon_name("pan-down-symbolic"));
        let desktop_title = gtk4::Button::builder()
            .child(&title_row)
            .css_classes(["flat", "desktop-title"])
            .build();
        content_header.pack_start(&desktop_title);

        let agent_activity_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .build();
        let agent_spinner = gtk4::Spinner::new();
        let agent_status_lbl = gtk4::Label::builder()
            .label("")
            .max_width_chars(17)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        agent_activity_box.append(&agent_spinner);
        agent_activity_box.append(&agent_status_lbl);
        let artifacts_btn = gtk4::Button::from_icon_name("folder-documents-symbolic");
        artifacts_btn.set_tooltip_text(Some(lang.t(
            "Экспорт чата",
            "Export chat",
            "Chat exportieren",
        )));

        let inspector_btn = gtk4::Button::from_icon_name("view-dual-symbolic");
        inspector_btn.set_tooltip_text(Some(inspector::Inspector::label(lang)));
        content_header.pack_end(&inspector_btn);
        let desktop_prefs = gtk4::Button::from_icon_name("emblem-system-symbolic");
        desktop_prefs.set_tooltip_text(Some(tr(lang, "settings")));
        let profiles_btn = gtk4::Button::from_icon_name(desktop::Route::Profiles.icon());
        profiles_btn.set_tooltip_text(Some(desktop::Route::Profiles.label(lang)));
        let chat_find = chat_find::Find::new(lang);
        let chat_outline = chat_find::outline::Outline::new(lang);
        let header_shortcuts = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        let header_wide = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let menu = gtk4::Popover::new();
        let items = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let mut header_items = vec![];
        for original in [
            &chat_find.button,
            &profiles_btn,
            &desktop_prefs,
            &artifacts_btn,
        ] {
            header_wide.append(original);
            let proxy = gtk4::Button::builder()
                .label(original.tooltip_text().as_deref().unwrap_or(""))
                .css_classes(["flat"])
                .build();
            original
                .bind_property("sensitive", &proxy, "sensitive")
                .sync_create()
                .build();
            let original_weak = original.downgrade();
            let pop = menu.downgrade();
            proxy.connect_clicked(move |_| {
                if let Some(menu) = pop.upgrade() {
                    menu.popdown();
                }
                if let Some(original) = original_weak.upgrade() {
                    original.emit_clicked();
                }
            });
            items.append(&proxy);
            header_items.push((original.clone(), proxy));
        }
        menu.set_child(Some(&items));
        let header_more = gtk4::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(lang.t("Действия чата", "Chat actions", "Chat-Aktionen"))
            .popover(&menu)
            .visible(false)
            .build();
        header_shortcuts.append(&header_wide);
        header_shortcuts.append(&header_more);
        content_header.pack_end(&header_shortcuts);
        content_header.pack_end(&agent_activity_box);

        content_toolbar.add_top_bar(&content_header);

        let content_vbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .build();

        let (msg_spacing, max_w) = {
            let st = state.borrow();
            let sp = match st.config.appearance.message_spacing.as_str() {
                "compact" => 8,
                "spacious" => 18,
                _ => 12,
            };
            (sp, st.config.appearance.chat_max_width)
        };

        let messages_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(msg_spacing)
            .margin_start(18)
            .margin_end(18)
            .margin_top(14)
            .margin_bottom(14)
            .css_classes(["chat-messages-box"])
            .build();

        let messages_clamp = adw::Clamp::builder()
            .maximum_size(max_w)
            .child(&messages_box)
            .build();

        let messages_scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&messages_clamp)
            .build();

        let connection_banner_lbl = gtk4::Label::builder()
            .label("")
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let banner_btn = gtk4::Button::builder()
            .label(tr(lang, "retry"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "banner-action"])
            .build();
        let banner_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["connection-banner"])
            .build();
        banner_box.append(&gtk4::Image::from_icon_name("dialog-warning-symbolic"));
        banner_box.append(&connection_banner_lbl);
        banner_box.append(&banner_btn);
        let connection_banner = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(200)
            .reveal_child(false)
            .child(&banner_box)
            .build();

        let update_label = gtk4::Label::builder()
            .label(tr(lang, "update_available"))
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let update_btn = gtk4::Button::builder()
            .label(tr(lang, "update_now"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "banner-action"])
            .build();
        let update_dismiss = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr(lang, "update_later"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        let update_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["connection-banner", "update-banner"])
            .build();
        update_box.append(&gtk4::Image::from_icon_name(
            "software-update-available-symbolic",
        ));
        update_box.append(&update_label);
        update_box.append(&update_btn);
        update_box.append(&update_dismiss);
        let update_banner = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(200)
            .reveal_child(false)
            .child(&update_box)
            .build();
        content_vbox.append(&update_banner);
        content_vbox.append(&connection_banner);
        let opening_banner = adw::Banner::builder()
            .use_markup(false)
            .button_label(tr(lang, "cancel"))
            .revealed(false)
            .build();
        content_vbox.append(&opening_banner);
        let first_submit = first_submit::FirstSubmit::new();
        content_vbox.append(&first_submit.banner);
        let saved_history = saved_history::Strip::new();
        content_vbox.append(&saved_history.root);
        content_vbox.append(&chat_find.root);
        let latest_scroll = latest_scroll::Scroll::new(lang);
        let transcript_overlay = gtk4::Overlay::new();
        transcript_overlay.set_child(Some(&messages_scroll));
        transcript_overlay.add_overlay(&latest_scroll.button);
        transcript_overlay.set_clip_overlay(&latest_scroll.button, true);
        transcript_overlay.add_overlay(&chat_outline.root);
        transcript_overlay.set_measure_overlay(&chat_outline.root, false);
        transcript_overlay.set_clip_overlay(&chat_outline.root, true);
        messages_scroll.set_focusable(true);
        let notices = adw::ToastOverlay::new();
        notices.set_child(Some(&transcript_overlay));
        content_vbox.append(&notices);

        // ── Composer ─────────────────────────────────────────────────────────
        let composer_outer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .margin_start(16)
            .margin_end(16)
            .margin_top(3)
            .margin_bottom(8)
            .build();

        let attachments_strip = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .min_children_per_line(1)
            .max_children_per_line(6)
            .column_spacing(4)
            .row_spacing(2)
            .build();
        let attachment_disclosure = gtk4::Button::builder()
            .halign(gtk4::Align::Start)
            .css_classes(["flat", "caption", "attachment-disclosure"])
            .visible(false)
            .build();
        let attachment_clear = attachment_clear::Clear::new(&attachment_disclosure);
        let attachment_notice = gtk4::Label::builder()
            .xalign(0.)
            .wrap(true)
            .visible(false)
            .css_classes(["caption", "composer-note"])
            .build();
        let attachments_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(100)
            .margin_top(2)
            .margin_start(2)
            .margin_end(2)
            .margin_bottom(2)
            .visible(false)
            .child(&attachments_strip)
            .build();

        let (comp_max_h, show_model, show_timer, show_ctx) = {
            let st = state.borrow();
            (
                st.config.appearance.composer_max_height,
                st.config.appearance.composer_show_model,
                st.config.appearance.composer_show_timer,
                st.config.appearance.composer_show_context,
            )
        };

        let composer_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .css_classes(["composer-box"])
            .build();
        composer_box.append(&attachments_scroll);
        composer_box.append(&attachment_clear.row);
        composer_box.append(&attachment_clear.slot);
        composer_box.append(&attachment_notice);

        let add_menu_btn = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(tr(lang, "add"))
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "circular", "composer-icon-btn"])
            .build();

        let input_view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .accepts_tab(false)
            .hexpand(true)
            .top_margin(7)
            .bottom_margin(7)
            .left_margin(8)
            .right_margin(8)
            .build();
        input_view.update_property(&[gtk4::accessible::Property::Label(composer_focus::label(
            lang,
        ))]);
        // Placeholder is centered in the same 32px input area as the
        // TextView: the 18px line plus symmetric 7px top/bottom margins
        // fills the area, so the label's centered baseline lines up with
        // the first input line (same left inset too).
        let input_placeholder = gtk4::Label::builder()
            .label(tr(lang, "message_placeholder"))
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Center)
            .margin_start(8)
            .css_classes(["composer-placeholder"])
            .can_target(false)
            .build();
        let input_overlay = gtk4::Overlay::new();
        input_overlay.set_child(Some(&input_view));
        input_overlay.add_overlay(&input_placeholder);

        let input_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .min_content_height(32)
            .max_content_height(comp_max_h)
            .hexpand(true)
            .child(&input_overlay)
            .build();

        let model_lbl = gtk4::Label::builder()
            .label(tr(lang, "model"))
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(28)
            .build();
        let model_btn_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .build();
        model_btn_box.append(&model_lbl);
        model_btn_box.append(&gtk4::Image::from_icon_name("pan-down-symbolic"));
        let model_btn = gtk4::Button::builder()
            .child(&model_btn_box)
            .valign(gtk4::Align::Center)
            .tooltip_text(tr(lang, "select_model"))
            .visible(show_model)
            .css_classes(["flat", "model-picker-btn"])
            .build();

        let toolbar_spacer = gtk4::Box::builder().hexpand(true).build();

        let turn_timer_lbl = gtk4::Label::builder()
            .label("")
            .valign(gtk4::Align::Center)
            .visible(false)
            .width_chars(6)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .xalign(0.5)
            .css_classes(["turn-timer-pill"])
            .build();
        let _ = show_timer;

        let context_ring = gtk4::DrawingArea::builder()
            .content_width(24)
            .content_height(24)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .visible(show_ctx)
            .tooltip_text("0%")
            .build();

        let send_btn = gtk4::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text(tr(lang, "send"))
            .valign(gtk4::Align::Center)
            .sensitive(false)
            .css_classes([
                "suggested-action",
                "circular",
                "composer-send-btn",
                "composer-icon-btn",
            ])
            .build();

        // Context ring lives in its own flat button next to the model
        // selector (plus, model, context ring, timer, send). Clicking it
        // opens a popover above with usage details and a Compact action.
        let context_btn = gtk4::Button::builder()
            .child(&context_ring)
            .valign(gtk4::Align::Center)
            .visible(show_ctx)
            .css_classes(["flat", "circular", "composer-icon-btn"])
            .tooltip_text("0%")
            .build();

        let composer_toolbar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(2)
            .css_classes(["composer-toolbar"])
            .build();
        composer_toolbar.append(&add_menu_btn);
        composer_toolbar.append(&model_btn);
        composer_toolbar.append(&context_btn);
        composer_toolbar.append(&turn_timer_lbl);
        composer_toolbar.append(&toolbar_spacer);
        let stop_btn = gtk4::Button::builder()
            .icon_name("media-playback-stop-symbolic")
            .tooltip_text(tr(lang, "stop"))
            .css_classes(["flat", "circular", "composer-icon-btn"])
            .visible(false)
            .build();
        composer_toolbar.append(&stop_btn);
        composer_toolbar.append(&send_btn);

        composer_box.append(&input_scroll);
        composer_box.append(&composer_toolbar);
        let todo_panel = todo_panel::TodoPanel::new(lang);
        let genui_dock = super::genui::dock::GenUiDock::new(lang);
        let workspace_shortcuts = workspace::Strip::new();
        composer_outer.append(&todo_panel.root);
        composer_outer.append(&genui_dock.root);
        composer_outer.append(&workspace_shortcuts.root);
        composer_outer.append(&composer_box);

        let composer_clamp = adw::Clamp::builder()
            .maximum_size(max_w)
            .child(&composer_outer)
            .build();
        content_vbox.append(&composer_clamp);

        let inspector = inspector::Inspector::new();
        let chat_split = adw::OverlaySplitView::builder()
            .sidebar(&inspector.root)
            .content(&content_vbox)
            .sidebar_position(gtk4::PackType::End)
            .pin_sidebar(true)
            .min_sidebar_width(240.)
            .max_sidebar_width(350.)
            .sidebar_width_fraction(0.33)
            .show_sidebar(false)
            .build();
        content_toolbar.set_content(Some(&chat_split));
        content_toolbar.set_hexpand(true);
        content_toolbar.set_vexpand(true);

        let page_stack = gtk4::Stack::builder()
            .hhomogeneous(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        page_stack.add_named(&content_toolbar, Some("chat"));
        // The split view can give a closing sidebar zero width for a frame
        // while changing breakpoints. Clip the pane at its edge instead of
        // squeezing its toolbar and buttons below their minimum allocations.
        let sidebar_clip = gtk4::Viewport::builder()
            .scroll_to_focus(false)
            .child(&sidebar_shell)
            .build();
        let main_shell = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_clip)
            .content(&page_stack)
            .show_sidebar(true)
            .min_sidebar_width(232.)
            .max_sidebar_width(275.)
            .sidebar_width_fraction(0.245)
            .vexpand(true)
            .build();

        let window_body = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let status = desktop::StatusBar::new(lang);
        let narrow_inspector =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 1000sp").unwrap());
        narrow_inspector.add_setter(&chat_split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow_inspector);
        // libadwaita applies the last matching breakpoint.
        let compact =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 760sp").unwrap());
        compact.add_setter(&main_shell, "collapsed", Some(&true.to_value()));
        compact.add_setter(&chat_split, "collapsed", Some(&true.to_value()));
        // The spinner and its tooltip remain available; an arbitrarily long
        // remote tool name must not push Stop or the inspector offscreen.
        compact.add_setter(&agent_status_lbl, "visible", Some(&false.to_value()));
        compact.add_setter(&header_wide, "visible", Some(&false.to_value()));
        compact.add_setter(&header_more, "visible", Some(&true.to_value()));
        status.compact_at(&compact);
        window.add_breakpoint(compact);
        window_body.append(&main_shell);
        window_body.append(&status.root);

        // Hidden onboarding and embedded pages must not set the minimum width of Chat.
        let root_stack = gtk4::Stack::builder()
            .hhomogeneous(false)
            .transition_type(gtk4::StackTransitionType::Crossfade)
            .transition_duration(260)
            .build();

        let stack_for_done = root_stack.clone();
        let state_for_done = state.clone();
        let welcome_view = welcome::build_welcome_view(
            state.clone(),
            ui_tx.clone(),
            Rc::new(move || {
                stack_for_done.set_visible_child_name("main");
            }),
        );
        let _ = state_for_done;

        root_stack.add_named(&welcome_view.root, Some("welcome"));
        root_stack.add_named(&window_body, Some("main"));
        if state.borrow().config.onboarding_completed {
            root_stack.set_visible_child_name("main");
        } else {
            root_stack.set_visible_child_name("welcome");
        }

        window.set_content(Some(&root_stack));

        let inner = Rc::new(MainWindowInner {
            history_serial: Default::default(),
            opening_serial: Default::default(),
            opening: Default::default(),
            opening_guard: Default::default(),
            quick_switch: Default::default(),
            opening_banner,
            saved_history,
            first_submit,
            model_picker: Default::default(),
            chat_find,
            chat_outline,
            code_wrap: Default::default(),
            inline_image: Default::default(),
            draft_key: RefCell::new(None),
            draft_serial: Default::default(),
            attachment_feedback: Default::default(),
            copy_feedback: Default::default(),
            text_scale_feedback: Default::default(),
            draft_reuse: Default::default(),
            input_history: Default::default(),
            drafts: RefCell::new(HashMap::new()),
            close_drafts: Default::default(),
            state: state.clone(),
            ui_tx,
            root_stack: root_stack.clone(),
            notices,
            welcome_view,
            shell: main_shell,
            page_stack,
            inspector,
            todo_panel,
            workspace_shortcuts,
            workspace_pane: Default::default(),
            workspace_dialogs: Default::default(),
            inspector_btn,
            chat_split,
            desktop_title,
            desktop_title_text,
            desktop_prefs,
            header_shortcuts,
            header_more,
            header_items,
            desktop_hide,
            desktop_search,
            classic_status: status_bar,
            profiles_btn,
            artifacts_btn,
            status,
            desktop_nav,
            destination_route: Default::default(),
            nav_entries: Default::default(),
            session_list,
            search_entry,
            status_dot,
            status_icon_slot,
            status_host_lbl,
            status_detail_lbl,
            instance_btn: instance_btn.clone(),
            prefs_btn: prefs_btn.clone(),
            new_session_btn: new_session_btn.clone(),
            skills_btn: skills_btn.clone(),
            tools_btn: tools_btn.clone(),
            search_toggle_btn: search_toggle_btn.clone(),
            toggle_sidebar_btn: toggle_sidebar_btn.clone(),
            banner_btn: banner_btn.clone(),
            add_menu_btn: add_menu_btn.clone(),
            connection_banner,
            connection_banner_lbl,
            update_banner,
            update_label,
            update_btn: update_btn.clone(),
            latest_release: RefCell::new(None),
            update_busy: Cell::new(false),
            chat_title_lbl,
            agent_activity_box,
            agent_spinner,
            agent_status_lbl,
            messages_box,
            messages_clamp,
            messages_scroll,
            latest_scroll,
            attachments_strip,
            attachment_notice,
            attachment_disclosure,
            attachment_clear,
            attachments_expanded: Default::default(),
            attachments_scroll,
            pending_attachments: RefCell::new(Vec::new()),
            input_scroll,
            input_view,
            input_placeholder,
            model_btn: model_btn.clone(),
            model_lbl,
            turn_timer_lbl,
            context_ring: context_ring.clone(),
            context_btn,
            send_btn,
            stop_btn,
            known_msg_keys: RefCell::new(HashSet::new()),
            last_rendered_session: RefCell::new(None),
            streaming_body_box: RefCell::new(None),
            streaming_thinking_label: RefCell::new(None),
            stream_render_at: RefCell::new(None),
            timer_source: RefCell::new(None),
            slash_popover: RefCell::new(None),
            slash_list: RefCell::new(None),
            expanded_cards: new_expanded_cards(),
            step_disclosures: StepDisclosures::default(),
            collapsed_genui: RefCell::new(HashSet::new()),
            genui_dock,
            genui_windows: super::genui::surfaces::GenUiWindowManager::default(),
            prompts: Default::default(),
            last_chat_sig: RefCell::new(String::new()),
            last_sessions_sig: RefCell::new(String::new()),
            context_anim_pct: RefCell::new(0.0),
            context_anim_source: RefCell::new(None),
        });

        let inner_ring = inner.clone();
        context_ring.set_draw_func(move |_, cr, w, h| {
            let pct = (*inner_ring.context_anim_pct.borrow())
                .round()
                .clamp(0.0, 100.0) as u8;
            draw_context_ring(cr, w as f64, h as f64, pct);
        });

        let mw = Self {
            window,
            inner: inner.clone(),
        };

        let weak = Rc::downgrade(&mw.inner);
        let win = mw.window.downgrade();
        mw.inner.opening_banner.connect_button_clicked(move |_| {
            if let (Some(inner), Some(window)) = (weak.upgrade(), win.upgrade()) {
                let w = MainWindow { inner, window };
                w.cancel_opening();
                w.inner.input_view.grab_focus();
            }
        });
        let weak = Rc::downgrade(&mw.inner);
        let win = mw.window.downgrade();
        mw.inner.attachment_disclosure.connect_clicked(move |_| {
            if let (Some(inner), Some(window)) = (weak.upgrade(), win.upgrade()) {
                inner
                    .attachments_expanded
                    .set(!inner.attachments_expanded.get());
                MainWindow { inner, window }.refresh_attachments_strip();
            }
        });
        let style = adw::StyleManager::default();
        let weak = mw.window.downgrade();
        let update_theme = move |style: &adw::StyleManager| {
            if let Some(window) = weak.upgrade() {
                if style.is_dark() {
                    window.add_css_class("dark-shell");
                } else {
                    window.remove_css_class("dark-shell");
                }
            }
        };
        update_theme(&style);
        style.connect_dark_notify(update_theme);
        let m = mw.clone();
        mw.inner
            .desktop_hide
            .connect_clicked(move |_| m.toggle_sidebar());
        let target = mw.inner.prefs_btn.downgrade();
        mw.inner.desktop_prefs.connect_clicked(move |_| {
            if let Some(b) = target.upgrade() {
                b.emit_clicked();
            }
        });
        let m = mw.clone();
        mw.inner
            .desktop_title
            .connect_clicked(move |b| m.active_menu(b));
        let m = mw.clone();
        mw.inner.desktop_search.connect_clicked(move |_| {
            let toggle = &m.inner.search_toggle_btn;
            toggle.set_active(!toggle.is_active());
            if toggle.is_active() {
                m.inner.search_entry.grab_focus();
            } else {
                m.inner.desktop_search.grab_focus();
            }
        });
        let selector = mw.inner.search_entry.downgrade();
        mw.inner.search_toggle_btn.connect_toggled(move |b| {
            if !b.is_active() {
                if let Some(entry) = selector.upgrade() {
                    entry.set_text("");
                }
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.shell.connect_show_sidebar_notify(move |s| {
            if let Some(inner) = weak.upgrade() {
                inner
                    .toggle_sidebar_btn
                    .set_visible(!inner.desktop_nav.is_visible() || !s.shows_sidebar());
            }
        });
        let weak = mw.window.downgrade();
        let state = mw.inner.state.clone();
        mw.inner.artifacts_btn.connect_clicked(move |_| {
            let Some(parent) = weak.upgrade() else { return };
            let st = state.borrow();
            let messages = st
                .main_session_id
                .as_ref()
                .and_then(|id| st.live_sessions.get(id))
                .map(|session| session.messages.as_slice())
                .unwrap_or_default();
            super::artifacts::show(&parent, resolve_lang(&st.config.language), messages);
        });
        let m = mw.clone();
        mw.inner
            .profiles_btn
            .connect_clicked(move |_| desktop::Route::Profiles.open(&m));
        mw.inner.inspector.bind(&mw);
        mw.inner.workspace_shortcuts.bind(&mw);
        // The narrow layout has a single drawer; one overlay may not trap the
        // close affordance or keyboard focus behind the other.
        let other = mw.inner.chat_split.downgrade();
        mw.inner.shell.connect_show_sidebar_notify(move |s| {
            if s.is_collapsed() && s.shows_sidebar() {
                if let Some(right) = other.upgrade() {
                    right.set_show_sidebar(false);
                }
            }
        });
        let left = mw.inner.shell.downgrade();
        mw.inner.chat_split.connect_show_sidebar_notify(move |s| {
            if s.is_collapsed() && s.shows_sidebar() {
                if let Some(left) = left.upgrade().filter(|l| l.is_collapsed()) {
                    left.set_show_sidebar(false);
                }
            }
        });
        let weak = Rc::downgrade(&mw.inner);
        mw.inner
            .chat_split
            .connect_show_sidebar_notify(move |split| {
                if !split.shows_sidebar() {
                    if let Some(inner) = weak.upgrade() {
                        inner.workspace_pane.replace(None);
                        inner.inspector.show_overview();
                    }
                }
            });
        let esc = gtk4::EventControllerKey::new();
        esc.set_name(Some("main-chat-keys"));
        esc.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let m = mw.clone();
        esc.connect_key_pressed(move |_, key, code, mods| {
            if m.draft_close_key_pressed(key, code) {
                return glib::Propagation::Stop;
            }
            if let Some(result) = m.outline_key_pressed(key, code, mods) {
                return result;
            }
            if key != gdk::Key::Escape || m.window.visible_dialog().is_some() {
                return glib::Propagation::Proceed;
            }
            if m.close_model_popover()
                || m.close_focused_chat_find()
                || m.cancel_focused_attachment_clear()
            {
                return glib::Propagation::Stop;
            }
            if m.inner.search_toggle_btn.is_active()
                && m.inner.shell.shows_sidebar()
                && gtk4::prelude::GtkWindowExt::focus(&m.window).is_some_and(|w| {
                    w == *m.inner.search_entry.upcast_ref::<gtk4::Widget>()
                        || w.is_ancestor(&m.inner.search_entry)
                })
            {
                m.inner.search_toggle_btn.set_active(false);
                if m.inner.desktop_search.is_visible() {
                    m.inner.desktop_search.grab_focus();
                } else {
                    m.inner.search_toggle_btn.grab_focus();
                }
                return glib::Propagation::Stop;
            }
            let workspace_focused = m.inner.workspace_pane.borrow().is_some()
                && gtk4::prelude::GtkWindowExt::focus(&m.window)
                    .is_some_and(|w| w.is_ancestor(&m.inner.inspector.root));
            if m.inner.chat_split.shows_sidebar()
                && (m.inner.chat_split.is_collapsed() || workspace_focused)
            {
                m.close_inspector();
                return glib::Propagation::Stop;
            }
            if m.inner.shell.is_collapsed() && m.inner.shell.shows_sidebar() {
                m.inner.shell.set_show_sidebar(false);
                m.inner.toggle_sidebar_btn.grab_focus();
                return glib::Propagation::Stop;
            }
            if m.close_focused_saved_history() || collapse_focused_tool(&m.inner.messages_box) {
                return glib::Propagation::Stop;
            }
            if m.inner.opening.get().is_some() {
                m.cancel_opening();
                m.inner.input_view.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        let m = mw.clone();
        esc.connect_key_released(move |_, key, code, _| {
            m.draft_close_key_released(code);
            m.outline_key_released(key, code);
        });
        shortcuts::bind(&mw, &esc);
        mw.window.add_controller(esc);
        let m = mw.clone();
        mw.inner.inspector_btn.connect_clicked(move |_| {
            let show = !m.inner.chat_split.shows_sidebar();
            if show {
                m.inner.inspector.update(&m);
                m.inner.chat_split.set_show_sidebar(true);
            } else {
                m.close_inspector();
            }
        });
        let bar = &mw.inner.status;
        bar.bind(&mw);
        bar.translate(lang);
        let m = mw.clone();
        bar.palette
            .connect_clicked(move |_| m.open_command_palette());
        let m = mw.clone();
        bar.host
            .connect_clicked(move |b| m.open_instance_popover(b));
        let m = mw.clone();
        bar.usage
            .connect_clicked(move |b| m.open_context_popover(b));
        let m = mw.clone();
        bar.model.connect_clicked(move |b| m.open_model_popover(b));
        let mw_stack = mw.clone();
        root_stack.connect_visible_child_name_notify(move |stk| {
            if stk.visible_child_name().as_deref() == Some("main") {
                mw_stack.refresh_connection();
                mw_stack.refresh_appearance();
            }
        });

        let mw_update = mw.clone();
        update_btn.connect_clicked(move |_| mw_update.install_update());
        let mw_dismiss = mw.clone();
        update_dismiss.connect_clicked(move |_| {
            mw_dismiss.inner.update_banner.set_reveal_child(false);
        });

        let mw_banner = mw.clone();
        banner_btn.connect_clicked(move |_| {
            let cfg = mw_banner.inner.state.borrow().config.clone();
            let _ = mw_banner
                .inner
                .ui_tx
                .send_blocking(UiCommand::Reconnect(cfg));
        });

        mw.inner.attachment_clear.bind(&mw);
        mw.inner.saved_history.bind(&mw);
        mw.inner.first_submit.bind(&mw);
        mw.inner.model_picker.bind(&mw);
        mw.inner.chat_find.bind(&mw);
        mw.inner.chat_outline.bind(&mw);
        mw.inner.latest_scroll.bind(&mw);
        mw.inner.close_drafts.bind(&mw);
        mw.window.connect_destroy(crate::ui::keep_awake::release);
        if app.lookup_action("focus-session").is_none() {
            let focus_action =
                gio::SimpleAction::new("focus-session", Some(glib::VariantTy::STRING));
            let weak_inner = Rc::downgrade(&inner);
            let weak_window = mw.window.downgrade();
            focus_action.connect_activate(move |_, param| {
                if let (Some(inner), Some(window)) = (weak_inner.upgrade(), weak_window.upgrade()) {
                    let mw = MainWindow { inner, window };
                    mw.present();
                    if let Some(sid) = param.and_then(|v| v.str()) {
                        if !sid.is_empty() {
                            mw.select_history(sid);
                        }
                    }
                }
            });
            app.add_action(&focus_action);
        }
        let weak_state = Rc::downgrade(&inner.state);
        mw.window.connect_is_active_notify(move |win| {
            if win.is_active() {
                if let Some(st) = weak_state.upgrade() {
                    crate::ui::notifications::clear_for_active(win, &st.borrow());
                }
            }
        });
        mw.connect_signals(
            &new_session_btn,
            &skills_btn,
            &tools_btn,
            &toggle_sidebar_btn,
            &instance_btn,
            &prefs_btn,
            &add_menu_btn,
            &model_btn,
        );

        // F9 toggles the sidebar, matching the GNOME convention.
        let mw_f9 = mw.clone();
        let shortcut = gtk4::ShortcutController::new();
        shortcut.set_scope(gtk4::ShortcutScope::Global);
        shortcut.add_shortcut(gtk4::Shortcut::new(
            gtk4::ShortcutTrigger::parse_string("F9"),
            Some(gtk4::CallbackAction::new(move |_, _| {
                if !shortcuts::visible(&mw_f9.window) {
                    mw_f9.toggle_sidebar();
                }
                glib::Propagation::Stop
            })),
        ));
        for trigger in ["<Control><Shift>n", "<Control><Shift>Cyrillic_TE"] {
            let weak_inner = Rc::downgrade(&inner);
            let weak_window = mw.window.downgrade();
            shortcut.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(trigger),
                Some(gtk4::CallbackAction::new(move |_, _| {
                    if let (Some(inner), Some(window)) =
                        (weak_inner.upgrade(), weak_window.upgrade())
                    {
                        let mw = MainWindow { window, inner };
                        if !shortcuts::visible(&mw.window) {
                            if let Err(e) = mw.new_window(None, None) {
                                mw.show_error(&e);
                            }
                        }
                    }
                    glib::Propagation::Stop
                })),
            ));
        }
        for trigger in ["<Control>f", "<Control>Cyrillic_a"] {
            let weak_inner = Rc::downgrade(&inner);
            let weak_window = mw.window.downgrade();
            shortcut.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(trigger),
                Some(gtk4::CallbackAction::new(move |_, _| {
                    if let (Some(inner), Some(window)) =
                        (weak_inner.upgrade(), weak_window.upgrade())
                    {
                        let mw = MainWindow { window, inner };
                        let popup = gtk4::prelude::GtkWindowExt::focus(&mw.window)
                            .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some());
                        if mw.window.is_active() && !popup {
                            if mw.open_chat_find() {
                                return glib::Propagation::Stop;
                            }
                            if mw.window.visible_dialog().is_none()
                                && mw.inner.root_stack.visible_child_name().as_deref()
                                    == Some("main")
                            {
                                mw.inner.shell.set_show_sidebar(true);
                                mw.inner.search_toggle_btn.set_active(true);
                                mw.inner.search_entry.grab_focus();
                                return glib::Propagation::Stop;
                            }
                        }
                    }
                    glib::Propagation::Proceed
                })),
            ));
        }
        for (triggers, step) in [
            (
                ["<Control>plus", "<Control>equal", "<Control>KP_Add"].as_slice(),
                text_scale::Step::Increase,
            ),
            (
                ["<Control>minus", "<Control>KP_Subtract"].as_slice(),
                text_scale::Step::Decrease,
            ),
            (
                ["<Control>0", "<Control>KP_0"].as_slice(),
                text_scale::Step::Reset,
            ),
        ] {
            for trigger in triggers {
                let weak_inner = Rc::downgrade(&inner);
                let weak_window = mw.window.downgrade();
                shortcut.add_shortcut(gtk4::Shortcut::new(
                    gtk4::ShortcutTrigger::parse_string(trigger),
                    Some(gtk4::CallbackAction::new(move |_, _| {
                        if let (Some(inner), Some(window)) =
                            (weak_inner.upgrade(), weak_window.upgrade())
                        {
                            let mw = MainWindow { window, inner };
                            let popup =
                                gtk4::prelude::GtkWindowExt::focus(&mw.window).is_some_and(|w| {
                                    w.ancestor(gtk4::Popover::static_type()).is_some()
                                });
                            if mw.window.is_active() && !popup && mw.step_text_scale(step) {
                                return glib::Propagation::Stop;
                            }
                        }
                        glib::Propagation::Proceed
                    })),
                ));
            }
        }
        for trigger in ["<Control><Shift>c", "<Control><Shift>Cyrillic_ES"] {
            let weak_inner = Rc::downgrade(&inner);
            let weak_window = mw.window.downgrade();
            shortcut.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(trigger),
                Some(gtk4::CallbackAction::new(move |_, _| {
                    if let (Some(inner), Some(window)) =
                        (weak_inner.upgrade(), weak_window.upgrade())
                    {
                        let mw = MainWindow { window, inner };
                        let popup = gtk4::prelude::GtkWindowExt::focus(&mw.window)
                            .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some());
                        if mw.window.is_active()
                            && !popup
                            && mw.inner.root_stack.visible_child_name().as_deref() == Some("main")
                            && mw.inner.page_stack.visible_child_name().as_deref() == Some("chat")
                            && mw.copy_last_reply()
                        {
                            return glib::Propagation::Stop;
                        }
                    }
                    glib::Propagation::Proceed
                })),
            ));
        }
        for trigger in ["<Control>comma", "<Control>Cyrillic_be"] {
            let weak_inner = Rc::downgrade(&inner);
            let weak_window = mw.window.downgrade();
            shortcut.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(trigger),
                Some(gtk4::CallbackAction::new(move |_, _| {
                    if let (Some(inner), Some(window)) =
                        (weak_inner.upgrade(), weak_window.upgrade())
                    {
                        let mw = MainWindow { window, inner };
                        let popup = gtk4::prelude::GtkWindowExt::focus(&mw.window)
                            .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some());
                        if mw.window.is_active()
                            && !popup
                            && mw.window.visible_dialog().is_none()
                            && mw.inner.root_stack.visible_child_name().as_deref() == Some("main")
                        {
                            mw.inner.prefs_btn.emit_clicked();
                            return glib::Propagation::Stop;
                        }
                    }
                    glib::Propagation::Proceed
                })),
            ));
        }
        mw.window.add_controller(shortcut);

        let palette_shortcut = gtk4::ShortcutController::new();
        palette_shortcut.set_scope(gtk4::ShortcutScope::Global);
        for trigger in ["<Control>k", "<Control>Cyrillic_el"] {
            let weak_inner = Rc::downgrade(&inner);
            let weak_window = mw.window.downgrade();
            palette_shortcut.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(trigger),
                Some(gtk4::CallbackAction::new(move |_, _| {
                    if let (Some(inner), Some(window)) =
                        (weak_inner.upgrade(), weak_window.upgrade())
                    {
                        MainWindow { window, inner }.open_command_palette();
                    }
                    glib::Propagation::Stop
                })),
            ));
        }
        for trigger in ["<Control>p", "<Control>Cyrillic_ze"] {
            let weak_inner = Rc::downgrade(&inner);
            let weak_window = mw.window.downgrade();
            palette_shortcut.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(trigger),
                Some(gtk4::CallbackAction::new(move |_, _| {
                    if let (Some(inner), Some(window)) =
                        (weak_inner.upgrade(), weak_window.upgrade())
                    {
                        if window.is_active()
                            && (MainWindow { window, inner }).open_quick_switch(None)
                        {
                            return glib::Propagation::Stop;
                        }
                    }
                    glib::Propagation::Proceed
                })),
            ));
        }
        mw.window.add_controller(palette_shortcut);

        let weak_inner = Rc::downgrade(&inner);
        let weak_window = mw.window.downgrade();
        crate::i18n::register_retranslator(Rc::new(move || {
            if let (Some(inner), Some(window)) = (weak_inner.upgrade(), weak_window.upgrade()) {
                let mw = MainWindow { window, inner };
                mw.retranslate();
            }
        }));

        mw.refresh_appearance();
        mw.refresh_chat();
        let mw_updates = mw.clone();
        glib::timeout_add_seconds_local_once(6, move || mw_updates.check_updates(false));
        mw
    }

    /// Re-apply localized strings to all persistent widgets and rebuild the
    /// dynamic views (sidebar, chat, status) after a language switch.
    pub fn retranslate(&self) {
        self.refresh_appearance();
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        self.inner.status.translate(lang);
        self.refresh_attachments_strip();
        self.inner
            .opening_banner
            .set_button_label(Some(tr(lang, "cancel")));
        self.inner.header_more.set_tooltip_text(Some(lang.t(
            "Действия чата",
            "Chat actions",
            "Chat-Aktionen",
        )));
        self.inner
            .profiles_btn
            .set_tooltip_text(Some(desktop::Route::Profiles.label(lang)));
        self.inner
            .artifacts_btn
            .set_tooltip_text(Some(tr(lang, "export_chat")));
        self.inner
            .inspector_btn
            .set_tooltip_text(Some(inspector::Inspector::label(lang)));
        for (original, proxy) in &self.inner.header_items {
            proxy.set_label(original.tooltip_text().as_deref().unwrap_or(""));
        }
        self.inner.inspector.update(self);
        self.refresh_todos();
        self.inner
            .new_session_btn
            .set_tooltip_text(Some(tr(lang, "new_session")));
        self.inner
            .skills_btn
            .set_tooltip_text(Some(tr(lang, "skills")));
        self.inner
            .tools_btn
            .set_tooltip_text(Some(tr(lang, "tools")));
        self.inner
            .search_toggle_btn
            .set_tooltip_text(Some(tr(lang, "search")));
        self.inner
            .search_entry
            .set_placeholder_text(Some(tr(lang, "search_placeholder")));
        self.inner
            .instance_btn
            .set_tooltip_text(Some(tr(lang, "select_instance")));
        self.inner
            .prefs_btn
            .set_tooltip_text(Some(tr(lang, "settings")));
        self.inner
            .toggle_sidebar_btn
            .set_tooltip_text(Some(&format!("{} (F9)", tr(lang, "sidebar"))));
        self.inner.banner_btn.set_label(tr(lang, "retry"));
        self.inner
            .add_menu_btn
            .set_tooltip_text(Some(tr(lang, "add")));
        self.inner
            .input_placeholder
            .set_label(tr(lang, "message_placeholder"));
        self.inner
            .input_view
            .update_property(&[gtk4::accessible::Property::Label(composer_focus::label(
                lang,
            ))]);
        self.inner
            .model_btn
            .set_tooltip_text(Some(tr(lang, "select_model")));
        self.translate_chat_find(lang);
        self.translate_chat_outline(lang);
        self.inner.latest_scroll.translate(lang);
        *self.inner.last_chat_sig.borrow_mut() = String::new();
        *self.inner.last_sessions_sig.borrow_mut() = String::new();
        self.refresh_connection();
        self.refresh_model_selector();
        self.refresh_sessions();
        self.refresh_chat();
    }

    pub fn toggle_sidebar(&self) {
        self.inner
            .shell
            .set_show_sidebar(!self.inner.shell.shows_sidebar());
    }

    pub fn refresh_welcome_icons(&self) {
        self.inner.welcome_view.refresh_icons();
    }

    pub fn refresh_model_selector(&self) {
        self.refresh_model_picker();
        let draft = self.draft_model_label();
        let st = self.inner.state.borrow();
        let lang = resolve_lang(&st.config.language);
        let default = matches!(draft, Some(None));
        let (provider, model) = match &draft {
            Some(Some(choice)) => (choice.provider.as_str(), choice.model.as_str()),
            // Only the active catalogue can describe the profile default.
            // Never project a previous connection's model onto a new draft.
            Some(None) => match &st.model_catalogue {
                crate::state::ModelCatalogue::Ready(c) => {
                    (c.preferred.provider.as_str(), c.preferred.model.as_str())
                }
                _ => ("", ""),
            },
            None => st.chat_model(),
        };
        let label = if !model.is_empty() {
            model
        } else if default {
            first_submit::model_default(lang)
        } else {
            tr(lang, "model")
        };
        let mut details = if provider.is_empty() || model.is_empty() {
            label.to_owned()
        } else {
            format!("{provider} · {model}")
        };
        if default && !model.is_empty() {
            details = format!("{} · {details}", first_submit::model_default(lang));
        }
        let label = if let Some(alias) = st.model_alias(provider, model) {
            details = format!("{alias} · {details}");
            alias
        } else {
            label
        };
        let tooltip = if self.model_pick_pending() {
            format!("{details}\n{}", model_picker::pending_text(lang))
        } else {
            format!("{} · {details}", tr(lang, "select_model"))
        };
        self.inner.model_lbl.set_label(label);
        self.inner.status.model_label.set_label(label);
        for button in [&self.inner.model_btn, &self.inner.status.model] {
            button.set_tooltip_text(Some(&tooltip));
            button.update_property(&[gtk4::accessible::Property::Label(&tooltip)]);
        }
    }

    pub(super) fn lang(&self) -> crate::i18n::ResolvedLang {
        resolve_lang(&self.inner.state.borrow().config.language)
    }

    pub(super) fn state(&self) -> &Rc<RefCell<AppState>> {
        &self.inner.state
    }

    pub(super) fn active_id(&self) -> Option<String> {
        self.state().borrow().main_session_id.clone()
    }

    pub(super) fn refresh_agents_count(&self) {
        let st = self.state().borrow();
        let count = st
            .main_session_id
            .as_ref()
            .and_then(|id| st.rosters.get(id))
            .map(|r| r.agents.iter().filter(|a| a.active()).count())
            .unwrap_or_default();
        self.inner
            .status
            .agent_count(resolve_lang(&st.config.language), count);
    }

    pub(super) fn api(&self) -> Option<crate::desktop_api::Api> {
        let st = self.inner.state.borrow();
        st.desktop_api
            .clone()
            .filter(|api| api.is_active() && st.connection == ConnectionStatus::Connected)
    }

    pub(super) fn workspace(&self) -> (String, String, String) {
        let st = self.inner.state.borrow();
        let Some(chat) = st
            .main_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id))
        else {
            return (String::new(), String::new(), String::new());
        };
        let cwd = chat.info["cwd"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                st.sessions
                    .iter()
                    .find(|row| row.stored_id == chat.stored_id)
                    .map(|row| row.cwd.as_str())
            })
            .unwrap_or_default();
        let backend = chat.info["terminal_backend"].as_str().unwrap_or_default();
        (cwd.to_string(), chat.stored_id.clone(), backend.to_string())
    }

    pub(super) fn voice_scope_is_current(
        &self,
        source: &crate::desktop_api::Api,
        session: Option<&str>,
    ) -> bool {
        self.active_id().as_deref() == session
            && self
                .api()
                .is_some_and(|api| api.same_connection(source) && api.profile == source.profile)
    }

    pub(super) fn insert_voice_draft(
        &self,
        source: &crate::desktop_api::Api,
        session: Option<&str>,
        text: &str,
    ) -> bool {
        if self.inner.opening.get().is_some() || !self.voice_scope_is_current(source, session) {
            return false;
        }
        self.return_to_chat();
        self.inner.input_view.buffer().insert_at_cursor(text);
        true
    }

    pub(super) fn uses_desktop_shell(&self) -> bool {
        self.inner.state.borrow().config.appearance.ui_style != "classic"
    }

    pub(super) fn show_destination(&self, surface: &impl IsA<gtk4::Widget>) {
        self.cancel_opening();
        self.return_to_chat();
        self.inner
            .page_stack
            .add_named(surface, Some("destination"));
        self.inner.page_stack.set_visible_child(surface);
        if self.inner.shell.is_collapsed() {
            self.inner.shell.set_show_sidebar(false);
        }
    }

    pub(super) fn close_destination(&self, surface: &impl IsA<gtk4::Widget>) {
        if self.inner.page_stack.child_by_name("destination").as_ref() == Some(surface.as_ref()) {
            self.return_to_chat();
        }
    }

    pub(super) fn set_destination_route(&self, route: Option<desktop::Route>) {
        self.inner.destination_route.set(route);
        for (r, b) in self.inner.nav_entries.borrow().iter() {
            if Some(*r) == route {
                b.add_css_class("current-destination");
            } else {
                b.remove_css_class("current-destination");
            }
            b.update_state(&[gtk4::accessible::State::Selected(Some(Some(*r) == route))]);
        }
    }

    fn return_to_chat(&self) {
        self.set_destination_route(None);
        if let Some(old) = self.inner.page_stack.child_by_name("destination") {
            self.inner.page_stack.set_visible_child_name("chat");
            self.inner.page_stack.remove(&old);
        }
    }

    pub(super) fn resume_from(&self, source: &crate::desktop_api::Api, id: &str) -> bool {
        if id.is_empty()
            || !self
                .api()
                .is_some_and(|api| api.same_connection(source) && api.profile == source.profile)
        {
            return false;
        }
        let result = self.request_history(id);
        if result {
            self.return_to_chat();
        }
        result
    }

    pub fn present(&self) {
        self.window.present();
        if self.inner.state.borrow().config.onboarding_completed {
            self.inner.root_stack.set_visible_child_name("main");
            self.inner.input_view.grab_focus();
        } else {
            self.inner.welcome_view.reset_to_start();
            self.inner.root_stack.set_visible_child_name("welcome");
        }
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

    #[allow(clippy::too_many_arguments)]
    fn connect_signals(
        &self,
        new_session_btn: &gtk4::Button,
        skills_btn: &gtk4::Button,
        tools_btn: &gtk4::Button,
        toggle_sidebar_btn: &gtk4::Button,
        instance_btn: &gtk4::Button,
        prefs_btn: &gtk4::Button,
        add_menu_btn: &gtk4::Button,
        model_btn: &gtk4::Button,
    ) {
        let mw_side = self.clone();
        toggle_sidebar_btn.connect_clicked(move |_| {
            mw_side.toggle_sidebar();
        });

        let mw_sk = self.clone();
        skills_btn.connect_clicked(move |_| {
            skills::open_skills_manager(
                &mw_sk.window,
                mw_sk.inner.state.clone(),
                mw_sk.inner.ui_tx.clone(),
            );
        });

        // Tools button opens a "+"-style menu: MCP manager, skills,
        // agent tools, plugins, context compact, screenshot.
        let mw_tl = self.clone();
        tools_btn.connect_clicked(move |btn| {
            let anchor = if btn.is_mapped() {
                btn
            } else {
                &mw_tl.inner.desktop_title
            };
            mw_tl.open_tools_menu(anchor);
        });

        let mw_mod = self.clone();
        model_btn.connect_clicked(move |btn| {
            let anchor = if btn.is_mapped() {
                btn
            } else if mw_mod.inner.status.model.is_mapped() {
                &mw_mod.inner.status.model
            } else {
                &mw_mod.inner.add_menu_btn
            };
            mw_mod.open_model_popover(anchor);
        });

        let mw_ctx = self.clone();
        self.inner.context_btn.connect_clicked(move |btn| {
            mw_ctx.open_context_popover(btn);
        });

        let mw_inst = self.clone();
        instance_btn.connect_clicked(move |btn| {
            let anchor = if btn.is_mapped() {
                btn
            } else if mw_inst.inner.status.host.is_mapped() {
                &mw_inst.inner.status.host
            } else {
                &mw_inst.inner.toggle_sidebar_btn
            };
            mw_inst.open_instance_popover(anchor);
        });

        let tx_new = self.inner.ui_tx.clone();
        let new_chat = self.clone();
        new_session_btn.connect_clicked(move |_| {
            if new_chat.state().borrow().config.active_instance().kind == AgentKind::Hermes {
                new_chat.start_local_new_chat();
            } else {
                new_chat.cancel_opening();
                new_chat.return_to_chat();
                let _ = tx_new.send_blocking(UiCommand::CreateSession {
                    for_spotlight: false,
                });
            }
        });

        let mw_prefs = self.clone();
        prefs_btn.connect_clicked(move |_| {
            let inner = Rc::downgrade(&mw_prefs.inner);
            let win = mw_prefs.window.downgrade();
            preferences::open_preferences(
                &mw_prefs.window,
                mw_prefs.inner.state.clone(),
                mw_prefs.inner.ui_tx.clone(),
                Rc::new(move || {
                    if let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) {
                        MainWindow { inner, window }.refresh_chat();
                    }
                }),
            );
        });

        // Search filter
        let mw_search = self.clone();
        self.inner.search_entry.connect_search_changed(move |_| {
            mw_search.refresh_sessions();
        });

        // Session list selection
        let mw_sel = self.clone();
        self.inner
            .session_list
            .connect_row_activated(move |_, row| {
                if row.has_css_class("session-row") {
                    mw_sel.select_history(row.widget_name().as_str());
                }
            });

        // Placeholder visibility, send-button state (steer vs stop), slash popup
        let buf = self.inner.input_view.buffer();
        let ph = self.inner.input_placeholder.clone();
        buf.connect_changed(move |b| {
            ph.set_visible(b.char_count() == 0);
        });
        let mw_buf = self.clone();
        buf.connect_changed(move |b| {
            let edit = &mw_buf.inner.draft_reuse.edit;
            edit.set(edit.get().wrapping_add(1));
            mw_buf.reset_input_history();
            let generating = mw_buf.is_current_generating();
            mw_buf.update_send_button(generating);
            mw_buf.refresh_model_picker();
            mw_buf.refresh_slash_popover();
            mw_buf.refresh_draft_reuse_selection(b);
            mw_buf.sync_draft_title();
        });
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        buf.connect_mark_set(move |b, _, mark| {
            if mark == &b.get_insert() || mark == &b.selection_bound() {
                if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                    MainWindow { inner, window }.refresh_draft_reuse_selection(b);
                }
            }
        });

        // Leaving the composer dismisses the slash popup.
        let focus_ctrl = gtk4::EventControllerFocus::new();
        let mw_focus = self.clone();
        focus_ctrl.connect_is_focus_notify(move |ctrl| {
            if !ctrl.contains_focus() {
                // Defer: a click on a slash row moves focus into the
                // popover first; only hide once focus has settled outside
                // both the composer and the popover.
                let mw_idle = mw_focus.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                    if !mw_idle.inner.input_view.has_focus() {
                        mw_idle.hide_slash_popover();
                    }
                });
            }
        });
        self.inner.input_view.add_controller(focus_ctrl);

        // Keyboard controller for composer (Enter send, Shift+Enter newline, Esc interrupt, Ctrl+V image)
        let key_ctrl = gtk4::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let mw_key = self.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            // Slash-command popup navigation takes priority over send.
            if mw_key.slash_popover_visible() {
                match key {
                    gdk::Key::Down => {
                        mw_key.move_slash_selection(1);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Up => {
                        mw_key.move_slash_selection(-1);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Page_Down => {
                        mw_key.move_slash_selection(6);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Page_Up => {
                        mw_key.move_slash_selection(-6);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab => {
                        mw_key.activate_selected_slash();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Escape => {
                        mw_key.hide_slash_popover();
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }
            if mw_key.handle_input_history_key(key, mods) {
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
                if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                    return glib::Propagation::Proceed;
                }
                mw_key.composer_return();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape {
                let buf = mw_key.inner.input_view.buffer();
                let empty = buf.char_count() == 0;
                let is_gen = mw_key.is_current_generating();
                if is_gen && empty {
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
                    clipboard.read_texture_async(None::<&gio::Cancellable>, move |res| {
                        if let Ok(Some(tex)) = res {
                            let png_bytes = tex.save_to_png_bytes();
                            let slice = png_bytes.as_ref();
                            let b64 = base64::engine::general_purpose::STANDARD.encode(slice);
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
                    });
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        self.inner.input_view.add_controller(key_ctrl);

        // Drag and Drop support on composer
        let drop_target = gtk4::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        let mw_drop = self.clone();
        drop_target.connect_drop(move |_, val, _, _| mw_drop.single_file_drop(val));
        self.inner.input_view.add_controller(drop_target);

        // Send/Stop button
        let mw_send = self.clone();
        let stop_mw = self.clone();
        self.inner.stop_btn.connect_clicked(move |_| {
            if stop_mw.is_current_generating()
                && stop_mw.inner.state.borrow().connection == ConnectionStatus::Connected
            {
                stop_mw.interrupt_current();
            }
        });
        self.inner.send_btn.connect_clicked(move |_| {
            mw_send.send_or_stop();
        });

        // + Attach / Screenshot menu popover
        let mw_menu = self.clone();
        add_menu_btn.connect_clicked(move |btn| {
            let lang = mw_menu.lang();
            let pop = gtk4::Popover::new();
            pop.set_parent(btn);
            pop.connect_closed(|p| {
                if p.parent().is_some() {
                    p.unparent();
                }
            });

            let menu_box = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(4)
                .margin_start(6)
                .margin_end(6)
                .margin_top(6)
                .margin_bottom(6)
                .build();

            let shot_row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(8)
                .build();
            shot_row.append(&gtk4::Image::from_icon_name("camera-photo-symbolic"));
            shot_row.append(&gtk4::Label::new(Some(tr(lang, "screenshot"))));
            let shot_btn = gtk4::Button::builder()
                .child(&shot_row)
                .css_classes(["flat"])
                .build();

            let file_row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(8)
                .build();
            file_row.append(&gtk4::Image::from_icon_name("document-open-symbolic"));
            file_row.append(&gtk4::Label::new(Some(tr(lang, "files"))));
            let file_btn = gtk4::Button::builder()
                .child(&file_row)
                .css_classes(["flat"])
                .build();

            let pop_s = pop.downgrade();
            let mw_shot = mw_menu.clone();
            shot_btn.connect_clicked(move |_| {
                if let Some(p) = pop_s.upgrade() {
                    p.popdown();
                }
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
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(140),
                        move || {
                            let _ = tx.send_blocking(UiCommand::CaptureScreenshot {
                                target: CaptureTarget::MainWindow,
                                max_width: max_w,
                                jpeg_quality: quality,
                            });
                        },
                    );
                } else {
                    let _ = mw_shot
                        .inner
                        .ui_tx
                        .send_blocking(UiCommand::CaptureScreenshot {
                            target: CaptureTarget::MainWindow,
                            max_width: max_w,
                            jpeg_quality: quality,
                        });
                }
            });

            let pop_f = pop.downgrade();
            let mw_attach = mw_menu.clone();
            file_btn.connect_clicked(move |_| {
                if let Some(p) = pop_f.upgrade() {
                    p.popdown();
                }
                mw_attach.pick_local_attachment();
            });

            menu_box.append(&shot_btn);
            menu_box.append(&file_btn);
            pop.set_child(Some(&menu_box));
            pop.popup();
        });
    }

    pub fn add_attachment(&self, att: Attachment) {
        self.inner.pending_attachments.borrow_mut().push(att);
        self.refresh_attachments_strip();
        self.update_send_button(self.is_current_generating());
    }

    fn add_attachments(&self, batch: Vec<Attachment>) {
        self.inner.pending_attachments.borrow_mut().extend(batch);
        self.refresh_attachments_strip();
        self.update_send_button(self.is_current_generating());
    }

    fn refresh_attachments_strip(&self) {
        let strip = &self.inner.attachments_strip;
        while let Some(c) = strip.first_child() {
            strip.remove(&c);
        }
        let atts = self.inner.pending_attachments.borrow();
        self.inner.attachments_scroll.set_visible(!atts.is_empty());
        let lang = resolve_lang(&self.inner.state.borrow().config.language);

        // A clipped third row used to be the only indication that more files
        // were attached. Start with two whole chips and an exact count; every
        // file (and its own Remove) remains reachable without losing the draft.
        let count = atts.len();
        if count <= 2 {
            self.inner.attachments_expanded.set(false);
        }
        let expanded = self.inner.attachments_expanded.get();
        let more = &self.inner.attachment_disclosure;
        more.set_visible(count > 2);
        more.update_state(&[gtk4::accessible::State::Expanded(Some(expanded))]);
        let label = if expanded {
            format!(
                "{} · {count}",
                lang.t(
                    "Свернуть вложения",
                    "Collapse attachments",
                    "Anhänge einklappen"
                )
            )
        } else {
            format!(
                "{}: {}",
                lang.t("Ещё вложения", "More attachments", "Weitere Anhänge"),
                count.saturating_sub(2)
            )
        };
        more.set_label(&label);
        self.inner
            .attachments_scroll
            .set_max_content_height(if expanded { 140 } else { 100 });
        for att in atts.iter().take(if expanded { count } else { 2 }) {
            let (basename, remove_label) = attachment_chip_labels(&att.name, lang);
            let chip = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(6)
                .valign(gtk4::Align::Center)
                .css_classes(["attachment-chip"])
                .tooltip_text(basename)
                .build();

            if att.is_image {
                if let Some(thumb) = attachment_thumbnail(&att.id, &att.raw_bytes, 32, 32) {
                    chip.append(&thumb);
                } else {
                    let icon = gtk4::Image::from_icon_name("image-x-generic-symbolic");
                    icon.set_pixel_size(18);
                    chip.append(&icon);
                }
            } else {
                let icon = gtk4::Image::from_icon_name("text-x-generic-symbolic");
                icon.set_pixel_size(18);
                chip.append(&icon);
            }

            let lbl = gtk4::Label::builder()
                .label(basename)
                .max_width_chars(20)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .css_classes(["attachment-name"])
                .build();
            chip.append(&lbl);

            let rm_icon = gtk4::Image::from_icon_name("window-close-symbolic");
            rm_icon.set_pixel_size(12);
            let rm_btn = gtk4::Button::builder()
                .child(&rm_icon)
                .tooltip_text(&remove_label)
                .valign(gtk4::Align::Center)
                .css_classes(["flat", "circular", "attachment-remove"])
                .build();
            rm_btn.update_property(&[gtk4::accessible::Property::Label(&remove_label)]);
            let mw_rm = self.clone();
            let att_id = att.id.clone();
            rm_btn.connect_clicked(move |_| {
                mw_rm
                    .inner
                    .pending_attachments
                    .borrow_mut()
                    .retain(|a| a.id != att_id);
                mw_rm.refresh_attachments_strip();
                mw_rm.update_send_button(mw_rm.is_current_generating());
            });
            chip.append(&rm_btn);
            strip.insert(&chip, -1);
        }
        drop(atts);
        self.refresh_attachment_clear();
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
        if self.inner.opening.get().is_some()
            || self.inner.state.borrow().connection != ConnectionStatus::Connected
        {
            return;
        }
        let st = self.inner.state.borrow();
        let live_id = st.main_session_id.clone();
        if let Some(lid) = live_id {
            let generation = st
                .live_sessions
                .get(&lid)
                .map(|s| s.execution_generation)
                .unwrap_or(0);
            drop(st);
            let _ = self.inner.ui_tx.send_blocking(UiCommand::Interrupt {
                live_session_id: lid,
                execution_generation: generation,
            });
        }
    }

    fn composer_return(&self) {
        let buffer = self.inner.input_view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        // Return submits text; it is not the Stop button. In particular a
        // repeated key event must not stop a just-accepted first message.
        if self.is_current_generating() && text.trim().is_empty() {
            return;
        }
        self.send_or_stop();
    }

    fn send_or_stop(&self) {
        if self.inner.opening.get().is_some()
            || self.inner.state.borrow().connection != ConnectionStatus::Connected
            || self.inner.ui_tx.is_closed()
        {
            return;
        }
        if self.active_id().is_none() {
            self.sync_draft();
        }
        let buf = self.inner.input_view.buffer();
        let text = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let sanitized = crate::ui::input_sanitize::sanitize_composer_input(&text);
        let trimmed = sanitized.trim().to_string();
        let has_files = !self.inner.pending_attachments.borrow().is_empty();
        let has_input = !trimmed.is_empty() || has_files;

        // Mid-turn steer: while the agent is generating, Enter / the send
        // button injects the text into the running turn (Hermes
        // `session.steer`) instead of interrupting it. Stop stays
        // available with an empty composer (button) or Esc.
        if self.is_current_generating() {
            if trimmed.is_empty() {
                // Only an explicitly displayed Stop button may interrupt. Files
                // alone wait for the next turn; they are not a text correction.
                if !has_files {
                    self.interrupt_current();
                }
                return;
            }
            buf.set_text("");
            self.reset_input_history();
            let main_lid = self.inner.state.borrow().main_session_id.clone();
            if let Some(lid) = main_lid {
                {
                    let mut st = self.inner.state.borrow_mut();
                    if let Some(sess) = st.live_sessions.get_mut(&lid) {
                        sess.messages.push(ChatMessage {
                            id: uuid::Uuid::new_v4().to_string(),
                            role: MessageRole::User,
                            text: trimmed.clone(),
                            thinking: String::new(),
                            thinking_duration_s: None,
                            tools: Vec::new(),
                            attachments: Vec::new(),
                            is_streaming: false,
                            timestamp: Some(chrono::Utc::now().timestamp() as f64),
                        });
                    }
                }
                self.refresh_chat();
                let generation = self
                    .inner
                    .state
                    .borrow()
                    .live_sessions
                    .get(&lid)
                    .map(|s| s.execution_generation)
                    .unwrap_or(0);
                let _ = self.inner.ui_tx.send_blocking(UiCommand::SteerSession {
                    live_session_id: lid,
                    text: trimmed,
                    execution_generation: generation,
                });
            }
            return;
        }

        if !has_input || self.model_pick_pending() {
            return;
        }

        let is_slash = trimmed.starts_with('/');
        let live_id = self.active_id();
        if live_id.is_none() {
            self.submit_first(text, trimmed, is_slash);
            return;
        }

        buf.set_text("");
        self.reset_input_history();
        // Slash execution, like a steer, only transports text. Leave unsent
        // attachments in this chat's draft rather than claiming they were sent.
        let atts = if is_slash {
            Vec::new()
        } else {
            std::mem::take(&mut *self.inner.pending_attachments.borrow_mut())
        };
        self.refresh_attachments_strip();
        self.hide_slash_popover();

        let user_msg = ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            role: MessageRole::User,
            text: trimmed.clone(),
            thinking: String::new(),
            thinking_duration_s: None,
            tools: Vec::new(),
            attachments: atts.iter().cloned().map(Into::into).collect(),
            is_streaming: false,
            timestamp: Some(chrono::Utc::now().timestamp() as f64),
        };

        {
            let mut st = self.inner.state.borrow_mut();
            if let Some(sess) = live_id.as_ref().and_then(|id| st.live_sessions.get_mut(id)) {
                sess.messages.push(user_msg);
                sess.await_local_turn();
            }
        }
        self.refresh_chat();

        if is_slash {
            let _ = self.inner.ui_tx.send_blocking(UiCommand::ExecuteSlash {
                live_session_id: live_id,
                command: trimmed,
            });
        } else {
            let _ = self.inner.ui_tx.send_blocking(UiCommand::SubmitPrompt {
                live_session_id: live_id,
                for_spotlight: false,
                text: trimmed,
                attachments: atts,
            });
        }
    }

    pub fn refresh_connection(&self) {
        self.refresh_quick_switch();
        self.sync_chat_find();
        self.refresh_first_submit();
        self.refresh_model_selector();
        self.refresh_saved_history();
        self.refresh_workspace();
        let st = self.inner.state.borrow();
        crate::ui::keep_awake::sync_state(&self.window, &st);
        let lang = resolve_lang(&st.config.language);
        let active = st.config.active_instance();
        self.inner.status_host_lbl.set_label(&active.name);

        while let Some(c) = self.inner.status_icon_slot.first_child() {
            self.inner.status_icon_slot.remove(&c);
        }
        self.inner
            .status_icon_slot
            .append(&agent_icon(active.kind, 18));

        let note = st.connection_note.trim();
        let (detail, tooltip, show_banner, banner_text, banner_error) = match &st.connection {
            ConnectionStatus::Connected => {
                let detail = if note.is_empty() {
                    tr(lang, "connected").to_string()
                } else {
                    format!("{} · {note}", tr(lang, "connected"))
                };
                (detail.clone(), detail, false, String::new(), false)
            }
            ConnectionStatus::Connecting => {
                let detail = tr(lang, "connecting").to_string();
                let tip = if note.is_empty() {
                    detail.clone()
                } else {
                    format!("{} · {note}…", tr(lang, "connecting"))
                };
                (detail, tip, false, String::new(), false)
            }
            ConnectionStatus::Disconnected => {
                let show = !note.is_empty();
                let tip = if note.is_empty() {
                    tr(lang, "no_connection").to_string()
                } else {
                    format!("{} · {note}", tr(lang, "no_link"))
                };
                (
                    tr(lang, "no_link").to_string(),
                    tip,
                    show,
                    tr(lang, "hermes_unavailable").to_string(),
                    true,
                )
            }
            ConnectionStatus::Error(e) => {
                let tip = if e.trim().is_empty() {
                    tr(lang, "connection_error").to_string()
                } else {
                    format!("{}: {e}", tr(lang, "connection_error"))
                };
                (
                    tr(lang, "connection_error").to_string(),
                    tip,
                    true,
                    format!("{} · {e}", tr(lang, "hermes_unavailable_err")),
                    true,
                )
            }
        };

        let short = if st.connection == ConnectionStatus::Connected && st.desktop_api.is_some() {
            lang.t("Шлюз готов", "Gateway ready", "Gateway bereit")
        } else {
            detail.as_str()
        };
        self.inner.status.connection.set_label(short);
        self.inner.status.host.set_tooltip_text(Some(&tooltip));
        self.inner.status_detail_lbl.set_label(&detail);
        self.inner
            .status_detail_lbl
            .set_tooltip_text(Some(&tooltip));
        self.inner.instance_btn.set_tooltip_text(Some(&tooltip));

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
        dot.set_tooltip_text(Some(&tooltip));

        if show_banner {
            self.inner.connection_banner_lbl.set_label(&banner_text);
            self.inner.connection_banner.set_reveal_child(true);
            if banner_error {
                self.inner
                    .connection_banner
                    .add_css_class("connection-banner-error");
            }
        } else {
            self.inner.connection_banner.set_reveal_child(false);
        }
        drop(st);
        // Refresh the note even without a chat rebuild or draft edit.
        // Leave Send and Stop on their existing status-update path.
        self.refresh_composer_presentation(self.is_current_generating(), false);
    }

    /// The socket list is a small readiness response. The dashboard owns the
    /// authoritative archive filter, project, unread and pin information.
    pub(super) fn reload_history(&self) {
        self.invalidate_sidebar_page();
        let Some(api) = self.api() else { return };
        let (draft, scope) = {
            let state = self.state().borrow();
            (
                DraftOwner::from_config(&state.config),
                crate::desktop_api::sessions::ChatRoute::capture(&api, &state.config),
            )
        };
        let serial = self.inner.history_serial.get();
        let mw = self.clone();
        glib::spawn_future_local(async move {
            let is_current = || {
                serial == mw.inner.history_serial.get()
                    && mw.api().is_some_and(|a| {
                        if !a.same_connection(&api) || a.profile != api.profile {
                            return false;
                        }
                        let st = mw.state().borrow();
                        DraftOwner::from_config(&st.config) == draft
                            && scope
                                .as_ref()
                                .is_none_or(|route| route.matches(&a, &st.config))
                    })
            };
            glib::timeout_future(std::time::Duration::from_millis(100)).await;
            if !is_current() {
                return;
            }
            let Ok(page) = api
                .get(
                    "/api/sessions?offset=0&limit=100&min_messages=0&archived=exclude&order=recent",
                )
                .await
            else {
                return;
            };
            if !is_current() || !page["sessions"].is_array() {
                return;
            }
            let proof = scope.filter(|_| quick_switch::proven_page(&page, &api.profile));
            let mut sessions = crate::protocol::parse_session_list(&page);
            let mut st = mw.state().borrow_mut();
            for item in &mut sessions {
                if let Some(chat) = st
                    .live_sessions
                    .values()
                    .find(|c| c.stored_id == item.stored_id)
                {
                    item.running = chat.is_generating;
                }
            }
            st.sessions = sessions;
            drop(st);
            mw.commit_quick_inventory(proof);
            mw.refresh_sessions();
        });
    }

    pub(in crate::ui) fn invalidate_sidebar_page(&self) {
        self.inner
            .history_serial
            .set(self.inner.history_serial.get().wrapping_add(1));
        self.invalidate_quick_inventory();
    }

    pub(in crate::ui) fn discard_pending_sidebar_page(&self) {
        self.inner
            .history_serial
            .set(self.inner.history_serial.get().wrapping_add(1));
    }

    pub(super) fn clear_deleted_draft(&self, id: &str) {
        let key = (
            DraftOwner::from_config(&self.state().borrow().config),
            Some(id.to_owned()),
        );
        self.inner.drafts.borrow_mut().remove(&key);
    }

    fn open_rename_dialog(&self, session_id: &str, current_title: &str) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        let dialog = gtk4::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title(tr(lang, "rename"))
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
        let cancel_btn = gtk4::Button::with_label(tr(lang, "cancel"));
        let save_btn = gtk4::Button::builder()
            .label(tr(lang, "save"))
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

    fn desktop_navigation(&self, lang: crate::i18n::ResolvedLang) {
        let nav = &self.inner.desktop_nav;
        self.inner.nav_entries.borrow_mut().clear();
        while let Some(c) = nav.first_child() {
            nav.remove(&c);
        }
        let add_nav = |symbol, name| {
            let (btn, lab) = desktop::labeled_button(symbol, name);
            lab.set_hexpand(true);
            lab.set_xalign(0.);
            btn.set_tooltip_text(Some(name));
            nav.append(&btn);
            btn
        };
        let target = self.inner.new_session_btn.downgrade();
        let new_chat = add_nav("list-add-symbolic", tr(lang, "new_session"));
        new_chat.connect_clicked(move |_| {
            if let Some(target) = target.upgrade() {
                target.emit_clicked();
            }
        });
        for route in [
            desktop::Route::Capabilities,
            desktop::Route::Artifacts,
            desktop::Route::Starmap,
            desktop::Route::Messaging,
        ] {
            let btn = add_nav(route.icon(), route.label(lang));
            let mw = self.clone();
            btn.connect_clicked(move |_| route.open(&mw));
            self.inner.nav_entries.borrow_mut().push((route, btn));
        }
        self.set_destination_route(self.inner.destination_route.get());
    }

    pub fn refresh_appearance(&self) {
        self.refresh_workspace();
        let st = self.inner.state.borrow();
        crate::ui::keep_awake::sync_state(&self.window, &st);
        let desktop = st.config.appearance.ui_style != "classic";
        if desktop {
            self.window.add_css_class("hermes-desktop");
            self.desktop_navigation(resolve_lang(&st.config.language));
        } else {
            self.window.remove_css_class("hermes-desktop");
            self.return_to_chat();
        }
        self.inner
            .status
            .root
            .set_visible(desktop && st.config.appearance.show_statusbar);
        self.inner
            .status
            .apply_prefs(&st.config.appearance.statusbar_hidden_items);
        self.inner.desktop_title.set_visible(desktop);
        self.inner.chat_title_lbl.set_visible(!desktop);
        self.inner.classic_status.set_visible(!desktop);
        self.inner.desktop_prefs.set_visible(desktop);
        self.inner.header_shortcuts.set_visible(desktop);
        self.inner.desktop_hide.set_visible(desktop);
        self.inner.desktop_search.set_visible(desktop);
        self.inner.search_toggle_btn.set_visible(!desktop);
        self.inner
            .desktop_hide
            .set_tooltip_text(Some(&format!("{}  F9", tr(self.lang(), "sidebar"))));
        self.inner
            .desktop_search
            .set_tooltip_text(Some(self.lang().t(
                "Поиск по списку чатов",
                "Filter chats",
                "Chats filtern",
            )));
        self.inner
            .desktop_prefs
            .set_tooltip_text(Some(tr(self.lang(), "settings")));
        self.inner
            .toggle_sidebar_btn
            .set_visible(!desktop || !self.inner.shell.shows_sidebar());
        self.inner
            .shell
            .set_max_sidebar_width(if desktop { 275. } else { 320. });
        self.inner
            .shell
            .set_min_sidebar_width(if desktop { 232. } else { 280. });
        self.inner.profiles_btn.set_visible(desktop);
        self.inner.artifacts_btn.set_visible(desktop);
        self.inner.inspector_btn.set_visible(desktop);
        if !desktop {
            self.inner.chat_split.set_show_sidebar(false);
        }
        self.inner.desktop_nav.set_visible(desktop);
        self.inner.new_session_btn.set_visible(!desktop);
        self.inner.skills_btn.set_visible(!desktop);
        self.inner.tools_btn.set_visible(!desktop);
        let sp = match st.config.appearance.message_spacing.as_str() {
            "compact" => 8,
            "spacious" => 18,
            _ => 12,
        };
        self.inner.messages_box.set_spacing(sp);
        let dir = gtk_text_direction(st.config.appearance.text_direction);
        self.inner.messages_box.set_direction(dir);
        self.inner.input_view.set_direction(dir);
        self.inner
            .messages_clamp
            .set_maximum_size(st.config.appearance.chat_max_width);
        self.inner
            .input_scroll
            .set_max_content_height(st.config.appearance.composer_max_height);
        self.inner
            .model_btn
            .set_visible(st.config.appearance.composer_show_model);
        self.inner
            .context_btn
            .set_visible(st.config.appearance.composer_show_context);
        if !st.config.appearance.composer_show_timer {
            self.inner.turn_timer_lbl.set_visible(false);
        }
    }

    pub(super) fn toggle_statusbar(&self) {
        let save_err = {
            let mut st = self.inner.state.borrow_mut();
            st.config.appearance.show_statusbar = !st.config.appearance.show_statusbar;
            st.config.save().err()
        };
        if let Some(err) = save_err {
            self.show_error(&err);
        }
        self.refresh_appearance();
    }

    fn copy_last_reply(&self) -> bool {
        let text = {
            let st = self.inner.state.borrow();
            st.main_session_id
                .as_ref()
                .and_then(|id| st.live_sessions.get(id))
                .and_then(|sess| last_settled_assistant_reply(&sess.messages))
        };
        let Some(text) = text else {
            return false;
        };
        self.write_main_copy(&text);
        self.show_copy_feedback();
        true
    }

    fn open_command_palette(&self) {
        if self.window.visible_dialog().is_some() {
            return;
        }
        // Opening the existing palette must not make a covered composer
        // eligible by changing the focus or leaving another chat surface.
        let editor_scope = self.composer_focus_scope(None);
        self.retire_chat_outline(true);
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        let previous = gtk4::prelude::GtkWindowExt::focus(&self.window).map(|w| w.downgrade());
        let dialog = gtk4::Window::builder()
            .title(tr(lang, "command_palette"))
            .transient_for(&self.window)
            .modal(true)
            .default_width(self.window.width().clamp(320, 460))
            .default_height(360)
            .build();
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .margin_top(16)
            .margin_bottom(16)
            .margin_start(16)
            .margin_end(16)
            .build();
        let search = gtk4::SearchEntry::builder()
            .placeholder_text(tr(lang, "search_placeholder"))
            .build();
        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let actions = [
            ("new_session", self.inner.new_session_btn.clone()),
            ("skills", self.inner.skills_btn.clone()),
            ("tools", self.inner.tools_btn.clone()),
            ("export_chat", self.inner.artifacts_btn.clone()),
            ("settings", self.inner.prefs_btn.clone()),
            ("select_model", self.inner.model_btn.clone()),
            ("select_instance", self.inner.instance_btn.clone()),
            ("sidebar", self.inner.toggle_sidebar_btn.clone()),
        ];
        let quick = gtk4::Button::new();
        let mw = self.clone();
        let quick_focus = previous.clone();
        quick.connect_clicked(move |_| {
            mw.open_quick_switch(quick_focus.clone());
        });
        let outline = self.chat_outline_ticket().map(|(context, serial)| {
            let action = gtk4::Button::new();
            let mw = self.clone();
            let focus = previous.clone();
            action.connect_clicked(move |_| {
                if mw
                    .chat_outline_ticket()
                    .is_some_and(|(now, current)| serial == current && context.same(&now))
                {
                    mw.open_chat_outline(focus.clone());
                }
            });
            (chat_find::outline::title(lang), action)
        });
        let help = gtk4::Button::new();
        let mw = self.clone();
        help.connect_clicked(move |_| {
            mw.open_keyboard_help(previous.clone());
        });
        let mark_all_read_action = self.has_any_unread().then(|| {
            let button = gtk4::Button::new();
            let mw = self.clone();
            button.connect_clicked(move |_| {
                mw.mark_all_chats_read();
            });
            (
                lang.t(
                    "Отметить все чаты прочитанными",
                    "Mark all chats read",
                    "Alle Chats als gelesen markieren",
                ),
                button,
            )
        });
        let refresh_sessions_action = {
            let connected = self.inner.state.borrow().connection == ConnectionStatus::Connected;
            connected.then(|| {
                let button = gtk4::Button::new();
                let tx = self.inner.ui_tx.clone();
                button.connect_clicked(move |_| {
                    let _ = tx.try_send(UiCommand::FetchSessions);
                });
                (
                    lang.t(
                        "Обновить список чатов",
                        "Refresh chat list",
                        "Chatliste aktualisieren",
                    ),
                    button,
                )
            })
        };
        let inspector_action = (self.inner.state.borrow().config.appearance.ui_style != "classic")
            .then(|| {
                (
                    lang.t(
                        "Показать или скрыть инспектор",
                        "Toggle inspector",
                        "Inspektor ein- oder ausblenden",
                    ),
                    self.inner.inspector_btn.clone(),
                )
            });
        let new_window_action = {
            let button = gtk4::Button::new();
            let mw = self.clone();
            button.connect_clicked(move |_| {
                if let Err(e) = mw.new_window(None, None) {
                    mw.show_error(&e);
                }
            });
            (lang.t("Новое окно", "New window", "Neues Fenster"), button)
        };
        let statusbar_action = {
            let st = self.inner.state.borrow();
            (st.config.appearance.ui_style != "classic").then(|| {
                let visible = st.config.appearance.show_statusbar;
                let title = if visible {
                    lang.t(
                        "Скрыть строку состояния",
                        "Hide status bar",
                        "Statusleiste ausblenden",
                    )
                } else {
                    lang.t(
                        "Показать строку состояния",
                        "Show status bar",
                        "Statusleiste anzeigen",
                    )
                };
                let button = gtk4::Button::new();
                let mw = self.clone();
                button.connect_clicked(move |_| {
                    mw.toggle_statusbar();
                });
                (title, button)
            })
        };
        let copy_last_action = {
            let st = self.inner.state.borrow();
            st.main_session_id
                .as_ref()
                .and_then(|id| st.live_sessions.get(id))
                .and_then(|sess| last_settled_assistant_reply(&sess.messages))
                .is_some()
                .then(|| {
                    let button = gtk4::Button::new();
                    let mw = self.clone();
                    button.connect_clicked(move |_| {
                        mw.copy_last_reply();
                    });
                    (
                        lang.t(
                            "Скопировать последний ответ",
                            "Copy last reply",
                            "Letzte Antwort kopieren",
                        ),
                        button,
                    )
                })
        };
        let compact_action = {
            let st = self.inner.state.borrow();
            let connected = st.connection == ConnectionStatus::Connected;
            drop(st);
            connected
                .then(|| self.active_id())
                .flatten()
                .filter(|_| !self.is_current_generating())
                .map(|lid| {
                    let button = gtk4::Button::new();
                    let tx = self.inner.ui_tx.clone();
                    button.connect_clicked(move |_| {
                        let _ = tx.try_send(UiCommand::CompressSession {
                            live_session_id: lid.clone(),
                        });
                    });
                    (tr(lang, "compact"), button)
                })
        };
        let text_scale_actions = [
            (text_scale::increase_title(lang), text_scale::Step::Increase),
            (text_scale::decrease_title(lang), text_scale::Step::Decrease),
            (text_scale::reset_title(lang), text_scale::Step::Reset),
        ]
        .map(|(title, step)| {
            let button = gtk4::Button::new();
            let mw = self.clone();
            button.connect_clicked(move |_| {
                mw.step_text_scale(step);
            });
            (title, button)
        });
        // Closing on a physical key press can send its repeats to the
        // composer or the next modal. The key must actually be released.
        type PendingQuick = Option<(glib::WeakRef<gtk4::Button>, glib::GString)>;
        let held = Rc::new(RefCell::new(quick_switch::KeyHold::default()));
        let pending: Rc<RefCell<PendingQuick>> = Rc::new(RefCell::new(None));
        enum Action {
            Button(gtk4::Button),
            Composer {
                main: MainWindow,
                scope: attachment_ingress::Scope,
            },
        }
        let mut rows = Vec::new();
        let routes = desktop::ROUTES.iter().map(|&route| {
            let target = gtk4::Button::new();
            let mw = self.clone();
            target.connect_clicked(move |_| route.open(&mw));
            (route.label(lang), target)
        });
        for (text, target) in actions
            .into_iter()
            .map(|(key, target)| (tr(lang, key), target))
            .chain([
                (quick_switch::title(lang), quick.clone()),
                (chat_find::title(lang), self.inner.chat_find.button.clone()),
            ])
            .chain(outline)
            .chain(copy_last_action)
            .chain(compact_action)
            .chain(mark_all_read_action)
            .chain(refresh_sessions_action)
            .chain(inspector_action)
            .chain(std::iter::once(new_window_action))
            .chain(statusbar_action)
            .chain(text_scale_actions)
            .chain([(shortcuts::title(lang), help)])
            .map(|(title, button)| (title, Action::Button(button)))
            .chain(editor_scope.map(|scope| {
                (
                    composer_focus::title(lang),
                    Action::Composer {
                        main: self.clone(),
                        scope,
                    },
                )
            }))
            .chain(routes.map(|(title, button)| (title, Action::Button(button))))
        {
            let button = gtk4::Button::builder()
                .label(text)
                .css_classes(["flat"])
                .build();
            let weak_dialog = dialog.downgrade();
            let choice_keys = held.clone();
            let pending = pending.clone();
            let query = search.downgrade();
            button.connect_clicked(move |b| {
                if choice_keys.borrow().held() {
                    if choice_keys.borrow_mut().consume_arm() {
                        if let Some(search) = query.upgrade() {
                            pending.replace(Some((b.downgrade(), search.text())));
                        }
                    }
                    return;
                }
                match &target {
                    Action::Button(target) => {
                        if let Some(dialog) = weak_dialog.upgrade() {
                            dialog.close();
                        }
                        target.emit_clicked();
                    }
                    Action::Composer { main, scope } => {
                        if b.is_mapped() && b.is_sensitive() {
                            if let Some(dialog) = weak_dialog.upgrade() {
                                if !main.focus_composer_from_palette(&dialog, scope) {
                                    b.set_sensitive(false);
                                }
                            }
                        }
                    }
                }
            });
            let row = gtk4::ListBoxRow::builder().child(&button).build();
            list.append(&row);
            rows.push((text.to_lowercase(), row, button));
        }
        let rows = Rc::new(rows);
        let filtered = rows.clone();
        search.connect_search_changed(move |search| {
            let query = search.text().to_lowercase();
            for (name, row, _) in filtered.iter() {
                row.set_visible(name.contains(&query));
            }
        });
        search.connect_activate(move |search| {
            let query = search.text().to_lowercase();
            if let Some((_, _, button)) = rows.iter().find(|(name, _, _)| name.contains(&query)) {
                button.emit_clicked();
            }
        });
        let changed = held.clone();
        let queued = pending.clone();
        search.connect_changed(move |_| {
            changed.borrow_mut().cancel_pick();
            queued.take();
        });
        let keys = gtk4::EventControllerKey::new();
        keys.set_name(Some("quick-chat-palette-keys"));
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let pressed = held.clone();
        let queued = pending.clone();
        keys.connect_key_pressed(move |_, key, code, mods| {
            let result = pressed.borrow_mut().press(key, code, mods);
            if matches!(key, gdk::Key::Escape | gdk::Key::F1) {
                queued.take();
            }
            result.unwrap_or(glib::Propagation::Proceed)
        });
        let weak_dialog = dialog.downgrade();
        let query = search.downgrade();
        let released = held.clone();
        let queued = pending.clone();
        keys.connect_key_released(move |_, key, code, _| {
            let decision = released.borrow_mut().release(key, code);
            if let Some(dismiss) = decision {
                let item = queued.take();
                if dismiss {
                    if let Some(dialog) = weak_dialog.upgrade() {
                        dialog.close();
                    }
                } else if let Some((button, exact)) = item {
                    if query.upgrade().is_some_and(|e| e.text() == exact) {
                        if let Some(button) = button.upgrade().filter(|w| w.is_mapped()) {
                            button.emit_clicked();
                        }
                    }
                }
            }
        });
        dialog.connect_close_request(move |_| {
            if held.borrow_mut().defer_close() {
                pending.take();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        dialog.add_controller(keys);
        content.append(&search);
        content.append(
            &gtk4::ScrolledWindow::builder()
                .child(&list)
                .vexpand(true)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .build(),
        );
        dialog.set_child(Some(&content));
        dialog.present();
        search.grab_focus();
    }

    /// Checks the public release feed without blocking the GTK main loop.
    pub fn check_updates(&self, manual: bool) {
        if self.inner.update_busy.replace(true) {
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::updates::check(crate::version::VERSION));
        });
        let mw = self.clone();
        glib::spawn_future_local(async move {
            let result = rx.recv().await.unwrap_or_else(|_| Err("cancelled".into()));
            mw.finish_update_check(result, manual);
        });
    }

    fn finish_update_check(
        &self,
        result: Result<Option<crate::updates::Release>, String>,
        manual: bool,
    ) {
        self.inner.update_busy.set(false);
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        match result {
            Ok(Some(release)) => {
                self.inner.update_label.set_label(&format!(
                    "{} · {}",
                    tr(lang, "update_available"),
                    release.version
                ));
                *self.inner.latest_release.borrow_mut() = Some(release);
                self.inner.update_banner.set_reveal_child(true);
            }
            Ok(None) if manual => self.show_backend_notice(tr(lang, "update_current")),
            Ok(None) => {}
            Err(err) if manual => {
                tracing::warn!("Update check failed: {err}");
                self.show_backend_notice(tr(lang, "update_failed"));
            }
            Err(err) => tracing::warn!("Update check failed: {err}"),
        }
    }

    fn open_release_page(&self, url: &str) {
        let launcher = gtk4::UriLauncher::new(url);
        launcher.launch(Some(&self.window), None::<&gio::Cancellable>, |_| {});
    }

    fn install_update(&self) {
        let Some(release) = self.inner.latest_release.borrow().clone() else {
            return;
        };
        let target = crate::updates::installable();
        let (Some(binary), Some(target)) = (release.binary.clone(), target) else {
            self.open_release_page(&release.page);
            return;
        };
        if self.inner.update_busy.replace(true) {
            return;
        }
        self.inner.update_btn.set_sensitive(false);
        let (tx, rx) = async_channel::bounded(1);
        let download_target = target.clone();
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::updates::download(&binary, &download_target));
        });
        let mw = self.clone();
        glib::spawn_future_local(async move {
            let result = rx.recv().await.unwrap_or_else(|_| Err("cancelled".into()));
            mw.inner.update_busy.set(false);
            mw.inner.update_btn.set_sensitive(true);
            let lang = resolve_lang(&mw.inner.state.borrow().config.language);
            match result {
                Ok(staged) => match crate::updates::swap(&staged, &target) {
                    Ok(()) => {
                        mw.inner.update_banner.set_reveal_child(false);
                        mw.show_backend_notice(tr(lang, "update_installed"));
                    }
                    Err(err) => {
                        tracing::warn!("Update swap failed: {err}");
                        mw.open_release_page(&release.page);
                    }
                },
                Err(err) => {
                    tracing::warn!("Update download failed: {err}");
                    mw.open_release_page(&release.page);
                }
            }
        });
    }

    pub fn refresh_usage(&self) {
        let st = self.inner.state.borrow();
        let lang = resolve_lang(&st.config.language);
        let tip = st
            .main_session_id
            .as_ref()
            .and_then(|sid| st.live_sessions.get(sid))
            .map(|s| {
                let u = &s.context_usage;
                if u.max_tokens > 0 {
                    format!(
                        "{}: {:.1}k / {:.0}k ({}%)",
                        tr(lang, "context_label"),
                        u.used_tokens as f64 / 1000.0,
                        u.max_tokens as f64 / 1000.0,
                        u.percent
                    )
                } else {
                    format!("{}: 0%", tr(lang, "context_label"))
                }
            })
            .unwrap_or_else(|| format!("{}: 0%", tr(lang, "context_label")));
        let usage = st
            .main_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id))
            .map(|s| s.context_usage.used_tokens)
            .unwrap_or(0);
        self.inner
            .status
            .set_usage_available(usage > 0, &st.config.appearance.statusbar_hidden_items);
        self.inner
            .status
            .usage
            .set_label(&format!("{:.1}k tok", usage as f64 / 1000.));
        self.inner.status.usage.set_tooltip_text(Some(&tip));
        self.inner.context_ring.set_tooltip_text(Some(&tip));
        self.inner
            .context_btn
            .update_property(&[gtk4::accessible::Property::Label(&tip)]);
        self.inner.context_btn.set_tooltip_text(Some(&tip));
        self.start_context_animation();
        self.inner.context_ring.queue_draw();
    }

    fn start_context_animation(&self) {
        if self.inner.context_anim_source.borrow().is_some() {
            return;
        }
        let mw = self.clone();
        let id = glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            let target = {
                let st = mw.inner.state.borrow();
                st.main_session_id
                    .as_ref()
                    .and_then(|sid| st.live_sessions.get(sid))
                    .map(|s| s.context_usage.percent as f64)
                    .unwrap_or(0.0)
            };
            let mut pct = mw.inner.context_anim_pct.borrow_mut();
            let diff = target - *pct;
            if diff.abs() < 0.6 {
                *pct = target;
                drop(pct);
                mw.inner.context_ring.queue_draw();
                *mw.inner.context_anim_source.borrow_mut() = None;
                return glib::ControlFlow::Break;
            }
            *pct += diff * 0.22;
            drop(pct);
            mw.inner.context_ring.queue_draw();
            glib::ControlFlow::Continue
        });
        *self.inner.context_anim_source.borrow_mut() = Some(id);
    }

    fn sync_draft_title(&self) {
        if self.active_id().is_some() {
            return;
        }
        let buf = self.inner.input_view.buffer();
        let text = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let derived = derive_draft_title(&text);
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        self.inner
            .desktop_title_text
            .set_label(if derived.is_empty() {
                tr(lang, "new_session")
            } else {
                &derived
            });
        self.inner
            .desktop_title
            .set_tooltip_text((!derived.is_empty()).then_some(derived.as_str()));
    }

    pub fn refresh_status_only(&self) {
        self.sync_chat_find();
        self.refresh_workspace();
        self.refresh_usage();
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        if self.active_id().is_none() {
            self.sync_draft_title();
            self.inner
                .chat_title_lbl
                .set_label(&crate::version::title());
        }
        let secs = tr(lang, "seconds_short");

        let (title, is_gen, status, compacting, started_at, last_dur) = {
            let st = self.inner.state.borrow();
            let Some(sid) = &st.main_session_id else {
                self.inner.agent_activity_box.set_visible(false);
                self.inner.agent_spinner.stop();
                self.inner.turn_timer_lbl.set_visible(false);
                self.update_send_button(false);
                return;
            };
            let Some(sess) = st.live_sessions.get(sid) else {
                self.inner.agent_activity_box.set_visible(false);
                self.inner.agent_spinner.stop();
                self.inner.turn_timer_lbl.set_visible(false);
                self.update_send_button(false);
                return;
            };
            (
                sess.title.clone(),
                sess.is_generating,
                sess.agent_status.clone(),
                sess.compacting,
                sess.turn_started_at,
                sess.last_turn_duration_s,
            )
        };

        let chat_title = if title.is_empty() {
            crate::version::title()
        } else {
            title.clone()
        };
        self.inner.chat_title_lbl.set_label(&chat_title);

        self.inner
            .desktop_title_text
            .set_label(if title.trim().is_empty() {
                tr(lang, "new_session")
            } else {
                &title
            });
        self.inner
            .desktop_title
            .set_tooltip_text((!title.is_empty()).then_some(title.as_str()));
        self.update_send_button(is_gen);
        if compacting {
            let label = lang.t(
                "Сжатие контекста…",
                "Compacting context…",
                "Kontext wird komprimiert…",
            );
            self.inner.agent_status_lbl.set_label(label);
            self.inner.agent_activity_box.set_tooltip_text(Some(label));
            self.inner.agent_activity_box.set_visible(true);
            self.inner.agent_spinner.start();
        } else {
            match &status {
                AgentStatus::Idle => {
                    self.inner.agent_activity_box.set_visible(false);
                    self.inner.agent_spinner.stop();
                }
                AgentStatus::Thinking => {
                    self.inner.agent_status_lbl.set_label(tr(lang, "thinking"));
                    self.inner
                        .agent_activity_box
                        .set_tooltip_text(Some(tr(lang, "thinking")));
                    self.inner.agent_activity_box.set_visible(true);
                    self.inner.agent_spinner.start();
                }
                AgentStatus::Tool(name) => {
                    let name = super::widgets::status_tool_name(name, lang);
                    let label = format!("{}: {name}", tr(lang, "using_tool"));
                    self.inner.agent_status_lbl.set_label(&label);
                    self.inner.agent_activity_box.set_tooltip_text(Some(&label));
                    self.inner.agent_activity_box.set_visible(true);
                    self.inner.agent_spinner.start();
                }
            }
        }

        let show_timer = self
            .inner
            .state
            .borrow()
            .config
            .appearance
            .composer_show_timer;
        if !show_timer {
            self.inner.turn_timer_lbl.set_visible(false);
        } else if is_gen {
            if let Some(t0) = started_at {
                self.set_timer_text(&format!("{:.1} {secs}", t0.elapsed().as_secs_f64()));
                self.inner.turn_timer_lbl.set_visible(true);
            }
            if self.inner.timer_source.borrow().is_none() {
                let mw_t = self.clone();
                let id =
                    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                        let st = mw_t.inner.state.borrow();
                        let active = st
                            .main_session_id
                            .as_ref()
                            .and_then(|sid| st.live_sessions.get(sid));
                        if let Some(sess) = active {
                            if sess.is_generating {
                                if let Some(t0) = sess.turn_started_at {
                                    let secs =
                                        tr(resolve_lang(&st.config.language), "seconds_short");
                                    mw_t.set_timer_text(&format!(
                                        "{:.1} {secs}",
                                        t0.elapsed().as_secs_f64()
                                    ));
                                    mw_t.inner.turn_timer_lbl.set_visible(true);
                                }
                                return glib::ControlFlow::Continue;
                            }
                        }
                        *mw_t.inner.timer_source.borrow_mut() = None;
                        glib::ControlFlow::Break
                    });
                *self.inner.timer_source.borrow_mut() = Some(id);
            }
        } else if let Some(d) = last_dur {
            self.set_timer_text(&format!("{d:.1} {secs}"));
            self.inner.turn_timer_lbl.set_visible(true);
        } else {
            self.inner.turn_timer_lbl.set_visible(false);
        }
    }

    fn update_send_button(&self, generating: bool) {
        crate::ui::keep_awake::sync_state(&self.window, &self.inner.state.borrow());
        self.refresh_composer_presentation(generating, true);
    }

    fn refresh_composer_presentation(&self, generating: bool, update_controls: bool) {
        self.refresh_attachment_clear();
        let buf = self.inner.input_view.buffer();
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
        let has_text = !text.trim().is_empty();
        let has_attachments = !self.inner.pending_attachments.borrow().is_empty();
        let has_input = has_text || has_attachments;
        let (lang, connected, link_hint) = {
            let st = self.inner.state.borrow();
            let lang = resolve_lang(&st.config.language);
            (
                lang,
                st.connection == ConnectionStatus::Connected,
                composer_link_hint(lang, &st.connection, has_input),
            )
        };
        let opening = self.inner.opening.get().is_some();
        let wait_files = lang.t(
            "Вложения останутся для следующего сообщения",
            "Attachments are kept for your next message",
            "Anhänge bleiben für deine nächste Nachricht erhalten",
        );
        let notice = if connected {
            (!opening && has_attachments && (generating || text.trim_start().starts_with('/')))
                .then_some(wait_files)
        } else {
            link_hint.filter(|_| has_input)
        };
        let note = &self.inner.attachment_notice;
        let text_to_show = notice.unwrap_or_default();
        if note.label().as_str() != text_to_show {
            note.set_label(text_to_show);
        }
        note.set_visible(notice.is_some());
        if !update_controls {
            return;
        }

        if opening {
            self.inner.send_btn.set_sensitive(false);
            self.inner.send_btn.set_tooltip_text(Some(lang.t(
                "Чат открывается",
                "Opening chat",
                "Chat wird geöffnet",
            )));
            self.inner.stop_btn.set_visible(false);
            return;
        }
        self.inner.stop_btn.set_tooltip_text(Some(tr(lang, "stop")));
        self.inner
            .stop_btn
            .set_visible(connected && generating && has_input);
        if !connected || (generating && has_attachments && !has_text) {
            self.inner.send_btn.set_icon_name("go-next-symbolic");
            self.inner
                .send_btn
                .set_tooltip_text(Some(link_hint.unwrap_or(wait_files)));
            self.inner.send_btn.remove_css_class("destructive-action");
            self.inner.send_btn.add_css_class("suggested-action");
            self.inner.send_btn.set_sensitive(false);
            return;
        }
        if generating && has_text {
            // Typing during a turn => button sends a mid-turn steer.
            self.inner.send_btn.set_icon_name("go-next-symbolic");
            self.inner
                .send_btn
                .set_tooltip_text(Some(tr(lang, "steer_send")));
            self.inner.send_btn.remove_css_class("destructive-action");
            self.inner.send_btn.add_css_class("suggested-action");
            self.inner.send_btn.set_sensitive(true);
        } else if generating {
            self.inner
                .send_btn
                .set_icon_name("media-playback-stop-symbolic");
            self.inner.send_btn.set_tooltip_text(Some(tr(lang, "stop")));
            self.inner.send_btn.remove_css_class("suggested-action");
            self.inner.send_btn.add_css_class("destructive-action");
            self.inner.send_btn.set_sensitive(true);
        } else {
            self.inner.send_btn.set_icon_name("go-next-symbolic");
            let picking = self.model_pick_pending();
            let first_block = self.first_submit_block(&text);
            self.inner
                .send_btn
                .set_tooltip_text(Some(if let Some(hint) = first_block {
                    hint
                } else if picking {
                    model_picker::pending_text(lang)
                } else {
                    tr(lang, "send")
                }));
            self.inner.send_btn.remove_css_class("destructive-action");
            self.inner.send_btn.add_css_class("suggested-action");
            // Keep the draft and wait for an explicitly selected route.
            self.inner
                .send_btn
                .set_sensitive(has_input && !picking && first_block.is_none());
        }
    }

    fn set_timer_text(&self, text: &str) {
        if self.inner.turn_timer_lbl.label() != text {
            self.inner.turn_timer_lbl.set_label(text);
        }
    }

    pub fn update_streaming_delta(&self) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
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
            // Throttle markdown re-renders: re-parsing the whole growing
            // message on every token is O(n^2) and lags the UI. The final
            // full refresh on MessageComplete renders the exact text.
            let now = std::time::Instant::now();
            let due = self
                .inner
                .stream_render_at
                .borrow()
                .map(|t| now.duration_since(t) >= std::time::Duration::from_millis(90))
                .unwrap_or(true);
            if due {
                *self.inner.stream_render_at.borrow_mut() = Some(now);
                self.before_latest_layout();
                self.park_latest_focus(body_box);
                let host = self.genui_host(lang);
                crate::ui::markdown::render_markdown_with_genui(
                    body_box,
                    &text,
                    lang,
                    Some(&host),
                    |_| false,
                    |_, _| {},
                    |_| {},
                );
                self.chat_find_body_changed(body_box);
            }
            self.request_latest_motion();
            return;
        }
        self.refresh_chat();
    }

    pub(crate) fn genui_host(
        &self,
        lang: crate::i18n::ResolvedLang,
    ) -> crate::ui::genui::GenUiHost {
        let mw_draft = self.clone();
        let mw_send = self.clone();
        let mw_panel = self.clone();
        let mw_win = self.clone();
        let mw_dock = self.clone();
        crate::ui::genui::GenUiHost {
            on_draft: Rc::new(move |text| {
                mw_draft.inner.input_view.buffer().set_text(&text);
                mw_draft.inner.input_view.grab_focus();
            }),
            on_send: Rc::new(move |text| {
                mw_send.inner.input_view.buffer().set_text(&text);
                mw_send.send_or_stop();
            }),
            on_open_panel: Some(Rc::new(move |title, source| {
                let host = mw_panel.genui_host(lang);
                let mw_close = mw_panel.clone();
                let panel = crate::ui::genui::surfaces::build_panel_view(
                    &source,
                    lang,
                    host,
                    Rc::new(move || {
                        mw_close.inner.inspector.show_overview();
                        mw_close.inner.chat_split.set_show_sidebar(false);
                    }),
                );
                mw_panel.inner.inspector.show_pane(&panel);
                mw_panel.inner.chat_split.set_show_sidebar(true);
                let _ = title;
            })),
            on_pin_dock: Some(Rc::new(move |title, source| {
                let sid = mw_dock
                    .inner
                    .state
                    .borrow()
                    .main_session_id
                    .clone()
                    .unwrap_or_else(|| "default".into());
                let host = mw_dock.genui_host(lang);
                let key = format!("pin:{title}:{}", source.len());
                mw_dock
                    .inner
                    .genui_dock
                    .pin_explicit(&sid, key, None, source, lang, host);
            })),
            on_open_window: Rc::new(move |title, source| {
                let host = mw_win.genui_host(lang);
                let id = format!("inline-{title}");
                mw_win.inner.genui_windows.open_or_update(
                    Some(&mw_win.window),
                    &id,
                    Some(&title),
                    &source,
                    lang,
                    host,
                );
            }),
            on_toggle_collapsed: None,
            compact: false,
        }
    }

    pub fn show_mcp_genui(&self, id: &str, source: &str, surface: crate::state::GenUiSurface) {
        let lang = self.lang();
        let host = self.genui_host(lang);
        match surface {
            crate::state::GenUiSurface::Panel => {
                let mw_close = self.clone();
                let panel = crate::ui::genui::surfaces::build_panel_view(
                    source,
                    lang,
                    host,
                    Rc::new(move || {
                        mw_close.inner.inspector.show_overview();
                        mw_close.inner.chat_split.set_show_sidebar(false);
                    }),
                );
                self.inner.inspector.show_pane(&panel);
                self.inner.chat_split.set_show_sidebar(true);
            }
            crate::state::GenUiSurface::Dock => {
                let sid = self
                    .inner
                    .state
                    .borrow()
                    .main_session_id
                    .clone()
                    .unwrap_or_else(|| "default".into());
                let key = format!("mcp:{id}:{}", source.len());
                self.inner.genui_dock.pin_explicit(
                    &sid,
                    key,
                    Some(id.to_string()),
                    source.to_string(),
                    lang,
                    host,
                );
            }
            crate::state::GenUiSurface::Window => {
                self.inner.genui_windows.open_or_update(
                    Some(&self.window),
                    id,
                    None,
                    source,
                    lang,
                    host,
                );
            }
        }
    }

    pub fn patch_mcp_genui(&self, id: Option<&str>, patch: &crate::genui::UiPatch) {
        let lang = self.lang();
        let host = self.genui_host(lang);
        if let Some(sid) = self.inner.state.borrow().main_session_id.clone() {
            self.inner
                .genui_dock
                .apply_patch(&sid, id, patch, lang, host.clone());
        }
        self.inner.genui_windows.apply_patch(id, patch, lang, host);
    }

    pub fn close_mcp_genui(&self, id: Option<&str>) {
        self.inner.genui_windows.close(id);
        self.inner.genui_dock.close_by_id(id);
        if id.is_none() {
            self.inner.inspector.show_overview();
        }
    }

    pub fn update_streaming_reasoning(&self) {
        // Hot path during thinking: update the existing label in place.
        // A full refresh_chat() here rebuilt every message widget on each
        // delta, which is what made scrolling/streaming lag.
        let thinking_opt = {
            let st = self.inner.state.borrow();
            st.main_session_id
                .as_ref()
                .and_then(|sid| st.live_sessions.get(sid))
                .and_then(|s| s.messages.last())
                .filter(|m| m.role == MessageRole::Assistant)
                .map(|m| m.thinking.clone())
        };
        if let (Some(text), Some(lbl)) = (
            thinking_opt,
            self.inner.streaming_thinking_label.borrow().clone(),
        ) {
            let trimmed = text.trim();
            if lbl.label() != trimmed {
                self.before_latest_layout();
                lbl.set_label(trimmed);
            }
            self.request_latest_motion();
            return;
        }
        self.refresh_chat();
    }

    fn sync_draft(&self) {
        let key = draft_key_for(&self.inner.state.borrow());
        let previous = self.inner.draft_key.replace(Some(key.clone()));
        let Some(old) = previous else { return };
        if old == key {
            return;
        }
        self.inner.input_history.reset(&old);
        self.inner.input_history.reset(&key);
        self.inner
            .draft_serial
            .set(self.inner.draft_serial.get().wrapping_add(1));
        self.dismiss_attachment_feedback();
        let buf = self.inner.input_view.buffer();
        let draft = Draft {
            text: buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string(),
            cursor: buf.cursor_position(),
            attachments: self.inner.pending_attachments.take(),
        };
        let mut drafts = self.inner.drafts.borrow_mut();
        if !draft.text.is_empty() || !draft.attachments.is_empty() {
            drafts.insert(old, draft);
        }
        let next = drafts.remove(&key).unwrap_or_default();
        drop(drafts);
        self.inner.pending_attachments.replace(next.attachments);
        self.inner.attachments_expanded.set(false);
        buf.set_text(&next.text);
        buf.place_cursor(&buf.iter_at_offset(next.cursor));
        self.hide_slash_popover();
        self.refresh_attachments_strip();
    }

    pub fn refresh_chat(&self) {
        self.refresh_quick_switch();
        self.sync_chat_find();
        self.refresh_first_submit();
        self.refresh_model_selector();
        self.refresh_saved_history();
        self.refresh_agents_count();
        self.refresh_todos();
        self.sync_draft();
        self.refresh_status_only();
        if self.inner.chat_split.shows_sidebar() {
            self.inner.inspector.update(self);
        }

        let container = &self.inner.messages_box;
        let clear = || {
            self.inner.draft_reuse.clear_rows();
            self.before_latest_layout();
            let focus = self.park_latest_focus(container);
            while let Some(c) = container.first_child() {
                container.remove(&c);
            }
            *self.inner.streaming_body_box.borrow_mut() = None;
            *self.inner.streaming_thinking_label.borrow_mut() = None;

            self.inner.last_chat_sig.borrow_mut().clear();
            focus
        };
        let st = self.inner.state.borrow();
        let lang = resolve_lang(&st.config.language);
        let desktop = st.config.appearance.ui_style != "classic";
        let scope = chat_find::TranscriptScope::from_state(&st);
        let mut mounted = chat_find::Mounted::new(scope.clone());
        let mut latest_rows = latest_scroll::Mounted::new(scope.clone());
        let Some(sid) = st.main_session_id.clone() else {
            let _ = clear();
            if desktop {
                container.append(&sidebar::welcome(lang));
            }
            *self.inner.last_rendered_session.borrow_mut() = None;
            drop(st);
            self.mount_chat_find(mounted);
            self.mount_latest_rows(latest_rows);
            return;
        };
        let prev_rendered = self.inner.last_rendered_session.borrow().clone();
        let session_changed = prev_rendered.as_deref() != Some(sid.as_str());
        *self.inner.last_rendered_session.borrow_mut() = Some(sid.clone());

        let Some(sess) = st.live_sessions.get(&sid) else {
            let _ = clear();
            drop(st);
            self.mount_chat_find(mounted);
            self.mount_latest_rows(latest_rows);
            return;
        };

        let show_loaded_start = loaded_start::restored(&st, sess);
        let show_timestamps = st.config.appearance.show_timestamps;
        let expand_thinking = st.config.appearance.expand_thinking;
        let raw_tool_calls = st.config.appearance.raw_tool_calls;
        let reuse = message_actions::Target::from_state(&st, sess).map(Rc::new);
        let same_reuse = match (
            self.inner.draft_reuse.mounted.borrow().as_ref(),
            reuse.as_ref(),
        ) {
            (Some(old), Some(new)) => old.same(new),
            (None, None) => true,
            _ => false,
        };

        // Skip the expensive full rebuild when nothing visible changed
        // (status/usage events also funnel through refresh_chat).
        let sig = {
            let mut h = format!(
                "{sid}|{desktop}|{show_loaded_start}|{show_timestamps}|{expand_thinking}|{raw_tool_calls}|{:?}|{}|{}|{}",
                lang,
                sess.messages.len(),
                sess.is_generating,
                sess.title
            );
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut content = DefaultHasher::new();
            sess.prompts.hash(&mut content);
            tool_signature(&st, &mut content);
            for m in &sess.messages {
                m.text.hash(&mut content);
                m.thinking.hash(&mut content);
                if m.role == MessageRole::User {
                    for a in m.attachments.iter().filter(|a| a.is_image) {
                        // Only the allocation identity, never the image bytes,
                        // participates in frequent transcript signature checks.
                        std::sync::Arc::as_ptr(a).hash(&mut content);
                    }
                }
                h.push_str(&format!(
                    "|{}:{:?}:{}:{}:{}/{}:{:?}",
                    m.id,
                    m.role,
                    m.text.len(),
                    m.thinking.len(),
                    m.tools.len(),
                    m.attachments.len(),
                    m.is_streaming
                ));
                for t in &m.tools {
                    h.push_str(&format!("{:?}{}", t.status, t.duration_s.unwrap_or(-1.0)));
                    tool_fingerprint(t, &mut content);
                }
            }
            h.push_str(&format!("|{}", content.finish()));
            h
        };
        if same_reuse && *self.inner.last_chat_sig.borrow() == sig {
            drop(st);
            return;
        }
        let tool_focus = clear().filter(|_| !session_changed);
        self.inner.draft_reuse.mounted.replace(reuse.clone());
        *self.inner.last_chat_sig.borrow_mut() = sig;

        let msg_count = sess.messages.len();
        if msg_count == 0 && !sess.is_generating && sess.prompts.is_empty() {
            if desktop {
                container.append(&sidebar::welcome(lang));
                drop(st);
                self.mount_chat_find(mounted);
                self.mount_latest_rows(latest_rows);
                return;
            }
            let lang = resolve_lang(&st.config.language);
            let empty = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .halign(gtk4::Align::Center)
                .valign(gtk4::Align::Center)
                .spacing(10)
                .margin_top(48)
                .margin_bottom(48)
                .css_classes(["empty-state"])
                .build();
            let badge = gtk4::Box::builder()
                .halign(gtk4::Align::Center)
                .valign(gtk4::Align::Center)
                .css_classes(["empty-state-badge"])
                .build();
            let badge_icon = gtk4::Image::from_icon_name("accessories-text-editor-symbolic");
            badge_icon.set_pixel_size(26);
            badge.append(&badge_icon);
            empty.append(&badge);
            empty.append(
                &gtk4::Label::builder()
                    .label(tr(lang, "empty_title"))
                    .css_classes(["empty-state-title"])
                    .build(),
            );
            container.append(&empty);
            drop(st);
            self.mount_chat_find(mounted);
            self.mount_latest_rows(latest_rows);
            self.request_latest_motion();
            return;
        }
        let image_scope = scope.map(Rc::new);
        let mut has_loaded_body = false;
        for (idx, msg) in sess.messages.iter().enumerate() {
            let is_last = idx + 1 == msg_count;
            let known_key = format!("{sid}:{}", msg.id);
            let animate = {
                let known = self.inner.known_msg_keys.borrow();
                !known.contains(&known_key) && (!session_changed || msg_count <= 2)
            };
            self.inner.known_msg_keys.borrow_mut().insert(known_key);
            let mut bubble_classes = vec!["user-bubble"];
            if animate {
                bubble_classes.push("msg-enter");
            }
            match &msg.role {
                MessageRole::Notice(n) => {
                    let card = super::widgets::notice_card(n, &msg.text, lang);
                    latest_rows.add(&msg.id, &card);
                    container.append(&card);
                }
                MessageRole::User => {
                    let row = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .halign(if desktop {
                            gtk4::Align::Fill
                        } else {
                            gtk4::Align::End
                        })
                        .spacing(6)
                        .css_classes(bubble_classes)
                        .build();

                    if !msg.attachments.is_empty() {
                        let att_row = gtk4::FlowBox::builder()
                            .selection_mode(gtk4::SelectionMode::None)
                            .min_children_per_line(1)
                            .max_children_per_line(6)
                            .column_spacing(4)
                            .row_spacing(2)
                            .build();
                        for (slot, att) in msg.attachments.iter().enumerate() {
                            if att.is_image {
                                if let Some(thumb) = self.inline_thumbnail(
                                    image_scope.as_ref(),
                                    msg,
                                    idx,
                                    slot,
                                    att,
                                    lang,
                                ) {
                                    att_row.insert(&thumb, -1);
                                }
                            } else {
                                let lbl = gtk4::Label::builder()
                                    .label(&att.name)
                                    .max_width_chars(20)
                                    .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                                    .tooltip_text(&att.name)
                                    .build();
                                att_row.insert(&lbl, -1);
                            }
                        }
                        has_loaded_body |= att_row.first_child().is_some();
                        row.append(&att_row);
                    }

                    let body = (!msg.text.trim().is_empty()).then(|| {
                        let lbl = gtk4::Label::builder()
                            .label(&msg.text)
                            .wrap(true)
                            .wrap_mode(gtk4::pango::WrapMode::WordChar)
                            .selectable(true)
                            .xalign(0.0)
                            .build();
                        row.append(&lbl);
                        mounted.user(&msg.id, idx, &lbl);
                        lbl
                    });
                    has_loaded_body |= body.is_some();
                    let action = body
                        .as_ref()
                        .zip(reuse.as_ref())
                        .map(|(body, target)| (body, idx, target));
                    self.message_actions(&row, sess, msg, lang, show_timestamps, action);
                    latest_rows.add(&msg.id, &row);
                    container.append(&row);
                }
                MessageRole::Assistant => {
                    let mut bubble_classes = vec!["assistant-bubble"];
                    if animate {
                        bubble_classes.push("msg-enter");
                    }
                    let row = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .halign(gtk4::Align::Fill)
                        .spacing(8)
                        .css_classes(bubble_classes)
                        .build();

                    let msg_key = format!("{sid}:{}", msg.id);
                    if !msg.thinking.trim().is_empty() {
                        let think_key = format!("{msg_key}:thinking");
                        let (card, t_lbl) = build_thinking_card_with_default(
                            &msg.thinking,
                            lang,
                            msg.thinking_duration_s,
                            &think_key,
                            &self.inner.expanded_cards,
                            expand_thinking,
                        );
                        if is_last && msg.is_streaming {
                            *self.inner.streaming_thinking_label.borrow_mut() = Some(t_lbl);
                        }
                        row.append(&card);
                    }

                    ToolSteps {
                        state: &self.inner.state,
                        session: &sid,
                        message: msg,
                        lang,
                        expanded: &self.inner.expanded_cards,
                        steps: &self.inner.step_disclosures,
                        previous_focus: tool_focus.as_ref(),
                    }
                    .append(&row);

                    let body_box = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .spacing(8)
                        .css_classes(["assistant-text-body"])
                        .build();
                    let host = self.genui_host(lang);
                    let msg_id_for_collapse = msg.id.clone();
                    let collapsed_set = self.inner.collapsed_genui.clone();
                    let collapsed_set_toggle = self.inner.collapsed_genui.clone();
                    let msg_id_toggle = msg.id.clone();
                    crate::ui::markdown::render_markdown_with_genui(
                        &body_box,
                        &msg.text,
                        lang,
                        Some(&host),
                        move |gidx| {
                            collapsed_set
                                .borrow()
                                .contains(&(msg_id_for_collapse.clone(), gidx))
                        },
                        move |gidx, is_collapsed| {
                            let key = (msg_id_toggle.clone(), gidx);
                            if is_collapsed {
                                collapsed_set_toggle.borrow_mut().insert(key);
                            } else {
                                collapsed_set_toggle.borrow_mut().remove(&key);
                            }
                        },
                        |view| {
                            if !msg.is_streaming {
                                self.mount_code_wrap(&msg.id, idx, lang, view);
                            }
                        },
                    );
                    has_loaded_body |= body_box.first_child().is_some();
                    mounted.assistant(&msg.id, idx, &body_box);
                    if is_last && msg.is_streaming {
                        *self.inner.streaming_body_box.borrow_mut() = Some(body_box.clone());
                    }
                    row.append(&body_box);
                    self.message_actions(&row, sess, msg, lang, show_timestamps, None);
                    latest_rows.add(&msg.id, &row);
                    container.append(&row);
                }
            }
        }

        if show_loaded_start && has_loaded_body {
            // Decorative boundary only: never register it as a Find or
            // reading-position row, or include it in message state.
            container.prepend(&loaded_start::marker(lang));
        }

        self.inner.prompts.append(
            container,
            &sess.prompts,
            lang,
            &self.inner.state,
            &self.inner.ui_tx,
        );
        let dock_sid = sess.live_id.clone();
        let latest_dock = extract_latest_dock_and_patches(&sess.messages);
        drop(st);
        let dock_host = self.genui_host(lang);
        self.inner
            .genui_dock
            .sync_session(Some(&dock_sid), latest_dock, lang, dock_host);
        self.mount_chat_find(mounted);
        self.mount_latest_rows(latest_rows);
        if let Some(focus) = tool_focus {
            focus.restore(container);
        }
        self.request_latest_motion();
    }

    // ── Context popover (ring click) ────────────────────────────────────
    fn open_context_popover(&self, anchor: &gtk4::Button) {
        let pop = gtk4::Popover::new();
        pop.set_parent(anchor);
        pop.connect_closed(|p| {
            if p.parent().is_some() {
                p.unparent();
            }
        });
        pop.set_position(gtk4::PositionType::Top);

        let vbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .margin_start(10)
            .margin_end(10)
            .margin_top(10)
            .margin_bottom(10)
            .width_request(260)
            .build();

        let (usage_line, model_line, live_id) = {
            let st = self.inner.state.borrow();
            let lang = resolve_lang(&st.config.language);
            let usage = st
                .main_session_id
                .as_ref()
                .and_then(|sid| st.live_sessions.get(sid))
                .map(|s| {
                    let u = &s.context_usage;
                    if u.max_tokens > 0 {
                        format!(
                            "{}: {:.1}k / {:.0}k ({}%)",
                            tr(lang, "context_label"),
                            u.used_tokens as f64 / 1000.0,
                            u.max_tokens as f64 / 1000.0,
                            u.percent
                        )
                    } else {
                        format!("{}: 0%", tr(lang, "context_label"))
                    }
                })
                .unwrap_or_else(|| format!("{}: 0%", tr(lang, "context_label")));
            let (provider, model) = if st.main_session_id.is_some() {
                st.chat_model()
            } else {
                ("", "")
            };
            let model = match (provider, model) {
                ("", model) => model.to_owned(),
                (p, "") => p.to_owned(),
                (p, m) => format!("{p} / {m}"),
            };
            (usage, model, st.main_session_id.clone())
        };

        vbox.append(
            &gtk4::Label::builder()
                .label(&usage_line)
                .xalign(0.0)
                .build(),
        );
        if !model_line.trim().is_empty() {
            vbox.append(
                &gtk4::Label::builder()
                    .label(&model_line)
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .css_classes(["dim-label"])
                    .build(),
            );
        }

        let pop_lang = resolve_lang(&self.inner.state.borrow().config.language);
        let compact_btn = gtk4::Button::builder()
            .label(tr(pop_lang, "compact"))
            .tooltip_text(tr(pop_lang, "compact_hint"))
            .sensitive(live_id.is_some())
            .css_classes(["suggested-action"])
            .build();
        let pop_c = pop.downgrade();
        let tx_c = self.inner.ui_tx.clone();
        compact_btn.connect_clicked(move |_| {
            if let Some(p) = pop_c.upgrade() {
                p.popdown();
            }
            if let Some(lid) = &live_id {
                let _ = tx_c.send_blocking(UiCommand::CompressSession {
                    live_session_id: lid.clone(),
                });
            }
        });
        vbox.append(&compact_btn);

        pop.set_child(Some(&vbox));
        pop.popup();
    }

    // ── Slash-command popup ─────────────────────────────────────────────
    fn slash_popover_visible(&self) -> bool {
        self.inner
            .slash_popover
            .borrow()
            .as_ref()
            .map(|p| p.is_visible())
            .unwrap_or(false)
    }

    fn hide_slash_popover(&self) {
        if let Some(pop) = self.inner.slash_popover.borrow().as_ref() {
            pop.popdown();
        }
    }

    fn ensure_slash_popover(&self) {
        if self.inner.slash_popover.borrow().is_some() {
            return;
        }
        let pop = gtk4::Popover::new();
        pop.set_parent(&self.inner.input_view);
        pop.set_position(gtk4::PositionType::Top);
        // Autohide popovers grab keyboard focus, which stole typing from
        // the composer after every character. Keep focus in the TextView
        // and manage dismissal ourselves (pattern break, Esc, complete,
        // focus leaving the composer).
        pop.set_autohide(false);
        pop.add_css_class("slash-popover");

        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Single)
            .css_classes(["slash-command-list"])
            .build();
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(300)
            .propagate_natural_height(true)
            .child(&list)
            .width_request((self.inner.input_view.width() - 24).clamp(192, 520))
            .css_classes(["slash-scroll"])
            .build();
        pop.set_child(Some(&scroll));

        let mw = self.clone();
        list.connect_row_activated(move |_, row| {
            let name = row.widget_name().to_string();
            if !name.is_empty() {
                mw.complete_slash(&name);
            }
        });

        *self.inner.slash_popover.borrow_mut() = Some(pop);
        *self.inner.slash_list.borrow_mut() = Some(list);
    }

    pub fn refresh_slash_popover(&self) {
        if self.inner.draft_reuse.inserting.get() {
            return;
        }
        let buf = self.inner.input_view.buffer();
        let text = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let Some(query) = text.strip_prefix('/') else {
            self.hide_slash_popover();
            return;
        };
        if text.contains('\n') || query.contains(' ') || query.contains('\t') {
            self.hide_slash_popover();
            return;
        }

        self.ensure_slash_popover();
        if let Some(scroll) = self
            .inner
            .slash_popover
            .borrow()
            .as_ref()
            .and_then(|p| p.child())
        {
            scroll.set_width_request((self.inner.input_view.width() - 24).clamp(192, 520));
        }
        let q = query.trim().to_lowercase();
        let cmds: Vec<crate::state::SlashCommand> = {
            let st = self.inner.state.borrow();
            st.slash_commands.clone()
        };
        if cmds.is_empty() {
            // Ask Hermes for its catalog; the popup fills in on arrival
            // (CommandsCatalogLoaded re-triggers this refresh).
            let _ = self
                .inner
                .ui_tx
                .send_blocking(UiCommand::FetchCommandsCatalog);
            self.hide_slash_popover();
            return;
        }

        let Some(list) = self.inner.slash_list.borrow().clone() else {
            return;
        };
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }

        let mut first_row: Option<gtk4::ListBoxRow> = None;
        for cmd in cmds.iter().filter(|c| {
            q.is_empty()
                || c.name.to_lowercase().starts_with(&q)
                || c.name.to_lowercase().contains(&q)
        }) {
            let row = gtk4::ListBoxRow::new();
            row.set_widget_name(&cmd.name);
            let hbox = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(10)
                .margin_start(8)
                .margin_end(8)
                .margin_top(5)
                .margin_bottom(5)
                .build();
            let name_lbl = gtk4::Label::builder()
                .label(format!("/{}", cmd.name))
                .xalign(0.0)
                .css_classes(["heading"])
                .build();
            let desc_lbl = gtk4::Label::builder()
                .label(&cmd.description)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(["dim-label"])
                .build();
            hbox.append(&name_lbl);
            hbox.append(&desc_lbl);
            row.set_child(Some(&hbox));
            if first_row.is_none() {
                first_row = Some(row.clone());
            }
            list.append(&row);
        }
        if let Some(row) = first_row {
            list.select_row(Some(&row));
        }
        if let Some(scroll) = self.slash_scroll() {
            scroll.vadjustment().set_value(0.0);
        }

        let pop = self.inner.slash_popover.borrow().clone();
        if let Some(pop) = pop {
            if !pop.is_visible() {
                pop.popup();
            }
        }
        self.inner.input_view.grab_focus();
    }

    fn slash_scroll(&self) -> Option<gtk4::ScrolledWindow> {
        self.inner
            .slash_popover
            .borrow()
            .as_ref()
            .and_then(|p| p.child())
            .and_then(|w| w.downcast::<gtk4::ScrolledWindow>().ok())
    }

    fn slash_row_bounds(
        scroll: &gtk4::ScrolledWindow,
        list: &gtk4::ListBox,
        row: &gtk4::ListBoxRow,
    ) -> Option<(f64, f64, bool)> {
        if !scroll.is_mapped()
            || !row.is_mapped()
            || row.parent().as_ref() != Some(list.upcast_ref())
        {
            return None;
        }
        let adj = scroll.vadjustment();
        if adj.page_size() <= 0.0 {
            return None;
        }
        let bounds = row.compute_bounds(list).filter(|r| r.height() > 0.0)?;
        let top = f64::from(bounds.y());
        let bottom = f64::from(bounds.y() + bounds.height());
        let visible = top >= adj.value() - 1.0 && bottom <= adj.value() + adj.page_size() + 1.0;
        Some((top, bottom, visible))
    }

    fn reveal_slash_row(&self, row: &gtk4::ListBoxRow, retries: u8) {
        let Some((scroll, list)) = self
            .slash_scroll()
            .zip(self.inner.slash_list.borrow().clone())
        else {
            return;
        };
        if let Some((top, bottom, visible)) = Self::slash_row_bounds(&scroll, &list, row) {
            if !visible {
                let adj = scroll.vadjustment();
                adj.clamp_page(
                    (top - 2.0).max(adj.lower()),
                    (bottom + 2.0).min(adj.upper()),
                );
            }
            if Self::slash_row_bounds(&scroll, &list, row).is_some_and(|(_, _, vis)| vis) {
                return;
            }
        }
        if retries == 0 {
            return;
        }
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        row.add_tick_callback(move |row, _| {
            let (inner, window, row) = (inner.clone(), window.clone(), row.downgrade());
            glib::idle_add_local_once(move || {
                let Some(((inner, window), row)) =
                    inner.upgrade().zip(window.upgrade()).zip(row.upgrade())
                else {
                    return;
                };
                let mw = MainWindow { inner, window };
                let still_selected = mw
                    .inner
                    .slash_list
                    .borrow()
                    .as_ref()
                    .and_then(|l| l.selected_row())
                    .as_ref()
                    == Some(&row);
                if mw.slash_popover_visible() && still_selected {
                    mw.reveal_slash_row(&row, retries - 1);
                }
            });
            glib::ControlFlow::Break
        });
    }

    fn move_slash_selection(&self, delta: isize) {
        let Some(list) = self.inner.slash_list.borrow().clone() else {
            return;
        };
        let mut child = list.first_child();
        let mut rows: Vec<gtk4::ListBoxRow> = Vec::new();
        while let Some(c) = child {
            if let Ok(row) = c.clone().downcast::<gtk4::ListBoxRow>() {
                rows.push(row.clone());
                child = row.next_sibling();
            } else {
                child = c.next_sibling();
            }
        }
        if rows.is_empty() {
            return;
        }
        let cur = list
            .selected_row()
            .and_then(|r| rows.iter().position(|x| x == &r))
            .unwrap_or(0);
        let next = step_slash_index(cur, rows.len(), delta);
        list.select_row(Some(&rows[next]));
        self.reveal_slash_row(&rows[next], 4);
    }

    fn activate_selected_slash(&self) {
        let name = {
            let list = self.inner.slash_list.borrow();
            list.as_ref()
                .and_then(|l| l.selected_row())
                .map(|r| r.widget_name().to_string())
                .filter(|n| !n.is_empty())
        };
        if let Some(name) = name {
            self.complete_slash(&name);
        } else {
            self.refresh_slash_popover();
            if let Some(list) = self.inner.slash_list.borrow().clone() {
                if let Some(row) = list.row_at_index(0) {
                    let name = row.widget_name().to_string();
                    self.complete_slash(&name);
                }
            }
        }
    }

    fn complete_slash(&self, name: &str) {
        let clean = name.trim().trim_start_matches('/');
        let buf = self.inner.input_view.buffer();
        buf.set_text(&format!("/{clean} "));
        let end = buf.end_iter();
        buf.select_range(&end, &end);
        self.hide_slash_popover();
        self.inner.input_view.grab_focus();
    }

    fn open_tools_menu(&self, anchor: &gtk4::Button) {
        let pop = gtk4::Popover::new();
        pop.set_parent(anchor);
        pop.connect_closed(|p| {
            if p.parent().is_some() {
                p.unparent();
            }
        });
        pop.set_position(gtk4::PositionType::Bottom);

        let vbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .margin_start(6)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .width_request(260)
            .build();

        fn menu_row(icon: &str, label: &str, on_click: Rc<dyn Fn()>) -> gtk4::Button {
            let hbox = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(10)
                .build();
            hbox.append(&gtk4::Image::from_icon_name(icon));
            hbox.append(
                &gtk4::Label::builder()
                    .label(label)
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            let btn = gtk4::Button::builder()
                .child(&hbox)
                .css_classes(["flat"])
                .build();
            btn.connect_clicked(move |_| on_click());
            btn
        }

        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        let pop_sk = pop.downgrade();
        let mw_sk = self.clone();
        vbox.append(&menu_row(
            "accessories-dictionary-symbolic",
            tr(lang, "skills"),
            Rc::new(move || {
                if let Some(p) = pop_sk.upgrade() {
                    p.popdown();
                }
                skills::open_skills_manager(
                    &mw_sk.window,
                    mw_sk.inner.state.clone(),
                    mw_sk.inner.ui_tx.clone(),
                );
            }),
        ));

        let pop_mcp = pop.downgrade();
        let mw_mcp = self.clone();
        vbox.append(&menu_row(
            "network-server-symbolic",
            tr(lang, "mcp_servers"),
            Rc::new(move || {
                if let Some(p) = pop_mcp.upgrade() {
                    p.popdown();
                }
                tools::open_mcp_manager(
                    &mw_mcp.window,
                    mw_mcp.inner.state.clone(),
                    mw_mcp.inner.ui_tx.clone(),
                );
            }),
        ));

        let pop_tl = pop.downgrade();
        let mw_tl2 = self.clone();
        vbox.append(&menu_row(
            "preferences-system-symbolic",
            tr(lang, "agent_tools"),
            Rc::new(move || {
                if let Some(p) = pop_tl.upgrade() {
                    p.popdown();
                }
                tools::open_tools_manager(&mw_tl2.window, mw_tl2.inner.state.clone());
            }),
        ));

        let pop_pl = pop.downgrade();
        let mw_pl = self.clone();
        vbox.append(&menu_row(
            "application-x-executable-symbolic",
            tr(lang, "plugins"),
            Rc::new(move || {
                if let Some(p) = pop_pl.upgrade() {
                    p.popdown();
                }
                tools::open_plugins_manager(
                    &mw_pl.window,
                    mw_pl.inner.state.clone(),
                    mw_pl.inner.ui_tx.clone(),
                );
            }),
        ));

        vbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let pop_cp = pop.downgrade();
        let mw_cp = self.clone();
        vbox.append(&menu_row(
            "object-concatenate-symbolic",
            tr(lang, "compact_context"),
            Rc::new(move || {
                if let Some(p) = pop_cp.upgrade() {
                    p.popdown();
                }
                let live_id = mw_cp.inner.state.borrow().main_session_id.clone();
                if let Some(lid) = live_id {
                    let _ = mw_cp.inner.ui_tx.send_blocking(UiCommand::CompressSession {
                        live_session_id: lid,
                    });
                }
            }),
        ));

        let pop_sh = pop.downgrade();
        let mw_sh = self.clone();
        vbox.append(&menu_row(
            "camera-photo-symbolic",
            tr(lang, "screenshot_screen"),
            Rc::new(move || {
                if let Some(p) = pop_sh.upgrade() {
                    p.popdown();
                }
                let (max_w, quality) = {
                    let st = mw_sh.inner.state.borrow();
                    (
                        st.config.screenshot.max_width,
                        st.config.screenshot.jpeg_quality,
                    )
                };
                let _ = mw_sh
                    .inner
                    .ui_tx
                    .send_blocking(UiCommand::CaptureScreenshot {
                        target: CaptureTarget::MainWindow,
                        max_width: max_w,
                        jpeg_quality: quality,
                    });
            }),
        ));

        pop.set_child(Some(&vbox));
        pop.popup();
    }

    fn open_instance_popover(&self, anchor: &gtk4::Button) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        let pop = gtk4::Popover::new();
        pop.set_parent(anchor);
        pop.connect_closed(|p| {
            if p.parent().is_some() {
                p.unparent();
            }
        });

        let vbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .margin_start(6)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .width_request(240)
            .build();

        let (instances, active_id) = {
            let st = self.inner.state.borrow();
            (
                st.config.hermes.instances.clone(),
                st.config.hermes.active_instance_id.clone(),
            )
        };

        for inst in instances {
            let row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(4)
                .build();

            let sel_box = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(8)
                .build();
            sel_box.append(&agent_icon(inst.kind, 18));
            let name_lbl = gtk4::Label::builder()
                .label(&inst.name)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();
            sel_box.append(&name_lbl);
            if inst.id == active_id {
                sel_box.append(&gtk4::Image::from_icon_name("object-select-symbolic"));
            }

            let sel_btn = gtk4::Button::builder()
                .child(&sel_box)
                .hexpand(true)
                .css_classes(["flat"])
                .build();

            let pop_s = pop.downgrade();
            let mw_s = self.clone();
            let id_s = inst.id.clone();
            sel_btn.connect_clicked(move |_| {
                if let Some(p) = pop_s.upgrade() {
                    p.popdown();
                }
                mw_s.switch_instance(&id_s);
            });
            row.append(&sel_btn);

            if !inst.is_local {
                let del_btn = gtk4::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text(tr(lang, "delete"))
                    .css_classes(["flat", "destructive-action"])
                    .build();
                let pop_d = pop.downgrade();
                let mw_d = self.clone();
                let id_d = inst.id.clone();
                del_btn.connect_clicked(move |_| {
                    if let Some(p) = pop_d.upgrade() {
                        p.popdown();
                    }
                    mw_d.delete_instance(&id_d);
                });
                row.append(&del_btn);
            }

            vbox.append(&row);
        }

        vbox.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

        let add_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        add_box.append(&gtk4::Image::from_icon_name("list-add-symbolic"));
        add_box.append(&gtk4::Label::new(Some(tr(lang, "add_instance"))));
        let add_btn = gtk4::Button::builder()
            .child(&add_box)
            .css_classes(["flat"])
            .build();
        let pop_a = pop.downgrade();
        let mw_a = self.clone();
        add_btn.connect_clicked(move |_| {
            if let Some(p) = pop_a.upgrade() {
                p.popdown();
            }
            mw_a.open_add_instance_dialog();
        });
        vbox.append(&add_btn);

        pop.set_child(Some(&vbox));
        pop.popup();
    }

    pub(super) fn show_backend_notice(&self, message: &str) {
        let msg = message.replace('\0', "�");
        self.inner
            .notices
            .add_toast(adw::Toast::builder().title(msg).use_markup(false).build());
    }

    pub(super) fn show_error(&self, message: &str) {
        let alert = adw::AlertDialog::new(
            Some(self.lang().t("Ошибка", "Error", "Fehler")),
            Some(message),
        );
        alert.add_response("ok", "OK");
        alert.present(Some(&self.window));
    }

    pub(super) fn new_window(
        &self,
        profile: Option<&str>,
        session: Option<&str>,
    ) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut process = std::process::Command::new(exe);
        process.arg("--new-window");
        let active = self.inner.state.borrow().config.active_instance();
        if let Some(name) =
            profile.or_else(|| (!active.profile.is_empty()).then_some(active.profile.as_str()))
        {
            process.arg(format!("--profile={name}"));
        } else {
            process.arg(format!("--instance={}", active.id));
        }
        if let Some(id) = session {
            process.arg(format!("--session={id}"));
        }
        let mut child = process.spawn().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    pub(super) fn select_profile(&self, name: &str, startup: bool) -> Result<(), String> {
        let mut st = self.inner.state.borrow_mut();
        let id = st.config.register_profile(name)?;
        if startup {
            if st.config.hermes.startup_instance_id.as_deref() == Some(&id) {
                st.config.hermes.startup_instance_id = None;
            } else {
                st.config.hermes.startup_instance_id = Some(id);
            }
            return st.config.save();
        }
        drop(st);
        self.switch_instance(&id);
        Ok(())
    }

    pub(super) fn default_profile(&self) -> Option<String> {
        let st = self.inner.state.borrow();
        let h = &st.config.hermes;
        let id = h.startup_instance_id.as_ref()?;
        h.instances
            .iter()
            .find(|i| &i.id == id)
            .map(|i| i.profile.clone())
    }

    pub(super) fn profile_changed(&self, old: &str, new: Option<&str>) {
        let mut st = self.inner.state.borrow_mut();
        let h = &mut st.config.hermes;
        let id = format!("hermes-profile-{old}");
        if let Some(new) = new {
            let next = format!("hermes-profile-{new}");
            for i in &mut h.instances {
                if i.id == id {
                    i.id = next.clone();
                    i.profile = new.into();
                    i.name = format!("Hermes · {new}");
                }
            }
            if h.startup_instance_id.as_ref() == Some(&id) {
                h.startup_instance_id = Some(next.clone());
            }
            if let Some(pins) = h.pins.remove(&id) {
                h.pins.insert(next, pins);
            }
        } else {
            h.instances.retain(|i| i.id != id);
            h.pins.remove(&id);
            if h.startup_instance_id.as_ref() == Some(&id) {
                h.startup_instance_id = None;
            }
        }
        let active = h.active_instance_id == id;
        let target = new
            .map(|s| format!("hermes-profile-{s}"))
            .unwrap_or_else(|| "local".into());
        if !active {
            let _ = st.config.save();
        }
        drop(st);
        if active {
            self.switch_instance(&target);
        }
    }

    fn switch_instance(&self, id: &str) {
        let new_cfg = {
            let mut st = self.inner.state.borrow_mut();
            let mut next = st.config.clone();
            if let Err(e) = next.select_instance(id).and_then(|_| next.save()) {
                drop(st);
                self.show_error(&e);
                return;
            }
            *st = AppState::new(next.clone());
            st.connection = ConnectionStatus::Connecting;
            next
        };
        self.return_to_chat();
        self.inner.chat_split.set_show_sidebar(false);
        self.inner.last_sessions_sig.borrow_mut().clear();
        self.inner.last_chat_sig.borrow_mut().clear();
        self.inner.known_msg_keys.borrow_mut().clear();
        self.refresh_model_selector();
        self.refresh_connection();
        self.refresh_sessions();
        self.refresh_chat();
        let _ = self.inner.ui_tx.try_send(UiCommand::Reconnect(new_cfg));
    }

    fn delete_instance(&self, id: &str) {
        let need_reconnect = {
            let mut st = self.inner.state.borrow_mut();
            st.config.hermes.instances.retain(|i| i.id != id);
            st.config.hermes.pins.remove(id);
            if st.config.hermes.startup_instance_id.as_deref() == Some(id) {
                st.config.hermes.startup_instance_id = None;
            }
            let was_active = st.config.hermes.active_instance_id == id;
            if was_active {
                st.config.hermes.active_instance_id = "local".to_string();
                let active = st.config.active_instance();
                st.config.hermes.ws_url = active.ws_url;
                st.config.hermes.auth_token = active.auth_token;
            }
            let _ = st.config.save();
            was_active
        };
        if need_reconnect {
            self.switch_instance("local");
        }
    }

    fn open_add_instance_dialog(&self) {
        let lang = resolve_lang(&self.inner.state.borrow().config.language);
        let dialog = gtk4::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title(tr(lang, "new_instance"))
            .default_width(420)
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

        let selected_kind = Rc::new(RefCell::new(AgentKind::Hermes));
        let kind_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .homogeneous(true)
            .build();

        let make_kind_btn = |kind: AgentKind| {
            let b_box = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(6)
                .halign(gtk4::Align::Center)
                .build();
            b_box.append(&agent_icon(kind, 28));
            b_box.append(&gtk4::Label::new(Some(kind.label())));
            gtk4::ToggleButton::builder()
                .child(&b_box)
                .css_classes(["agent-choice-card"])
                .build()
        };

        let btn_hermes = make_kind_btn(AgentKind::Hermes);
        let btn_openclaw = make_kind_btn(AgentKind::OpenClaw);
        let btn_acp = make_kind_btn(AgentKind::Acp);
        btn_hermes.set_active(true);
        btn_openclaw.set_group(Some(&btn_hermes));
        btn_acp.set_group(Some(&btn_hermes));
        kind_row.append(&btn_hermes);
        kind_row.append(&btn_openclaw);
        kind_row.append(&btn_acp);

        let name_entry = gtk4::Entry::builder()
            .placeholder_text(tr(lang, "name"))
            .build();
        let url_entry = gtk4::Entry::builder()
            .placeholder_text("ws://host:9119/api/ws")
            .build();
        let token_entry = gtk4::PasswordEntry::builder()
            .placeholder_text(tr(lang, "auth_token"))
            .show_peek_icon(true)
            .build();
        let acp_cmd_entry = gtk4::Entry::builder()
            .placeholder_text(tr(lang, "acp_command_hint"))
            .visible(false)
            .build();
        let acp_args_entry = gtk4::Entry::builder()
            .placeholder_text(tr(lang, "acp_args_hint"))
            .visible(false)
            .build();

        let sync_fields = {
            let u = url_entry.clone();
            let t = token_entry.clone();
            let ac = acp_cmd_entry.clone();
            let aa = acp_args_entry.clone();
            let sk = selected_kind.clone();
            move |kind: AgentKind| {
                *sk.borrow_mut() = kind;
                let is_acp = kind == AgentKind::Acp;
                u.set_visible(!is_acp);
                t.set_visible(!is_acp);
                ac.set_visible(is_acp);
                aa.set_visible(is_acp);
                match kind {
                    AgentKind::Hermes => u.set_placeholder_text(Some("ws://host:9119/api/ws")),
                    AgentKind::OpenClaw => u.set_placeholder_text(Some("ws://127.0.0.1:18789")),
                    AgentKind::Acp => {}
                }
            }
        };

        let sf1 = sync_fields.clone();
        btn_hermes.connect_toggled(move |b| {
            if b.is_active() {
                sf1(AgentKind::Hermes);
            }
        });
        let sf2 = sync_fields.clone();
        btn_openclaw.connect_toggled(move |b| {
            if b.is_active() {
                sf2(AgentKind::OpenClaw);
            }
        });
        let sf3 = sync_fields.clone();
        btn_acp.connect_toggled(move |b| {
            if b.is_active() {
                sf3(AgentKind::Acp);
            }
        });

        let hbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk4::Align::End)
            .margin_top(6)
            .build();
        let cancel_btn = gtk4::Button::with_label(tr(lang, "cancel"));
        let save_btn = gtk4::Button::builder()
            .label(tr(lang, "save"))
            .css_classes(["suggested-action"])
            .build();

        let dlg_c = dialog.clone();
        cancel_btn.connect_clicked(move |_| dlg_c.close());

        let dlg_s = dialog.clone();
        let mw_s = self.clone();
        let n_e = name_entry.clone();
        let u_e = url_entry.clone();
        let t_e = token_entry.clone();
        let ac_e = acp_cmd_entry.clone();
        let aa_e = acp_args_entry.clone();
        let sk_s = selected_kind.clone();
        save_btn.connect_clicked(move |_| {
            let kind = *sk_s.borrow();
            let name = n_e.text().trim().to_string();
            if name.is_empty() {
                return;
            }
            let id = uuid::Uuid::new_v4().to_string();
            let inst = if kind == AgentKind::Acp {
                let cmd = ac_e.text().trim().to_string();
                if cmd.is_empty() {
                    return;
                }
                let args: Vec<String> = aa_e
                    .text()
                    .split_whitespace()
                    .map(|s| s.to_string())
                    .collect();
                HermesInstance {
                    id: id.clone(),
                    name,
                    kind,
                    ws_url: String::new(),
                    auth_token: String::new(),
                    acp_command: cmd,
                    acp_args: args,
                    is_local: false,
                    profile: String::new(),
                }
            } else {
                let raw_url = u_e.text().trim().to_string();
                if raw_url.is_empty() {
                    return;
                }
                let ws_url = if kind == AgentKind::Hermes {
                    normalize_ws_url(&raw_url)
                } else {
                    raw_url
                };
                HermesInstance {
                    id: id.clone(),
                    name,
                    kind,
                    ws_url,
                    auth_token: t_e.text().to_string(),
                    acp_command: String::new(),
                    acp_args: Vec::new(),
                    is_local: false,
                    profile: String::new(),
                }
            };
            {
                let mut st = mw_s.inner.state.borrow_mut();
                st.config.hermes.instances.push(inst);
                let _ = st.config.save();
            }
            dlg_s.close();
            mw_s.switch_instance(&id);
        });

        hbox.append(&cancel_btn);
        hbox.append(&save_btn);
        vbox.append(&kind_row);
        vbox.append(&name_entry);
        vbox.append(&url_entry);
        vbox.append(&token_entry);
        vbox.append(&acp_cmd_entry);
        vbox.append(&acp_args_entry);
        vbox.append(&hbox);
        dialog.set_child(Some(&vbox));
        dialog.present();
    }
}

fn draw_context_ring(cr: &gtk4::cairo::Context, width: f64, height: f64, percent: u8) {
    let cx = width / 2.0;
    let cy = height / 2.0;
    let r = (width.min(height) / 2.0) - 3.0;
    let lw = 2.6;

    cr.set_line_width(lw);
    cr.set_source_rgba(0.6, 0.6, 0.65, 0.25);
    cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
    let _ = cr.stroke();

    if percent > 0 {
        let frac = (percent as f64 / 100.0).clamp(0.0, 1.0);
        let start = -std::f64::consts::FRAC_PI_2;
        let end = start + frac * std::f64::consts::TAU;
        if percent >= 85 {
            cr.set_source_rgba(0.94, 0.27, 0.27, 0.95);
        } else if percent >= 60 {
            cr.set_source_rgba(0.96, 0.62, 0.04, 0.95);
        } else {
            cr.set_source_rgba(0.22, 0.74, 0.52, 0.95);
        }
        cr.arc(cx, cy, r, start, end);
        let _ = cr.stroke();
    }
}

pub(super) fn format_message_time(ts: f64) -> Option<(String, String)> {
    if !ts.is_finite() || ts <= 0.0 {
        return None;
    }
    let dt = Local.timestamp_opt(ts as i64, 0).single()?;
    let short = if dt.date_naive() == Local::now().date_naive() {
        dt.format("%H:%M").to_string()
    } else {
        dt.format("%d.%m %H:%M").to_string()
    };
    let full = dt.format("%Y-%m-%d %H:%M:%S").to_string();
    Some((short, full))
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

pub(in crate::ui) fn gtk_text_direction(dir: crate::config::TextDirection) -> gtk4::TextDirection {
    match dir {
        crate::config::TextDirection::Auto => gtk4::TextDirection::None,
        crate::config::TextDirection::Ltr => gtk4::TextDirection::Ltr,
        crate::config::TextDirection::Rtl => gtk4::TextDirection::Rtl,
    }
}

const MAX_DRAFT_TITLE_CHARS: usize = 48;

fn derive_draft_title(text: &str) -> String {
    let Some(line) = text.lines().find(|l| !l.trim().is_empty()) else {
        return String::new();
    };
    let trimmed = line.trim();
    let stripped = if trimmed.starts_with('/') {
        trimmed
            .split_once(char::is_whitespace)
            .map(|(_, tail)| tail)
            .unwrap_or("")
    } else {
        trimmed
    };
    let body = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    if body.is_empty() {
        return String::new();
    }
    if body.chars().count() <= MAX_DRAFT_TITLE_CHARS {
        return body;
    }
    let cut: String = body.chars().take(MAX_DRAFT_TITLE_CHARS).collect();
    let kept = match cut.rfind(' ') {
        Some(byte_idx) if cut[..byte_idx].chars().count() > MAX_DRAFT_TITLE_CHARS / 2 => {
            &cut[..byte_idx]
        }
        _ => cut.as_str(),
    };
    let clean = kept.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':' | '—' | '-')
    });
    format!("{clean}…")
}

fn step_slash_index(current: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    let last = len - 1;
    if delta >= 0 {
        current.saturating_add(delta as usize).min(last)
    } else {
        current.saturating_sub(delta.unsigned_abs()).min(last)
    }
}

fn last_settled_assistant_reply(messages: &[ChatMessage]) -> Option<String> {
    messages
        .iter()
        .rev()
        .find(|m| {
            matches!(m.role, MessageRole::Assistant) && !m.is_streaming && !m.text.trim().is_empty()
        })
        .map(|m| m.text.clone())
}

#[cfg(test)]
mod message_time_tests {
    use super::{
        derive_draft_title, format_message_time, last_settled_assistant_reply, step_slash_index,
        ChatMessage, MainWindow, MessageRole,
    };

    fn msg(role: MessageRole, text: &str, is_streaming: bool) -> ChatMessage {
        ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            role,
            text: text.into(),
            thinking: String::new(),
            thinking_duration_s: None,
            tools: Vec::new(),
            attachments: Vec::new(),
            is_streaming,
            timestamp: None,
        }
    }

    #[test]
    fn format_message_time_rejects_invalid_and_formats_valid() {
        assert_eq!(format_message_time(0.0), None);
        assert_eq!(format_message_time(-1.0), None);
        assert_eq!(format_message_time(f64::NAN), None);
        let (short, full) = format_message_time(1_700_000_000.0).expect("valid timestamp");
        assert!(short.contains(':'));
        assert!(full.contains('-') && full.contains(':'));
    }

    #[test]
    fn last_settled_assistant_reply_skips_streaming_empty_and_user_messages() {
        assert_eq!(last_settled_assistant_reply(&[]), None);
        assert_eq!(
            last_settled_assistant_reply(&[
                msg(MessageRole::User, "hello", false),
                msg(MessageRole::Assistant, "   \n ", false),
                msg(MessageRole::Assistant, "partial", true),
            ]),
            None
        );
        assert_eq!(
            last_settled_assistant_reply(&[
                msg(MessageRole::Assistant, "first", false),
                msg(MessageRole::User, "next", false),
                msg(MessageRole::Assistant, "second", false),
                msg(MessageRole::User, "follow up", false),
                msg(MessageRole::Assistant, "streaming...", true),
            ]),
            Some("second".to_string())
        );
    }

    #[test]
    fn derive_draft_title_handles_commands_whitespace_and_utf8_truncation() {
        assert_eq!(derive_draft_title(""), "");
        assert_eq!(derive_draft_title("  \n\t\n "), "");
        assert_eq!(derive_draft_title("/compact"), "");
        assert_eq!(derive_draft_title("/skin   "), "");
        assert_eq!(derive_draft_title("/model   claude   opus"), "claude opus");
        assert_eq!(
            derive_draft_title("\n\n  First   meaningful   line\nSecond line"),
            "First meaningful line"
        );
        let long_ru = "Пожалуйста помоги разобраться с настройкой локального сервера в контейнере";
        let truncated = derive_draft_title(long_ru);
        assert!(truncated.ends_with('…'));
        assert!(truncated.chars().count() <= 49);
        assert!(!truncated.contains("контейнере"));
        let unbroken = "а".repeat(60);
        let hard_cut = derive_draft_title(&unbroken);
        assert_eq!(hard_cut.chars().count(), 49);
        assert!(hard_cut.ends_with('…'));
    }

    #[test]
    fn step_slash_index_clamps_within_bounds() {
        assert_eq!(step_slash_index(0, 0, 1), 0);
        assert_eq!(step_slash_index(3, 0, -1), 0);
        assert_eq!(step_slash_index(0, 5, -1), 0);
        assert_eq!(step_slash_index(0, 5, 1), 1);
        assert_eq!(step_slash_index(4, 5, 1), 4);
        assert_eq!(step_slash_index(1, 25, 6), 7);
        assert_eq!(step_slash_index(22, 25, 6), 24);
        assert_eq!(step_slash_index(8, 25, -6), 2);
        assert_eq!(step_slash_index(3, 25, -6), 0);
    }

    #[test]
    #[ignore = "requires a private GTK display"]
    fn slash_popover_scroll_workflows() {
        use crate::{
            config::Config,
            state::{AppState, SlashCommand},
        };
        use gtk4::{gio, glib, prelude::*};
        use libadwaita as adw;
        use std::{cell::RefCell, rc::Rc, time::Duration};

        let app = adw::Application::builder()
            .application_id("poly.caduceus.slash-scroll-test")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let cfg = Config {
            onboarding_completed: true,
            language: "en".into(),
            ..Default::default()
        };
        crate::load_css(&cfg.appearance);
        let mut st = AppState::new(cfg);
        st.slash_commands = (0..25)
            .map(|i| SlashCommand {
                name: format!("cmd-{i:02}"),
                description: format!("Command description #{i}"),
                category: "general".into(),
            })
            .collect();
        let (tx, _rx) = async_channel::unbounded();
        let mw = MainWindow::new(&app, Rc::new(RefCell::new(st)), tx);
        mw.window.set_default_size(900, 720);
        mw.present();

        glib::MainContext::default().block_on(async {
            mw.inner.input_view.buffer().set_text("/");
            let mut ready = false;
            for _ in 0..80 {
                glib::timeout_future(Duration::from_millis(25)).await;
                if mw.slash_popover_visible() {
                    if let Some(scroll) = mw.slash_scroll() {
                        let adj = scroll.vadjustment();
                        if scroll.is_mapped()
                            && adj.upper() > adj.page_size()
                            && adj.page_size() > 0.0
                        {
                            ready = true;
                            break;
                        }
                    }
                }
            }
            assert!(
                ready,
                "slash popover scroll viewport did not map with overflow"
            );

            let scroll = mw.slash_scroll().unwrap();
            let list = mw.inner.slash_list.borrow().clone().unwrap();

            for _ in 0..20 {
                mw.move_slash_selection(1);
            }
            for _ in 0..40 {
                glib::timeout_future(Duration::from_millis(25)).await;
                let selected = list.selected_row().unwrap();
                if MainWindow::slash_row_bounds(&scroll, &list, &selected)
                    .is_some_and(|(_, _, vis)| vis)
                    && scroll.vadjustment().value() > 0.0
                {
                    break;
                }
            }
            let down_selected = list.selected_row().unwrap();
            assert_eq!(down_selected.widget_name(), "cmd-20");
            assert!(
                scroll.vadjustment().value() > 0.0,
                "expected viewport to scroll down, value={}",
                scroll.vadjustment().value()
            );
            assert!(
                MainWindow::slash_row_bounds(&scroll, &list, &down_selected)
                    .is_some_and(|(_, _, vis)| vis),
                "expected selected row cmd-20 to be visible in viewport"
            );

            for _ in 0..20 {
                mw.move_slash_selection(-1);
            }
            for _ in 0..40 {
                glib::timeout_future(Duration::from_millis(25)).await;
                let selected = list.selected_row().unwrap();
                if MainWindow::slash_row_bounds(&scroll, &list, &selected)
                    .is_some_and(|(_, _, vis)| vis)
                    && scroll.vadjustment().value() <= 1.0
                {
                    break;
                }
            }
            let up_selected = list.selected_row().unwrap();
            assert_eq!(up_selected.widget_name(), "cmd-00");
            assert!(
                scroll.vadjustment().value() <= 1.0,
                "expected viewport to scroll back to top, value={}",
                scroll.vadjustment().value()
            );
            assert!(
                MainWindow::slash_row_bounds(&scroll, &list, &up_selected)
                    .is_some_and(|(_, _, vis)| vis),
                "expected selected row cmd-00 to be visible in viewport"
            );
        });
    }
}
