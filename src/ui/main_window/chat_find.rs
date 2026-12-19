//! Find over the mounted, displayed conversation, not gateway history.
use super::*;
use crate::{
    desktop_api::Api,
    i18n::ResolvedLang as Lang,
    ui::markdown::{is_table_cell, reveal_cell, visit_cells},
};
use std::{cell::Cell, collections::VecDeque, time::Duration};

mod code;
pub(super) mod outline;

const ROW_LIMIT: usize = 512;
const ROW_BYTES: usize = 32 * 1024;
const QUERY_BYTES: usize = 1024;
const LIVE_DELAY: Duration = Duration::from_millis(180);
const MARK: &str = "chat-find-current";

#[derive(Clone, PartialEq, Eq)]
pub(super) struct TranscriptScope {
    owner: DraftOwner,
    live: String,
    stored: String,
}

impl TranscriptScope {
    pub fn from_state(st: &AppState) -> Option<Self> {
        let live = st.main_session_id.as_ref()?;
        let chat = st.live_sessions.get(live)?;
        Some(Self {
            owner: DraftOwner::from_config(&st.config),
            live: live.clone(),
            stored: chat.stored_id.clone(),
        })
    }
}

#[derive(Clone)]
pub(super) struct Context {
    transcript: TranscriptScope,
    api: Option<Api>,
    opening_serial: u64,
}

