use super::*;
use crate::{config::Config, i18n::ResolvedLang as Lang};

/// Persist just this section. A second window can be connected to a different
/// profile and must never change which one reopens at application startup.
pub(super) fn save(state: &Rc<RefCell<AppState>>, mut cfg: SpotlightConfig) -> Result<(), String> {
    cfg.normalize();
    let path = Config::config_path();
    let mut stored = if path.exists() {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        toml::from_str::<Config>(&text).map_err(|e| e.message().to_string())?
    } else {
        state.borrow().config.clone()
    };
    stored.spotlight = cfg.clone();
    stored.save_to(&path)?;
    state.borrow_mut().config.spotlight = cfg;
    Ok(())
}

pub(super) fn swatch(look: &Look) -> gtk4::DrawingArea {
    let c = design::Palette::new(look);
    let radius = (look.radius as f64 / 4.).clamp(1.0, 9.);
    let view = gtk4::DrawingArea::builder()
        .content_width(40)
        .content_height(22)
        .valign(gtk4::Align::Center)
        .build();
    let mark = look.mark.clone();
    view.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let color = |s: &str, a: f64| {
            let (r, g, b) = design::rgb(s);
            cr.set_source_rgba(r, g, b, a)
        };
        let d = std::f64::consts::FRAC_PI_2;
        for (x, y, i) in [
            (w - radius - 1., radius + 1., -1.),
            (w - radius - 1., h - radius - 1., 0.),
            (radius + 1., h - radius - 1., 1.),
            (radius + 1., radius + 1., 2.),
        ] {
            cr.arc(x, y, radius, d * i, d * (i + 1.))
        }
        cr.close_path();
        color(&c.bg, 1.);
        let _ = cr.fill_preserve();
        cr.set_line_width(1.);
        color(&c.fg, 0.24);
        let _ = cr.stroke();
        if mark != "none" {
            color(&c.accent, 1.);
            cr.arc(9., h / 2., 2.5, 0., std::f64::consts::TAU);
            let _ = cr.fill();
        }
        color(&c.fg, 0.72);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_width(1.6);
        cr.move_to(16., h / 2.);
        cr.line_to(w - 9., h / 2.);
        let _ = cr.stroke();
    });
    view
}

fn row(cfg: &SpotlightConfig, l: Lang, id: &str) -> gtk4::Button {
    let content = gtk4::Box::new(gtk4::Orientation::Horizontal, 11);
    let view = cfg
        .variants
        .get(id)
        .cloned()
        .unwrap_or_else(|| Look::builtin(id));
    content.append(&swatch(&view));
    let name = gtk4::Label::builder()
        .label(design::preset_label(cfg, id, l))
        .xalign(0.)
        .hexpand(true)
        .max_width_chars(21)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    content.append(&name);
    if cfg.preset == id {
        content.append(&gtk4::Image::from_icon_name("object-select-symbolic"))
    }
    if let Some(i) = BUILTINS.iter().position(|k| *k == id) {
        content.append(
            &gtk4::Label::builder()
                .label(format!("Alt+{}", i + 1))
                .css_classes(["caption", "dim-label"])
                .build(),
        );
    }
    gtk4::Button::builder()
        .child(&content)
        .css_classes(["flat"])
        .build()
}

impl SpotlightWindow {
    pub(super) fn select_design(&self, id: &str) {
        if self.capturing() || self.inner.editing.get() {
            return;
        }
        let mut cfg = self.inner.state.borrow().config.spotlight.clone();
        if id == cfg.preset {
            return;
        }
        cfg.preset = id.into();
        if let Err(e) = save(&self.inner.state, cfg) {
            self.inner.notice.replace(Some(e));
            self.refresh_status_only();
            return;
        }
        self.redesign();
    }
    pub(super) fn redesign(&self) {
        let adj = self.inner.response_scroll.vadjustment();
        let scroll = (!self.inner.follow.get()).then(|| adj.value());
        self.inner.card.remove_css_class("spotlight-open");
        self.sync_preferences();
        self.refresh_connection();
        self.refresh_response();
        if let Some(pos) = scroll {
            self.inner.follow.set(false);
            glib::idle_add_local_once(move || adj.set_value(pos));
        }
        self.inner.motion.pulse();
        if self.window.is_active() {
            self.inner.entry.grab_focus_without_selecting();
        }
    }
    fn edit_design(&self) {
        if self.capturing() || !self.window.is_visible() || self.inner.editing.replace(true) {
            return;
        }
        if let Some(menu) = self.inner.chooser.upgrade() {
            menu.popdown();
        }
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        let editor = editor::open(&self.window, self.inner.state.clone(), move |applied| {
            let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) else {
                return;
            };
            inner.editor.set(None::<&adw::Window>);
            inner.editing.set(false);
            if window.is_visible() {
                let sp = SpotlightWindow { window, inner };
                if applied {
                    sp.redesign();
                }
                sp.inner.entry.grab_focus_without_selecting();
            }
        });
        self.inner.editor.set(Some(&editor));
    }
    pub(super) fn choose_design(&self) {
        if self.capturing() || self.inner.editing.get() {
            return;
        }
        if let Some(old) = self.inner.chooser.upgrade() {
            old.popdown();
            return;
        }
        let st = self.inner.state.borrow();
        let cfg = &st.config.spotlight;
        let l = resolve_lang(&st.config.language);
        let popup = gtk4::Popover::builder()
            .has_arrow(false)
            .position(gtk4::PositionType::Bottom)
            .halign(gtk4::Align::Start)
            .css_classes(["spotlight-design-menu"])
            .build();
        popup.set_parent(&self.inner.input_row);
        self.inner.chooser.set(Some(&popup));
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        body.append(
            &gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .max_content_height(355)
                .propagate_natural_height(true)
                .child(&list)
                .build(),
        );
        for id in cfg.ids() {
            let button = row(cfg, l, &id);
            let weak = popup.downgrade();
            let sp = self.clone();
            button.connect_clicked(move |_| {
                if let Some(menu) = weak.upgrade() {
                    menu.popdown()
                }
                sp.select_design(&id)
            });
            list.append(&button)
        }
        body.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let edit = gtk4::Button::with_label(l.t(
            "Редактор дизайна…",
            "Edit design…",
            "Design bearbeiten…",
        ));
        edit.add_css_class("flat");
        edit.set_widget_name("spotlight-edit-design");
        let sp = self.clone();
        edit.connect_clicked(move |_| sp.edit_design());
        body.append(&edit);
        let inner = Rc::downgrade(&self.inner);
        popup.connect_closed(move |menu| {
            if let Some(inner) = inner.upgrade() {
                inner.chooser.set(None::<&gtk4::Popover>);
            }
            menu.unparent();
        });
        popup.set_child(Some(&body));
        drop(st);
        popup.popup();
    }
}
