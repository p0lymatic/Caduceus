//! Search only the sidebar page already loaded for this configuration and
//! socket. The switcher never refreshes that page or searches saved content.
use super::*;
use crate::{desktop_api::sessions::ChatRoute, i18n::ResolvedLang as Lang, state::SessionSummary};
use std::cell::Cell;

const PAGE: usize = 100;
// Hermes can back-fill pins beyond the requested page. Allow the already
// returned pins without letting a large/malformed page grow the chooser.
const ROW_CAP: usize = 512;
const QUERY_BYTES: usize = 1024;

#[derive(Default)]
pub(super) struct Switch {
    route: RefCell<Option<ChatRoute>>,
    inventory: RefCell<Option<Rc<ChatRoute>>>,
    view: RefCell<Option<Rc<View>>>,
}

struct View {
    dialog: adw::Dialog,
    search: gtk4::SearchEntry,
    list: gtk4::ListBox,
    scroll: gtk4::ScrolledWindow,
    empty: gtk4::Label,
    close: gtk4::Button,
    previous: Option<glib::WeakRef<gtk4::Widget>>,
    route: RefCell<Option<ChatRoute>>,
    rendered: RefCell<Option<Rendered>>,
    rows: RefCell<Vec<(gtk4::ListBoxRow, String)>>,
    explicit_selection: Cell<bool>,
    recursing: Cell<bool>,
    accepted: Cell<bool>,
    keys: RefCell<KeyHold>,
    armed: RefCell<Option<Pick>>,
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    id: String,
    title: String,
    details: String,
}

struct Rendered {
    token: Option<Rc<ChatRoute>>,
    lang: Lang,
    query: String,
    entries: Vec<Entry>,
}

#[derive(Clone)]
struct Pick {
    token: Rc<ChatRoute>,
    query: String,
    id: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Pinned,
    Messenger,
    Recent,
}

impl Group {
    fn label(self, l: Lang) -> &'static str {
        match self {
            Self::Pinned => l.t("Закреплённые", "Pinned", "Angeheftet"),
            Self::Messenger => l.t("Мессенджеры", "Messaging", "Messenger"),
            Self::Recent => l.t("Недавние", "Recent", "Zuletzt"),
        }
    }
}

pub(super) fn title(l: Lang) -> &'static str {
    l.t("Перейти к чату", "Go to chat", "Zu einem Chat wechseln")
}

/// Exact dashboard rows carry their owning profile; legacy/WS lists
/// without row provenance are not evidence. An explicitly corrupt store
/// isn't an empty, verified list. Keep the existing sidebar read intact.
pub(super) fn proven_page(page: &serde_json::Value, profile: &str) -> bool {
    if profile.trim().is_empty()
        || page["offset"].as_u64() != Some(0)
        || page["limit"].as_u64() != Some(PAGE as u64)
        || ["profile", "profile_name"]
            .iter()
            .any(|field| page.get(field).is_some_and(|p| p.as_str() != Some(profile)))
        || page.get("ok").is_some_and(|v| v.as_bool() != Some(true))
        || page
            .get("storage")
            .is_some_and(|s| !s.as_object().is_some_and(|m| m.is_empty()))
    {
        return false;
    }
    page["sessions"].as_array().is_some_and(|rows| {
        rows.len() <= ROW_CAP
            && rows.iter().all(|row| {
                row["profile"].as_str() == Some(profile)
                    && row["is_default_profile"].as_bool() == Some(profile == "default")
                    && row["archived"].is_boolean()
                    && row
                        .get("profile_name")
                        .is_none_or(|v| v.as_str() == Some(profile))
            })
    })
}

pub(super) fn display_title(stored: &str, l: Lang) -> String {
    let title: String = stored
        .chars()
        .take(240)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = title.trim();
    if trimmed.is_empty() {
        tr(l, "new_chat").into()
    } else {
        trimmed.into()
    }
}

