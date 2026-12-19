use crate::apply_appearance_css;
use crate::config::{normalize_ws_url, AgentKind};
use crate::i18n::{hermes_setting, resolve_lang, tr};
use crate::state::{AppState, ConnectionStatus, UiCommand};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum HermesKind {
    Bool,
    Number,
    Choice,
}

struct HermesSpec {
    group: &'static str,
    key: &'static str,
    kind: HermesKind,
    choices: &'static [&'static str],
}

const HERMES_SPECS: &[HermesSpec] = &[
    HermesSpec {
        group: "hermes_agent_behavior",
        key: "agent.max_turns",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_agent_behavior",
        key: "agent.run_budget_seconds",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_agent_behavior",
        key: "agent.gateway_timeout",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_agent_behavior",
        key: "agent.reasoning_echo",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_agent_behavior",
        key: "agent.verify_on_stop",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_approvals",
        key: "approvals.destructive_slash_confirm",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_approvals",
        key: "approvals.mcp_reload_confirm",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_approvals",
        key: "approvals.approvers_only",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_approvals",
        key: "approvals.timeout",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_approvals",
        key: "approvals.denial_breaker_threshold",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_approvals",
        key: "approvals.cron_mode",
        kind: HermesKind::Choice,
        choices: &["deny", "approve"],
    },
    HermesSpec {
        group: "hermes_approvals",
        key: "approvals.unattended_mode",
        kind: HermesKind::Choice,
        choices: &["deny", "approve"],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.show_reasoning",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.reasoning_full",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.bell_on_complete",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.bell_on_prompt",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.timestamps",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.busy_input_mode",
        kind: HermesKind::Choice,
        choices: &["interrupt", "queue", "steer"],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.interim_assistant_messages",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_display",
        key: "display.compact",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_compression",
        key: "compression.enabled",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_compression",
        key: "compression.threshold",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_compression",
        key: "compression.target_ratio",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_compression",
        key: "compression.protect_last_n",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_compression",
        key: "compression.max_attempts",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_compression",
        key: "compression.progress_notices",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_terminal",
        key: "terminal.timeout",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_terminal",
        key: "terminal.persistent_shell",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_terminal",
        key: "terminal.process_wait_auto_notify",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_web",
        key: "web.cache_enabled",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_web",
        key: "web.cache_ttl_minutes",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_web",
        key: "web.extract_char_limit",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_web",
        key: "web.keyless_fallback",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_browser",
        key: "browser.headed",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_browser",
        key: "browser.inactivity_timeout",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_browser",
        key: "browser.command_timeout",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_browser",
        key: "browser.allow_private_urls",
        kind: HermesKind::Bool,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_tools",
        key: "tool_output.max_bytes",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_tools",
        key: "tool_output.max_lines",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_tools",
        key: "file_read_max_chars",
        kind: HermesKind::Number,
        choices: &[],
    },
    HermesSpec {
        group: "hermes_tools",
        key: "mcp_discovery_timeout",
        kind: HermesKind::Number,
        choices: &[],
    },
];

enum HermesRowHandle {
    Bool {
        key: &'static str,
        row: adw::SwitchRow,
    },
    Entry {
        key: &'static str,
        row: adw::EntryRow,
    },
    Choice {
        key: &'static str,
        row: adw::ComboRow,
        values: &'static [&'static str],
    },
}

