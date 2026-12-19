//! Edits stay local to this window until Apply. The preview has no transport.
use super::*;
use crate::{config::spotlight::*, i18n::ResolvedLang as Lang};
use adw::prelude::*;
mod controls;
pub(super) mod library;
mod preview;
use preview::Preview;

struct Editor {
    win: glib::WeakRef<adw::Window>,
    state: Rc<RefCell<AppState>>,
    l: Lang,
    cfg: RefCell<SpotlightConfig>,
    preview: Preview,
    selector: glib::WeakRef<gtk4::DropDown>,
    reset: glib::WeakRef<gtk4::Button>,
    remove: glib::WeakRef<gtk4::Button>,
    pages: glib::WeakRef<gtk4::Stack>,
    colors: RefCell<Vec<glib::WeakRef<gtk4::ColorDialogButton>>>,
    refreshing: Cell<bool>,
}

fn icon(symbol: &str, tip: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .icon_name(symbol)
        .tooltip_text(tip)
        .css_classes(["flat"])
        .build()
}
fn line(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Horizontal, spacing)
}
fn margins(w: &impl IsA<gtk4::Widget>, side: i32, top: i32, bottom: i32) {
    w.set_margin_start(side);
    w.set_margin_end(side);
    w.set_margin_top(top);
    w.set_margin_bottom(bottom);
}

impl Editor {
    fn change(&self, apply: impl FnOnce(&mut Look)) {
        if self.refreshing.get() {
            return;
        }
        self.cfg.borrow_mut().change(apply);
        self.preview();
    }
    fn preview(&self) {
        let s = self.state.borrow();
        let animations = s.config.appearance.animations_enabled
            && self.preview.stage.settings().is_gtk_enable_animations();
        let cfg = self.cfg.borrow();
        self.preview.update(&cfg, animations);
        if let Some(b) = self.reset.upgrade() {
            b.set_sensitive(cfg.variants.contains_key(&cfg.preset))
        }
        if let Some(b) = self.remove.upgrade() {
            b.set_visible(cfg.preset.starts_with("user-"))
        }
        if self.refreshing.replace(true) {
            return;
        }
        let colors = design::Palette::new(&cfg.look());
        for (weak, color) in self
            .colors
            .borrow()
            .iter()
            .zip([colors.bg, colors.fg, colors.accent])
        {
            if let (Some(b), Ok(c)) = (weak.upgrade(), gdk::RGBA::parse(color)) {
                if c != b.rgba() {
                    b.set_rgba(&c)
                }
            }
        }
        self.refreshing.set(false);
    }
    fn rebuild(self: &Rc<Self>) {
        let Some(selector) = self.selector.upgrade() else {
            return;
        };
        self.refreshing.set(true);
        let cfg = self.cfg.borrow();
        let ids = cfg.ids();
        let names = gtk4::StringList::new(&[]);
        for k in &ids {
            names.append(&design::name(&cfg, k, self.l))
        }
        selector.set_model(Some(&names));
        selector.set_selected(
            ids.iter()
                .position(|k| k == &cfg.preset)
                .unwrap_or_default() as u32,
        );
        drop(cfg);
        self.refreshing.set(false);
        self.rebuild_controls();
    }
    fn rebuild_controls(self: &Rc<Self>) {
        let Some(stack) = self.pages.upgrade() else {
            return;
        };
        self.refreshing.set(true);
        let previous = stack.visible_child_name();
        self.colors.borrow_mut().clear();
        while let Some(w) = stack.first_child() {
            stack.remove(&w)
        }
        self.controls(&stack);
        if let Some(id) = previous {
            stack.set_visible_child_name(&id)
        }
        self.refreshing.set(false);
        self.preview();
    }
    fn error(&self, msg: &str) {
        let Some(win) = self.win.upgrade() else {
            return;
        };
        let dialog = adw::AlertDialog::new(Some("Spotlight"), Some(msg));
        dialog.add_response("close", "OK");
        dialog.present(Some(&win));
    }
}