impl Context {
    pub(super) fn same_transcript(&self, transcript: &TranscriptScope) -> bool {
        &self.transcript == transcript
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        self.transcript == other.transcript
            && self.opening_serial == other.opening_serial
            && match (&self.api, &other.api) {
                (Some(a), Some(b)) => a.same_connection(b) && a.profile == b.profile,
                (None, None) => true,
                _ => false,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    id: String,
    position: usize,
}

enum Body {
    User(glib::WeakRef<gtk4::Label>),
    Assistant(glib::WeakRef<gtk4::Box>),
}

struct Anchor {
    key: Key,
    body: Body,
    projection: RefCell<Option<Projection>>,
}

#[derive(Default)]
pub(super) struct Mounted {
    scope: Option<TranscriptScope>,
    rows: VecDeque<Anchor>,
    limited: bool,
}

impl Mounted {
    pub fn new(scope: Option<TranscriptScope>) -> Self {
        Self {
            scope,
            ..Default::default()
        }
    }

    fn push(&mut self, id: &str, position: usize, body: Body) {
        if self.rows.len() == ROW_LIMIT {
            self.rows.pop_front();
            self.limited = true;
        }
        self.rows.push_back(Anchor {
            key: Key {
                id: id.into(),
                position,
            },
            body,
            projection: Default::default(),
        });
    }

    pub fn user(&mut self, id: &str, position: usize, label: &gtk4::Label) {
        self.push(id, position, Body::User(label.downgrade()));
    }

    pub fn assistant(&mut self, id: &str, position: usize, body: &gtk4::Box) {
        self.push(id, position, Body::Assistant(body.downgrade()));
    }
}

pub(super) fn fold(text: &str) -> glib::GString {
    let nfc = glib::normalize(text, glib::NormalizeMode::DefaultCompose);
    glib::normalize(glib::casefold(nfc), glib::NormalizeMode::DefaultCompose)
}

fn utf8_prefix(s: &str, budget: usize) -> &str {
    let mut end = budget.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

struct Piece {
    folded: glib::GString,
    visible_bytes: usize,
    label: glib::WeakRef<gtk4::Label>,
}

#[derive(Default)]
struct Projection {
    pieces: Vec<Piece>,
    bytes: usize,
    limited: bool,
}

impl Projection {
    fn append(&mut self, label: &gtk4::Label) {
        // text() is the resolved Pango plain label, not label()/raw href.
        let text = label.text();
        let capped = utf8_prefix(&text, ROW_BYTES.saturating_sub(self.bytes));
        self.bytes += capped.len();
        self.limited |= capped.len() < text.len();
        if !capped.trim().is_empty() {
            self.pieces.push(Piece {
                folded: fold(capped),
                visible_bytes: capped.len(),
                label: label.downgrade(),
            });
        }
    }

    fn from_body(body: &Body) -> Self {
        let mut result = Self::default();
        match body {
            Body::User(label) => {
                if let Some(label) = label.upgrade().filter(|w| w.is_visible()) {
                    result.append(&label);
                }
            }
            Body::Assistant(body) => {
                let Some(body) = body.upgrade().filter(|w| w.is_visible()) else {
                    return result;
                };
                let mut next = body.first_child();
                while let Some(w) = next {
                    next = w.next_sibling();
                    if !w.is_visible() {
                        continue;
                    }
                    if let Some(label) = w.downcast_ref::<gtk4::Label>() {
                        result.append(label);
                    } else if w.has_css_class("code-block") {
                        // Only the code body here, never the language title,
                        // toolbar, Copy, thinking, tools or prompt widgets.
                        if let Some(label) = rendered_code(&w, 4) {
                            result.append(&label);
                        }
                    } else {
                        visit_cells(&w, |label| {
                            result.append(label);
                            !result.limited
                        });
                    }
                    if result.limited {
                        break;
                    }
                }
            }
        }
        result
    }
}

fn rendered_code(w: &gtk4::Widget, depth: u8) -> Option<gtk4::Label> {
    if !w.is_visible() {
        return None;
    }
    if w.has_css_class("code-content") {
        return w.clone().downcast::<gtk4::Label>().ok();
    }
    if depth == 0 {
        return None;
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(label) = rendered_code(&c, depth - 1) {
            return Some(label);
        }
        child = c.next_sibling();
    }
    None
}

#[derive(Clone)]
struct Hit {
    key: Key,
    visible_bytes: usize,
    label: glib::WeakRef<gtk4::Label>,
}

#[derive(Default)]
struct Results {
    query: String,
    hits: Vec<Hit>,
    at: usize,
    limited: bool,
    has_text: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Query,
    Live,
    Visibility,
    Next,
    Previous,
}

fn restored_index<'a>(
    keys: impl Iterator<Item = &'a Key> + Clone,
    previous: Option<&Key>,
    previous_index: usize,
) -> usize {
    let Some(previous) = previous else {
        return 0;
    };
    if let Some(at) = keys.clone().position(|k| k == previous) {
        return at;
    }
    let mut matches = keys
        .clone()
        .enumerate()
        .filter(|(_, k)| k.id == previous.id);
    if let Some((at, _)) = matches.next() {
        if matches.next().is_none() {
            return at;
        }
    }
    previous_index.min(keys.count().saturating_sub(1))
}

fn stepped(at: usize, count: usize, backwards: bool) -> usize {
    if count == 0 {
        return 0;
    }
    if backwards {
        at.checked_sub(1).unwrap_or(count - 1)
    } else {
        (at + 1) % count
    }
}

pub(super) fn title(l: Lang) -> &'static str {
    l.t("Найти в чате", "Find in chat", "Im Chat suchen")
}

pub(super) struct Find {
    pub root: gtk4::Box,
    pub button: gtk4::Button,
    search: gtk4::SearchEntry,
    previous: gtk4::Button,
    next: gtk4::Button,
    close: gtk4::Button,
    counter: gtk4::Label,
    context: RefCell<Option<Context>>,
    mounted: RefCell<Mounted>,
    pub serial: Cell<u64>,
    jump: Cell<u64>,
    pending_jump: RefCell<Option<gtk4::TickCallbackId>>,
    pending: RefCell<Option<glib::SourceId>>,
    results: RefCell<Results>,
    dirty: Cell<bool>,
    previous_focus: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
    marked: RefCell<Option<glib::WeakRef<gtk4::Label>>>,
    reverse_return: Cell<bool>,
}

impl Find {
    pub fn new(l: Lang) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .css_classes(["chat-find-bar"])
            .visible(false)
            .accessible_role(gtk4::AccessibleRole::Search)
            .build();
        let button = gtk4::Button::from_icon_name("system-search-symbolic");
        button.set_sensitive(false);
        button.add_css_class("chat-find-action");
        let search = gtk4::SearchEntry::builder().hexpand(true).build();
        search.add_css_class("chat-find-entry");
        search.set_width_chars(12);
        search.set_search_delay(155);
        search.set_activates_default(false);
        let counter = gtk4::Label::builder()
            .max_width_chars(16)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["chat-find-count", "numeric"])
            .build();
        let action = |icon, class| {
            let b = gtk4::Button::from_icon_name(icon);
            b.add_css_class("flat");
            b.add_css_class(class);
            b
        };
        let previous = action("go-up-symbolic", "chat-find-previous");
        let next = action("go-down-symbolic", "chat-find-next");
        let close = action("window-close-symbolic", "chat-find-close");
        for w in [
            search.upcast_ref::<gtk4::Widget>(),
            counter.upcast_ref(),
            previous.upcast_ref(),
            next.upcast_ref(),
            close.upcast_ref(),
        ] {
            root.append(w);
        }
        let find = Self {
            root,
            button,
            search,
            previous,
            next,
            close,
            counter,
            context: Default::default(),
            mounted: Default::default(),
            serial: Default::default(),
            jump: Default::default(),
            pending_jump: Default::default(),
            pending: Default::default(),
            results: Default::default(),
            dirty: Default::default(),
            previous_focus: Default::default(),
            marked: Default::default(),
            reverse_return: Default::default(),
        };
        find.translate(l);
        find
    }

    pub fn active(&self) -> bool {
        self.root.is_visible()
    }

    fn focus_search(&self) -> bool {
        // Selecting an editable programmatically may take the primary
        // selection away from the composer, even within the same window.
        focus_without_selecting(self.search.clone().upcast())
    }

    fn translate(&self, l: Lang) {
        self.root
            .update_property(&[gtk4::accessible::Property::Label(title(l))]);
        self.button.set_tooltip_text(Some(title(l)));
        self.button.update_property(&[
            gtk4::accessible::Property::Label(title(l)),
            gtk4::accessible::Property::KeyShortcuts("Control+F"),
        ]);
        self.search.set_placeholder_text(Some(title(l)));
        self.search
            .update_property(&[gtk4::accessible::Property::Label(title(l))]);
        for (button, name) in [
            (
                &self.previous,
                l.t(
                    "Предыдущее сообщение",
                    "Previous matching message",
                    "Vorheriger Treffer",
                ),
            ),
            (
                &self.next,
                l.t(
                    "Следующее сообщение",
                    "Next matching message",
                    "Nächster Treffer",
                ),
            ),
            (
                &self.close,
                l.t("Закрыть поиск", "Close find", "Suche schließen"),
            ),
        ] {
            button.set_tooltip_text(Some(name));
            button.update_property(&[gtk4::accessible::Property::Label(name)]);
        }
        self.render_counter(l);
    }

    fn render_counter(&self, l: Lang) {
        let r = self.results.borrow();
        self.previous.set_sensitive(!r.hits.is_empty());
        self.next.set_sensitive(!r.hits.is_empty());
        let shown = !r.query.is_empty();
        self.counter.set_visible(shown);
        if !shown {
            return;
        }
        let (short, full) = if r.query.len() > QUERY_BYTES {
            let text = l.t("Длинный запрос", "Query too long", "Suchtext zu lang");
            (text.into(), text.into())
        } else if r.hits.is_empty() {
            let text = if !r.has_text && !r.limited {
                l.t("Нет сообщений", "No loaded messages", "Keine Nachrichten")
            } else {
                l.t("Нет совпадений", "No matches", "Keine Treffer")
            };
            let short = if r.limited {
                format!("{text} +")
            } else {
                text.to_owned()
            };
            (short, text.into())
        } else {
            let i = r.at + 1;
            let n = r.hits.len();
            (
                format!("{i}/{n}{}", if r.limited { "+" } else { "" }),
                match l {
                    Lang::Ru => format!("Сообщение {i} из {n} совпавших"),
                    Lang::En => format!("Message {i} of {n} matching messages"),
                    Lang::De => format!("Nachricht {i} von {n} Treffern"),
                },
            )
        };
        let full = if r.limited {
            format!("{full}. {}", l.t(
                "Поиск частичный: только последние 512 загруженных сообщений и до 32 КиБ в каждом.",
                "Partial search: the last 512 loaded messages and up to 32 KiB of each.",
                "Teilweise Suche: die letzten 512 geladenen Nachrichten und je bis zu 32 KiB.",
            ))
        } else {
            full
        };
        if self.counter.text() != short {
            self.counter.set_label(&short);
        }
        if self.counter.tooltip_text().as_deref() != Some(&full) {
            self.counter.set_tooltip_text(Some(&full));
            self.counter
                .update_property(&[gtk4::accessible::Property::Label(&full)]);
        }
    }

    fn mark(&self, label: Option<gtk4::Label>) {
        if self
            .marked
            .borrow()
            .as_ref()
            .and_then(glib::WeakRef::upgrade)
            == label
        {
            return;
        }
        self.unmark();
        if let Some(label) = label {
            label.add_css_class(MARK);
            self.marked.replace(Some(label.downgrade()));
        }
    }

    fn unmark(&self) {
        if let Some(label) = self.marked.take().and_then(|w| w.upgrade()) {
            label.remove_css_class(MARK);
        }
    }

    pub fn bind(&self, mw: &MainWindow) {
        let window = weak_window(mw);
        let get = window.clone();
        self.button.connect_clicked(move |_| {
            if let Some(mw) = get() {
                mw.open_chat_find();
            }
        });
        let get = window.clone();
        self.search.connect_search_changed(move |_| {
            if let Some(mw) = get() {
                mw.change_chat_find(Change::Query);
            }
        });
        let get = window.clone();
        self.search.connect_activate(move |_| {
            if let Some(mw) = get() {
                let reverse = mw.inner.chat_find.reverse_return.replace(false);
                mw.change_chat_find(if reverse {
                    Change::Previous
                } else {
                    Change::Next
                });
            }
        });
        for (button, change) in [
            (&self.previous, Change::Previous),
            (&self.next, Change::Next),
        ] {
            let get = window.clone();
            button.connect_clicked(move |_| {
                if let Some(mw) = get() {
                    mw.change_chat_find(change);
                }
            });
        }
        let get = window.clone();
        self.close.connect_clicked(move |_| {
            if let Some(mw) = get() {
                mw.close_chat_find(true);
            }
        });

        // Observe modifiers without consuming normal activation, so the
        // SearchEntry's input method can handle composition before Enter.
        let capture = gtk4::EventControllerKey::new();
        capture.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let get = window.clone();
        capture.connect_key_pressed(move |_, key, _, mods| {
            if let Some(mw) = get() {
                let reverse = is_return(key)
                    && mods.contains(gdk::ModifierType::SHIFT_MASK)
                    && !mods
                        .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK);
                mw.inner.chat_find.reverse_return.set(reverse);
                if reverse {
                    let reset = get.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(mw) = reset() {
                            mw.inner.chat_find.reverse_return.set(false);
                        }
                    });
                }
            }
            glib::Propagation::Proceed
        });
        self.search.add_controller(capture);
        // Some GTK input paths do not emit activate for Shift+Enter.
        // Handle the still-unconsumed key only after the editable's IME.
        let keys = gtk4::EventControllerKey::new();
        let get = window.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if is_return(key)
                && get().is_some_and(|mw| {
                    if mw.inner.chat_find.reverse_return.replace(false) {
                        mw.change_chat_find(Change::Previous);
                        true
                    } else {
                        false
                    }
                })
            {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.search.add_controller(keys);
        for stack in [&mw.inner.page_stack, &mw.inner.root_stack] {
            let get = window.clone();
            stack.connect_visible_child_name_notify(move |_| {
                if let Some(mw) = get() {
                    mw.sync_chat_find();
                }
            });
        }
        for split in [&mw.inner.shell, &mw.inner.chat_split] {
            let get = window.clone();
            split.connect_show_sidebar_notify(move |_| {
                if let Some(mw) = get() {
                    mw.sync_chat_find();
                }
            });
            let get = window.clone();
            split.connect_collapsed_notify(move |_| {
                if let Some(mw) = get() {
                    mw.sync_chat_find();
                }
            });
        }
    }
}