fn json_path<'a>(val: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    path.split('.').try_fold(val, |cur, part| cur.get(part))
}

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

    let hermes_loading = Rc::new(RefCell::new(false));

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
    let hide_focus_row = adw::SwitchRow::builder()
        .title(tr(lang, "hide_on_focus_lost"))
        .active(cfg.spotlight.hide_on_focus_lost)
        .build();
    let spot_w_row = adw::SpinRow::with_range(480.0, 1200.0, 20.0);
    spot_w_row.set_title(tr(lang, "window_width"));
    spot_w_row.set_value(cfg.spotlight.width as f64);
    spot_group.add(&hide_focus_row);
    spot_group.add(&spot_w_row);
    conn_page.add(&spot_group);

    let ov_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "overlay"))
        .build();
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

    let mono_font_row = adw::EntryRow::builder()
        .title(tr(lang, "mono_font"))
        .text(&cfg.appearance.mono_font)
        .build();

    let code_sz_row = adw::SpinRow::with_range(10.0, 20.0, 1.0);
    code_sz_row.set_title(tr(lang, "code_font_size"));
    code_sz_row.set_value(cfg.appearance.code_font_size as f64);
    typo_group.add(&font_sz_row);
    typo_group.add(&mono_font_row);
    typo_group.add(&code_sz_row);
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

    style_group.add(&accent_row);
    style_group.add(&bubble_row);
    style_group.add(&spacing_row);
    style_group.add(&radius_row);
    style_group.add(&width_row);
    style_group.add(&anim_row);
    app_page.add(&style_group);

    let comp_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "composer"))
        .build();
    let comp_two_row = adw::SwitchRow::builder()
        .title(tr(lang, "composer_two_row"))
        .active(cfg.appearance.composer_two_row)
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
    comp_group.add(&comp_two_row);
    comp_group.add(&comp_model_row);
    comp_group.add(&comp_timer_row);
    comp_group.add(&comp_ctx_row);
    comp_group.add(&comp_max_h_row);
    app_page.add(&comp_group);

    // ── Page 3: Hermes ───────────────────────────────────────────────────────
    let hermes_page = adw::PreferencesPage::builder()
        .name("hermes")
        .title("Hermes")
        .icon_name("emblem-system-symbolic")
        .build();

    let h_group = adw::PreferencesGroup::builder()
        .title(tr(lang, "agent"))
        .build();

    let h_provider_row = adw::EntryRow::builder()
        .title(tr(lang, "provider"))
        .show_apply_button(true)
        .build();
    let h_model_row = adw::EntryRow::builder()
        .title(tr(lang, "model"))
        .show_apply_button(true)
        .build();

    let efforts = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
    let effort_labels: Vec<&str> = [
        "effort_none",
        "effort_minimal",
        "effort_low",
        "effort_medium",
        "effort_high",
        "effort_xhigh",
        "effort_max",
    ]
    .iter()
    .map(|k| tr(lang, k))
    .collect();
    let effort_model = gtk4::StringList::new(&effort_labels);
    let h_effort_row = adw::ComboRow::builder()
        .title(tr(lang, "reasoning_effort"))
        .model(&effort_model)
        .build();

    let approvals = ["manual", "smart", "yolo"];
    let approval_labels = [
        tr(lang, "approval_manual"),
        tr(lang, "approval_smart"),
        tr(lang, "approval_auto"),
    ];
    let approval_model = gtk4::StringList::new(&approval_labels);
    let h_approval_row = adw::ComboRow::builder()
        .title(tr(lang, "approval_mode"))
        .model(&approval_model)
        .build();

    let h_fast_row = adw::SwitchRow::builder()
        .title(tr(lang, "priority_inference"))
        .build();

    let thinking_modes = ["collapsed", "truncated", "full"];
    let thinking_labels = [
        tr(lang, "thinking_collapsed"),
        tr(lang, "thinking_truncated"),
        tr(lang, "thinking_full"),
    ];
    let thinking_model = gtk4::StringList::new(&thinking_labels);
    let h_thinking_row = adw::ComboRow::builder()
        .title(tr(lang, "thinking_mode"))
        .model(&thinking_model)
        .build();

    let h_cwd_row = adw::EntryRow::builder()
        .title(tr(lang, "working_dir"))
        .show_apply_button(true)
        .build();

    h_group.add(&h_provider_row);
    h_group.add(&h_model_row);
    h_group.add(&h_effort_row);
    h_group.add(&h_approval_row);
    h_group.add(&h_fast_row);
    h_group.add(&h_thinking_row);
    h_group.add(&h_cwd_row);
    hermes_page.add(&h_group);

    // Curated Hermes settings, grouped and localized, instead of dumping raw
    // config keys. Every row maps back to the dotted Hermes config path.
    let hermes_rows: Rc<RefCell<Vec<HermesRowHandle>>> = Rc::new(RefCell::new(Vec::new()));
    let mut current_group_key = "";
    let mut current_group: Option<adw::PreferencesGroup> = None;
    for spec in HERMES_SPECS {
        if spec.group != current_group_key {
            let group = adw::PreferencesGroup::builder()
                .title(tr(lang, spec.group))
                .build();
            hermes_page.add(&group);
            current_group = Some(group);
            current_group_key = spec.group;
        }
        let Some(group) = current_group.as_ref() else {
            continue;
        };
        let (title, desc) = hermes_setting(lang, spec.key).unwrap_or((spec.key, ""));
        match spec.kind {
            HermesKind::Bool => {
                let row = adw::SwitchRow::builder()
                    .title(title)
                    .subtitle(desc)
                    .build();
                let tx = ui_tx.clone();
                let hl = hermes_loading.clone();
                let key = spec.key;
                row.connect_active_notify(move |r| {
                    if *hl.borrow() {
                        return;
                    }
                    let _ = tx.send_blocking(UiCommand::SetHermesConfig {
                        key: key.to_string(),
                        value: serde_json::json!(r.is_active()),
                    });
                });
                group.add(&row);
                hermes_rows
                    .borrow_mut()
                    .push(HermesRowHandle::Bool { key, row });
            }
            HermesKind::Choice => {
                let labels: Vec<&str> = spec
                    .choices
                    .iter()
                    .map(|v| tr(lang, &format!("choice_{v}")))
                    .collect();
                let model = gtk4::StringList::new(&labels);
                let row = adw::ComboRow::builder()
                    .title(title)
                    .subtitle(desc)
                    .model(&model)
                    .build();
                let tx = ui_tx.clone();
                let hl = hermes_loading.clone();
                let key = spec.key;
                let values = spec.choices;
                row.connect_selected_notify(move |r| {
                    if *hl.borrow() {
                        return;
                    }
                    if let Some(val) = values.get(r.selected() as usize) {
                        let _ = tx.send_blocking(UiCommand::SetHermesConfig {
                            key: key.to_string(),
                            value: serde_json::json!(val),
                        });
                    }
                });
                group.add(&row);
                hermes_rows
                    .borrow_mut()
                    .push(HermesRowHandle::Choice { key, row, values });
            }
            HermesKind::Number => {
                let row = adw::EntryRow::builder()
                    .title(title)
                    .show_apply_button(true)
                    .build();
                if !desc.is_empty() {
                    row.set_tooltip_text(Some(desc));
                }
                let tx = ui_tx.clone();
                let hl = hermes_loading.clone();
                let key = spec.key;
                row.connect_apply(move |r| {
                    if *hl.borrow() {
                        return;
                    }
                    let raw = r.text().trim().to_string();
                    if raw.is_empty() {
                        return;
                    }
                    let value = raw
                        .parse::<i64>()
                        .map(|v| serde_json::json!(v))
                        .unwrap_or_else(|_| {
                            raw.parse::<f64>()
                                .map(|f| serde_json::json!(f))
                                .unwrap_or_else(|_| serde_json::json!(raw))
                        });
                    let _ = tx.send_blocking(UiCommand::SetHermesConfig {
                        key: key.to_string(),
                        value,
                    });
                });
                group.add(&row);
                hermes_rows
                    .borrow_mut()
                    .push(HermesRowHandle::Entry { key, row });
            }
        }
    }

    win.add(&conn_page);
    win.add(&app_page);
    win.add(&hermes_page);
    if let Some(page) = initial_page.as_deref() {
        win.set_visible_page_name(page);
    }

    let sync_hermes = {
        let state = state.clone();
        let hl = hermes_loading.clone();
        let hm = h_model_row.clone();
        let hp = h_provider_row.clone();
        let he = h_effort_row.clone();
        let ha = h_approval_row.clone();
        let hf = h_fast_row.clone();
        let ht = h_thinking_row.clone();
        let hc = h_cwd_row.clone();
        let rows = hermes_rows.clone();
        Rc::new(move || {
            let cfg_val = state.borrow().hermes_remote_config.clone();
            if cfg_val.is_null() {
                return;
            }
            *hl.borrow_mut() = true;
            if let Some(pr) = cfg_val
                .get("provider")
                .and_then(|v| v.as_str())
                .or_else(|| {
                    cfg_val
                        .get("model")
                        .and_then(|m| m.get("provider"))
                        .and_then(|v| v.as_str())
                })
            {
                hp.set_text(pr);
            }
            if let Some(m) = cfg_val.get("model").and_then(|v| v.as_str()).or_else(|| {
                cfg_val
                    .get("model")
                    .and_then(|m| m.get("default"))
                    .and_then(|v| v.as_str())
            }) {
                hm.set_text(m);
            }
            if let Some(eff) = cfg_val
                .get("agent")
                .and_then(|a| a.get("reasoning_effort"))
                .and_then(|v| v.as_str())
            {
                if let Some(idx) = efforts.iter().position(|&e| e == eff) {
                    he.set_selected(idx as u32);
                }
            }
            if let Some(ap) = cfg_val
                .get("approvals")
                .and_then(|a| a.get("mode"))
                .and_then(|v| v.as_str())
            {
                if let Some(idx) = approvals.iter().position(|&a| a == ap) {
                    ha.set_selected(idx as u32);
                }
            }
            if let Some(fast) = cfg_val
                .get("agent")
                .and_then(|a| a.get("fast"))
                .and_then(|v| v.as_bool())
            {
                hf.set_active(fast);
            }
            if let Some(tm) = cfg_val
                .get("display")
                .and_then(|d| d.get("thinking_mode"))
                .and_then(|v| v.as_str())
            {
                if let Some(idx) = thinking_modes.iter().position(|&t| t == tm) {
                    ht.set_selected(idx as u32);
                }
            }
            if let Some(cwd) = cfg_val
                .get("terminal")
                .and_then(|t| t.get("cwd"))
                .and_then(|v| v.as_str())
            {
                hc.set_text(cwd);
            }
            for handle in rows.borrow().iter() {
                match handle {
                    HermesRowHandle::Bool { key, row } => {
                        if let Some(b) = json_path(&cfg_val, key).and_then(|v| v.as_bool()) {
                            row.set_active(b);
                        }
                    }
                    HermesRowHandle::Entry { key, row } => {
                        if let Some(v) = json_path(&cfg_val, key) {
                            let text = match v {
                                serde_json::Value::String(s) => s.clone(),
                                serde_json::Value::Number(n) => n.to_string(),
                                serde_json::Value::Bool(b) => b.to_string(),
                                _ => String::new(),
                            };
                            row.set_text(&text);
                        }
                    }
                    HermesRowHandle::Choice { key, row, values } => {
                        if let Some(s) = json_path(&cfg_val, key).and_then(|v| v.as_str()) {
                            if let Some(idx) = values.iter().position(|&x| x == s) {
                                row.set_selected(idx as u32);
                            }
                        }
                    }
                }
            }
            *hl.borrow_mut() = false;
        })
    };

    let sync_id = NEXT_SYNC_ID.with(|c| {
        let id = c.get();
        c.set(id + 1);
        id
    });
    ACTIVE_HERMES_SYNC.with(|c| *c.borrow_mut() = Some((sync_id, sync_hermes.clone())));
    sync_hermes();
    let _ = ui_tx.send_blocking(UiCommand::FetchHermesConfig);

    // Wire Hermes remote setters
    let tx_hp = ui_tx.clone();
    let hl_hp = hermes_loading.clone();
    h_provider_row.connect_apply(move |r| {
        if *hl_hp.borrow() {
            return;
        }
        let val = r.text().trim().to_string();
        if !val.is_empty() {
            let _ = tx_hp.send_blocking(UiCommand::SetHermesConfig {
                key: "provider".to_string(),
                value: serde_json::json!(val),
            });
            let _ = tx_hp.send_blocking(UiCommand::FetchModels);
        }
    });

    let tx_hm = ui_tx.clone();
    let hl_hm = hermes_loading.clone();
    h_model_row.connect_apply(move |r| {
        if *hl_hm.borrow() {
            return;
        }
        let val = r.text().trim().to_string();
        if !val.is_empty() {
            let _ = tx_hm.send_blocking(UiCommand::SetHermesConfig {
                key: "model".to_string(),
                value: serde_json::json!(val),
            });
        }
    });

    let tx_he = ui_tx.clone();
    let hl_he = hermes_loading.clone();
    h_effort_row.connect_selected_notify(move |r| {
        if *hl_he.borrow() {
            return;
        }
        if let Some(val) = efforts.get(r.selected() as usize) {
            let _ = tx_he.send_blocking(UiCommand::SetHermesConfig {
                key: "reasoning".to_string(),
                value: serde_json::json!(val),
            });
        }
    });

    let tx_ha = ui_tx.clone();
    let hl_ha = hermes_loading.clone();
    h_approval_row.connect_selected_notify(move |r| {
        if *hl_ha.borrow() {
            return;
        }
        if let Some(val) = approvals.get(r.selected() as usize) {
            let _ = tx_ha.send_blocking(UiCommand::SetHermesConfig {
                key: "approval_mode".to_string(),
                value: serde_json::json!(val),
            });
        }
    });

    let tx_hf = ui_tx.clone();
    let hl_hf = hermes_loading.clone();
    h_fast_row.connect_active_notify(move |r| {
        if *hl_hf.borrow() {
            return;
        }
        let _ = tx_hf.send_blocking(UiCommand::SetHermesConfig {
            key: "fast".to_string(),
            value: serde_json::json!(if r.is_active() { "on" } else { "off" }),
        });
    });

    let tx_ht = ui_tx.clone();
    let hl_ht = hermes_loading.clone();
    h_thinking_row.connect_selected_notify(move |r| {
        if *hl_ht.borrow() {
            return;
        }
        if let Some(val) = thinking_modes.get(r.selected() as usize) {
            let _ = tx_ht.send_blocking(UiCommand::SetHermesConfig {
                key: "thinking_mode".to_string(),
                value: serde_json::json!(val),
            });
        }
    });

    let tx_hc = ui_tx.clone();
    let hl_hc = hermes_loading.clone();
    h_cwd_row.connect_apply(move |r| {
        if *hl_hc.borrow() {
            return;
        }
        let val = r.text().trim().to_string();
        if !val.is_empty() {
            let _ = tx_hc.send_blocking(UiCommand::SetHermesConfig {
                key: "cwd".to_string(),
                value: serde_json::json!(val),
            });
        }
    });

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
        let spot_w_row = spot_w_row.clone();
        let mcp_bind_row = mcp_bind_row.clone();
        let mcp_token_row = mcp_token_row.clone();
        let top_off_row = top_off_row.clone();
        let dur_row = dur_row.clone();
        let font_sz_row = font_sz_row.clone();
        let mono_font_row = mono_font_row.clone();
        let code_sz_row = code_sz_row.clone();
        let accent_row = accent_row.clone();
        let bubble_row = bubble_row.clone();
        let spacing_row = spacing_row.clone();
        let radius_row = radius_row.clone();
        let width_row = width_row.clone();
        let anim_row = anim_row.clone();
        let lang_row = lang_row.clone();
        let ui_style_row = ui_style_row.clone();
        let comp_two_row = comp_two_row.clone();
        let comp_model_row = comp_model_row.clone();
        let comp_timer_row = comp_timer_row.clone();
        let comp_ctx_row = comp_ctx_row.clone();
        let comp_max_h_row = comp_max_h_row.clone();

        Rc::new(move |reconnect: bool| {
            let old_lang = resolve_lang(&state.borrow().config.language);
            let old_style = state.borrow().config.appearance.ui_style.clone();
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
                st.config.spotlight.width = spot_w_row.value().round() as i32;
                st.config.overlay.mcp_bind = mcp_bind_row.text().trim().to_string();
                st.config.overlay.mcp_auth_token = mcp_token_row.text().trim().to_string();
                st.config.overlay.top_bar_offset_px = top_off_row.value().round() as i32;
                st.config.overlay.default_duration_sec = dur_row.value().round() as u64;

                st.config.appearance.font_size = font_sz_row.value().round() as u32;
                st.config.appearance.mono_font = mono_font_row.text().trim().to_string();
                st.config.appearance.code_font_size = code_sz_row.value().round() as u32;
                st.config.appearance.accent_preset = accents
                    .get(accent_row.selected() as usize)
                    .unwrap_or(&"system")
                    .to_string();
                st.config.appearance.bubble_style = bubble_styles
                    .get(bubble_row.selected() as usize)
                    .unwrap_or(&"filled")
                    .to_string();
                st.config.appearance.message_spacing = spacings
                    .get(spacing_row.selected() as usize)
                    .unwrap_or(&"normal")
                    .to_string();
                st.config.appearance.card_radius = radius_row.value().round() as u32;
                st.config.appearance.chat_max_width = width_row.value().round() as i32;
                st.config.appearance.animations_enabled = anim_row.is_active();
                st.config.appearance.ui_style = if ui_style_row.selected() == 1 {
                    "classic".into()
                } else {
                    "hermes".into()
                };
                st.config.language = langs
                    .get(lang_row.selected() as usize)
                    .unwrap_or(&"auto")
                    .to_string();
                st.config.appearance.composer_two_row = comp_two_row.is_active();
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
            let connection = new_cfg.active_instance();
            if old_connection.ws_url != connection.ws_url
                || old_connection.auth_token != connection.auth_token
                || old_connection.profile != connection.profile
            {
                on_route_change();
            }
            let cmd = if reconnect {
                UiCommand::Reconnect(new_cfg)
            } else {
                UiCommand::UpdateConfig(new_cfg)
            };
            let _ = ui_tx.send_blocking(cmd);
            if state.borrow().config.appearance.ui_style != old_style && !lang_changed {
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
    wire_change!(spot_w_row, connect_value_notify);
    wire_change!(mcp_bind_row, connect_changed);
    wire_change!(mcp_token_row, connect_changed);
    wire_change!(top_off_row, connect_value_notify);
    wire_change!(dur_row, connect_value_notify);
    wire_change!(font_sz_row, connect_value_notify);
    wire_change!(mono_font_row, connect_changed);
    wire_change!(code_sz_row, connect_value_notify);
    wire_change!(accent_row, connect_selected_notify);
    wire_change!(bubble_row, connect_selected_notify);
    wire_change!(spacing_row, connect_selected_notify);
    wire_change!(radius_row, connect_value_notify);
    wire_change!(width_row, connect_value_notify);
    wire_change!(anim_row, connect_active_notify);
    wire_change!(lang_row, connect_selected_notify);
    wire_change!(ui_style_row, connect_selected_notify);
    wire_change!(comp_two_row, connect_active_notify);
    wire_change!(comp_model_row, connect_active_notify);
    wire_change!(comp_timer_row, connect_active_notify);
    wire_change!(comp_ctx_row, connect_active_notify);
    wire_change!(comp_max_h_row, connect_value_notify);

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
