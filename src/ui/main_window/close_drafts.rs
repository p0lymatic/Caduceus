//! Confirm a true close of this Main window, never hiding or global quit.
use super::*;
use crate::i18n::ResolvedLang as Lang;
use std::{cell::Cell, time::Duration};

const CLOSE: &str = "close-window";
const CANCEL: &str = "cancel";
const CLOSE_WAIT: u8 = 16;

#[derive(PartialEq, Eq)]
struct Drafts {
    count: usize,
    key: Option<DraftKey>,
    scope: u64,
    edit: u64,
    files: Vec<String>,
}

struct Plan {
    drafts: Drafts,
    alert: glib::WeakRef<adw::AlertDialog>,
    accepted: Cell<bool>,
}

#[derive(Default)]
pub(super) struct Guard {
    plan: RefCell<Option<Rc<Plan>>>,
    bypass: Cell<bool>,
    held: RefCell<HashSet<u32>>,
}

fn title(l: Lang) -> &'static str {
    l.t(
        "Закрыть окно с черновиками?",
        "Close this window with drafts?",
        "Fenster mit Entwürfen schließen?",
    )
}

fn body(l: Lang, n: usize) -> String {
    match l {
        Lang::Ru => format!("Черновики в этом окне: {n}. Они хранятся только в памяти."),
        Lang::En => format!("Drafts in this window: {n}. They are kept only in memory."),
        Lang::De => format!("Entwürfe in diesem Fenster: {n}. Sie liegen nur im Arbeitsspeicher."),
    }
}

fn action(l: Lang) -> &'static str {
    l.t("Закрыть окно", "Close window", "Fenster schließen")
}

fn true_close(window: &adw::ApplicationWindow) -> bool {
    !window.hides_on_close() && window.is_mapped() && window.application().is_some()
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

impl Guard {
    pub(super) fn pending(&self) -> bool {
        self.plan.borrow().is_some()
    }

    pub fn bind(&self, mw: &MainWindow) {
        let get = weak_window(mw);
        mw.window.connect_close_request(move |_| {
            get().map_or(glib::Propagation::Proceed, |mw| mw.request_draft_close())
        });
    }

    fn owns(&self, plan: &Rc<Plan>) -> bool {
        self.plan
            .borrow()
            .as_ref()
            .is_some_and(|active| Rc::ptr_eq(plan, active))
    }
}

impl MainWindow {
    fn close_manifest(&self) -> Drafts {
        let attachments = self.inner.pending_attachments.borrow();
        let active = self.inner.input_view.buffer().char_count() > 0 || !attachments.is_empty();
        let stored = self
            .inner
            .drafts
            .borrow()
            .values()
            .filter(|draft| !draft.text.is_empty() || !draft.attachments.is_empty())
            .count();
        Drafts {
            count: stored + usize::from(active),
            key: self.inner.draft_key.borrow().clone(),
            // All moves to/from the stashed map advance this scope serial.
            scope: self.inner.draft_serial.get(),
            edit: self.inner.draft_reuse.edit.get(),
            files: attachments.iter().map(|file| file.id.clone()).collect(),
        }
    }

    fn request_draft_close(&self) -> glib::Propagation {
        let guard = &self.inner.close_drafts;
        if guard.bypass.replace(false) || !true_close(&self.window) {
            return glib::Propagation::Proceed;
        }
        let drafts = self.close_manifest();
        if drafts.count == 0 && guard.plan.borrow().is_none() {
            return glib::Propagation::Proceed;
        }
        if guard.plan.borrow().is_some() || self.window.visible_dialog().is_some() {
            // Keep the existing modal or pending decision; repeated
            // close requests must not stack prompts or discard more drafts.
            return glib::Propagation::Stop;
        }
        let l = self.lang();
        let alert = adw::AlertDialog::new(Some(title(l)), Some(&body(l, drafts.count)));
        alert.add_responses(&[(CANCEL, tr(l, "cancel")), (CLOSE, action(l))]);
        alert.set_default_response(Some(CANCEL));
        alert.set_close_response(CANCEL);
        alert.set_response_appearance(CLOSE, adw::ResponseAppearance::Destructive);
        let plan = Rc::new(Plan {
            drafts,
            alert: alert.downgrade(),
            accepted: Cell::new(false),
        });
        guard.plan.replace(Some(plan.clone()));

        let weak = Rc::downgrade(&plan);
        let get = weak_window(self);
        alert.connect_response(Some(CLOSE), move |_, _| {
            if let Some((mw, plan)) = get().zip(weak.upgrade()) {
                if mw.inner.close_drafts.owns(&plan) && !plan.accepted.replace(true) {
                    mw.finish_draft_close(plan, CLOSE_WAIT);
                }
            }
        });
        let weak = Rc::downgrade(&plan);
        let get = weak_window(self);
        alert.connect_closed(move |_| {
            let weak = weak.clone();
            let get = get.clone();
            glib::idle_add_local_once(move || {
                if let Some((mw, plan)) = get().zip(weak.upgrade()) {
                    if !plan.accepted.get() && mw.inner.close_drafts.owns(&plan) {
                        mw.inner.close_drafts.plan.take();
                    }
                }
            });
        });
        alert.present(Some(&self.window));
        glib::Propagation::Stop
    }

    fn finish_draft_close(&self, plan: Rc<Plan>, remaining: u8) {
        let get = weak_window(self);
        // Let the ordinary response dismiss the alert first. A different
        // modal or a window that became hide-only cannot inherit this intent.
        glib::timeout_add_local_once(Duration::from_millis(25), move || {
            let Some(mw) = get() else { return };
            let guard = &mw.inner.close_drafts;
            if !guard.owns(&plan) {
                return;
            }
            if !true_close(&mw.window) {
                guard.plan.take();
                return;
            }
            if let Some(visible) = mw.window.visible_dialog() {
                if remaining > 0
                    && plan
                        .alert
                        .upgrade()
                        .is_some_and(|alert| alert.upcast_ref::<adw::Dialog>() == &visible)
                {
                    mw.finish_draft_close(plan, remaining - 1);
                } else {
                    guard.plan.take();
                }
                return;
            }
            guard.plan.take();
            if mw.close_manifest() != plan.drafts {
                mw.show_backend_notice(mw.lang().t(
                    "Черновики изменились. Повторите закрытие окна.",
                    "Drafts changed. Close the window again to review.",
                    "Die Entwürfe haben sich geändert. Schließe das Fenster erneut.",
                ));
                return;
            }
            guard.bypass.set(true);
            mw.window.close();
            guard.bypass.set(false);
        });
    }

    pub(super) fn draft_close_key_pressed(&self, key: gdk::Key, code: u32) -> bool {
        let guard = &self.inner.close_drafts;
        if guard.held.borrow().contains(&code) {
            return true;
        }
        if matches!(
            key,
            gdk::Key::Escape
                | gdk::Key::Return
                | gdk::Key::KP_Enter
                | gdk::Key::ISO_Enter
                | gdk::Key::space
                | gdk::Key::KP_Space
        ) && guard
            .plan
            .borrow()
            .as_ref()
            .and_then(|plan| plan.alert.upgrade())
            .is_some_and(|alert| self.window.visible_dialog().as_ref() == Some(alert.upcast_ref()))
        {
            // Native alert handles the initial activation; never let its
            // held repeats fall into Send or Stop after dismissing it.
            guard.held.borrow_mut().insert(code);
        }
        false
    }

    pub(super) fn draft_close_key_released(&self, code: u32) {
        self.inner.close_drafts.held.borrow_mut().remove(&code);
    }
}

#[cfg(test)]
mod tests;
