use crate::state::{AppState, ConnectionStatus, UiCommand};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub fn notify_hermes_config_loaded() {}

pub fn open_preferences(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
) {
    let win = adw::PreferencesWindow::builder()
        .transient_for(parent)
        .modal(true)
        .title("Настройки")
        .default_width(600)
        .default_height(640)
        .build();

    let page = adw::PreferencesPage::new();
    let cfg = state.borrow().config.clone();
    let (conn_text, conn_tooltip) = match &state.borrow().connection {
        ConnectionStatus::Connected => ("Подключено", None),
        ConnectionStatus::Connecting => ("Подключение", None),
        ConnectionStatus::Disconnected => ("Отключено", None),
        ConnectionStatus::Error(e) => ("Ошибка", Some(e.clone())),
    };

    // ── Подключение ──────────────────────────────────────────────────────────
    let conn_group = adw::PreferencesGroup::builder()
        .title("Подключение")
        .build();

    let ws_row = adw::EntryRow::builder()
        .title("URL сервера")
        .text(&cfg.hermes.ws_url)
        .build();
    let token_row = adw::PasswordEntryRow::builder()
        .title("Токен авторизации")
        .text(&cfg.hermes.auth_token)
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
    conn_group.add(&status_row);
    page.add(&conn_group);

    // ── Скриншоты ───────────────────────────────────────────────────────────
    let shot_group = adw::PreferencesGroup::builder()
        .title("Скриншоты")
        .build();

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
    page.add(&shot_group);

    // ── Spotlight ────────────────────────────────────────────────────────────
    let spot_group = adw::PreferencesGroup::builder()
        .title("Spotlight")
        .build();

    let hide_focus_row = adw::SwitchRow::builder()
        .title("Скрывать при потере фокуса")
        .active(cfg.spotlight.hide_on_focus_lost)
        .build();

    let spot_w_row = adw::SpinRow::with_range(480.0, 1200.0, 20.0);
    spot_w_row.set_title("Ширина окна");
    spot_w_row.set_value(cfg.spotlight.width as f64);

    spot_group.add(&hide_focus_row);
    spot_group.add(&spot_w_row);
    page.add(&spot_group);

    // ── Оверлей ──────────────────────────────────────────────────────────────
    let ov_group = adw::PreferencesGroup::builder().title("Оверлей").build();

    let mcp_bind_row = adw::EntryRow::builder()
        .title("Адрес MCP-сервера")
        .text(&cfg.overlay.mcp_bind)
        .build();

    let top_off_row = adw::SpinRow::with_range(0.0, 128.0, 2.0);
    top_off_row.set_title("Отступ верхней панели, px");
    top_off_row.set_value(cfg.overlay.top_bar_offset_px as f64);

    let dur_row = adw::SpinRow::with_range(1.0, 60.0, 1.0);
    dur_row.set_title("Таймаут показа, с");
    dur_row.set_value(cfg.overlay.default_duration_sec as f64);

    ov_group.add(&mcp_bind_row);
    ov_group.add(&top_off_row);
    ov_group.add(&dur_row);
    page.add(&ov_group);

    win.add(&page);

    let save_and_notify = {
        let state = state.clone();
        let ui_tx = ui_tx.clone();
        let ws_row = ws_row.clone();
        let token_row = token_row.clone();
        let max_w_row = max_w_row.clone();
        let quality_row = quality_row.clone();
        let hide_shot_row = hide_shot_row.clone();
        let hide_focus_row = hide_focus_row.clone();
        let spot_w_row = spot_w_row.clone();
        let mcp_bind_row = mcp_bind_row.clone();
        let top_off_row = top_off_row.clone();
        let dur_row = dur_row.clone();

        Rc::new(move |reconnect: bool| {
            let new_cfg = {
                let mut st = state.borrow_mut();
                let new_url = crate::config::normalize_ws_url(&ws_row.text());
                let new_tok = token_row.text().to_string();
                st.config.hermes.ws_url = new_url.clone();
                st.config.hermes.auth_token = new_tok.clone();
                let active_id = st.config.hermes.active_instance_id.clone();
                if let Some(inst) = st.config.hermes.instances.iter_mut().find(|i| i.id == active_id) {
                    inst.ws_url = new_url;
                    inst.auth_token = new_tok;
                }
                st.config.screenshot.max_width = max_w_row.value().round() as u32;
                st.config.screenshot.jpeg_quality = quality_row.value().round() as u8;
                st.config.screenshot.hide_window_during_capture = hide_shot_row.is_active();
                st.config.spotlight.hide_on_focus_lost = hide_focus_row.is_active();
                st.config.spotlight.width = spot_w_row.value().round() as i32;
                st.config.overlay.mcp_bind = mcp_bind_row.text().trim().to_string();
                st.config.overlay.top_bar_offset_px = top_off_row.value().round() as i32;
                st.config.overlay.default_duration_sec = dur_row.value().round() as u64;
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

    let cb = save_and_notify.clone();
    ws_row.connect_changed(move |_| cb(false));
    let cb = save_and_notify.clone();
    token_row.connect_changed(move |_| cb(false));
    let cb = save_and_notify.clone();
    max_w_row.connect_value_notify(move |_| cb(false));
    let cb = save_and_notify.clone();
    quality_row.connect_value_notify(move |_| cb(false));
    let cb = save_and_notify.clone();
    hide_shot_row.connect_active_notify(move |_| cb(false));
    let cb = save_and_notify.clone();
    hide_focus_row.connect_active_notify(move |_| cb(false));
    let cb = save_and_notify.clone();
    spot_w_row.connect_value_notify(move |_| cb(false));
    let cb = save_and_notify.clone();
    mcp_bind_row.connect_changed(move |_| cb(false));
    let cb = save_and_notify.clone();
    top_off_row.connect_value_notify(move |_| cb(false));
    let cb = save_and_notify.clone();
    dur_row.connect_value_notify(move |_| cb(false));

    win.present();
}
