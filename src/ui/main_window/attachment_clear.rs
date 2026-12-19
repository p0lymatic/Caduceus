//! Discard only the staged attachments of the current draft. Preparing a
//! confirmation stores attachment IDs, not file data, paths, or receipts.
use super::{attachment_ingress::Scope, *};
use crate::i18n::ResolvedLang as Lang;
use std::collections::BTreeMap;

fn label(l: Lang) -> &'static str {
    l.t(
        "Убрать все вложения",
        "Remove all attachments",
        "Alle Anhänge entfernen",
    )
}

fn question(l: Lang, n: usize) -> String {
    match l {
        Lang::Ru => format!("Убрать вложения из черновика ({n})? Файлы на диске не изменятся."),
        Lang::En => format!("Remove {n} attachments from this draft? Files on disk stay unchanged."),
        Lang::De => format!("{n} Anhänge aus dem Entwurf entfernen? Die Dateien auf dem Datenträger bleiben unverändert."),
    }
}

fn eligible_count(n: usize, expanded: bool) -> bool {
    n == 2 || (n > 2 && expanded)
}

fn same_files(ids: &[String], files: &[Attachment]) -> bool {
    ids.iter()
        .map(String::as_str)
        .eq(files.iter().map(|file| file.id.as_str()))
}

struct Plan {
    scope: Scope,
    ids: Vec<String>,
    panel: gtk4::Box,
    prompt: gtk4::Label,
    cancel: gtk4::Button,
    confirm: gtk4::Button,
}

impl Plan {
    fn new(scope: Scope, ids: Vec<String>) -> Self {
        let panel = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .margin_start(8)
            .margin_end(8)
            .css_classes(["attachment-clear-confirmation"])
            .build();
        let prompt = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .xalign(0.)
            .css_classes(["caption", "attachment-clear-question"])
            .build();
        panel.append(&prompt);
        let actions = gtk4::Box::builder()
            .halign(gtk4::Align::End)
            .spacing(6)
            .build();
        let cancel = gtk4::Button::builder()
            .css_classes(["flat", "attachment-clear-cancel"])
            .build();
        let confirm = gtk4::Button::builder()
            .css_classes(["destructive-action", "attachment-clear-confirm"])
            .build();
        actions.append(&cancel); // safer first destination from the open button
        actions.append(&confirm);
        panel.append(&actions);
        Self {
            scope,
            ids,
            panel,
            prompt,
            cancel,
            confirm,
        }
    }

    fn translate(&self, l: Lang) {
        let text = question(l, self.ids.len());
        self.prompt.set_label(&text);
        self.cancel.set_label(tr(l, "cancel"));
        self.confirm
            .set_label(l.t("Убрать все", "Remove all", "Alle entfernen"));
        self.confirm
            .update_property(&[gtk4::accessible::Property::Description(&text)]);
    }
}

// Claim activation presses only on our buttons. They fire at release,
// since a repeated Return must not reach Send after the confirmation
// disappears. Keep tracking the physical keys even if a plan is retired.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PressKind {
    Return,
    Space,
}

fn press_kind(key: gdk::Key) -> Option<PressKind> {
    match key {
        gdk::Key::Return | gdk::Key::ISO_Enter | gdk::Key::KP_Enter => Some(PressKind::Return),
        gdk::Key::space | gdk::Key::KP_Space => Some(PressKind::Space),
        _ => None,
    }
}

#[derive(Default)]
struct Keys {
    down: BTreeMap<u32, PressKind>,
    armed: Option<glib::WeakRef<gtk4::Button>>,
}

impl Keys {
    fn press(&mut self, key: PressKind, code: u32, target: Option<gtk4::Button>) -> bool {
        if self.down.is_empty() {
            let Some(target) = target else { return false };
            self.armed = Some(target.downgrade());
        } else if !self.down.contains_key(&code) {
            self.armed.take(); // two distinct physical keys are not one activation
        }
        self.down.entry(code).or_insert(key);
        true
    }

    fn release(&mut self, key: gdk::Key, code: u32) -> Option<gtk4::Button> {
        if self.down.get(&code) != Some(&press_kind(key)?) {
            return None;
        }
        self.down.remove(&code);
        if self.down.is_empty() {
            self.armed.take().and_then(|b| b.upgrade())
        } else {
            None
        }
    }
}

pub(super) struct Clear {
    pub row: gtk4::Box,
    pub slot: gtk4::Box,
    button: gtk4::Button,
    caption: gtk4::Label,
    plan: RefCell<Option<Rc<Plan>>>,
    keys: RefCell<Keys>,
}

fn weak_window(mw: &MainWindow) -> impl Fn() -> Option<MainWindow> + Clone + 'static {
    let inner = Rc::downgrade(&mw.inner);
    let window = mw.window.downgrade();
    move || {
        Some(MainWindow {
            inner: inner.upgrade()?,
            window: window.upgrade()?,
        })
    }
}