fn candidates(
    sessions: &[SessionSummary],
    pins: Option<&Vec<String>>,
    active: Option<&str>,
    l: Lang,
) -> Vec<Entry> {
    use std::collections::BTreeMap;
    let mut ids = BTreeMap::<&str, usize>::new();
    for row in sessions {
        *ids.entry(&row.stored_id).or_default() += 1;
    }
    let mut rows = Vec::new();
    for s in sessions {
        let id = s.stored_id.as_str();
        if !crate::desktop_api::saved_history::valid_id(id)
            || id.trim() != id
            || ids.get(id) != Some(&1)
            || !sidebar::session_eligible(s, active)
        {
            continue;
        }
        let pinned = s.pinned || pins.is_some_and(|pins| pins.contains(&s.stored_id));
        let group = if pinned {
            Group::Pinned
        } else if s.source == "cron" {
            // Scheduled runs have their own sidebar, not ordinary recents.
            continue;
        } else if sidebar::messenger(&s.source) {
            Group::Messenger
        } else {
            Group::Recent
        };
        let mut details = group.label(l).to_string();
        let date = format_timestamp(s.last_active.max(s.started_at));
        if !date.is_empty() {
            details.push_str(" · ");
            details.push_str(&date);
        }
        if active == Some(id) {
            details.push_str(" · ");
            details.push_str(l.t("Открыт сейчас", "Current chat", "Aktueller Chat"));
        }
        rows.push((
            group,
            Entry {
                id: s.stored_id.clone(),
                title: display_title(&s.title, l),
                details,
            },
        ));
    }
    // Preserve the already-loaded order within each stable group.
    rows.sort_by_key(|(group, _)| *group);
    let mut totals = BTreeMap::new();
    for (_, row) in &rows {
        *totals
            .entry((row.title.clone(), row.details.clone()))
            .or_insert(0_u32) += 1;
    }
    let mut ordinals = BTreeMap::new();
    rows.into_iter()
        .map(|(_, mut row)| {
            let key = (row.title.clone(), row.details.clone());
            if totals[&key] > 1 {
                let at = ordinals.entry(key).or_insert(0);
                *at += 1;
                row.details.push_str(&format!(" · #{at}"));
            }
            row
        })
        .collect()
}

// Narrow only the already-projected titles. A contiguous hit still
// wins the default choice, without moving that row within its group.
fn filter_titles(rows: &mut Vec<Entry>, query: &str) -> Option<usize> {
    if query.is_empty() {
        return None;
    }
    let folded = chat_find::fold(query);
    let terms = folded.split_whitespace().collect::<Vec<_>>();
    let mut first_contiguous = None;
    let mut kept = 0;
    rows.retain(|row| {
        let title = chat_find::fold(&row.title);
        let contiguous = title.contains(folded.as_str());
        let matches = contiguous || terms.iter().all(|term| title.contains(*term));
        if matches {
            if contiguous {
                first_contiguous.get_or_insert(kept);
            }
            kept += 1;
        }
        matches
    });
    first_contiguous.or_else(|| (!rows.is_empty()).then_some(0))
}

fn active_owned_id<'a>(st: &'a AppState, route: &ChatRoute) -> Option<&'a str> {
    let chat = st
        .main_session_id
        .as_ref()
        .and_then(|id| st.live_sessions.get(id))?;
    chat.model_connection
        .as_ref()
        .is_some_and(|proof| proof.matches(&route.api))
        .then_some(chat.stored_id.as_str())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModalKey {
    Enter,
    Escape,
    Help,
}

impl ModalKey {
    fn from_gdk(key: gdk::Key) -> Option<Self> {
        match key {
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => Some(Self::Enter),
            gdk::Key::Escape => Some(Self::Escape),
            gdk::Key::F1 => Some(Self::Help),
            _ => None,
        }
    }
}

/// Closing a keyboard surface on press lets the same held key repeat in
/// the composer (or reopen help). Wait for all matching hardware releases.
#[derive(Default)]
pub(super) struct KeyHold {
    down: std::collections::BTreeMap<u32, ModalKey>,
    can_arm: bool,
    dismiss: bool,
}

impl KeyHold {
    pub fn held(&self) -> bool {
        !self.down.is_empty()
    }

