use crate::apply_appearance_css;
use crate::config::{normalize_ws_url, AgentKind};
use crate::i18n::{resolve_lang, tr};
use crate::state::{AppState, ConnectionStatus, UiCommand};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static ACTIVE_HERMES_SYNC: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

pub fn notify_hermes_config_loaded() {
    ACTIVE_HERMES_SYNC.with(|c| {
        if let Some(cb) = c.borrow().as_ref() {
            cb();
        }
    });
}

pub fn open_preferences(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
) {
    let cfg = state.borrow().config.clone();
    let lang = resolve_lang(&cfg.language);
    let active_inst = cfg.active_instance();

    let win = adw::PreferencesWindow::builder()
        .transient_for(parent)
        .modal(true)
        .title(tr(lang, "settings"))
        .default_width(640)
        .default_height(700)
        .build();

    // ── Page 1: Подключение ──────────────────────────────────────────────────
    let conn_page = adw::PreferencesPage::builder()
        .title("Подключение")
        .icon_name("network-server-symbolic")
        .build();

    let (conn_text, conn_tooltip) = match &state.borrow().connection {
        ConnectionStatus::Connected => ("Подключено", None),
        ConnectionStatus::Connecting => ("Подключение", None),
        ConnectionStatus::Disconnected => ("Отключено", None),
        ConnectionStatus::Error(e) => ("Ошибка", Some(e.clone())),
    };

    let conn_group = adw::PreferencesGroup::builder()
        .title("Подключение")
        .build();

    let ws_row = adw::EntryRow::builder()
        .title("URL сервера")
        .text(&active_inst.ws_url)
        .visible(active_inst.kind != AgentKind::Acp)
        .build();
    let token_row = adw::PasswordEntryRow::builder()
        .title("Токен авторизации")
        .text(&active_inst.auth_token)
        .visible(active_inst.kind != AgentKind::Acp)
        .build();
    let acp_cmd_row = adw::EntryRow::builder()
        .title("Команда ACP")
        .text(&active_inst.acp_command)
        .visible(active_inst.kind == AgentKind::Acp)
        .build();

    let status_row = adw::ActionRow::builder().title("Статус").build();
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
        .label("Переподключить")
        .valign(gtk4::Align::Center)
        .build();
    status_row.add_suffix(&status_lbl);
    status_row.add_suffix(&reconnect_btn);

    conn_group.add(&ws_row);
    conn_group.add(&token_row);
    conn_group.add(&acp_cmd_row);
    conn_group.add(&status_row);
    conn_page.add(&conn_group);

    let shot_group = adw::PreferencesGroup::builder().title("Скриншоты").build();
    let max_w_row = adw::SpinRow::with_range(320.0, 3840.0, 64.0);
    max_w_row.set_title("Макс. ширина");
    max_w_row.set_value(cfg.screenshot.max_width as f64);

    let quality_row = adw::SpinRow::with_range(10.0, 100.0, 5.0);
    quality_row.set_title("Качество JPEG");
    quality_row.set_value(cfg.screenshot.jpeg_quality as f64);

    let hide_shot_row = adw::SwitchRow::builder()
        .title("Скрывать окно при захвате")
        .active(cfg.screenshot.hide_window_during_capture)
        .build();
    shot_group.add(&max_w_row);
    shot_group.add(&quality_row);
    shot_group.add(&hide_shot_row);
    conn_page.add(&shot_group);

    let spot_group = adw::PreferencesGroup::builder().title("Spotlight").build();
    let hide_focus_row = adw::SwitchRow::builder()
        .title("Скрывать при потере фокуса")
        .active(cfg.spotlight.hide_on_focus_lost)
        .build();
    let spot_w_row = adw::SpinRow::with_range(480.0, 1200.0, 20.0);
    spot_w_row.set_title("Ширина окна");
    spot_w_row.set_value(cfg.spotlight.width as f64);
    spot_group.add(&hide_focus_row);
    spot_group.add(&spot_w_row);
    conn_page.add(&spot_group);

    let ov_group = adw::PreferencesGroup::builder().title("Оверлей").build();
    let mcp_bind_row = adw::EntryRow::builder()
        .title(tr(lang, "overlay_mcp_bind"))
        .text(&cfg.overlay.mcp_bind)
        .build();
    let mcp_token_row = adw::PasswordEntryRow::builder()
        .title(tr(lang, "overlay_mcp_token"))
        .text(&cfg.overlay.mcp_auth_token)
        .build();
    let top_off_row = adw::SpinRow::with_range(0.0, 128.0, 2.0);
    top_off_row.set_title("Отступ верхней панели, px");
    top_off_row.set_value(cfg.overlay.top_bar_offset_px as f64);
    let dur_row = adw::SpinRow::with_range(1.0, 60.0, 1.0);
    dur_row.set_title("Таймаут показа, с");
    dur_row.set_value(cfg.overlay.default_duration_sec as f64);
    ov_group.add(&mcp_bind_row);
    ov_group.add(&mcp_token_row);
    ov_group.add(&top_off_row);
    ov_group.add(&dur_row);
    conn_page.add(&ov_group);

    // ── Page 2: Внешний вид ──────────────────────────────────────────────────
    let app_page = adw::PreferencesPage::builder()
        .title(tr(lang, "appearance"))
        .icon_name("starred-symbolic")
        .build();

    let lang_group = adw::PreferencesGroup::new();
    let langs = ["auto", "ru", "en", "de"];
    let lang_model = gtk4::StringList::new(&["Auto", "Русский", "English", "Deutsch"]);
    let lang_idx = langs.iter().position(|&s| s == cfg.language).unwrap_or(0) as u32;
    let lang_row = adw::ComboRow::builder()
        .title(tr(lang, "language"))
        .model(&lang_model)
        .selected(lang_idx)
        .build();
    lang_group.add(&lang_row);
    app_page.add(&lang_group);

    let typo_group = adw::PreferencesGroup::builder()
        .title("Типографика")
        .build();
    let font_sz_row = adw::SpinRow::with_range(11.0, 22.0, 1.0);
    font_sz_row.set_title("Размер шрифта");
    font_sz_row.set_value(cfg.appearance.font_size as f64);

    let mono_font_row = adw::EntryRow::builder()
        .title("Моноширинный шрифт")
        .text(&cfg.appearance.mono_font)
        .build();

    let code_sz_row = adw::SpinRow::with_range(10.0, 20.0, 1.0);
    code_sz_row.set_title("Размер кода");
    code_sz_row.set_value(cfg.appearance.code_font_size as f64);
    typo_group.add(&font_sz_row);
    typo_group.add(&mono_font_row);
    typo_group.add(&code_sz_row);
    app_page.add(&typo_group);

    let style_group = adw::PreferencesGroup::builder().title("Стиль").build();

    let accents = ["system", "amber", "blue", "green", "purple", "rose", "teal"];
    let accent_model = gtk4::StringList::new(&[
        "Системный",
        "Янтарный",
        "Синий",
        "Зелёный",
        "Фиолетовый",
        "Розовый",
        "Бирюзовый",
    ]);
    let accent_idx = accents
        .iter()
        .position(|&s| s == cfg.appearance.accent_preset)
        .unwrap_or(0) as u32;
    let accent_row = adw::ComboRow::builder()
        .title("Акцентный цвет")
        .model(&accent_model)
        .selected(accent_idx)
        .build();

    let bubble_styles = ["filled", "outlined", "minimal"];
    let bubble_model = gtk4::StringList::new(&["Карточка", "Контур", "Минимальный"]);
    let bubble_idx = bubble_styles
        .iter()
        .position(|&s| s == cfg.appearance.bubble_style)
        .unwrap_or(0) as u32;
    let bubble_row = adw::ComboRow::builder()
        .title("Стиль сообщений")
        .model(&bubble_model)
        .selected(bubble_idx)
        .build();

    let spacings = ["compact", "normal", "spacious"];
    let spacing_model = gtk4::StringList::new(&["Компактный", "Обычный", "Просторный"]);
    let spacing_idx = spacings
        .iter()
        .position(|&s| s == cfg.appearance.message_spacing)
        .unwrap_or(1) as u32;
    let spacing_row = adw::ComboRow::builder()
        .title("Интервал сообщений")
        .model(&spacing_model)
        .selected(spacing_idx)
        .build();

    let radius_row = adw::SpinRow::with_range(0.0, 24.0, 2.0);
    radius_row.set_title("Скругление карточек");
    radius_row.set_value(cfg.appearance.card_radius as f64);

    let width_row = adw::SpinRow::with_range(600.0, 1400.0, 20.0);
    width_row.set_title("Ширина ленты");
    width_row.set_value(cfg.appearance.chat_max_width as f64);

    let anim_row = adw::SwitchRow::builder()
        .title("Анимации")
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
        .title(tr(lang, "message_placeholder").trim_end_matches("..."))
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
        .title("Hermes")
        .icon_name("emblem-system-symbolic")
        .build();

    let h_group = adw::PreferencesGroup::builder().title("Агент").build();

    let h_provider_row = adw::EntryRow::builder().title("Провайдер").build();
    let h_model_row = adw::EntryRow::builder().title("Модель").build();

    let efforts = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
    let effort_model = gtk4::StringList::new(&efforts);
    let h_effort_row = adw::ComboRow::builder()
        .title("Уровень рассуждений")
        .model(&effort_model)
        .build();

    let approvals = ["manual", "smart", "yolo"];
    let approval_model = gtk4::StringList::new(&["Ручной", "Умный", "Авто"]);
    let h_approval_row = adw::ComboRow::builder()
        .title("Подтверждение действий")
        .model(&approval_model)
        .build();

    let h_fast_row = adw::SwitchRow::builder()
        .title(tr(lang, "priority_inference"))
        .build();

    let thinking_modes = ["collapsed", "truncated", "full"];
    let thinking_model = gtk4::StringList::new(&["Свёрнутый", "Сокращённый", "Полный"]);
    let h_thinking_row = adw::ComboRow::builder()
        .title("Режим рассуждений")
        .model(&thinking_model)
        .build();

    let h_cwd_row = adw::EntryRow::builder().title("Рабочая директория").build();

    h_group.add(&h_provider_row);
    h_group.add(&h_model_row);
    h_group.add(&h_effort_row);
    h_group.add(&h_approval_row);
    h_group.add(&h_fast_row);
    h_group.add(&h_thinking_row);
    h_group.add(&h_cwd_row);
    hermes_page.add(&h_group);

    // Dynamic group: every other scalar key Hermes reports in config.get
    // ("full") gets an editable row, so new Hermes options are reachable
    // from the GUI without editing config files by hand.
    let h_extra_group = adw::PreferencesGroup::builder()
        .title("Прочее (Hermes)")
        .build();
    hermes_page.add(&h_extra_group);

    win.add(&conn_page);
    win.add(&app_page);
    win.add(&hermes_page);

    let hermes_loading = Rc::new(RefCell::new(false));
    let extra_hermes_rows: Rc<RefCell<Vec<gtk4::Widget>>> = Rc::new(RefCell::new(Vec::new()));
    let sync_hermes = {
        let state = state.clone();
        let hl = hermes_loading.clone();
        let extra_rows = extra_hermes_rows.clone();
        let hm = h_model_row.clone();
        let hp = h_provider_row.clone();
        let h_extra = h_extra_group.clone();
        let tx_extra = ui_tx.clone();
        let he = h_effort_row.clone();
        let ha = h_approval_row.clone();
        let hf = h_fast_row.clone();
        let ht = h_thinking_row.clone();
        let hc = h_cwd_row.clone();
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
            rebuild_extra_hermes_rows(&h_extra, &extra_rows, &cfg_val, tx_extra.clone());
            *hl.borrow_mut() = false;
        })
    };

    ACTIVE_HERMES_SYNC.with(|c| *c.borrow_mut() = Some(sync_hermes.clone()));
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

    let save_and_notify = {
        let state = state.clone();
        let ui_tx = ui_tx.clone();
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
        let comp_two_row = comp_two_row.clone();
        let comp_model_row = comp_model_row.clone();
        let comp_timer_row = comp_timer_row.clone();
        let comp_ctx_row = comp_ctx_row.clone();
        let comp_max_h_row = comp_max_h_row.clone();

        Rc::new(move |reconnect: bool| {
            let new_cfg = {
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
                st.config.clone()
            };
            let cmd = if reconnect {
                UiCommand::Reconnect(new_cfg)
            } else {
                UiCommand::UpdateConfig(new_cfg)
            };
            let _ = ui_tx.send_blocking(cmd);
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
    wire_change!(comp_two_row, connect_active_notify);
    wire_change!(comp_model_row, connect_active_notify);
    wire_change!(comp_timer_row, connect_active_notify);
    wire_change!(comp_ctx_row, connect_active_notify);
    wire_change!(comp_max_h_row, connect_value_notify);

    win.connect_close_request(move |_| {
        ACTIVE_HERMES_SYNC.with(|c| *c.borrow_mut() = None);
        gtk4::glib::Propagation::Proceed
    });

    win.present();
}

/// Flatten scalar leaves of the Hermes "full" config into editable rows.
/// Keys already covered by dedicated rows above are skipped. Applying a
/// row sends `config.set` with the dotted path Hermes reported.
fn rebuild_extra_hermes_rows(
    group: &adw::PreferencesGroup,
    extra_rows: &Rc<RefCell<Vec<gtk4::Widget>>>,
    cfg: &serde_json::Value,
    ui_tx: async_channel::Sender<UiCommand>,
) {
    use gtk4::prelude::*;

    const SKIP: &[&str] = &[
        "model",
        "model.default",
        "model.provider",
        "provider",
        "agent.reasoning_effort",
        "approvals.mode",
        "agent.fast",
        "display.thinking_mode",
        "terminal.cwd",
    ];

    fn collect(
        path: &str,
        val: &serde_json::Value,
        depth: usize,
        out: &mut Vec<(String, serde_json::Value)>,
    ) {
        if out.len() >= 40 || depth > 3 {
            return;
        }
        match val {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    let p = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    collect(&p, v, depth + 1, out);
                }
            }
            serde_json::Value::String(_)
            | serde_json::Value::Bool(_)
            | serde_json::Value::Number(_)
                if !SKIP.contains(&path) =>
            {
                out.push((path.to_string(), val.clone()));
            }
            _ => {}
        }
    }

    // Only remove rows we added ourselves. `first_child()` points at
    // AdwPreferencesGroup's internal container, and passing that to
    // `remove()` is a no-op that logs a critical warning forever.
    let old_rows = std::mem::take(&mut *extra_rows.borrow_mut());
    for row in old_rows {
        group.remove(&row);
    }

    let mut leaves = Vec::new();
    collect("", cfg, 0, &mut leaves);

    for (path_key, value) in leaves {
        match &value {
            serde_json::Value::Bool(b) => {
                let row = adw::SwitchRow::builder()
                    .title(&path_key)
                    .active(*b)
                    .build();
                let tx = ui_tx.clone();
                let key = path_key.clone();
                row.connect_active_notify(move |r| {
                    let _ = tx.send_blocking(UiCommand::SetHermesConfig {
                        key: key.clone(),
                        value: serde_json::json!(r.is_active()),
                    });
                });
                group.add(&row);
                extra_rows.borrow_mut().push(row.upcast());
            }
            serde_json::Value::Number(n) => {
                let row = adw::EntryRow::builder()
                    .title(&path_key)
                    .text(n.to_string())
                    .build();
                let tx = ui_tx.clone();
                let key = path_key.clone();
                row.connect_apply(move |r| {
                    let raw = r.text().trim().to_string();
                    let parsed = raw
                        .parse::<i64>()
                        .map(|v| serde_json::json!(v))
                        .unwrap_or_else(|_| {
                            raw.parse::<f64>()
                                .map(|f| serde_json::json!(f))
                                .unwrap_or_else(|_| serde_json::json!(raw))
                        });
                    let _ = tx.send_blocking(UiCommand::SetHermesConfig {
                        key: key.clone(),
                        value: parsed,
                    });
                });
                group.add(&row);
                extra_rows.borrow_mut().push(row.upcast());
            }
            serde_json::Value::String(text) => {
                let row = adw::EntryRow::builder().title(&path_key).text(text).build();
                let tx = ui_tx.clone();
                let key = path_key.clone();
                row.connect_apply(move |r| {
                    let _ = tx.send_blocking(UiCommand::SetHermesConfig {
                        key: key.clone(),
                        value: serde_json::json!(r.text().trim()),
                    });
                });
                group.add(&row);
                extra_rows.borrow_mut().push(row.upcast());
            }
            _ => {}
        }
    }
}