fn focus_in(w: &gtk4::Widget, target: &impl IsA<gtk4::Widget>) -> bool {
    w == target.as_ref() || w.is_ancestor(target)
}

impl Clear {
    pub fn new(more: &gtk4::Button) -> Self {
        let row = gtk4::Box::builder().spacing(4).visible(false).build();
        row.append(more);
        let caption = gtk4::Label::builder()
            .max_width_chars(24)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let button = gtk4::Button::builder()
            .child(&caption)
            .css_classes(["flat", "caption", "attachment-clear"])
            .visible(false)
            .build();
        row.append(&button);
        let slot = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .build();
        Self {
            row,
            slot,
            button,
            caption,
            plan: Default::default(),
            keys: Default::default(),
        }
    }

    fn focused_button(&self, mw: &MainWindow) -> Option<gtk4::Button> {
        let focus = gtk4::prelude::GtkWindowExt::focus(&mw.window)?;
        let focused = |w: &gtk4::Button| w.is_mapped() && w.is_sensitive() && focus_in(&focus, w);
        if focused(&self.button) {
            Some(self.button.clone())
        } else {
            let plan = self.plan.borrow();
            let plan = plan.as_ref()?;
            if focused(&plan.cancel) {
                Some(plan.cancel.clone())
            } else {
                focused(&plan.confirm).then(|| plan.confirm.clone())
            }
        }
    }