    pub fn press(
        &mut self,
        key: gdk::Key,
        code: u32,
        mods: gdk::ModifierType,
    ) -> Option<glib::Propagation> {
        let kind = ModalKey::from_gdk(key)?;
        let first = !self.held();
        let std::collections::btree_map::Entry::Vacant(slot) = self.down.entry(code) else {
            return Some(glib::Propagation::Stop);
        };
        slot.insert(kind);
        match kind {
            ModalKey::Escape => {
                self.defer_close();
                return Some(glib::Propagation::Stop);
            }
            ModalKey::Help => {
                self.cancel_pick();
                return Some(glib::Propagation::Stop);
            }
            ModalKey::Enter => {}
        }
        self.can_arm = first
            && !mods.intersects(
                gdk::ModifierType::SHIFT_MASK
                    | gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            );
        // Let the first physical Return reach the text widget's IME.
        Some(if first {
            glib::Propagation::Proceed
        } else {
            glib::Propagation::Stop
        })
    }

    pub fn consume_arm(&mut self) -> bool {
        std::mem::take(&mut self.can_arm)
    }

    pub fn cancel_pick(&mut self) {
        self.can_arm = false;
    }

    pub fn defer_close(&mut self) -> bool {
        if self.held() {
            self.dismiss = true;
            self.cancel_pick();
            true
        } else {
            false
        }
    }

    pub fn release(&mut self, key: gdk::Key, code: u32) -> Option<bool> {
        let kind = ModalKey::from_gdk(key)?;
        if self.down.get(&code) != Some(&kind) {
            return None;
        }
        self.down.remove(&code);
        if self.held() {
            return None;
        }
        self.cancel_pick();
        Some(std::mem::take(&mut self.dismiss))
    }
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

impl View {
    fn selected(&self) -> Option<String> {
        self.list.selected_row().and_then(|row| self.id(&row))
    }

    fn id(&self, row: &gtk4::ListBoxRow) -> Option<String> {
        self.rows
            .borrow()
            .iter()
            .find(|(w, _)| w == row)
            .map(|(_, id)| id.clone())
    }

    fn pick(&self, selected: String) -> Option<Pick> {
        let r = self.rendered.borrow();
        let r = r.as_ref()?;
        r.entries.iter().any(|e| e.id == selected).then_some(())?;
        Some(Pick {
            token: r.token.clone()?,
            query: r.query.clone(),
            id: selected,
        })
    }

    fn cancel_pick(&self) {
        self.armed.take();
        self.keys.borrow_mut().cancel_pick();
    }

    fn row_interval(&self, row: &gtk4::ListBoxRow) -> Option<(f64, f64)> {
        if row.parent().as_ref() != Some(self.list.upcast_ref()) || !row.is_mapped() {
            return None;
        }
        let r = row.compute_bounds(&self.list).filter(|r| r.height() > 0.)?;
        Some((f64::from(r.y()), f64::from(r.y() + r.height())))
    }

    fn row_visible(&self, row: &gtk4::ListBoxRow) -> bool {
        let a = self.scroll.vadjustment();
        self.scroll.is_mapped()
            && a.page_size() > 0.
            && self.row_interval(row).is_some_and(|(top, bottom)| {
                top >= a.value() - 1. && bottom <= a.value() + a.page_size() + 1.
            })
    }

    fn visible_selection(&self) -> Option<String> {
        let row = self
            .list
            .selected_row()
            .filter(|row| self.row_visible(row))?;
        self.id(&row)
    }

    fn reveal_row(&self, row: &gtk4::ListBoxRow) -> bool {
        if !self.row_visible(row) {
            if let Some((top, bottom)) = self.row_interval(row) {
                self.scroll.vadjustment().clamp_page(top, bottom);
            }
        }
        self.row_visible(row)
    }

    fn reveal_after_layout(self: &Rc<Self>, mw: &MainWindow, row: &gtk4::ListBoxRow, retries: u8) {
        let get = weak_window(mw);
        let view = Rc::downgrade(self);
        row.add_tick_callback(move |row, _| {
            let (get, view, row) = (get.clone(), view.clone(), row.downgrade());
            glib::idle_add_local_once(move || {
                let Some(((mw, v), row)) = get().zip(view.upgrade()).zip(row.upgrade()) else {
                    return;
                };
                if mw.quick_view_active(&v)
                    && v.list.selected_row().as_ref() == Some(&row)
                    && !v.reveal_row(&row)
                    && retries > 0
                {
                    v.reveal_after_layout(&mw, &row, retries - 1);
                }
            });
            glib::ControlFlow::Break
        });
    }

