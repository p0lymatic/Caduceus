//! Standalone visible excerpt; the full code label and its Copy payload
//! are never modified to make a smaller card.
use super::*;
use crate::ui::markdown::CODE_SCROLLER;

const FOLDABLE: &str = "markdown-code-foldable";
const BUTTON: &str = "markdown-code-disclosure";
const PREVIEW: &str = "markdown-code-excerpt";
const LONG: usize = 48;
const LINES: usize = 6;
const BYTES: usize = 360;

fn excerpt(source: &str) -> Option<(usize, &str)> {
    let total = source.lines().count();
    if total < LONG {
        return None;
    }
    let end = source.match_indices('\n').nth(LINES - 1)?.0.min(BYTES);
    let mut boundary = end;
    while !source.is_char_boundary(boundary) {
        boundary -= 1;
    }
    Some((total, &source[..boundary]))
}

fn expanded_title(l: Lang) -> &'static str {
    l.t("Свернуть код", "Collapse code", "Code einklappen")
}

fn expand_title(l: Lang, n: usize) -> String {
    match l {
        Lang::Ru => {
            let lines = if (11..=14).contains(&(n % 100)) {
                "строк"
            } else {
                match n % 10 {
                    1 => "строку",
                    2..=4 => "строки",
                    _ => "строк",
                }
            };
            format!("Показать все {n} {lines}")
        }
        Lang::En => format!("Show all {n} lines"),
        Lang::De => format!("Alle {n} Zeilen anzeigen"),
    }
}

pub(super) fn reset(card: &gtk4::Widget) {
    if !card.has_css_class(FOLDABLE) {
        return;
    }
    if let Some(scroll) = siblings(card).find_map(|w| {
        w.downcast::<gtk4::ScrolledWindow>()
            .ok()
            .filter(|s| s.has_css_class(CODE_SCROLLER))
    }) {
        if !scroll.is_visible() {
            scroll.set_visible(true);
        }
    }
}

impl MainWindow {
    pub(super) fn mount_code_fold(
        &self,
        view: &CodeView<'_>,
        key: &Key,
        l: Lang,
        wrap: &gtk4::ToggleButton,
    ) {
        let Some((lines, preview_text)) = excerpt(view.source) else {
            return;
        };
        view.card.add_css_class(FOLDABLE);
        let expanded = !self.inner.code_wrap.collapsed.borrow().contains(key);
        let text = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(28)
            .build();
        let button = gtk4::Button::builder()
            .child(&text)
            .focus_on_click(false)
            .css_classes(["flat", BUTTON])
            .build();
        view.header.insert_child_after(&button, Some(view.language));

        let preview = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes([PREVIEW])
            .visible(false)
            .build();
        preview.append(
            &gtk4::Label::builder()
                .label(preview_text)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .xalign(0.)
                .css_classes(["code-content"])
                .build(),
        );
        preview.append(
            &gtk4::Label::builder()
                .label(l.t(
                    "Показано только начало",
                    "Start of the code only",
                    "Nur der Anfang des Codes",
                ))
                .wrap(true)
                .xalign(0.)
                .margin_start(12)
                .margin_bottom(8)
                .css_classes(["caption", "dim-label", "markdown-code-excerpt-note"])
                .build(),
        );
        view.card.append(&preview);

        let open = expanded_title(l);
        let show = expand_title(l, lines);
        let copy_full = l.t(
            "Скопировать весь код",
            "Copy full code",
            "Ganzen Code kopieren",
        );
        let preview = preview.downgrade();
        let wrap_control = wrap.downgrade();
        let action = button.downgrade();
        let text = text.downgrade();
        let copy = view.copy.downgrade();
        let present = move |expanded: bool| {
            let (Some(button), Some(text), Some(preview), Some(wrap), Some(copy)) = (
                action.upgrade(),
                text.upgrade(),
                preview.upgrade(),
                wrap_control.upgrade(),
                copy.upgrade(),
            ) else {
                return;
            };
            let copy_title = if expanded { tr(l, "copy") } else { copy_full };
            copy.set_tooltip_text(Some(copy_title));
            let copy_name = if expanded {
                super::super::copy_feedback::code_copy_name(l)
            } else {
                copy_full
            };
            copy.update_property(&[gtk4::accessible::Property::Label(copy_name)]);
            let title = if expanded { open } else { &show };
            text.set_label(title);
            button.set_tooltip_text(Some(title));
            button.update_property(&[gtk4::accessible::Property::Label(title)]);
            button.update_state(&[gtk4::accessible::State::Expanded(Some(expanded))]);
            preview.set_visible(!expanded);
            wrap.set_visible(expanded);
        };
        view.scroll.set_visible(expanded);
        present(expanded);
        // Scope reset may reopen a still-mounted card without an explicit
        // action. The Gtk presentation follows visibility, not storage/RPC.
        view.scroll
            .connect_visible_notify(move |scroll| present(scroll.is_visible()));

        let key = key.clone();
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        let scroll = view.scroll.downgrade();
        let card = view.card.downgrade();
        let wrap = wrap.downgrade();
        button.connect_clicked(move |button| {
            let (Some(inner), Some(window), Some(scroll), Some(card), Some(wrap)) = (
                inner.upgrade(),
                window.upgrade(),
                scroll.upgrade(),
                card.upgrade(),
                wrap.upgrade(),
            ) else {
                return;
            };
            let mw = MainWindow { inner, window };
            let Some(body) = card.parent().and_downcast::<gtk4::Box>() else {
                return;
            };
            if !body.has_css_class("assistant-text-body") || !mw.code_control_allowed(button) {
                return;
            }

            let closing = scroll.is_visible();
            if closing
                && gtk4::prelude::GtkWindowExt::focus(&mw.window).is_some_and(|w| {
                    w.is_ancestor(&scroll) || w == *wrap.upcast_ref::<gtk4::Widget>()
                })
                && !button.grab_focus()
            {
                return; // Do not withdraw a still-focused child.
            }
            mw.before_latest_layout();
            remember_in(&mw.inner.code_wrap.collapsed, &key, closing);
            scroll.set_visible(!closing);
            mw.chat_find_code_visibility_changed(&body);
            mw.request_latest_motion();
        });
    }
}

#[cfg(test)]
mod tests;