pub(in crate::ui) fn open(
    parent: &impl IsA<gtk4::Window>,
    state: Rc<RefCell<AppState>>,
    on_close: impl Fn(bool) + 'static,
) -> adw::Window {
    let l = resolve_lang(&state.borrow().config.language);
    let mut cfg = state.borrow().config.spotlight.clone();
    cfg.normalize();
    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .destroy_with_parent(true)
        .title(l.t("Дизайн Spotlight", "Spotlight design", "Spotlight-Design"))
        .default_width(724)
        .default_height(740)
        .build();
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    let cancel = gtk4::Button::with_label(tr(l, "cancel"));
    let apply = gtk4::Button::with_label(l.t("Применить", "Apply", "Anwenden"));
    apply.add_css_class("suggested-action");
    header.pack_start(&cancel);
    header.pack_end(&apply);
    toolbar.add_top_bar(&header);

    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let controls = line(5);
    margins(&controls, 18, 8, 4);
    let selector = gtk4::DropDown::from_strings(&[]);
    selector.set_hexpand(true);
    selector.set_tooltip_text(Some(l.t("Пресет", "Preset", "Vorlage")));
    let add = icon(
        "list-add-symbolic",
        l.t("Сохранить копию", "Save a copy", "Kopie speichern"),
    );
    let reset = icon(
        "edit-undo-symbolic",
        l.t(
            "Сбросить этот пресет",
            "Reset this preset",
            "Vorlage zurücksetzen",
        ),
    );
    let remove = icon(
        "user-trash-symbolic",
        l.t("Удалить пресет", "Delete preset", "Vorlage löschen"),
    );
    let more = gtk4::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(l.t(
            "Управление пресетами",
            "Manage presets",
            "Vorlagen verwalten",
        ))
        .css_classes(["flat"])
        .build();
    let modes = line(0);
    modes.add_css_class("linked");
    let replay = icon(
        "media-playback-start-symbolic",
        l.t(
            "Повторить анимацию",
            "Replay animation",
            "Animation wiederholen",
        ),
    );
    controls.append(&selector);
    for b in [&add, &reset, &remove] {
        controls.append(b)
    }
    controls.append(&more);
    content.append(&controls);
    let modes_bar = line(6);
    modes_bar.set_halign(gtk4::Align::Center);
    margins(&modes_bar, 12, 0, 8);
    modes_bar.append(&modes);
    modes_bar.append(&replay);
    content.append(&modes_bar);
    let preview = Preview::new(l);
    content.append(&preview.stage);
    let pages = gtk4::Stack::builder()
        .vexpand(true)
        .transition_type(gtk4::StackTransitionType::Crossfade)
        .transition_duration(110)
        .build();
    let tabs = gtk4::StackSwitcher::builder()
        .stack(&pages)
        .halign(gtk4::Align::Center)
        .build();
    margins(&tabs, 12, 16, 0);
    content.append(&tabs);
    content.append(&pages);
    toolbar.set_content(Some(&content));
    win.set_content(Some(&toolbar));
    let editor = Rc::new(Editor {
        l,
        win: win.downgrade(),
        cfg: RefCell::new(cfg),
        state,
        preview,
        selector: selector.downgrade(),
        pages: pages.downgrade(),
        reset: reset.downgrade(),
        remove: remove.downgrade(),
        colors: Default::default(),
        refreshing: Cell::new(false),
    });
    editor.preview.connect(&editor, &modes);
    editor.library(&add, &reset, &remove, &more);
    let e = editor.clone();
    selector.connect_selected_notify(move |s| {
        if e.refreshing.get() {
            return;
        }
        let ids = e.cfg.borrow().ids();
        if let Some(id) = ids.get(s.selected() as usize) {
            if *id == e.cfg.borrow().preset {
                return;
            }
            e.cfg.borrow_mut().preset = id.clone();
            // The dropdown is notifying on its model's own selection change.
            // Replacing that model here can invalidate GTK's emitting object.
            e.rebuild_controls();
            e.preview.replay()
        }
    });
    let e = editor.clone();
    replay.connect_clicked(move |_| e.preview.replay());
    let weak = Rc::downgrade(&editor);
    let theme = adw::StyleManager::default();
    let signal = theme.connect_dark_notify(move |_| {
        if let Some(ed) = weak.upgrade() {
            ed.preview()
        }
    });
    let saved = Rc::new(Cell::new(false));
    let ok = saved.clone();
    let e = editor.clone();
    apply.connect_clicked(move |_| {
        let cfg = e.cfg.borrow().clone();
        match chooser::save(&e.state, cfg) {
            Ok(()) => {
                if let Some(w) = e.win.upgrade() {
                    ok.set(true);
                    w.close()
                }
            }
            Err(err) => e.error(&err),
        }
    });
    let weak = win.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(win) = weak.upgrade() {
            win.close()
        }
    });
    let key = gtk4::EventControllerKey::new();
    let weak = win.downgrade();
    key.connect_key_pressed(move |_, k, _, _| {
        if k == gdk::Key::Escape {
            if let Some(win) = weak.upgrade().filter(|w| w.visible_dialog().is_none()) {
                win.close();
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    win.add_controller(key);
    let signal = Cell::new(Some(signal));
    win.connect_close_request(move |_| {
        if let Some(id) = signal.take() {
            theme.disconnect(id);
            on_close(saved.get())
        }
        glib::Propagation::Proceed
    });
    win.set_application(parent.as_ref().application().as_ref());
    editor.rebuild();
    win.present();
    win
}
