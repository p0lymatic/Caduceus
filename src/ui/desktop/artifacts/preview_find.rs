//! Search only the text already installed in the current Workspace preview.
use super::*;
use std::{cell::RefCell, rc::Weak};

const QUERY_BYTES: usize = 512;
const MATCH_TAG: &str = "workspace-preview-find-current";

#[derive(Clone, Copy)]
enum Direction {
    Next,
    Previous,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Query {
    Empty,
    Literal,
    TooLong,
}

fn classify(query: &str) -> Query {
    if query.is_empty() {
        Query::Empty
    } else if query.len() > QUERY_BYTES {
        Query::TooLong
    } else {
        Query::Literal
    }
}

fn next_match(
    buffer: &gtk4::TextBuffer,
    query: &str,
    current: Option<(i32, i32)>,
    direction: Direction,
) -> Option<(gtk4::TextIter, gtk4::TextIter)> {
    let flags = gtk4::TextSearchFlags::TEXT_ONLY | gtk4::TextSearchFlags::CASE_INSENSITIVE;
    match direction {
        Direction::Next => current
            .and_then(|(_, end)| {
                buffer
                    .iter_at_offset(end)
                    .forward_search(query, flags, None)
            })
            .or_else(|| buffer.start_iter().forward_search(query, flags, None)),
        Direction::Previous => current
            .and_then(|(start, _)| {
                buffer
                    .iter_at_offset(start)
                    .backward_search(query, flags, None)
            })
            .or_else(|| buffer.end_iter().backward_search(query, flags, None)),
    }
}

type Current = Rc<RefCell<Weak<View>>>;

pub(super) struct PreviewFind {
    current: Current,
}

impl PreviewFind {
    pub(super) fn bind(page: &Page) -> Option<Self> {
        let dialog = page.dialog.upgrade()?;
        let reload = page.reload.upgrade()?;
        let current: Current = Rc::new(RefCell::new(Weak::new()));
        let target = current.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.set_name(Some("workspace-preview-find-keys"));
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, mods| {
            if key.to_lower() != gdk::Key::f
                || mods & gtk4::accelerator_get_default_mod_mask()
                    != gdk::ModifierType::CONTROL_MASK
            {
                return glib::Propagation::Proceed;
            }
            let view = target.borrow().upgrade();
            view.and_then(|v| v.live())
                .is_some_and(|(entry, _)| entry.grab_focus_without_selecting())
                .into()
        });
        dialog.add_controller(keys);

        // These are the existing Refresh and close signals. They retire only
        // Find; they neither initiate nor alter any preview reads.
        let refresh = current.clone();
        reload.connect_clicked(move |_| retire(&refresh));
        let close = current.clone();
        dialog.connect_closed(move |_| retire(&close));
        Some(Self { current })
    }

    pub(super) fn attach(&self, page: &Page, text: &gtk4::TextView, truncated: bool) {
        let l = page.l;
        let name = l.t(
            "Найти в предпросмотре",
            "Find in preview",
            "In der Vorschau suchen",
        );
        let entry = gtk4::Entry::builder()
            .placeholder_text(name)
            .tooltip_text(format!("{name} (Ctrl+F)"))
            .primary_icon_name("system-search-symbolic")
            .hexpand(true)
            .width_chars(10)
            .css_classes(["workspace-preview-find"])
            .build();
        entry.update_property(&[
            gtk4::accessible::Property::Label(name),
            gtk4::accessible::Property::KeyShortcuts("Control+F"),
        ]);
        let prev_name = l.t(
            "Предыдущее совпадение",
            "Previous match",
            "Vorheriger Treffer",
        );
        let next_name = l.t("Следующее совпадение", "Next match", "Nächster Treffer");
        let prev = icon("go-up-symbolic", prev_name);
        let next = icon("go-down-symbolic", next_name);
        for (b, name) in [(&prev, prev_name), (&next, next_name)] {
            b.update_property(&[gtk4::accessible::Property::Label(name)]);
            b.set_focus_on_click(false);
            b.set_sensitive(false);
        }
        let row = line(4);
        row.append(&entry);
        row.append(&prev);
        row.append(&next);
        let status = gtk4::Label::builder()
            .label(idle_status(l, truncated))
            .accessible_role(gtk4::AccessibleRole::Status)
            .xalign(0.)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label", "workspace-preview-find-status"])
            .build();
        let bar = column(4);
        bar.append(&row);
        bar.append(&status);

        let tag = gtk4::TextTag::builder()
            .name(MATCH_TAG)
            .underline(gtk4::pango::Underline::Double)
            .build();
        text.buffer().tag_table().add(&tag);
        let state = Rc::new(View {
            page: page.clone(),
            serial: page.serial.get(),
            entry: entry.downgrade(),
            text: text.downgrade(),
            bar: bar.downgrade(),
            status: status.downgrade(),
            prev: prev.downgrade(),
            next: next.downgrade(),
            tag,
            current: Cell::new(None),
            truncated,
        });
        let update = state.clone();
        entry.connect_changed(move |_| update.update());
        let next_match = state.clone();
        entry.connect_activate(move |_| next_match.step(Direction::Next));
        for (button, direction) in [(prev, Direction::Previous), (next, Direction::Next)] {
            let activate = state.clone();
            button.connect_clicked(move |_| activate.step(direction));
        }
        self.current.replace(Rc::downgrade(&state));
        page.append(&bar);
    }
}

