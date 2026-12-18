use crate::apply_appearance_css;
use crate::config::{normalize_ws_url, AgentKind};
use crate::i18n::{resolve_lang, tr};
use crate::state::{AppState, UiCommand};
use crate::ui::icons::agent_icon;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct WelcomeView {
    pub root: gtk4::Box,
    carousel: adw::Carousel,
    icon_slots: Rc<RefCell<Vec<(AgentKind, gtk4::Box)>>>,
}

impl WelcomeView {
    pub fn refresh_icons(&self) {
        for (kind, slot) in self.icon_slots.borrow().iter() {
            while let Some(c) = slot.first_child() {
                slot.remove(&c);
            }
            slot.append(&agent_icon(*kind, 64));
        }
    }

    pub fn reset_to_start(&self) {
        if let Some(first) = self.carousel.nth_page(0).into() {
            self.carousel.scroll_to(&first, false);
        }
    }
}

pub fn build_welcome_view(
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
    on_done: Rc<dyn Fn()>,
) -> WelcomeView {
    let lang = resolve_lang(&state.borrow().config.language);
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_title(true);
    toolbar.add_top_bar(&header);

    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .vexpand(true)
        .hexpand(true)
        .build();

    let carousel = adw::Carousel::builder()
        .vexpand(true)
        .hexpand(true)
        .allow_scroll_wheel(true)
        .allow_mouse_drag(true)
        .build();

    let indicator = adw::CarouselIndicatorDots::builder()
        .carousel(&carousel)
        .margin_bottom(18)
        .build();

    let icon_slots: Rc<RefCell<Vec<(AgentKind, gtk4::Box)>>> = Rc::new(RefCell::new(Vec::new()));

    // ── Slide 1: Agent Type ──────────────────────────────────────────────────
    let slide1_clamp = adw::Clamp::builder()
        .maximum_size(640)
        .hexpand(true)
        .build();
    let slide1 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(22)
        .valign(gtk4::Align::Center)
        .margin_start(28)
        .margin_end(28)
        .build();

    slide1.append(
        &gtk4::Label::builder()
            .label(tr(lang, "agent_select"))
            .css_classes(["title-1"])
            .build(),
    );

    let selected_kind = Rc::new(RefCell::new(AgentKind::Hermes));
    let cards_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(14)
        .homogeneous(true)
        .build();

    let make_card = |kind: AgentKind| {
        let inner = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .margin_top(18)
            .margin_bottom(18)
            .build();
        let slot = gtk4::Box::builder()
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .build();
        slot.append(&agent_icon(kind, 64));
        icon_slots.borrow_mut().push((kind, slot.clone()));

        inner.append(&slot);
        inner.append(
            &gtk4::Label::builder()
                .label(kind.label())
                .css_classes(["title-4"])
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
    slide1.append(&cards_box);

    let next1 = gtk4::Button::builder()
        .label(tr(lang, "next"))
        .halign(gtk4::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .build();
    slide1.append(&next1);
    slide1_clamp.set_child(Some(&slide1));

    // ── Slide 2: Connection ──────────────────────────────────────────────────
    let slide2_clamp = adw::Clamp::builder()
        .maximum_size(520)
        .hexpand(true)
        .build();
    let slide2 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(20)
        .valign(gtk4::Align::Center)
        .margin_start(28)
        .margin_end(28)
        .build();

    slide2.append(
        &gtk4::Label::builder()
            .label(tr(lang, "connection"))
            .css_classes(["title-1"])
            .build(),
    );

    let group2 = adw::PreferencesGroup::new();
    let url_row = adw::EntryRow::builder()
        .title(tr(lang, "ws_url"))
        .text("ws://127.0.0.1:9119/api/ws")
        .build();
    let tok_row = adw::PasswordEntryRow::builder()
        .title(tr(lang, "auth_token"))
        .build();
    let acp_cmd_row = adw::EntryRow::builder()
        .title(tr(lang, "acp_command"))
        .visible(false)
        .build();
    let acp_args_row = adw::EntryRow::builder()
        .title(tr(lang, "acp_args"))
        .visible(false)
        .build();
    group2.add(&url_row);
    group2.add(&tok_row);
    group2.add(&acp_cmd_row);
    group2.add(&acp_args_row);
    slide2.append(&group2);

    let nav2 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .halign(gtk4::Align::Center)
        .build();
    let back2 = gtk4::Button::builder()
        .label(tr(lang, "back"))
        .css_classes(["pill"])
        .build();
    let next2 = gtk4::Button::builder()
        .label(tr(lang, "next"))
        .css_classes(["suggested-action", "pill"])
        .build();
    nav2.append(&back2);
    nav2.append(&next2);
    slide2.append(&nav2);
    slide2_clamp.set_child(Some(&slide2));

    // ── Slide 3: Appearance & Finish ─────────────────────────────────────────
    let slide3_clamp = adw::Clamp::builder()
        .maximum_size(520)
        .hexpand(true)
        .build();
    let slide3 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(20)
        .valign(gtk4::Align::Center)
        .margin_start(28)
        .margin_end(28)
        .build();

    slide3.append(
        &gtk4::Label::builder()
            .label(tr(lang, "appearance_step"))
            .css_classes(["title-1"])
            .build(),
    );

    let group3 = adw::PreferencesGroup::new();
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
    let accent_row = adw::ComboRow::builder()
        .title(tr(lang, "accent_color"))
        .model(&accent_model)
        .build();

    let styles = ["filled", "outlined", "minimal"];
    let bubble_labels = [
        tr(lang, "bubble_filled"),
        tr(lang, "bubble_outlined"),
        tr(lang, "bubble_minimal"),
    ];
    let style_model = gtk4::StringList::new(&bubble_labels);
    let style_row = adw::ComboRow::builder()
        .title(tr(lang, "bubble_style"))
        .model(&style_model)
        .build();

    let font_row = adw::SpinRow::with_range(11.0, 22.0, 1.0);
    font_row.set_title(tr(lang, "font_size"));
    font_row.set_value(state.borrow().config.appearance.font_size as f64);

    let anim_row = adw::SwitchRow::builder()
        .title(tr(lang, "animations"))
        .active(state.borrow().config.appearance.animations_enabled)
        .build();

    group3.add(&accent_row);
    group3.add(&style_row);
    group3.add(&font_row);
    group3.add(&anim_row);
    slide3.append(&group3);

    let nav3 = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .halign(gtk4::Align::Center)
        .build();
    let back3 = gtk4::Button::builder()
        .label(tr(lang, "back"))
        .css_classes(["pill"])
        .build();
    let finish_btn = gtk4::Button::builder()
        .label(tr(lang, "start_working"))
        .css_classes(["suggested-action", "pill"])
        .build();
    nav3.append(&back3);
    nav3.append(&finish_btn);
    slide3.append(&nav3);
    slide3_clamp.set_child(Some(&slide3));

    carousel.append(&slide1_clamp);
    carousel.append(&slide2_clamp);
    carousel.append(&slide3_clamp);

    outer.append(&carousel);
    outer.append(&indicator);
    toolbar.set_content(Some(&outer));

    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .vexpand(true)
        .hexpand(true)
        .build();
    root.append(&toolbar);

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

    let c1 = carousel.clone();
    let p2 = slide2_clamp.clone();
    next1.connect_clicked(move |_| c1.scroll_to(&p2, true));

    let c2b = carousel.clone();
    let p1 = slide1_clamp.clone();
    back2.connect_clicked(move |_| c2b.scroll_to(&p1, true));

    let c2n = carousel.clone();
    let p3 = slide3_clamp.clone();
    next2.connect_clicked(move |_| c2n.scroll_to(&p3, true));

    let c3b = carousel.clone();
    let p2b = slide2_clamp.clone();
    back3.connect_clicked(move |_| c3b.scroll_to(&p2b, true));

    finish_btn.connect_clicked(move |_| {
        let kind = *selected_kind.borrow();
        let new_cfg = {
            let mut st = state.borrow_mut();
            st.config.onboarding_completed = true;
            st.config.appearance.accent_preset = accents
                .get(accent_row.selected() as usize)
                .unwrap_or(&"system")
                .to_string();
            st.config.appearance.bubble_style = styles
                .get(style_row.selected() as usize)
                .unwrap_or(&"filled")
                .to_string();
            st.config.appearance.font_size = font_row.value().round() as u32;
            st.config.appearance.animations_enabled = anim_row.is_active();

            let active_id = st.config.hermes.active_instance_id.clone();
            let mut synced_url = None;
            let mut synced_tok = None;
            if let Some(inst) = st
                .config
                .hermes
                .instances
                .iter_mut()
                .find(|i| i.id == active_id)
            {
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
                    inst.is_local =
                        kind == AgentKind::Hermes && inst.ws_url.contains("127.0.0.1:9119");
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
    });

    WelcomeView {
        root,
        carousel,
        icon_slots,
    }
}
