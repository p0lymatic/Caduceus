use crate::apply_appearance_css;
use crate::config::{normalize_ws_url, AgentKind};
use crate::i18n::{hermes_setting, resolve_lang, tr};
use crate::state::{AppState, ConnectionStatus, UiCommand};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn hex(c: &gtk4::gdk::RGBA) -> String {
    let byte = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(c.red()),
        byte(c.green()),
        byte(c.blue())
    )
}

type SyncCallback = (u64, Rc<dyn Fn()>);
thread_local! {
    static ACTIVE_HERMES_SYNC: RefCell<Option<SyncCallback>> = const { RefCell::new(None) };
    static NEXT_SYNC_ID: Cell<u64> = const { Cell::new(1) };
}

pub fn notify_hermes_config_loaded() {
    ACTIVE_HERMES_SYNC.with(|c| {
        if let Some((_, cb)) = c.borrow().as_ref() {
            cb();
        }
    });
}

mod hermes;
pub use hermes::connection_changed;

pub fn open_preferences(
    parent: &impl IsA<gtk4::Window>,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    on_route_change: Rc<dyn Fn()>,
) {
    open_preferences_inner(parent, state, ui_tx, on_route_change, None, None, None);
}

fn open_preferences_inner(
    parent: &impl IsA<gtk4::Window>,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    on_route_change: Rc<dyn Fn()>,
    initial_page: Option<String>,
    initial_width: Option<i32>,
    initial_height: Option<i32>,
) {
    let parent_win: gtk4::Window = parent.clone().upcast();
    let cfg = state.borrow().config.clone();
    let lang = resolve_lang(&cfg.language);
    let active_inst = cfg.active_instance();

    let win = adw::PreferencesWindow::builder()
        .transient_for(&parent_win)
        .modal(true)
        .title(tr(lang, "settings"))
        .default_width(initial_width.filter(|w| *w > 0).unwrap_or(640))
        .default_height(initial_height.filter(|h| *h > 0).unwrap_or(700))
        .build();

    // ── Page 1: Подключение ──────────────────────────────────────────────────
    let conn_page = adw::PreferencesPage::builder()
        .name("connection")
        .title(tr(lang, "connection"))
        .icon_name("network-server-symbolic")
        .build();

    let (conn_text, conn_tooltip) = match &state.borrow().connection {
        ConnectionStatus::Connected => (tr(lang, "connected"), None),
        ConnectionStatus::Connecting => (tr(lang, "connecting"), None),
        ConnectionStatus::Disconnected => (tr(lang, "disconnected"), None),
        ConnectionStatus::Error(e) => (tr(lang, "error"), Some(e.clone())),
    };

    let conn_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "connection"))
        .build();

    let ws_row = adw::EntryRow::builder()
        .title(tr(lang, "ws_url"))
        .text(&active_inst.ws_url)
        .visible(active_inst.kind != AgentKind::Acp)
        .build();
    let token_row = adw::PasswordEntryRow::builder()
        .title(tr(lang, "auth_token"))
        .text(&active_inst.auth_token)
        .visible(active_inst.kind != AgentKind::Acp)
        .build();
    let acp_cmd_row = adw::EntryRow::builder()
        .title(tr(lang, "acp_command"))
        .text(&active_inst.acp_command)
        .visible(active_inst.kind == AgentKind::Acp)
        .build();

    let status_row = adw::ActionRow::builder().title(tr(lang, "status")).build();
    let status_lbl = gtk4::Label::builder()
        .label(conn_text)
        .valign(gtk4::Align::Center)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(18)
        .css_classes(["dim-label"])
        .build();
    if let Some(tip) = conn_tooltip {
        status_lbl.set_tooltip_text(Some(&tip));
    }
    let reconnect_btn = gtk4::Button::builder()
        .label(tr(lang, "reconnect"))
        .valign(gtk4::Align::Center)
        .build();
    status_row.add_suffix(&status_lbl);
    status_row.add_suffix(&reconnect_btn);

    conn_group.add(&ws_row);
    conn_group.add(&token_row);
    conn_group.add(&acp_cmd_row);
    conn_group.add(&status_row);
    conn_page.add(&conn_group);

    let shot_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "screenshots"))
        .build();
    let max_w_row = adw::SpinRow::with_range(320.0, 3840.0, 64.0);
    max_w_row.set_title(tr(lang, "screenshot_max_width"));
    max_w_row.set_value(cfg.screenshot.max_width as f64);

    let quality_row = adw::SpinRow::with_range(10.0, 100.0, 5.0);
    quality_row.set_title(tr(lang, "jpeg_quality"));
    quality_row.set_value(cfg.screenshot.jpeg_quality as f64);

    let hide_shot_row = adw::SwitchRow::builder()
        .title(tr(lang, "hide_on_capture"))
        .active(cfg.screenshot.hide_window_during_capture)
        .build();
    shot_group.add(&max_w_row);
    shot_group.add(&quality_row);
    shot_group.add(&hide_shot_row);
    conn_page.add(&shot_group);

    let spot_group = adw::PreferencesGroup::builder().title("Spotlight").build();
    let spot_w_row = super::spotlight::window_width_row(lang, cfg.spotlight.width);
    let spot_rise_row = super::spotlight::launch_rise_row(lang, cfg.spotlight.launch_rise);
    spot_group.add(&spot_rise_row);
    spot_group.add(&spot_w_row);
    let (spot_pin, hide_focus_row) =
        super::keep_above::spotlight_rows(&spot_group, &cfg.spotlight, lang);
    let session_rows =
        super::spotlight::session::SessionRows::new(&spot_group, &cfg.spotlight, lang);
    conn_page.add(&spot_group);

    let ov_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "overlay"))
        .build();
    let overlay_pin = super::keep_above::pin_row(&ov_group, cfg.overlay.always_on_top, lang);
    let mcp_bind_row = adw::EntryRow::builder()
        .title(tr(lang, "overlay_mcp_bind"))
        .text(&cfg.overlay.mcp_bind)
        .build();
    let mcp_token_row = adw::PasswordEntryRow::builder()
        .title(tr(lang, "overlay_mcp_token"))
        .text(&cfg.overlay.mcp_auth_token)
        .build();
    let top_off_row = adw::SpinRow::with_range(0.0, 128.0, 2.0);
    top_off_row.set_title(tr(lang, "top_bar_offset"));
    top_off_row.set_value(cfg.overlay.top_bar_offset_px as f64);
    let dur_row = adw::SpinRow::with_range(1.0, 60.0, 1.0);
    dur_row.set_title(tr(lang, "display_duration"));
    dur_row.set_value(cfg.overlay.default_duration_sec as f64);
    ov_group.add(&mcp_bind_row);
    ov_group.add(&mcp_token_row);
    ov_group.add(&top_off_row);
    ov_group.add(&dur_row);
    conn_page.add(&ov_group);

    let power_group = adw::PreferencesGroup::builder()
        .title(super::keep_awake::group_title(lang))
        .build();
    let keep_awake_labels =
        super::keep_awake::MODES.map(|m| super::keep_awake::mode_label(m, lang));
    let keep_awake_model = gtk4::StringList::new(&keep_awake_labels);
    let keep_awake_idx = super::keep_awake::MODES
        .iter()
        .position(|&m| m == cfg.keep_awake)
        .unwrap_or(1) as u32;
    let keep_awake_row = adw::ComboRow::builder()
        .title(super::keep_awake::row_title(lang))
        .subtitle(super::keep_awake::row_subtitle(lang))
        .model(&keep_awake_model)
        .selected(keep_awake_idx)
        .build();
    power_group.add(&keep_awake_row);
    conn_page.add(&power_group);

    let notif_group = adw::PreferencesGroup::builder()
        .title(lang.t("Уведомления", "Notifications", "Benachrichtigungen"))
        .build();
    let notif_enabled_row = adw::SwitchRow::builder()
        .title(lang.t(
            "Системные уведомления",
            "Desktop notifications",
            "Systembenachrichtigungen",
        ))
        .active(cfg.notifications.enabled)
        .build();
    let notif_prompts_row = adw::SwitchRow::builder()
        .title(lang.t(
            "Запросы разрешений и уточнений",
            "Approvals and clarification prompts",
            "Genehmigungen und Rückfragen",
        ))
        .active(cfg.notifications.prompts)
        .sensitive(cfg.notifications.enabled)
        .build();
    let notif_done_row = adw::SwitchRow::builder()
        .title(lang.t(
            "Завершение ответа",
            "Completed replies",
            "Abgeschlossene Antworten",
        ))
        .active(cfg.notifications.turn_done)
        .sensitive(cfg.notifications.enabled)
        .build();
    let notif_error_row = adw::SwitchRow::builder()
        .title(lang.t("Ошибки ответа", "Reply errors", "Antwortfehler"))
        .active(cfg.notifications.turn_error)
        .sensitive(cfg.notifications.enabled)
        .build();
    notif_group.add(&notif_enabled_row);
    notif_group.add(&notif_prompts_row);
    notif_group.add(&notif_done_row);
    notif_group.add(&notif_error_row);
    conn_page.add(&notif_group);

    // ── Page 2: Внешний вид ──────────────────────────────────────────────────
    let app_page = adw::PreferencesPage::builder()
        .name("appearance")
        .title(tr(lang, "appearance"))
        .icon_name("starred-symbolic")
        .build();

    let lang_group = adw::PreferencesGroup::new();
    let langs = ["auto", "ru", "en", "de"];
    let lang_labels = [tr(lang, "auto_lang"), "Русский", "English", "Deutsch"];
    let lang_model = gtk4::StringList::new(&lang_labels);
    let lang_idx = langs.iter().position(|&s| s == cfg.language).unwrap_or(0) as u32;
    let lang_row = adw::ComboRow::builder()
        .title(tr(lang, "language"))
        .model(&lang_model)
        .selected(lang_idx)
        .build();
    lang_group.add(&lang_row);
    let ui_style_row = adw::ComboRow::builder()
        .title(tr(lang, "ui_style"))
        .model(&gtk4::StringList::new(&[
            "Hermes Desktop",
            tr(lang, "ui_classic"),
        ]))
        .selected(if cfg.appearance.ui_style == "classic" {
            1
        } else {
            0
        })
        .build();
    lang_group.add(&ui_style_row);
    app_page.add(&lang_group);

    let typo_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "typography"))
        .build();
    let font_sz_row = adw::SpinRow::with_range(11.0, 22.0, 1.0);
    font_sz_row.set_title(tr(lang, "font_size"));
    font_sz_row.set_value(cfg.appearance.font_size as f64);

    let chat_font_row = adw::EntryRow::builder()
        .title(lang.t("Шрифт чата", "Chat font", "Chat-Schriftart"))
        .text(&cfg.appearance.chat_font)
        .tooltip_text(lang.t(
            "Оставьте пустым для системного шрифта (например, Inter, Atkinson Hyperlegible, Lexend)",
            "Leave empty for system font (e.g. Inter, Atkinson Hyperlegible, Lexend)",
            "Leer lassen für Systemschrift (z. B. Inter, Atkinson Hyperlegible, Lexend)",
        ))
        .build();

    let mono_font_row = adw::EntryRow::builder()
        .title(tr(lang, "mono_font"))
        .text(&cfg.appearance.mono_font)
        .build();

    let code_sz_row = adw::SpinRow::with_range(10.0, 20.0, 1.0);
    code_sz_row.set_title(tr(lang, "code_font_size"));
    code_sz_row.set_value(cfg.appearance.code_font_size as f64);

    let text_dirs = [
        crate::config::TextDirection::Auto,
        crate::config::TextDirection::Ltr,
        crate::config::TextDirection::Rtl,
    ];
    let text_dir_labels = [
        lang.t("Авто", "Auto", "Automatisch"),
        lang.t(
            "Слева направо (LTR)",
            "Left to right (LTR)",
            "Links nach rechts (LTR)",
        ),
        lang.t(
            "Справа налево (RTL)",
            "Right to left (RTL)",
            "Rechts nach links (RTL)",
        ),
    ];
    let text_dir_idx = text_dirs
        .iter()
        .position(|&d| d == cfg.appearance.text_direction)
        .unwrap_or(0) as u32;
    let text_dir_row = adw::ComboRow::builder()
        .title(lang.t("Направление текста", "Text direction", "Textrichtung"))
        .model(&gtk4::StringList::new(&text_dir_labels))
        .selected(text_dir_idx)
        .build();

    typo_group.add(&font_sz_row);
    typo_group.add(&chat_font_row);
    typo_group.add(&mono_font_row);
    typo_group.add(&code_sz_row);
    typo_group.add(&text_dir_row);
    app_page.add(&typo_group);

    let style_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "style"))
        .build();

    let accents = ["system", "amber", "blue", "green", "purple", "rose", "teal"];
    let accent_labels = [
        tr(lang, "accent_system"),
        tr(lang, "accent_amber"),
        tr(lang, "accent_blue"),
        tr(lang, "accent_green"),
        tr(lang, "accent_purple"),
        tr(lang, "accent_rose"),
        tr(lang, "accent_teal"),
    ];
    let accent_model = gtk4::StringList::new(&accent_labels);
    let accent_idx = accents
        .iter()
        .position(|&s| s == cfg.appearance.accent_preset)
        .unwrap_or(0) as u32;
    let accent_row = adw::ComboRow::builder()
        .title(tr(lang, "accent_color"))
        .model(&accent_model)
        .selected(accent_idx)
        .build();

    let bubble_styles = ["filled", "outlined", "minimal"];
    let bubble_labels = [
        tr(lang, "bubble_filled"),
        tr(lang, "bubble_outlined"),
        tr(lang, "bubble_minimal"),
    ];
    let bubble_model = gtk4::StringList::new(&bubble_labels);
    let bubble_idx = bubble_styles
        .iter()
        .position(|&s| s == cfg.appearance.bubble_style)
        .unwrap_or(0) as u32;
    let bubble_row = adw::ComboRow::builder()
        .title(tr(lang, "bubble_style"))
        .model(&bubble_model)
        .selected(bubble_idx)
        .build();

    let user_bubble_alpha_row = adw::SpinRow::with_range(0.0, 100.0, 5.0);
    user_bubble_alpha_row.set_title(lang.t(
        "Прозрачность моих сообщений (%)",
        "Your message transparency (%)",
        "Transparenz eigener Nachrichten (%)",
    ));
    user_bubble_alpha_row.set_value(cfg.appearance.user_bubble_transparency.min(100) as f64);

    let spacings = ["compact", "normal", "spacious"];
    let spacing_labels = [
        tr(lang, "spacing_compact"),
        tr(lang, "spacing_normal"),
        tr(lang, "spacing_spacious"),
    ];
    let spacing_model = gtk4::StringList::new(&spacing_labels);
    let spacing_idx = spacings
        .iter()
        .position(|&s| s == cfg.appearance.message_spacing)
        .unwrap_or(1) as u32;
    let spacing_row = adw::ComboRow::builder()
        .title(tr(lang, "message_spacing"))
        .model(&spacing_model)
        .selected(spacing_idx)
        .build();

    let sidebar_density_labels = super::main_window::sidebar::SIDEBAR_DENSITIES
        .map(|d| super::main_window::sidebar::density_label(d, lang));
    let sidebar_density_model = gtk4::StringList::new(&sidebar_density_labels);
    let sidebar_density_idx = super::main_window::sidebar::SIDEBAR_DENSITIES
        .iter()
        .position(|&d| d == cfg.appearance.sidebar_density)
        .unwrap_or(0) as u32;
    let sidebar_density_row = adw::ComboRow::builder()
        .title(lang.t(
            "Плотность списка чатов",
            "Sidebar density",
            "Dichte der Chatliste",
        ))
        .model(&sidebar_density_model)
        .selected(sidebar_density_idx)
        .build();

    let sidebar_sort_labels = super::main_window::sidebar::SIDEBAR_SORTS
        .map(|s| super::main_window::sidebar::sort_label(s, lang));
    let sidebar_sort_model = gtk4::StringList::new(&sidebar_sort_labels);
    let sidebar_sort_idx = super::main_window::sidebar::SIDEBAR_SORTS
        .iter()
        .position(|&s| s == cfg.appearance.sidebar_sort)
        .unwrap_or(0) as u32;
    let sidebar_sort_row = adw::ComboRow::builder()
        .title(lang.t("Сортировка чатов", "Chat sort order", "Chat-Sortierung"))
        .model(&sidebar_sort_model)
        .selected(sidebar_sort_idx)
        .build();

    let radius_row = adw::SpinRow::with_range(0.0, 24.0, 2.0);
    radius_row.set_title(tr(lang, "card_radius"));
    radius_row.set_value(cfg.appearance.card_radius as f64);

    let width_row = adw::SpinRow::with_range(600.0, 1400.0, 20.0);
    width_row.set_title(tr(lang, "chat_width"));
    width_row.set_value(cfg.appearance.chat_max_width as f64);

    let anim_row = adw::SwitchRow::builder()
        .title(tr(lang, "animations"))
        .active(cfg.appearance.animations_enabled)
        .build();

    let show_timestamps_row = adw::SwitchRow::builder()
        .title(lang.t(
            "Время сообщений",
            "Message timestamps",
            "Zeitstempel anzeigen",
        ))
        .active(cfg.appearance.show_timestamps)
        .build();

    let show_statusbar_row = adw::SwitchRow::builder()
        .title(lang.t("Строка состояния", "Status bar", "Statusleiste"))
        .active(cfg.appearance.show_statusbar)
        .build();

    let expand_thinking_row = adw::SwitchRow::builder()
        .title(lang.t(
            "Разворачивать размышления",
            "Expand thinking by default",
            "Überlegungen standardmäßig ausklappen",
        ))
        .active(cfg.appearance.expand_thinking)
        .build();

    let raw_tool_calls_row = adw::SwitchRow::builder()
        .title(lang.t(
            "Сырой JSON в вызовах инструментов",
            "Raw JSON for tool calls",
            "Rohes JSON für Werkzeugaufrufe",
        ))
        .subtitle(lang.t(
            "Показывать исходный JSON вместо форматированного вида",
            "Show raw JSON instead of formatted view",
            "Rohes JSON statt formatierter Ansicht anzeigen",
        ))
        .active(cfg.appearance.raw_tool_calls)
        .build();

    style_group.add(&accent_row);
    style_group.add(&bubble_row);
    style_group.add(&user_bubble_alpha_row);
    style_group.add(&spacing_row);
    style_group.add(&sidebar_density_row);
    style_group.add(&sidebar_sort_row);
    style_group.add(&radius_row);
    style_group.add(&width_row);
    style_group.add(&show_timestamps_row);
    style_group.add(&show_statusbar_row);
    style_group.add(&expand_thinking_row);
    style_group.add(&raw_tool_calls_row);
    style_group.add(&anim_row);
    app_page.add(&style_group);

    let panel_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "panels"))
        .build();
    let panel_bg_pick =
        gtk4::ColorDialogButton::new(Some(gtk4::ColorDialog::builder().with_alpha(false).build()));
    panel_bg_pick.set_valign(gtk4::Align::Center);
    let panel_fg_pick =
        gtk4::ColorDialogButton::new(Some(gtk4::ColorDialog::builder().with_alpha(false).build()));
    panel_fg_pick.set_valign(gtk4::Align::Center);
    let panel_bg_auto = Rc::new(Cell::new(cfg.appearance.panel_bg.trim().is_empty()));
    let panel_fg_auto = Rc::new(Cell::new(cfg.appearance.panel_fg.trim().is_empty()));
    let initial = |value: &str, fallback: &str| {
        gtk4::gdk::RGBA::parse(if value.trim().is_empty() {
            fallback
        } else {
            value
        })
        .unwrap_or_else(|_| gtk4::gdk::RGBA::parse(fallback).expect("valid fallback"))
    };
    panel_bg_pick.set_rgba(&initial(&cfg.appearance.panel_bg, "#f2f5fc"));
    panel_fg_pick.set_rgba(&initial(&cfg.appearance.panel_fg, "#333846"));

    let panel_bg_row = adw::ActionRow::builder()
        .title(tr(lang, "panel_background"))
        .subtitle(if panel_bg_auto.get() {
            tr(lang, "system_color")
        } else {
            ""
        })
        .build();
    let panel_fg_row = adw::ActionRow::builder()
        .title(tr(lang, "panel_text"))
        .subtitle(if panel_fg_auto.get() {
            tr(lang, "system_color")
        } else {
            ""
        })
        .build();
    let bg_reset = gtk4::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text(tr(lang, "panel_reset"))
        .valign(gtk4::Align::Center)
        .visible(!panel_bg_auto.get())
        .css_classes(["flat"])
        .build();
    let fg_reset = gtk4::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text(tr(lang, "panel_reset"))
        .valign(gtk4::Align::Center)
        .visible(!panel_fg_auto.get())
        .css_classes(["flat"])
        .build();
    panel_bg_row.add_suffix(&panel_bg_pick);
    panel_bg_row.add_suffix(&bg_reset);
    panel_fg_row.add_suffix(&panel_fg_pick);
    panel_fg_row.add_suffix(&fg_reset);
    panel_group.add(&panel_bg_row);
    panel_group.add(&panel_fg_row);
    app_page.add(&panel_group);

    let comp_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "composer"))
        .build();
    let comp_model_row = adw::SwitchRow::builder()
        .title(tr(lang, "composer_show_model"))
        .active(cfg.appearance.composer_show_model)
        .build();
    let comp_timer_row = adw::SwitchRow::builder()
        .title(tr(lang, "composer_show_timer"))
        .active(cfg.appearance.composer_show_timer)
        .build();
    let comp_ctx_row = adw::SwitchRow::builder()
        .title(tr(lang, "composer_show_context"))
        .active(cfg.appearance.composer_show_context)
        .build();
    let comp_max_h_row = adw::SpinRow::with_range(80.0, 360.0, 20.0);
    comp_max_h_row.set_title(tr(lang, "composer_max_height"));
    comp_max_h_row.set_value(cfg.appearance.composer_max_height as f64);
    comp_group.add(&comp_model_row);
    comp_group.add(&comp_timer_row);
    comp_group.add(&comp_ctx_row);
    comp_group.add(&comp_max_h_row);
    app_page.add(&comp_group);

    let update_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "updates"))
        .build();
    let version_row = adw::ActionRow::builder()
        .title(crate::version::title())
        .subtitle(format!("v{}", crate::version::VERSION))
        .build();
    let check_updates = gtk4::Button::builder()
        .label(tr(lang, "update_check"))
        .valign(gtk4::Align::Center)
        .css_classes(["flat"])
        .build();
    version_row.add_suffix(&check_updates);
    update_group.add(&version_row);
    app_page.add(&update_group);

    {
        let win = win.downgrade();
        check_updates.connect_clicked(move |button| {
            button.set_sensitive(false);
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(crate::updates::check(crate::version::VERSION));
            });
            let win = win.clone();
            let button = button.clone();
            gtk4::glib::spawn_future_local(async move {
                let result = rx.recv().await.unwrap_or_else(|_| Err("cancelled".into()));
                button.set_sensitive(true);
                let Some(win) = win.upgrade() else {
                    return;
                };
                match result {
                    Ok(Some(release)) => {
                        let dialog = adw::AlertDialog::new(
                            Some(tr(lang, "update_available")),
                            Some(&format!(
                                "{}\n\n{}",
                                release.version,
                                release
                                    .notes
                                    .lines()
                                    .take(12)
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            )),
                        );
                        dialog.add_response("later", tr(lang, "update_later"));
                        dialog.add_response("open", tr(lang, "update_open"));
                        dialog.set_default_response(Some("open"));
                        dialog.set_close_response("later");
                        dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
                        let page = release.page.clone();
                        let win_next = win.clone();
                        dialog.connect_response(None, move |_, response| {
                            if response == "open" {
                                let launcher = gtk4::UriLauncher::new(&page);
                                launcher.launch(
                                    Some(&win_next),
                                    None::<&gtk4::gio::Cancellable>,
                                    |_| {},
                                );
                            }
                        });
                        dialog.present(Some(&win));
                    }
                    Ok(None) => {
                        let dialog = adw::AlertDialog::new(
                            Some(tr(lang, "updates")),
                            Some(tr(lang, "update_current")),
                        );
                        dialog.add_response("close", "OK");
                        dialog.present(Some(&win));
                    }
                    Err(err) => {
                        tracing::warn!("Update check failed: {err}");
                        let dialog = adw::AlertDialog::new(
                            Some(tr(lang, "updates")),
                            Some(tr(lang, "update_failed")),
                        );
                        dialog.add_response("close", "OK");
                        dialog.present(Some(&win));
                    }
                }
            });
        });
    }

    // ── Page 3: Hermes ───────────────────────────────────────────────────────
    let (hermes_page, sync_hermes) = hermes::page(&state, &ui_tx, lang);

    win.add(&conn_page);
    win.add(&app_page);
    win.add(&hermes_page);
    if let Some(page) = initial_page.as_deref() {
        win.set_visible_page_name(page);
    }

    let sync_id = NEXT_SYNC_ID.with(|c| {
        let id = c.get();
        c.set(id + 1);
        id
    });
    ACTIVE_HERMES_SYNC.with(|c| *c.borrow_mut() = Some((sync_id, sync_hermes.clone())));
    sync_hermes();

    let win_weak = win.downgrade();
    let parent_weak = parent_win.downgrade();

    let save_and_notify = {
        let state = state.clone();
        let ui_tx = ui_tx.clone();
        let win_weak = win_weak.clone();
        let parent_weak = parent_weak.clone();
        let ws_row = ws_row.clone();
        let token_row = token_row.clone();
        let acp_cmd_row = acp_cmd_row.clone();
        let max_w_row = max_w_row.clone();
        let quality_row = quality_row.clone();
        let hide_shot_row = hide_shot_row.clone();
        let hide_focus_row = hide_focus_row.clone();
        let spot_pin = spot_pin.clone();
        let overlay_pin = overlay_pin.clone();
        let session_rows = session_rows.clone();
        let spot_w_row = spot_w_row.clone();
        let spot_rise_row = spot_rise_row.clone();
        let mcp_bind_row = mcp_bind_row.clone();
        let mcp_token_row = mcp_token_row.clone();
        let top_off_row = top_off_row.clone();
        let dur_row = dur_row.clone();
        let keep_awake_row = keep_awake_row.clone();
        let notif_enabled_row = notif_enabled_row.clone();
        let notif_prompts_row = notif_prompts_row.clone();
        let notif_done_row = notif_done_row.clone();
        let notif_error_row = notif_error_row.clone();
        let font_sz_row = font_sz_row.clone();
        let chat_font_row = chat_font_row.clone();
        let mono_font_row = mono_font_row.clone();
        let code_sz_row = code_sz_row.clone();
        let text_dir_row = text_dir_row.clone();
        let accent_row = accent_row.clone();
        let bubble_row = bubble_row.clone();
        let user_bubble_alpha_row = user_bubble_alpha_row.clone();
        let spacing_row = spacing_row.clone();
        let sidebar_density_row = sidebar_density_row.clone();
        let sidebar_sort_row = sidebar_sort_row.clone();
        let radius_row = radius_row.clone();
        let width_row = width_row.clone();
        let show_timestamps_row = show_timestamps_row.clone();
        let show_statusbar_row = show_statusbar_row.clone();
        let expand_thinking_row = expand_thinking_row.clone();
        let raw_tool_calls_row = raw_tool_calls_row.clone();
        let anim_row = anim_row.clone();
        let lang_row = lang_row.clone();
        let ui_style_row = ui_style_row.clone();
        let comp_model_row = comp_model_row.clone();
        let comp_timer_row = comp_timer_row.clone();
        let comp_ctx_row = comp_ctx_row.clone();
        let comp_max_h_row = comp_max_h_row.clone();
        let panel_bg_pick = panel_bg_pick.clone();
        let panel_fg_pick = panel_fg_pick.clone();
        let panel_bg_auto = panel_bg_auto.clone();
        let panel_fg_auto = panel_fg_auto.clone();

        Rc::new(move |reconnect: bool| {
            let old_lang = resolve_lang(&state.borrow().config.language);
            let old_style = state.borrow().config.appearance.ui_style.clone();
            let old_sidebar = (
                state.borrow().config.appearance.sidebar_density,
                state.borrow().config.appearance.sidebar_sort,
            );
            let old_chat_display = (
                state.borrow().config.appearance.show_timestamps,
                state.borrow().config.appearance.expand_thinking,
                state.borrow().config.appearance.raw_tool_calls,
                state.borrow().config.appearance.show_statusbar,
                state.borrow().config.appearance.text_direction,
            );
            let old_connection = state.borrow().config.active_instance();
            let (new_cfg, lang_changed) = {
                let mut st = state.borrow_mut();
                let active_id = st.config.hermes.active_instance_id.clone();
                let new_url = normalize_ws_url(&ws_row.text());
                let new_tok = token_row.text().to_string();
                let new_acp = acp_cmd_row.text().trim().to_string();
                st.config.hermes.ws_url = new_url.clone();
                st.config.hermes.auth_token = new_tok.clone();
                if let Some(inst) = st
                    .config
                    .hermes
                    .instances
                    .iter_mut()
                    .find(|i| i.id == active_id)
                {
                    if inst.kind == AgentKind::Hermes {
                        inst.ws_url = new_url;
                    } else if inst.kind == AgentKind::OpenClaw {
                        inst.ws_url = ws_row.text().trim().to_string();
                    }
                    inst.auth_token = new_tok;
                    inst.acp_command = new_acp;
                }
                st.config.screenshot.max_width = max_w_row.value().round() as u32;
                st.config.screenshot.jpeg_quality = quality_row.value().round() as u8;
                st.config.screenshot.hide_window_during_capture = hide_shot_row.is_active();
                st.config.spotlight.hide_on_focus_lost = hide_focus_row.is_active();
                st.config.spotlight.always_on_top = spot_pin.is_active();
                st.config.overlay.always_on_top = overlay_pin.is_active();
                session_rows.apply(&mut st.config.spotlight);
                st.config.spotlight.width = spot_w_row.value().round() as i32;
                st.config.spotlight.launch_rise = spot_rise_row.value().round() as i32;
                st.config.overlay.mcp_bind = mcp_bind_row.text().trim().to_string();
                st.config.overlay.mcp_auth_token = mcp_token_row.text().trim().to_string();
                st.config.overlay.top_bar_offset_px = top_off_row.value().round() as i32;
                st.config.overlay.default_duration_sec = dur_row.value().round() as u64;
                st.config.keep_awake = super::keep_awake::MODES
                    .get(keep_awake_row.selected() as usize)
                    .copied()
                    .unwrap_or_default();
                let notifs_on = notif_enabled_row.is_active();
                notif_prompts_row.set_sensitive(notifs_on);
                notif_done_row.set_sensitive(notifs_on);
                notif_error_row.set_sensitive(notifs_on);
                st.config.notifications.enabled = notifs_on;
                st.config.notifications.prompts = notif_prompts_row.is_active();
                st.config.notifications.turn_done = notif_done_row.is_active();
                st.config.notifications.turn_error = notif_error_row.is_active();

                st.config.appearance.font_size = font_sz_row.value().round() as u32;
                st.config.appearance.chat_font = chat_font_row.text().trim().to_string();
                st.config.appearance.mono_font = mono_font_row.text().trim().to_string();
                st.config.appearance.code_font_size = code_sz_row.value().round() as u32;
                st.config.appearance.text_direction = text_dirs
                    .get(text_dir_row.selected() as usize)
                    .copied()
                    .unwrap_or_default();
                st.config.appearance.accent_preset = accents
                    .get(accent_row.selected() as usize)
                    .unwrap_or(&"system")
                    .to_string();
                st.config.appearance.bubble_style = bubble_styles
                    .get(bubble_row.selected() as usize)
                    .unwrap_or(&"filled")
                    .to_string();
                st.config.appearance.user_bubble_transparency =
                    user_bubble_alpha_row.value().round().clamp(0.0, 100.0) as u8;
                st.config.appearance.message_spacing = spacings
                    .get(spacing_row.selected() as usize)
                    .unwrap_or(&"normal")
                    .to_string();
                st.config.appearance.sidebar_density =
                    super::main_window::sidebar::SIDEBAR_DENSITIES
                        .get(sidebar_density_row.selected() as usize)
                        .copied()
                        .unwrap_or_default();
                st.config.appearance.sidebar_sort = super::main_window::sidebar::SIDEBAR_SORTS
                    .get(sidebar_sort_row.selected() as usize)
                    .copied()
                    .unwrap_or_default();
                st.config.appearance.card_radius = radius_row.value().round() as u32;
                st.config.appearance.chat_max_width = width_row.value().round() as i32;
                st.config.appearance.show_timestamps = show_timestamps_row.is_active();
                st.config.appearance.show_statusbar = show_statusbar_row.is_active();
                st.config.appearance.expand_thinking = expand_thinking_row.is_active();
                st.config.appearance.raw_tool_calls = raw_tool_calls_row.is_active();
                st.config.appearance.animations_enabled = anim_row.is_active();
                st.config.appearance.ui_style = if ui_style_row.selected() == 1 {
                    "classic".into()
                } else {
                    "hermes".into()
                };
                st.config.appearance.panel_bg = if panel_bg_auto.get() {
                    String::new()
                } else {
                    hex(&panel_bg_pick.rgba())
                };
                st.config.appearance.panel_fg = if panel_fg_auto.get() {
                    String::new()
                } else {
                    hex(&panel_fg_pick.rgba())
                };
                st.config.language = langs
                    .get(lang_row.selected() as usize)
                    .unwrap_or(&"auto")
                    .to_string();
                st.config.appearance.composer_show_model = comp_model_row.is_active();
                st.config.appearance.composer_show_timer = comp_timer_row.is_active();
                st.config.appearance.composer_show_context = comp_ctx_row.is_active();
                st.config.appearance.composer_max_height = comp_max_h_row.value().round() as i32;

                apply_appearance_css(&st.config.appearance);
                if let Err(err) = st.config.save() {
                    tracing::warn!("Failed to save config: {err}");
                }
                let new_lang = resolve_lang(&st.config.language);
                (st.config.clone(), new_lang != old_lang)
            };
            if let Some(window) = parent_weak.upgrade() {
                super::keep_above::sync(&window, &new_cfg);
                super::keep_awake::sync_state(&window, &state.borrow());
            }
            let connection = new_cfg.active_instance();
            if old_connection.ws_url != connection.ws_url
                || old_connection.auth_token != connection.auth_token
                || old_connection.profile != connection.profile
            {
                on_route_change();
                connection_changed(&state);
            }
            let cmd = if reconnect {
                UiCommand::Reconnect(new_cfg)
            } else {
                UiCommand::UpdateConfig(new_cfg)
            };
            let _ = ui_tx.send_blocking(cmd);
            let sidebar_changed = {
                let st = state.borrow();
                st.config.appearance.ui_style != old_style
                    || (
                        st.config.appearance.sidebar_density,
                        st.config.appearance.sidebar_sort,
                    ) != old_sidebar
                    || (
                        st.config.appearance.show_timestamps,
                        st.config.appearance.expand_thinking,
                        st.config.appearance.raw_tool_calls,
                        st.config.appearance.show_statusbar,
                        st.config.appearance.text_direction,
                    ) != old_chat_display
            };
            if sidebar_changed && !lang_changed {
                crate::i18n::notify_language_changed();
            }

            if lang_changed {
                let state_next = state.clone();
                let tx_next = ui_tx.clone();
                let on_route_change = on_route_change.clone();
                let win_weak = win_weak.clone();
                let parent_weak = parent_weak.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(0),
                    move || {
                        crate::i18n::notify_language_changed();
                        let (Some(win_ref), Some(parent_ref)) =
                            (win_weak.upgrade(), parent_weak.upgrade())
                        else {
                            return;
                        };
                        let page = win_ref.visible_page_name().map(|s| s.to_string());
                        let width = win_ref.width();
                        let height = win_ref.height();
                        open_preferences_inner(
                            &parent_ref,
                            state_next,
                            tx_next,
                            on_route_change,
                            page,
                            Some(width),
                            Some(height),
                        );
                        win_ref.close();
                    },
                );
            }
        })
    };

    let cb = save_and_notify.clone();
    reconnect_btn.connect_clicked(move |_| cb(true));

    macro_rules! wire_change {
        ($row:expr, $sig:ident) => {{
            let cb = save_and_notify.clone();
            $row.$sig(move |_| cb(false));
        }};
    }

    wire_change!(ws_row, connect_changed);
    wire_change!(token_row, connect_changed);
    wire_change!(acp_cmd_row, connect_changed);
    wire_change!(max_w_row, connect_value_notify);
    wire_change!(quality_row, connect_value_notify);
    wire_change!(hide_shot_row, connect_active_notify);
    wire_change!(hide_focus_row, connect_active_notify);
    wire_change!(spot_pin, connect_active_notify);
    wire_change!(overlay_pin, connect_active_notify);
    let cb = save_and_notify.clone();
    session_rows.connect_changed(move |_| cb(false));
    wire_change!(spot_w_row, connect_value_notify);
    wire_change!(spot_rise_row, connect_value_notify);
    wire_change!(mcp_bind_row, connect_changed);
    wire_change!(mcp_token_row, connect_changed);
    wire_change!(top_off_row, connect_value_notify);
    wire_change!(dur_row, connect_value_notify);
    wire_change!(keep_awake_row, connect_selected_notify);
    wire_change!(notif_enabled_row, connect_active_notify);
    wire_change!(notif_prompts_row, connect_active_notify);
    wire_change!(notif_done_row, connect_active_notify);
    wire_change!(notif_error_row, connect_active_notify);
    wire_change!(font_sz_row, connect_value_notify);
    wire_change!(chat_font_row, connect_changed);
    wire_change!(mono_font_row, connect_changed);
    wire_change!(code_sz_row, connect_value_notify);
    wire_change!(text_dir_row, connect_selected_notify);
    wire_change!(accent_row, connect_selected_notify);
    wire_change!(bubble_row, connect_selected_notify);
    wire_change!(user_bubble_alpha_row, connect_value_notify);
    wire_change!(spacing_row, connect_selected_notify);
    wire_change!(sidebar_density_row, connect_selected_notify);
    wire_change!(sidebar_sort_row, connect_selected_notify);
    wire_change!(radius_row, connect_value_notify);
    wire_change!(width_row, connect_value_notify);
    wire_change!(show_timestamps_row, connect_active_notify);
    wire_change!(show_statusbar_row, connect_active_notify);
    wire_change!(expand_thinking_row, connect_active_notify);
    wire_change!(raw_tool_calls_row, connect_active_notify);
    wire_change!(anim_row, connect_active_notify);
    wire_change!(lang_row, connect_selected_notify);
    wire_change!(ui_style_row, connect_selected_notify);
    wire_change!(comp_model_row, connect_active_notify);
    wire_change!(comp_timer_row, connect_active_notify);
    wire_change!(comp_ctx_row, connect_active_notify);
    wire_change!(comp_max_h_row, connect_value_notify);

    {
        let cb = save_and_notify.clone();
        let auto = panel_bg_auto.clone();
        let row = panel_bg_row.clone();
        let reset = bg_reset.clone();
        panel_bg_pick.connect_rgba_notify(move |_| {
            auto.set(false);
            row.set_subtitle("");
            reset.set_visible(true);
            cb(false);
        });
    }
    {
        let cb = save_and_notify.clone();
        let auto = panel_fg_auto.clone();
        let row = panel_fg_row.clone();
        let reset = fg_reset.clone();
        panel_fg_pick.connect_rgba_notify(move |_| {
            auto.set(false);
            row.set_subtitle("");
            reset.set_visible(true);
            cb(false);
        });
    }
    {
        let cb = save_and_notify.clone();
        let auto = panel_bg_auto.clone();
        let row = panel_bg_row.clone();
        let reset = bg_reset.clone();
        bg_reset.connect_clicked(move |_| {
            auto.set(true);
            row.set_subtitle(tr(lang, "system_color"));
            reset.set_visible(false);
            cb(false);
        });
    }
    {
        let cb = save_and_notify.clone();
        let auto = panel_fg_auto.clone();
        let row = panel_fg_row.clone();
        let reset = fg_reset.clone();
        fg_reset.connect_clicked(move |_| {
            auto.set(true);
            row.set_subtitle(tr(lang, "system_color"));
            reset.set_visible(false);
            cb(false);
        });
    }

    win.connect_close_request(move |_| {
        ACTIVE_HERMES_SYNC.with(|c| {
            let mut guard = c.borrow_mut();
            if guard.as_ref().map(|(id, _)| *id) == Some(sync_id) {
                *guard = None;
            }
        });
        gtk4::glib::Propagation::Proceed
    });

    win.present();
}