fn is_return(key: gdk::Key) -> bool {
    matches!(
        key,
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter
    )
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

/// Locate the line where the first match ends. A prefix is taken only at
/// Pango's source-text wrap boundaries, then independently folded. Folded
/// offsets never index the actual UTF-8/marked-up Label, and no selection
/// is needed. Navigation remains bounded even in a very tall paragraph.
fn matching_line(label: &gtk4::Label, query: &str, visible_bytes: usize) -> Option<(f64, f64)> {
    let layout = label.layout();
    let input = layout.text();
    let input = utf8_prefix(&input, visible_bytes);
    let query = fold(query);
    let cutoff = i32::try_from(input.len()).ok()?;
    let (last, _) = layout.index_to_line_x(cutoff, false);
    let mut lo = 0;
    let mut hi = last.min(layout.line_count() - 1);
    let contains = |line: &gtk4::pango::LayoutLine| {
        let end = line.start_index().checked_add(line.length())?.min(cutoff);
        Some(fold(input.get(..usize::try_from(end).ok()?)?).contains(query.as_str()))
    };
    if hi < lo {
        return None;
    }
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if contains(&layout.line_readonly(mid)?)? {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let line = layout.line_readonly(lo)?;
    if !contains(&line)? {
        return None;
    }
    let rect = layout.index_to_pos(line.start_index());
    let scale = f64::from(gtk4::pango::SCALE);
    let y = f64::from(label.layout_offsets().1) + f64::from(rect.y()) / scale;
    Some((y, (f64::from(rect.height()) / scale).max(1.)))
}

pub(super) fn focus_without_selecting(w: gtk4::Widget) -> bool {
    if let Some(text) = w.downcast_ref::<gtk4::Text>() {
        text.grab_focus_without_selecting()
    } else if let Some(entry) = w.downcast_ref::<gtk4::Entry>() {
        entry.grab_focus_without_selecting()
    } else if let Some(text) = w
        .downcast_ref::<gtk4::SearchEntry>()
        .and_then(gtk4::prelude::EditableExt::delegate)
        .and_downcast::<gtk4::Text>()
    {
        text.grab_focus_without_selecting()
    } else {
        w.grab_focus()
    }
}

fn focus_in(focus: &gtk4::Widget, ancestor: &impl IsA<gtk4::Widget>) -> bool {
    focus == ancestor.as_ref() || focus.is_ancestor(ancestor)
}

impl MainWindow {
    pub(super) fn chat_obscured_by_drawer(&self) -> bool {
        [&self.inner.shell, &self.inner.chat_split]
            .iter()
            .any(|d| d.is_collapsed() && d.shows_sidebar())
    }

    fn transcript_page_context(&self) -> Option<Context> {
        if self.inner.root_stack.visible_child_name().as_deref() != Some("main")
            || self.inner.page_stack.visible_child_name().as_deref() != Some("chat")
            || self.inner.opening.get().is_some()
        {
            return None;
        }
        let st = self.state().borrow();
        Some(Context {
            transcript: TranscriptScope::from_state(&st)?,
            api: st.desktop_api.clone(),
            opening_serial: self.inner.opening_serial.get(),
        })
    }

    pub(super) fn transcript_view_context(&self) -> Option<Context> {
        if self.chat_obscured_by_drawer() {
            None
        } else {
            self.transcript_page_context()
        }
    }

    pub(super) fn sync_chat_find(&self) {
        let f = &self.inner.chat_find;
        let page = self.transcript_page_context();
        self.sync_code_wrap(page.as_ref());
        let current = page.filter(|_| !self.chat_obscured_by_drawer());
        self.sync_chat_outline(current.as_ref());
        self.sync_inline_viewer();
        let same = match (&*f.context.borrow(), &current) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            f.serial.set(f.serial.get().wrapping_add(1));
            f.context.replace(current);
            self.close_chat_find(false);
        }
        let enabled = f
            .context
            .borrow()
            .as_ref()
            .is_some_and(|c| f.mounted.borrow().scope.as_ref() == Some(&c.transcript));
        f.button.set_sensitive(enabled);
        self.sync_latest_scroll();
    }

    pub(super) fn translate_chat_find(&self, l: Lang) {
        self.inner.chat_find.translate(l);
    }

    pub(super) fn open_chat_find(&self) -> bool {
        self.sync_chat_find();
        let f = &self.inner.chat_find;
        if !f.button.is_sensitive() || self.window.visible_dialog().is_some() {
            return false;
        }
        self.retire_chat_outline(true);
        let focus = gtk4::prelude::GtkWindowExt::focus(&self.window);
        if f.active() {
            f.focus_search();
            return true;
        }
        f.serial.set(f.serial.get().wrapping_add(1));
        f.previous_focus.replace(focus.map(|w| w.downgrade()));
        f.root.set_visible(true);
        f.button
            .update_state(&[gtk4::accessible::State::Expanded(Some(true))]);
        self.pause_latest_for_transcript_navigation();
        if !f.focus_search() {
            let get = weak_window(self);
            let serial = f.serial.get();
            glib::idle_add_local_once(move || {
                if let Some(mw) = get() {
                    mw.sync_chat_find();
                    let f = &mw.inner.chat_find;
                    if f.active() && f.serial.get() == serial {
                        f.focus_search();
                    }
                }
            });
        }
        true
    }

    fn close_chat_find(&self, restore: bool) {
        let f = &self.inner.chat_find;
        if !f.active() {
            return;
        }
        f.serial.set(f.serial.get().wrapping_add(1));
        if let Some(timer) = f.pending.take() {
            timer.remove();
        }
        if let Some(tick) = f.pending_jump.take() {
            tick.remove();
        }
        f.unmark();
        if gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|w| focus_in(&w, &f.root)) {
            let restored = restore
                && f.previous_focus
                    .take()
                    .and_then(|w| w.upgrade())
                    .filter(|w| {
                        w.is_mapped()
                            && w.is_sensitive()
                            && w.root()
                                .is_some_and(|root| root == *self.window.upcast_ref::<gtk4::Root>())
                    })
                    .is_some_and(focus_without_selecting);
            if !restored && !(restore && self.inner.input_view.grab_focus()) {
                gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
            }
        }
        f.previous_focus.take();
        f.root.set_visible(false);
        f.button
            .update_state(&[gtk4::accessible::State::Expanded(Some(false))]);
        f.search.set_text("");
        f.results.replace(Results::default());
        f.render_counter(self.lang());
        for row in &f.mounted.borrow().rows {
            row.projection.take();
        }
        self.end_latest_transcript_navigation();
    }

    pub(super) fn close_focused_chat_find(&self) -> bool {
        let f = &self.inner.chat_find;
        if f.active()
            && gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|w| {
                focus_in(&w, &f.root)
                    || (focus_in(&w, &self.inner.input_view) && !self.slash_popover_visible())
            })
        {
            self.close_chat_find(true);
            true
        } else {
            false
        }
    }

    pub(super) fn mount_chat_find(&self, mounted: Mounted) {
        let f = &self.inner.chat_find;
        f.unmark();
        f.mounted.replace(mounted);
        f.dirty.set(true);
        self.sync_chat_find();
        self.refresh_chat_outline();
        self.schedule_chat_find();
    }

    pub(super) fn chat_find_body_changed(&self, body: &gtk4::Box) {
        let f = &self.inner.chat_find;
        if !f.active() {
            return;
        }
        let mounted = f.mounted.borrow();
        if let Some(row) = mounted
            .rows
            .back()
            .filter(|r| matches!(&r.body, Body::Assistant(w) if w.upgrade().as_ref() == Some(body)))
        {
            row.projection.take();
            f.dirty.set(true);
            drop(mounted);
            self.schedule_chat_find();
        }
    }

    /// A local disclosure changes one already mounted assistant body,
    /// including older rows. Refresh its visible projection immediately,
    /// without treating this as a query edit or navigation.
    pub(super) fn chat_find_code_visibility_changed(&self, body: &gtk4::Box) {
        let f = &self.inner.chat_find;
        if !f.active() || !body.is_ancestor(&self.inner.messages_box) {
            return;
        }
        let mounted = f.mounted.borrow();
        let Some(row) = mounted
            .rows
            .iter()
            .find(|r| matches!(&r.body, Body::Assistant(w) if w.upgrade().as_ref() == Some(body)))
        else {
            return;
        };
        {
            let r = f.results.borrow();
            if r.hits.get(r.at).is_some_and(|h| h.key == row.key) {
                // Invalidate both a scheduled tick and any idle job already
                // queued for an earlier layout of this selected result.
                f.jump.set(f.jump.get().wrapping_add(1));
                if let Some(tick) = f.pending_jump.take() {
                    tick.remove();
                }
            }
        }
        row.projection.take();
        drop(mounted);
        f.dirty.set(true);
        self.change_chat_find(Change::Visibility);
    }

    fn schedule_chat_find(&self) {
        let f = &self.inner.chat_find;
        if !f.active() || f.pending.borrow().is_some() || f.results.borrow().query.is_empty() {
            return;
        }
        let get = weak_window(self);
        let serial = f.serial.get();
        let source = glib::timeout_add_local_once(LIVE_DELAY, move || {
            if let Some(mw) = get() {
                let f = &mw.inner.chat_find;
                if f.serial.get() == serial {
                    f.pending.take();
                    mw.change_chat_find(Change::Live);
                }
            }
        });
        f.pending.replace(Some(source));
    }

    fn change_chat_find(&self, change: Change) {
        self.sync_chat_find();
        let f = &self.inner.chat_find;
        if !f.active() || !f.button.is_sensitive() {
            return;
        }
        let text = f.search.text();
        let query = text.trim();
        let mut r = f.results.borrow_mut();
        let changed = query != r.query;
        if changed && change == Change::Live {
            return; // the editable's debounced notification owns query changes.
        }
        let stepping = matches!(change, Change::Next | Change::Previous);
        let dirty = f.dirty.replace(false);
        if !dirty && !changed && !stepping {
            return;
        }
        if changed || dirty {
            let before = (!changed)
                .then(|| r.hits.get(r.at).map(|h| h.key.clone()))
                .flatten();
            let at = r.at;
            *r = Results {
                query: query.into(),
                ..Default::default()
            };
            if !query.is_empty() && query.len() <= QUERY_BYTES {
                let query = fold(query);
                let mounted = f.mounted.borrow();
                r.limited = mounted.limited;
                for row in &mounted.rows {
                    let mut view = row.projection.borrow_mut();
                    let p = view.get_or_insert_with(|| Projection::from_body(&row.body));
                    r.has_text |= !p.pieces.is_empty();
                    r.limited |= p.limited;
                    if let Some(piece) = p.pieces.iter().find(|p| p.folded.contains(query.as_str()))
                    {
                        r.hits.push(Hit {
                            key: row.key.clone(),
                            visible_bytes: piece.visible_bytes,
                            label: piece.label.clone(),
                        });
                    }
                }
                r.at = restored_index(r.hits.iter().map(|h| &h.key), before.as_ref(), at);
            }
        }
        if stepping {
            if changed {
                if change == Change::Previous {
                    r.at = r.hits.len().saturating_sub(1);
                }
            } else {
                r.at = stepped(r.at, r.hits.len(), change == Change::Previous);
            }
        }
        let hit = r.hits.get(r.at).cloned();
        drop(r);
        f.render_counter(self.lang());
        f.mark(hit.as_ref().and_then(|h| h.label.upgrade()));
        if let Some(hit) = hit {
            if stepping || (change == Change::Query && changed) {
                self.jump_chat_find(hit, query.to_owned(), stepping);
            }
        }
    }

    fn jump_chat_find(&self, hit: Hit, query: String, step: bool) {
        let f = &self.inner.chat_find;
        let serial = f.serial.get();
        let jump = f.jump.get().wrapping_add(1);
        f.jump.set(jump);
        // A step planned in a wrapped view must not become a horizontal
        // jump just because the user turns Wrap off before allocation.
        let reveal_code = step
            && hit
                .label
                .upgrade()
                .is_some_and(|label| code::unwrapped(&label));
        self.queue_chat_find_jump(hit, query, serial, jump, reveal_code, 4);
    }

    fn queue_chat_find_jump(
        &self,
        hit: Hit,
        query: String,
        serial: u64,
        jump: u64,
        reveal_code: bool,
        retries: u8,
    ) {
        let f = &self.inner.chat_find;
        if let Some(tick) = f.pending_jump.take() {
            tick.remove();
        }
        let get = weak_window(self);
        let window_for_tick = get.clone();
        let scroll = RefCell::new(Some(move || {
            let Some(mw) = get() else {
                return;
            };
            mw.sync_chat_find();
            let f = &mw.inner.chat_find;
            if !f.active()
                || f.serial.get() != serial
                || f.jump.get() != jump
                || f.search.text().trim() != query
            {
                return;
            }
            // A live/saved remount can replace the selected label while the
            // requested jump waits for layout. Resolve only that same hit
            // in the current bounded index, never a new or unrelated row.
            if f.dirty.get() {
                mw.change_chat_find(Change::Live);
            }
            let target = {
                let results = f.results.borrow();
                results
                    .hits
                    .get(results.at)
                    .filter(|now| {
                        now.key == hit.key
                            || (now.key.id == hit.key.id
                                && results
                                    .hits
                                    .iter()
                                    .filter(|h| h.key.id == hit.key.id)
                                    .count()
                                    == 1)
                    })
                    .cloned()
            };
            let Some(target) = target else {
                return;
            };
            let Some(w) = target
                .label
                .upgrade()
                .filter(|w| w.is_ancestor(&mw.inner.messages_box))
            else {
                return;
            };
            let retry = || {
                if retries != 0 {
                    mw.queue_chat_find_jump(
                        hit.clone(),
                        query.clone(),
                        serial,
                        jump,
                        reveal_code,
                        retries - 1,
                    );
                }
            };
            let Some(bounds) = w
                .compute_bounds(&mw.inner.messages_clamp)
                .filter(|bounds| w.is_mapped() && bounds.height() > 0. && bounds.width() > 0.)
            else {
                retry();
                return;
            };
            let adj = mw.inner.messages_scroll.vadjustment();
            let viewport = adj.page_size();
            let cell_height = f64::from(bounds.height());
            let (line_y, height) = if is_table_cell(&w) && cell_height <= viewport {
                // A short wrapped match may span several lines in a narrow
                // column. Show the whole cell when it physically fits.
                (0., cell_height)
            } else {
                matching_line(&w, &query, target.visible_bytes).unwrap_or((0., cell_height))
            };
            let top = f64::from(bounds.y()) + line_y;
            if viewport <= 0. || top + height.min(viewport) > adj.upper() + 1. {
                // Allocation and scroll geometry can settle on different
                // frames. Never clamp a requested hit to the old bottom.
                retry();
                return;
            }
            // A table's own viewport may need horizontal motion. Only an
            // explicit, still-owned Find jump adjusts it; live indexing does not.
            if !reveal_cell(&w) {
                retry();
                return;
            }
            if top < adj.value() || (top + height.min(viewport) > adj.value() + viewport) {
                mw.latest_find_scroll(
                    (top - 12.).clamp(adj.lower(), (adj.upper() - viewport).max(adj.lower())),
                );
            }
            // Keep normal vertical navigation as the query is typed.
            // Only stepping explicitly to a result can move its code pane;
            // it must not replace the ordinary vertical jump.
            if reveal_code
                && mw.window.visible_dialog().is_none()
                && !code::reveal(&w, &query, target.visible_bytes)
            {
                retry();
            }
        }));
        let tick = self.inner.messages_scroll.add_tick_callback(move |_, _| {
            if let Some(mw) = window_for_tick() {
                mw.inner.chat_find.pending_jump.take();
            }
            if let Some(scroll) = scroll.take() {
                // A just-mounted label may still have a one-line natural
                // layout. Let the frame allocate its real wrapping width.
                glib::idle_add_local_once(scroll);
            }
            glib::ControlFlow::Break
        });
        f.pending_jump.replace(Some(tick));
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod table_workflows;

#[cfg(test)]
mod code_workflows;