    fn move_by(self: &Rc<Self>, mw: &MainWindow, earlier: bool) {
        let rows = self.rows.borrow();
        if rows.is_empty() {
            return;
        }
        let n = rows.len();
        let i = self
            .list
            .selected_row()
            .and_then(|r| rows.iter().position(|(w, _)| *w == r));
        let index = i.map_or(if earlier { n - 1 } else { 0 }, |i| {
            if earlier {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            }
        });
        let (row, _) = &rows[index];
        self.explicit_selection.set(true);
        self.list.select_row(Some(row));
        if !self.reveal_row(row) {
            self.reveal_after_layout(mw, row, 2);
        }
    }
}

impl MainWindow {
    fn current_quick_route(&self) -> Option<ChatRoute> {
        let st = self.state().borrow();
        if st.connection != ConnectionStatus::Connected {
            return None;
        }
        ChatRoute::capture(st.desktop_api.as_ref()?, &st.config)
    }

    pub(in crate::ui) fn invalidate_quick_inventory(&self) {
        self.inner.quick_switch.inventory.take();
        self.refresh_quick_switch();
    }

    pub(super) fn commit_quick_inventory(&self, owner: Option<ChatRoute>) {
        self.inner
            .quick_switch
            .inventory
            .replace(owner.map(Rc::new));
    }

    fn quick_view_active(&self, v: &View) -> bool {
        !v.accepted.get() && self.window.visible_dialog().as_ref() == Some(&v.dialog)
    }

    pub(super) fn accepting_quick_chat(&self) -> bool {
        self.inner
            .quick_switch
            .view
            .borrow()
            .as_ref()
            .is_some_and(|v| {
                v.accepted.get() && self.window.visible_dialog().as_ref() == Some(&v.dialog)
            })
    }