fn retire(current: &Current) {
    if let Some(view) = current.replace(Weak::new()).upgrade() {
        view.retire();
    }
}

fn idle_status(l: Lang, truncated: bool) -> &'static str {
    if truncated {
        l.t(
            "Поиск по загруженной части файла",
            "Searches the loaded portion only",
            "Suche nur im geladenen Dateiausschnitt",
        )
    } else {
        l.t(
            "Без учёта регистра",
            "Case-insensitive search",
            "Suche ohne Groß-/Kleinschreibung",
        )
    }
}

struct View {
    page: Page,
    serial: u64,
    entry: glib::WeakRef<gtk4::Entry>,
    text: glib::WeakRef<gtk4::TextView>,
    bar: glib::WeakRef<gtk4::Box>,
    status: glib::WeakRef<gtk4::Label>,
    prev: glib::WeakRef<gtk4::Button>,
    next: glib::WeakRef<gtk4::Button>,
    tag: gtk4::TextTag,
    current: Cell<Option<(i32, i32)>>,
    truncated: bool,
}

impl View {
    fn live(&self) -> Option<(gtk4::Entry, gtk4::TextView)> {
        let entry = self.entry.upgrade()?;
        let text = self.text.upgrade()?;
        let body = self.page.body.upgrade()?;
        let dialog = self.page.dialog.upgrade()?;
        (self.page.serial.get() == self.serial
            && self.page.workspace_is_current()
            && self.page.mw.window().visible_dialog().as_ref() == Some(&dialog)
            && entry.is_mapped()
            && entry.is_sensitive()
            && entry.is_ancestor(&body)
            && text.is_mapped()
            && text.is_ancestor(&body))
        .then_some((entry, text))
    }

    fn unmark(&self, buffer: &gtk4::TextBuffer) {
        if let Some((a, b)) = self.current.take() {
            buffer.remove_tag(
                &self.tag,
                &buffer.iter_at_offset(a),
                &buffer.iter_at_offset(b),
            );
        }
    }

    fn say(&self, message: &str) {
        if let Some(status) = self.status.upgrade() {
            status.set_text(message);
        }
    }

    fn update(&self) {
        let Some((entry, text)) = self.live() else {
            return;
        };
        self.unmark(&text.buffer());
        let mode = classify(&entry.text());
        for b in [&self.prev, &self.next]
            .into_iter()
            .filter_map(glib::WeakRef::upgrade)
        {
            b.set_sensitive(mode == Query::Literal);
        }
        let l = self.page.l;
        self.say(if mode == Query::TooLong {
            l.t(
                "Слишком длинный запрос",
                "Search text is too long",
                "Suchtext ist zu lang",
            )
        } else {
            idle_status(l, self.truncated)
        });
    }

    fn step(&self, direction: Direction) {
        let Some((entry, text)) = self.live() else {
            return;
        };
        let query = entry.text();
        if classify(&query) != Query::Literal {
            return;
        }
        let buffer = text.buffer();
        let found = next_match(&buffer, &query, self.current.get(), direction);
        self.unmark(&buffer);
        let l = self.page.l;
        if let Some((mut start, end)) = found {
            buffer.apply_tag(&self.tag, &start, &end);
            self.current.set(Some((start.offset(), end.offset())));
            text.scroll_to_iter(&mut start, 0.1, false, 0., 0.);
            self.say(if self.truncated {
                l.t(
                    "Совпадение выделено в загруженной части",
                    "Match highlighted in the loaded portion",
                    "Treffer im geladenen Ausschnitt hervorgehoben",
                )
            } else {
                l.t(
                    "Совпадение выделено",
                    "Match highlighted",
                    "Treffer hervorgehoben",
                )
            });
        } else {
            self.say(if self.truncated {
                l.t(
                    "Нет совпадений в загруженной части",
                    "No matches in the loaded portion",
                    "Keine Treffer im geladenen Ausschnitt",
                )
            } else {
                l.t("Нет совпадений", "No matches", "Keine Treffer")
            });
        }
    }

    fn retire(&self) {
        if let Some(text) = self.text.upgrade() {
            self.unmark(&text.buffer());
        }
        if let Some(bar) = self.bar.upgrade() {
            bar.set_sensitive(false);
        }
        if let Some(entry) = self.entry.upgrade() {
            entry.set_text("");
        }
        self.say(idle_status(self.page.l, self.truncated));
    }
}

#[cfg(test)]
mod tests;