    pub fn bind(&self, mw: &MainWindow) {
        let make = weak_window(mw);
        let get = make.clone();
        self.button.connect_clicked(move |_| {
            if let Some(mw) = get() {
                mw.open_attachment_clear();
            }
        });
        let capture = gtk4::EventControllerKey::new();
        capture.set_name(Some("attachment-clear-keys"));
        capture.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let get = make.clone();
        capture.connect_key_pressed(move |_, key, code, mods| {
            let Some((mw, key)) = get().zip(press_kind(key)) else {
                return glib::Propagation::Proceed;
            };
            let clear = &mw.inner.attachment_clear;
            let target = (!mods.intersects(
                gdk::ModifierType::SHIFT_MASK
                    | gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            ))
            .then(|| clear.focused_button(&mw))
            .flatten();
            if clear.keys.borrow_mut().press(key, code, target) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let get = make.clone();
        capture.connect_key_released(move |_, key, code, _| {
            if let Some(mw) = get() {
                let clear = &mw.inner.attachment_clear;
                let armed = clear.keys.borrow_mut().release(key, code);
                if let Some(button) =
                    armed.filter(|w| clear.focused_button(&mw).as_ref() == Some(w))
                {
                    button.emit_clicked();
                }
            }
        });
        mw.window.add_controller(capture);
        let get = make.clone();
        mw.window.connect_focus_widget_notify(move |_| {
            if let Some(mw) = get() {
                mw.inner.attachment_clear.keys.borrow_mut().armed.take();
            }
        });
        let get = make.clone();
        mw.window.connect_is_active_notify(move |window| {
            if !window.is_active() {
                if let Some(mw) = get() {
                    mw.inner.attachment_clear.keys.replace(Keys::default());
                }
            }
        });
        let refresh = move || {
            if let Some(mw) = make() {
                mw.refresh_attachment_clear();
            }
        };
        let re = refresh.clone();
        mw.inner
            .root_stack
            .connect_visible_child_name_notify(move |_| re());
        let re = refresh.clone();
        mw.window.connect_visible_notify(move |_| re());
        let re = refresh.clone();
        mw.window.connect_visible_dialog_notify(move |_| re());
        for split in [&mw.inner.shell, &mw.inner.chat_split] {
            let re = refresh.clone();
            split.connect_show_sidebar_notify(move |_| re());
            let re = refresh.clone();
            split.connect_collapsed_notify(move |_| re());
        }
    }
}

impl MainWindow {
    fn clear_attachment_scope(&self) -> Option<Scope> {
        if self.first_submit_pending()
            || self.window.visible_dialog().is_some()
            || [&self.inner.shell, &self.inner.chat_split]
                .iter()
                .any(|drawer| drawer.is_collapsed() && drawer.shows_sidebar())
        {
            return None;
        }
        self.attachment_scope()
    }

    pub(super) fn refresh_attachment_clear(&self) {
        let clear = &self.inner.attachment_clear;
        let l = self.lang();
        let (scope, stale) = {
            let files = self.inner.pending_attachments.borrow();
            let scope = eligible_count(files.len(), self.inner.attachments_expanded.get())
                .then(|| self.clear_attachment_scope())
                .flatten();
            let plan = clear.plan.borrow();
            let stale = plan
                .as_ref()
                .is_some_and(|p| scope.as_ref() != Some(&p.scope) || !same_files(&p.ids, &files));
            (scope, stale)
        };
        if stale {
            self.dismiss_attachment_clear(scope.is_some(), false);
        }
        let title = label(l);
        if clear.caption.text().as_str() != title {
            clear.caption.set_label(title);
            clear.button.set_tooltip_text(Some(title));
            clear
                .button
                .update_property(&[gtk4::accessible::Property::Label(title)]);
        }
        clear.button.set_visible(scope.is_some());
        clear
            .row
            .set_visible(scope.is_some() || self.inner.attachment_disclosure.is_visible());
        if let Some(p) = clear.plan.borrow().as_ref() {
            p.translate(l);
        }
    }

    fn open_attachment_clear(&self) {
        let clear = &self.inner.attachment_clear;
        if clear.plan.borrow().is_some()
            || !clear.keys.borrow().down.is_empty()
            || !clear.button.is_mapped()
        {
            return;
        }
        let Some(scope) = self.clear_attachment_scope() else {
            return;
        };
        let ids: Vec<String> = {
            let files = self.inner.pending_attachments.borrow();
            if !eligible_count(files.len(), self.inner.attachments_expanded.get()) {
                return;
            }
            files.iter().map(|file| file.id.clone()).collect()
        };
        // Do not move focus into Confirm. A second activation of this
        // opener is harmless, and Tab enters the panel at Cancel.
        if !clear.button.grab_focus()
            || self.clear_attachment_scope().as_ref() != Some(&scope)
            || !same_files(&ids, &self.inner.pending_attachments.borrow())
        {
            return;
        }
        let plan = Rc::new(Plan::new(scope, ids));
        plan.translate(self.lang());
        let get = weak_window(self);
        let p = Rc::downgrade(&plan);
        plan.cancel.connect_clicked(move |_| {
            if let Some((mw, p)) = get().zip(p.upgrade()) {
                if mw.same_attachment_clear(&p)
                    && mw.inner.attachment_clear.keys.borrow().down.is_empty()
                {
                    mw.dismiss_attachment_clear(true, false);
                }
            }
        });
        let get = weak_window(self);
        let p = Rc::downgrade(&plan);
        plan.confirm.connect_clicked(move |_| {
            if let Some((mw, p)) = get().zip(p.upgrade()) {
                mw.confirm_attachment_clear(&p);
            }
        });
        clear.slot.append(&plan.panel);
        clear.plan.replace(Some(plan));
        clear.slot.set_visible(true);
        clear
            .button
            .update_state(&[gtk4::accessible::State::Expanded(Some(true))]);
    }

    fn same_attachment_clear(&self, plan: &Rc<Plan>) -> bool {
        self.inner
            .attachment_clear
            .plan
            .borrow()
            .as_ref()
            .is_some_and(|now| Rc::ptr_eq(now, plan))
    }

    fn confirm_attachment_clear(&self, plan: &Rc<Plan>) {
        if !self.same_attachment_clear(plan)
            || !self.inner.attachment_clear.keys.borrow().down.is_empty()
            || !plan.confirm.is_mapped()
        {
            return;
        }
        if self.clear_attachment_scope().as_ref() != Some(&plan.scope) {
            self.refresh_attachment_clear();
            return;
        }
        {
            let mut files = self.inner.pending_attachments.borrow_mut();
            if !eligible_count(files.len(), self.inner.attachments_expanded.get())
                || !same_files(&plan.ids, &files)
            {
                drop(files);
                self.refresh_attachment_clear();
                return;
            }
            files.clear();
        }
        self.dismiss_attachment_clear(false, true);
        self.dismiss_attachment_feedback();
        self.refresh_attachments_strip();
        self.update_send_button(self.is_current_generating());
    }

    fn dismiss_attachment_clear(&self, return_to_button: bool, removed_files: bool) {
        let clear = &self.inner.attachment_clear;
        let Some(plan) = clear.plan.take() else {
            return;
        };
        clear.keys.borrow_mut().armed.take();
        if gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|w| {
            focus_in(&w, &plan.panel)
                || (removed_files
                    && (focus_in(&w, &clear.row) || focus_in(&w, &self.inner.attachments_strip)))
        }) {
            // The input view is not a fallback for a disappearing button.
            // There is no Send action on the transcript viewport.
            if !(return_to_button && clear.button.is_mapped() && clear.button.grab_focus())
                && !(self.inner.messages_scroll.is_mapped()
                    && self.inner.messages_scroll.grab_focus())
            {
                gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
            }
        }
        clear.slot.remove(&plan.panel);
        clear.slot.set_visible(false);
        clear
            .button
            .update_state(&[gtk4::accessible::State::Expanded(Some(false))]);
    }

    pub(super) fn cancel_focused_attachment_clear(&self) -> bool {
        let clear = &self.inner.attachment_clear;
        let Some(plan) = clear.plan.borrow().clone() else {
            return false;
        };
        if gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| focus_in(&w, &plan.panel) || focus_in(&w, &clear.button))
        {
            self.dismiss_attachment_clear(true, false);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests;