    pub(in crate::ui) fn refresh_quick_switch(&self) {
        let q = &self.inner.quick_switch;
        let now = self.current_quick_route();
        let changed = match (&*q.route.borrow(), &now) {
            (Some(a), Some(b)) => !a.same(b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            q.route.replace(now.clone());
            q.inventory.take();
            self.discard_pending_sidebar_page();
        }
        let source = {
            let old = q.inventory.borrow();
            old.as_ref()
                .filter(|a| now.as_ref().is_some_and(|b| a.same(b)))
                .cloned()
        };
        if source.is_none() {
            q.inventory.take();
        }
        let Some(view) = q.view.borrow().clone() else {
            return;
        };
        if view.accepted.get() || view.recursing.replace(true) {
            return;
        }
        let route_changed = match (&*view.route.borrow(), &now) {
            (Some(a), Some(b)) => !a.same(b),
            (None, None) => false,
            _ => true,
        };
        view.route.replace(now);
        if route_changed {
            // A replacement may make the pick stale, not release the user's
            // key. Keep the hardware hold until its actual release.
            view.cancel_pick();
            view.search.set_text("");
        }
        let l = self.lang();
        let raw = view.search.text();
        let oversized = raw.len() > QUERY_BYTES;
        let query = raw.trim().to_string();
        let mut entries = Vec::new();
        let mut preferred = None;
        if source.is_some() && !oversized {
            let st = self.state().borrow();
            let active = source
                .as_ref()
                .and_then(|route| active_owned_id(&st, route));
            let h = &st.config.hermes;
            entries = candidates(&st.sessions, h.pins.get(&h.active_instance_id), active, l);
            preferred = filter_titles(&mut entries, &query);
        }
        let same_token = |prior: Option<&Rc<ChatRoute>>| match (prior, source.as_ref()) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let unchanged = view.rendered.borrow().as_ref().is_some_and(|r| {
            same_token(r.token.as_ref()) && r.lang == l && r.query == query && r.entries == entries
        });
        if !unchanged {
            // An explicit choice can survive filtering; an inferred
            // highlight must follow the new query's default. No old row
            // widget or armed activation survives a presentation change.
            let previous = (!route_changed && view.explicit_selection.get())
                .then(|| view.selected())
                .flatten();
            view.cancel_pick();
            while let Some(row) = view.list.first_child() {
                view.list.remove(&row);
            }
            let mut rows = Vec::new();
            for entry in &entries {
                let col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                for (line, dim) in [(&entry.title, false), (&entry.details, true)] {
                    let child = gtk4::Label::builder()
                        .label(line)
                        .xalign(0.)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .single_line_mode(true)
                        .build();
                    if dim {
                        child.add_css_class("dim-label");
                        child.add_css_class("caption");
                    }
                    col.append(&child);
                }
                let row = gtk4::ListBoxRow::builder()
                    .child(&col)
                    .focusable(false)
                    .css_classes(["quick-chat-row"])
                    .build();
                row.update_property(&[
                    gtk4::accessible::Property::Label(entry.title.as_str()),
                    gtk4::accessible::Property::Description(entry.details.as_str()),
                ]);
                view.list.append(&row);
                rows.push((row, entry.id.clone()));
            }
            let chosen = previous
                .as_ref()
                .and_then(|p| rows.iter().find(|(_, id)| id == p));
            view.explicit_selection.set(chosen.is_some());
            let selected = chosen.or_else(|| preferred.and_then(|at| rows.get(at)));
            view.list.select_row(selected.map(|(w, _)| w));
            if let Some((row, _)) = selected {
                // Token-only matches may precede the same contiguous
                // default that used to be at the top. Show it without
                // changing either the result order or keyboard focus.
                view.reveal_after_layout(self, row, 2);
            }
            view.rows.replace(rows);
            view.rendered.replace(Some(Rendered {
                token: source.clone(),
                lang: l,
                query,
                entries,
            }));
        }
        view.dialog.set_title(title(l));
        view.close.set_tooltip_text(Some(tr(l, "close")));
        view.close
            .update_property(&[gtk4::accessible::Property::Label(tr(l, "close"))]);
        view.search
            .set_placeholder_text(Some(l.t("Название чата", "Chat title", "Chattitel")));
        let status = if source.is_none() {
            l.t(
                "Список этого подключения пока недоступен",
                "Chats for this connection are not available yet",
                "Chats für diese Verbindung sind noch nicht verfügbar",
            )
        } else if oversized {
            l.t("Сократите запрос", "Shorten the search", "Kürze die Suche")
        } else if !raw.trim().is_empty() {
            l.t(
                "Нет совпадений среди загруженных чатов",
                "No matches in loaded chats",
                "Keine Treffer in geladenen Chats",
            )
        } else {
            l.t(
                "Нет загруженных чатов",
                "No loaded chats",
                "Keine geladenen Chats",
            )
        };
        view.empty.set_text(status);
        let empty = view.rows.borrow().is_empty();
        view.empty.set_visible(empty);
        view.scroll.set_visible(!empty);
        view.recursing.set(false);
    }

    fn activate_quick(&self, view: &View, pick: Pick) {
        self.refresh_quick_switch();
        let q = &self.inner.quick_switch;
        if !self.quick_view_active(view)
            || view.keys.borrow().held()
            || self.inner.opening.get().is_some()
            || self.first_submit_pending()
            || !q
                .inventory
                .borrow()
                .as_ref()
                .is_some_and(|a| Rc::ptr_eq(a, &pick.token))
            || view.search.text().trim() != pick.query
            || !view
                .rendered
                .borrow()
                .as_ref()
                .is_some_and(|r| r.entries.iter().any(|entry| entry.id == pick.id))
        {
            return;
        }
        let is_current = active_owned_id(&self.state().borrow(), &pick.token) == Some(&pick.id);
        if is_current {
            view.dialog.close();
            return;
        }
        view.accepted.set(true);
        if self.select_history_with(&pick.id, Some((*pick.token).clone())) {
            view.dialog.close();
        } else {
            view.accepted.set(false);
            self.refresh_quick_switch();
        }
    }

    pub(super) fn open_quick_switch(&self, previous: Option<glib::WeakRef<gtk4::Widget>>) -> bool {
        let q = &self.inner.quick_switch;
        let previous_view = q.view.borrow().clone();
        if let Some(view) = previous_view.as_ref().filter(|v| self.quick_view_active(v)) {
            return chat_find::focus_without_selecting(view.search.clone().upcast());
        }
        if self.inner.root_stack.visible_child_name().as_deref() != Some("main")
            || self.window.visible_dialog().is_some()
            || self.inner.opening.get().is_some()
            || self.first_submit_pending()
            || gtk4::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some())
        {
            return false;
        }
        let l = self.lang();
        let available = self.window.width().saturating_sub(24).clamp(300, 430);
        let dialog = adw::Dialog::builder()
            .title(title(l))
            .content_width(available)
            .content_height(410)
            .build();
        dialog.add_css_class("quick-chat-dialog");
        defer_dialog_release(&dialog);
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .margin_start(12)
            .margin_end(12)
            .margin_top(10)
            .margin_bottom(12)
            .focusable(true)
            .build();
        let search = gtk4::SearchEntry::new();
        search.add_css_class("quick-chat-query");
        if let Some(text) =
            gtk4::prelude::EditableExt::delegate(&search).and_downcast::<gtk4::Text>()
        {
            text.set_max_length(512);
        }
        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Single)
            .focusable(false)
            .css_classes(["boxed-list"])
            .build();
        let scroll = gtk4::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        let empty = gtk4::Label::builder()
            .wrap(true)
            .vexpand(true)
            .justify(gtk4::Justification::Center)
            .css_classes(["dim-label", "quick-chat-empty"])
            .build();
        body.append(&search);
        body.append(&empty);
        body.append(&scroll);
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .focusable(false)
            .build();
        header.pack_end(&close);
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&body));
        dialog.set_child(Some(&toolbar));
        // Initial native dialog focus is neutral. Focusing GtkSearchEntry
        // implicitly can select emerging query text and take GTK PRIMARY
        // from the previous editor; use the explicit no-selection path.
        dialog.set_focus(Some(&body));
        let view = Rc::new(View {
            dialog,
            search,
            list,
            scroll,
            empty,
            close,
            previous: previous.or_else(|| {
                gtk4::prelude::GtkWindowExt::focus(&self.window).map(|w| w.downgrade())
            }),
            route: RefCell::new(self.current_quick_route()),
            rendered: Default::default(),
            rows: Default::default(),
            explicit_selection: Default::default(),
            recursing: Default::default(),
            accepted: Default::default(),
            keys: Default::default(),
            armed: Default::default(),
        });
        let get = weak_window(self);
        let weak = Rc::downgrade(&view);
        let search_get = get.clone();
        let search_v = weak.clone();
        view.search.connect_changed(move |_| {
            if let Some((mw, v)) = search_get().zip(search_v.upgrade()) {
                v.cancel_pick();
                mw.refresh_quick_switch();
            }
        });
        let picked_row = weak.clone();
        view.list.connect_row_selected(move |_, selected| {
            if let Some(v) = picked_row.upgrade() {
                if !v.recursing.get() {
                    v.explicit_selection
                        .set(selected.and_then(|row| v.id(row)).is_some());
                }
                let held = v.keys.borrow().held();
                if held {
                    v.cancel_pick();
                }
            }
        });
        let act = get.clone();
        let click_v = weak.clone();
        view.list.connect_row_activated(move |_, row| {
            if let Some((mw, v)) = act().zip(click_v.upgrade()) {
                if !v.keys.borrow().held() {
                    if let Some(p) = v.id(row).and_then(|id| v.pick(id)) {
                        mw.activate_quick(&v, p);
                    }
                }
            }
        });
        let selected = weak.clone();
        view.search.connect_activate(move |_| {
            if let Some(v) = selected.upgrade() {
                // GTK has let the input method handle Return first. Wait
                // for release before closing, or repeat can reach Send.
                if v.keys.borrow_mut().consume_arm() {
                    // Do not arm a keyboard choice until its highlighted
                    // row is actually visible in this dialog.
                    let p = v.visible_selection().and_then(|id| v.pick(id));
                    v.armed.replace(p);
                }
            }
        });
        let key = gtk4::EventControllerKey::new();
        key.set_name(Some("quick-chat-capture"));
        key.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let down = weak.clone();
        key.connect_key_pressed(move |_, k, code, mods| {
            if let Some(v) = down.upgrade() {
                let action = v.keys.borrow_mut().press(k, code, mods);
                if let Some(result) = action {
                    if matches!(k, gdk::Key::Escape | gdk::Key::F1) {
                        v.armed.take();
                    }
                    v.dialog.set_can_close(false);
                    return result;
                }
            }
            glib::Propagation::Proceed
        });
        let up = weak.clone();
        let apply = get.clone();
        key.connect_key_released(move |_, k, code, _| {
            if let Some((mw, v)) = apply().zip(up.upgrade()) {
                let decision = v.keys.borrow_mut().release(k, code);
                if let Some(dismiss) = decision {
                    v.dialog.set_can_close(true);
                    let p = v.armed.take();
                    if dismiss {
                        v.dialog.close();
                    } else if let Some(p) = p {
                        if v.visible_selection().as_deref() == Some(p.id.as_str()) {
                            mw.activate_quick(&v, p);
                        }
                    }
                }
            }
        });
        view.dialog.add_controller(key);
        let navigate = gtk4::EventControllerKey::new();
        navigate.set_name(Some("quick-chat-navigation"));
        let mv = weak.clone();
        let mv_mw = get.clone();
        navigate.connect_key_pressed(move |_, k, _, mods| {
            if matches!(
                k,
                gdk::Key::Up | gdk::Key::Down | gdk::Key::KP_Up | gdk::Key::KP_Down
            ) && !mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK)
            {
                if let Some((mw, v)) = mv_mw().zip(mv.upgrade()) {
                    v.cancel_pick();
                    v.move_by(&mw, matches!(k, gdk::Key::Up | gdk::Key::KP_Up));
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        view.dialog.add_controller(navigate);
        let dismiss = view.dialog.downgrade();
        view.close.connect_clicked(move |_| {
            if let Some(d) = dismiss.upgrade() {
                d.close();
            }
        });
        let attempt = weak.clone();
        view.dialog.connect_close_attempt(move |_| {
            if let Some(v) = attempt.upgrade() {
                if v.keys.borrow_mut().defer_close() {
                    v.armed.take();
                }
            }
        });
        view.dialog.connect_closed(move |_| {
            if let Some((mw, v)) = get().zip(weak.upgrade()) {
                let q = &mw.inner.quick_switch;
                if !q
                    .view
                    .borrow()
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, &v))
                {
                    return;
                }
                q.view.take();
                v.armed.take();
                if !v.accepted.get() {
                    let prior = v.previous.clone();
                    let get = weak_window(&mw);
                    glib::idle_add_local_once(move || {
                        if let Some(mw) = get() {
                            if mw.window.visible_dialog().is_none()
                                && mw.inner.quick_switch.view.borrow().is_none()
                            {
                                if let Some(focus) = prior.and_then(|w| w.upgrade()).filter(|w| {
                                    w.is_mapped()
                                        && w.is_sensitive()
                                        && w.root().is_some_and(|r| {
                                            r == *mw.window.upcast_ref::<gtk4::Root>()
                                        })
                                }) {
                                    chat_find::focus_without_selecting(focus);
                                }
                            }
                        }
                    });
                }
            }
        });
        q.view.replace(Some(view.clone()));
        self.refresh_quick_switch();
        view.dialog.present(Some(&self.window));
        let get = weak_window(self);
        let shown = Rc::downgrade(&view);
        let neutral = body.downgrade();
        glib::idle_add_local_once(move || {
            if let Some((mw, v)) = get().zip(shown.upgrade()) {
                if mw.quick_view_active(&v)
                    && chat_find::focus_without_selecting(v.search.clone().upcast())
                {
                    if let Some(body) = neutral.upgrade() {
                        body.set_focusable(false);
                    }
                }
            }
        });
        true
    }
}

#[cfg(test)]
mod tests;
