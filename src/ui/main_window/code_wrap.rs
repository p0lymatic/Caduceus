//! Per-view controls for settled code blocks in the main transcript.
use super::{chat_find::Context, *};
use crate::{i18n::ResolvedLang as Lang, ui::markdown::CodeView};
use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
};

mod fold;

const TOGGLE: &str = "markdown-code-wrap";
// Only this many explicit choices are carried through a widget rebuild.
// Additional wrap buttons still work on their currently mounted blocks.
const RETAINED: usize = 64;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    message: String,
    position: usize,
    ordinal: usize,
    source: u64,
}

impl Key {
    fn new(message: &str, position: usize, ordinal: usize, source: &str) -> Self {
        let mut hash = DefaultHasher::new();
        source.hash(&mut hash);
        Self {
            message: message.into(),
            position,
            ordinal,
            source: hash.finish(),
        }
    }
}

#[derive(Default)]
pub(super) struct Wraps {
    scope: RefCell<Option<Context>>,
    retained: RefCell<HashSet<Key>>,
    collapsed: RefCell<HashSet<Key>>,
    resetting: Cell<bool>,
}

fn remember_in(retained: &RefCell<HashSet<Key>>, key: &Key, enabled: bool) {
    let mut retained = retained.borrow_mut();
    if !enabled {
        retained.remove(key);
    } else if retained.len() < RETAINED {
        retained.insert(key.clone());
    }
}

impl Wraps {
    fn remember(&self, key: &Key, enabled: bool) {
        remember_in(&self.retained, key, enabled);
    }
}

fn siblings(widget: &impl IsA<gtk4::Widget>) -> impl Iterator<Item = gtk4::Widget> {
    std::iter::successors(widget.first_child(), gtk4::Widget::next_sibling)
}

fn present(
    button: &gtk4::ToggleButton,
    label: &gtk4::Label,
    scroll: &gtk4::ScrolledWindow,
    enabled: bool,
) {
    label.set_wrap(enabled);
    scroll.set_hscrollbar_policy(if enabled {
        // The entire newly wrapped line starts at the left of the viewport.
        let h = scroll.hadjustment();
        h.set_value(h.lower());
        gtk4::PolicyType::Never
    } else {
        gtk4::PolicyType::Automatic
    });
    button.update_state(&[gtk4::accessible::State::Pressed(if enabled {
        gtk4::AccessibleTristate::True
    } else {
        gtk4::AccessibleTristate::False
    })]);
}

impl MainWindow {
    pub(super) fn sync_code_wrap(&self, now: Option<&Context>) {
        let wrap = &self.inner.code_wrap;
        let same = match (wrap.scope.borrow().as_ref(), now) {
            (Some(old), Some(new)) => old.same(new),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let previous = wrap.scope.replace(now.cloned());
        wrap.retained.borrow_mut().clear();
        wrap.collapsed.borrow_mut().clear();

        // Embedded destinations can leave the chat widgets mounted. Reset
        // Wrap on retirement. Reopen folded contents only when a chat
        // returns to view, not behind a destination transition.
        wrap.resetting.set(true);
        for row in siblings(&self.inner.messages_box) {
            for body in siblings(&row).filter(|w| w.has_css_class("assistant-text-body")) {
                for card in siblings(&body).filter(|w| w.has_css_class("code-block")) {
                    if now.is_some() {
                        fold::reset(&card);
                    }
                    if let Some(header) = card.first_child().filter(|_| previous.is_some()) {
                        for button in siblings(&header).filter_map(|w| {
                            w.downcast::<gtk4::ToggleButton>()
                                .ok()
                                .filter(|b| b.has_css_class(TOGGLE))
                        }) {
                            if button.is_active() {
                                button.set_active(false);
                            }
                        }
                    }
                }
            }
        }
        wrap.resetting.set(false);
    }

    fn code_control_allowed(&self, button: &impl IsA<gtk4::Widget>) -> bool {
        button.is_mapped()
            && button.is_ancestor(&self.inner.messages_box)
            && self.window.visible_dialog().is_none()
            && self.transcript_view_context().as_ref().is_some_and(|now| {
                self.inner
                    .code_wrap
                    .scope
                    .borrow()
                    .as_ref()
                    .is_some_and(|scope| scope.same(now))
            })
    }

    pub(super) fn mount_code_wrap(&self, message: &str, at: usize, l: Lang, view: CodeView<'_>) {
        let key = Key::new(message, at, view.ordinal, view.source);
        let enabled = self.inner.code_wrap.retained.borrow().contains(&key);
        let title = l.t("Переносить строки", "Wrap lines", "Zeilen umbrechen");
        let button = gtk4::ToggleButton::builder()
            .icon_name("view-wrapped-symbolic")
            .tooltip_text(title)
            .css_classes(["flat", "circular", TOGGLE])
            .focus_on_click(false)
            .active(enabled)
            .build();
        button.update_property(&[gtk4::accessible::Property::Label(title)]);
        view.language.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        view.label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        present(&button, view.label, view.scroll, enabled);
        view.header.insert_child_after(&button, Some(view.language));
        self.observe_completed_code_copy(view.copy, l);
        self.mount_code_fold(&view, &key, l, &button);

        let shown = Cell::new(enabled);
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        let label = view.label.downgrade();
        let scroll = view.scroll.downgrade();
        button.connect_toggled(move |button| {
            let enabled = button.is_active();
            if enabled == shown.get() {
                return;
            }
            let (Some(inner), Some(window), Some(label), Some(scroll)) = (
                inner.upgrade(),
                window.upgrade(),
                label.upgrade(),
                scroll.upgrade(),
            ) else {
                return;
            };
            let mw = MainWindow { inner, window };
            let wrap = &mw.inner.code_wrap;
            if wrap.resetting.get() && !enabled {
                shown.set(false);
                present(button, &label, &scroll, false);
                return;
            }
            if !button.is_sensitive() || !button.is_visible() || !mw.code_control_allowed(button) {
                button.set_active(shown.get());
                return;
            }
            mw.before_latest_layout();
            wrap.remember(&key, enabled);
            shown.set(enabled);
            present(button, &label, &scroll, enabled);
            mw.request_latest_motion();
        });
    }
}

#[cfg(test)]
mod tests;
