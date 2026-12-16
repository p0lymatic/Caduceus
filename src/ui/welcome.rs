use crate::apply_appearance_css;
use crate::config::{normalize_ws_url, AgentKind};
use crate::state::{AppState, UiCommand};
use crate::ui::icons::agent_icon;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub fn open_welcome(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    on_done: Rc<dyn Fn()>,
) {
    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title("Caduceus")
        .default_width(560)
        .default_height(460)
        .resizable(false)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);

    let stack = gtk4::Stack::builder()
        .transition_type(gtk4::StackTransitionType::SlideLeftRight)
        .transition_duration(240)
        .vexpand(true)
        .build();

    // ── Step 1: Agent Type ───────────────────────────────────────────────────
    let step1 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(18)
        .margin_start(28)
        .margin_end(28)
        .margin_top(24)
        .margin_bottom(24)
        .build();

    step1.append(
        &gtk4::Label::builder()
            .label("Выбор агента")
            .css_classes(["title-2"])
            .build(),
    );

    let selected_kind = Rc::new(RefCell::new(AgentKind::Hermes));
    let cards_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .homogeneous(true)
        .vexpand(true)
        .valign(gtk4::Align::Center)
        .build();

    let make_card = |kind: AgentKind| {
        let inner = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .margin_top(12)
            .margin_bottom(12)
            .build();
        inner.append(&agent_icon(kind, 48));
        inner.append(
            &gtk4::Label::builder()
                .label(kind.label())
                .css_classes(["heading"])
                .build(),
        );
        gtk4::ToggleButton::builder()
            .child(&inner)
            .css_classes(["agent-choice-card"])
            .build()
    };

    let c_hermes = make_card(AgentKind::Hermes);
    let c_openclaw = make_card(AgentKind::OpenClaw);
    let c_acp = make_card(AgentKind::Acp);
    c_hermes.set_active(true);
    c_openclaw.set_group(Some(&c_hermes));
    c_acp.set_group(Some(&c_hermes));
    cards_box.append(&c_hermes);
    cards_box.append(&c_openclaw);
    cards_box.append(&c_acp);
    step1.append(&cards_box);

    let next1 = gtk4::Button::builder()
        .label("Далее")
        .halign(gtk4::Align::End)
        .css_classes(["suggested-action", "pill"])
        .build();
    step1.append(&next1);

    // ── Step 2: Connection ───────────────────────────────────────────────────
    let step2 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(16)
        .margin_start(28)
        .margin_end(28)
        .margin_top(24)
        .margin_bottom(24)
        .build();

    step2.append(
        &gtk4::Label::builder()
            .label("Подключение")
            .css_classes(["title-2"])
            .build(),
    );

    let group2 = adw::PreferencesGroup::new();
    let url_row = adw::EntryRow::builder()
        .title("URL сервера")
        .text("ws://127.0.0.1:9119/api/ws")
        .build();
    let tok_row = adw::PasswordEntryRow::builder()
        .title("Токен авторизации")
        .build();
    let acp_cmd_row = adw::EntryRow::builder()
        .title("Команда ACP")
        .visible(false)
        .build();
    let acp_args_row = adw::EntryRow::builder()
        .title("Аргументы ACP")
        .visible(false)
        .build();
    group2.add(&url_row);
    group2.add(&tok_row);
    group2.add(&acp_cmd_row);
    group2.add(&acp_args_row);
    step2.append(&group2);

    let nav2 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .vexpand(true)
        .valign(gtk4::Align::End)
        .build();
    let back2 = gtk4::Button::builder()
        .label("Назад")
        .css_classes(["pill"])
        .build();
    let spacer2 = gtk4::Box::builder().hexpand(true).build();
    let next2 = gtk4::Button::builder()
        .label("Далее")
        .css_classes(["suggested-action", "pill"])
        .build();
    nav2.append(&back2);
    nav2.append(&spacer2);
    nav2.append(&next2);
    step2.append(&nav2);

    // ── Step 3: Appearance & Finish ──────────────────────────────────────────
    let step3 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(16)
        .margin_start(28)
        .margin_end(28)
        .margin_top(24)
        .margin_bottom(24)
        .build();

    step3.append(
        &gtk4::Label::builder()
            .label("Оформление")
            .css_classes(["title-2"])
            .build(),
    );

    let group3 = adw::PreferencesGroup::new();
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
    let accent_row = adw::ComboRow::builder()
        .title("Акцентный цвет")
        .model(&accent_model)
        .build();

    let styles = ["filled", "outlined", "minimal"];
    let style_model = gtk4::StringList::new(&["Карточка", "Контур", "Минимальный"]);
    let style_row = adw::ComboRow::builder()
        .title("Стиль сообщений")
        .model(&style_model)
        .build();
    group3.add(&accent_row);
    group3.add(&style_row);
    step3.append(&group3);

    let nav3 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .vexpand(true)
        .valign(gtk4::Align::End)
        .build();
    let back3 = gtk4::Button::builder()
        .label("Назад")
        .css_classes(["pill"])
        .build();
    let spacer3 = gtk4::Box::builder().hexpand(true).build();
    let finish_btn = gtk4::Button::builder()
        .label("Начать работу")
        .css_classes(["suggested-action", "pill"])
        .build();
    nav3.append(&back3);
    nav3.append(&spacer3);
    nav3.append(&finish_btn);
    step3.append(&nav3);

    stack.add_named(&step1, Some("step1"));
    stack.add_named(&step2, Some("step2"));
    stack.add_named(&step3, Some("step3"));
    toolbar.set_content(Some(&stack));
    win.set_content(Some(&toolbar));

    let sync_kind = {
        let sk = selected_kind.clone();
        let u = url_row.clone();
        let t = tok_row.clone();
        let ac = acp_cmd_row.clone();
        let aa = acp_args_row.clone();
        move |kind: AgentKind| {
            *sk.borrow_mut() = kind;
            let is_acp = kind == AgentKind::Acp;
            u.set_visible(!is_acp);
            t.set_visible(!is_acp);
            ac.set_visible(is_acp);
            aa.set_visible(is_acp);
            match kind {
                AgentKind::Hermes => u.set_text("ws://127.0.0.1:9119/api/ws"),
                AgentKind::OpenClaw => u.set_text("ws://127.0.0.1:18789"),
                AgentKind::Acp => {}
            }
        }
    };

    let s1 = sync_kind.clone();
    c_hermes.connect_toggled(move |b| {
        if b.is_active() {
            s1(AgentKind::Hermes);
        }
    });
    let s2 = sync_kind.clone();
    c_openclaw.connect_toggled(move |b| {
        if b.is_active() {
            s2(AgentKind::OpenClaw);
        }
    });
    let s3 = sync_kind.clone();
    c_acp.connect_toggled(move |b| {
        if b.is_active() {
            s3(AgentKind::Acp);
        }
    });

    let st_n1 = stack.clone();
    next1.connect_clicked(move |_| st_n1.set_visible_child_name("step2"));
    let st_b2 = stack.clone();
    back2.connect_clicked(move |_| st_b2.set_visible_child_name("step1"));
    let st_n2 = stack.clone();
    next2.connect_clicked(move |_| st_n2.set_visible_child_name("step3"));
    let st_b3 = stack.clone();
    back3.connect_clicked(move |_| st_b3.set_visible_child_name("step2"));

    let win_f = win.clone();
    let state_f = state.clone();
    finish_btn.connect_clicked(move |_| {
        let kind = *selected_kind.borrow();
        let new_cfg = {
            let mut st = state_f.borrow_mut();
            st.config.onboarding_completed = true;
            st.config.appearance.accent_preset = accents
                .get(accent_row.selected() as usize)
                .unwrap_or(&"system")
                .to_string();
            st.config.appearance.bubble_style = styles
                .get(style_row.selected() as usize)
                .unwrap_or(&"filled")
                .to_string();

            let active_id = st.config.hermes.active_instance_id.clone();
            let mut synced_url = None;
            let mut synced_tok = None;
            if let Some(inst) = st.config.hermes.instances.iter_mut().find(|i| i.id == active_id) {
                inst.kind = kind;
                if kind == AgentKind::Acp {
                    inst.acp_command = acp_cmd_row.text().trim().to_string();
                    inst.acp_args = acp_args_row
                        .text()
                        .split_whitespace()
                        .map(|s| s.to_string())
                        .collect();
                    inst.is_local = false;
                } else {
                    let raw = url_row.text().trim().to_string();
                    inst.ws_url = if kind == AgentKind::Hermes {
                        normalize_ws_url(&raw)
                    } else {
                        raw
                    };
                    inst.auth_token = tok_row.text().to_string();
                    inst.is_local = kind == AgentKind::Hermes
                        && inst.ws_url.contains("127.0.0.1:9119");
                    synced_url = Some(inst.ws_url.clone());
                    synced_tok = Some(inst.auth_token.clone());
                }
            }
            if let Some(u) = synced_url {
                st.config.hermes.ws_url = u;
            }
            if let Some(t) = synced_tok {
                st.config.hermes.auth_token = t;
            }
            apply_appearance_css(&st.config.appearance);
            let _ = st.config.save();
            st.config.clone()
        };
        let _ = ui_tx.send_blocking(UiCommand::Reconnect(new_cfg));
        on_done();
        win_f.close();
    });

    win.connect_close_request({
        let state = state.clone();
        move |_| {
            let mut st = state.borrow_mut();
            if !st.config.onboarding_completed {
                st.config.onboarding_completed = true;
                let _ = st.config.save();
            }
            gtk4::glib::Propagation::Proceed
        }
    });

    win.present();
}
