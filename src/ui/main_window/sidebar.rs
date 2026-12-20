use super::*;
use crate::{
    config::{SidebarDensity, SidebarSort},
    i18n::ResolvedLang as Lang,
    state::SessionSummary,
};
use std::collections::BTreeMap;

pub(in crate::ui) const SIDEBAR_DENSITIES: [SidebarDensity; 3] = [
    SidebarDensity::Compact,
    SidebarDensity::Comfortable,
    SidebarDensity::Detailed,
];

pub(in crate::ui) const SIDEBAR_SORTS: [SidebarSort; 4] = [
    SidebarSort::Recent,
    SidebarSort::Created,
    SidebarSort::Status,
    SidebarSort::Title,
];

pub(in crate::ui) fn density_label(density: SidebarDensity, l: Lang) -> &'static str {
    match density {
        SidebarDensity::Compact => l.t("Компактный", "Compact", "Kompakt"),
        SidebarDensity::Comfortable => l.t("Обычный", "Comfortable", "Komfortabel"),
        SidebarDensity::Detailed => l.t("Подробный", "Detailed", "Ausführlich"),
    }
}

pub(in crate::ui) fn sort_label(sort: SidebarSort, l: Lang) -> &'static str {
    match sort {
        SidebarSort::Recent => l.t("Недавние", "Recent", "Zuletzt aktiv"),
        SidebarSort::Created => l.t("По дате создания", "Created", "Erstellt"),
        SidebarSort::Status => l.t("По статусу", "Status", "Status"),
        SidebarSort::Title => l.t("По названию", "Title", "Titel"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SessionDotState {
    NeedsInput,
    Working,
    Unread,
    Idle,
}

pub(super) fn resolve_session_dot_states(
    sessions: &[SessionSummary],
    live: &HashMap<String, crate::state::SessionState>,
    unread_finished: &HashSet<String>,
    active_stored: Option<&str>,
) -> BTreeMap<String, SessionDotState> {
    let mut live_by_stored: HashMap<&str, (bool, bool)> = HashMap::new();
    for sess in live.values() {
        let key = if sess.stored_id.is_empty() {
            sess.live_id.as_str()
        } else {
            sess.stored_id.as_str()
        };
        let entry = live_by_stored.entry(key).or_insert((false, false));
        entry.0 |= !sess.prompts.is_empty();
        entry.1 |= sess.is_generating;
    }
    let mut out = BTreeMap::new();
    for s in sessions {
        let live_entry = live_by_stored.get(s.stored_id.as_str()).copied();
        let state = if live_entry.is_some_and(|(prompts, _)| prompts) {
            SessionDotState::NeedsInput
        } else if live_entry.map(|(_, gen)| gen).unwrap_or(s.running) {
            SessionDotState::Working
        } else if s.unread
            || (active_stored != Some(s.stored_id.as_str())
                && unread_finished.contains(&s.stored_id))
        {
            SessionDotState::Unread
        } else {
            SessionDotState::Idle
        };
        out.insert(s.stored_id.clone(), state);
    }
    out
}

fn sort_sessions(
    rows: &mut [&SessionSummary],
    sort: SidebarSort,
    dot_states: &BTreeMap<String, SessionDotState>,
) {
    match sort {
        SidebarSort::Recent => {}
        SidebarSort::Created => {
            rows.sort_by(|a, b| {
                b.started_at
                    .total_cmp(&a.started_at)
                    .then_with(|| b.last_active.total_cmp(&a.last_active))
                    .then_with(|| a.stored_id.cmp(&b.stored_id))
            });
        }
        SidebarSort::Status => {
            let rank = |s: &SessionSummary| {
                dot_states.get(&s.stored_id).copied().unwrap_or({
                    if s.running {
                        SessionDotState::Working
                    } else if s.unread {
                        SessionDotState::Unread
                    } else {
                        SessionDotState::Idle
                    }
                })
            };
            rows.sort_by(|a, b| {
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| {
                        b.last_active
                            .max(b.started_at)
                            .total_cmp(&a.last_active.max(a.started_at))
                    })
                    .then_with(|| a.stored_id.cmp(&b.stored_id))
            });
        }
        SidebarSort::Title => {
            let key = |s: &SessionSummary| {
                if s.title.is_empty() {
                    s.stored_id.to_lowercase()
                } else {
                    s.title.to_lowercase()
                }
            };
            rows.sort_by(|a, b| {
                key(a)
                    .cmp(&key(b))
                    .then_with(|| a.stored_id.cmp(&b.stored_id))
            });
        }
    }
}

pub(super) fn session_eligible(session: &SessionSummary, active: Option<&str>) -> bool {
    !session.archived
        && (!session.title.is_empty()
            || !session.preview.trim().is_empty()
            || session.message_count > 0
            || active == Some(session.stored_id.as_str()))
}

pub(super) fn messenger(source: &str) -> bool {
    matches!(
        source,
        "telegram"
            | "discord"
            | "slack"
            | "matrix"
            | "whatsapp"
            | "signal"
            | "feishu"
            | "email"
            | "mattermost"
            | "teams"
            | "wechat"
    )
}

type SessionGroups<'a> = BTreeMap<(u8, String), Vec<&'a SessionSummary>>;

struct RowView<'a> {
    desktop: bool,
    pinned: bool,
    density: SidebarDensity,
    color: Option<&'a str>,
    todo_badge: Option<&'a str>,
    dot_state: SessionDotState,
}

/// Project the ordinary sidebar from its already loaded session rows.
/// The caller uses the same normalized query for the render key and fold state.
#[allow(clippy::too_many_arguments)]
fn session_groups<'a>(
    sessions: &'a [SessionSummary],
    desktop: bool,
    group_projects: bool,
    pins: Option<&[String]>,
    active: Option<&str>,
    query: &str,
    sort: SidebarSort,
    dot_states: &BTreeMap<String, SessionDotState>,
) -> SessionGroups<'a> {
    let mut groups = SessionGroups::new();
    for sess in sessions {
        if !session_eligible(sess, active) {
            continue;
        }
        if !query.is_empty()
            && ![&sess.title, &sess.stored_id, &sess.preview, &sess.cwd]
                .iter()
                .any(|s| s.to_lowercase().contains(query))
        {
            continue;
        }
        let pinned = sess.pinned || pins.is_some_and(|ids| ids.contains(&sess.stored_id));
        let (idx, group) = if pinned {
            (0, "")
        } else if !desktop {
            (4, "")
        } else if group_projects && !sess.cwd.is_empty() {
            (1, sess.cwd.as_str())
        } else if sess.source == "cron" {
            (2, "")
        } else if messenger(&sess.source) {
            (3, "")
        } else {
            (4, "")
        };
        groups.entry((idx, group.into())).or_default().push(sess);
    }
    if desktop && query.is_empty() {
        groups.entry((0, String::new())).or_default();
        groups.entry((4, String::new())).or_default();
    }
    for rows in groups.values_mut() {
        sort_sessions(rows, sort, dot_states);
    }
    groups
}

fn todo_progress_by_stored_id(
    live: &HashMap<String, crate::state::SessionState>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for sess in live.values() {
        if let Some(label) = crate::todos::progress_label(&sess.todos.items) {
            let key = if sess.stored_id.is_empty() {
                sess.live_id.clone()
            } else {
                sess.stored_id.clone()
            };
            out.insert(key, label);
        }
    }
    out
}

/// Count non-archived, non-cron chats currently in the Unread dot state.
/// Cron runs finish unwatched by design and are excluded from the badge count.
pub(super) fn unread_chat_count(
    sessions: &[SessionSummary],
    dot_states: &BTreeMap<String, SessionDotState>,
) -> usize {
    sessions
        .iter()
        .filter(|s| {
            !s.archived
                && s.source != "cron"
                && dot_states.get(&s.stored_id) == Some(&SessionDotState::Unread)
        })
        .count()
}

impl MainWindow {
    pub(super) fn has_any_unread(&self) -> bool {
        let st = self.state().borrow();
        !st.unread_finished.is_empty() || st.sessions.iter().any(|s| !s.archived && s.unread)
    }

    pub(super) fn mark_all_chats_read(&self) {
        let server_unread: Vec<String> = {
            let mut st = self.state().borrow_mut();
            st.unread_finished.clear();
            st.sessions
                .iter()
                .filter(|s| !s.archived && s.unread)
                .map(|s| s.stored_id.clone())
                .collect()
        };
        self.refresh_sessions();
        if let Some(api) = self.api() {
            if !server_unread.is_empty() {
                let mw = self.clone();
                glib::spawn_future_local(async move {
                    for sid in server_unread {
                        if !mw.owns(&api) {
                            return;
                        }
                        match api
                            .edit_session(&sid, "read", serde_json::json!({"unread": false}))
                            .await
                        {
                            Ok(_) => {
                                if !mw.owns(&api) {
                                    return;
                                }
                                if let Some(row) = mw
                                    .state()
                                    .borrow_mut()
                                    .sessions
                                    .iter_mut()
                                    .find(|r| r.stored_id == sid)
                                {
                                    row.unread = false;
                                }
                            }
                            Err(err) => {
                                tracing::warn!("Failed to mark chat {sid} read: {err}");
                            }
                        }
                    }
                    if mw.owns(&api) {
                        mw.refresh_sessions();
                        mw.reload_history();
                    }
                });
            }
        }
    }

    pub fn refresh_sessions(&self) {
        self.refresh_quick_switch();
        let st = self.state().borrow();
        let l = self.lang();
        let desktop = st.config.appearance.ui_style != "classic";
        let density = st.config.appearance.sidebar_density;
        let sort = st.config.appearance.sidebar_sort;
        let backend = &st.config.hermes;
        let pins = backend.pins.get(&backend.active_instance_id);
        let colors = backend.session_colors.get(&backend.active_instance_id);
        let todo_progress = todo_progress_by_stored_id(&st.live_sessions);
        let collapsed = backend.collapsed_groups.get(&backend.active_instance_id);
        let query = self.inner.search_entry.text().trim().to_lowercase();
        let active = st
            .main_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id))
            .map(|s| &s.stored_id);
        let dot_states = resolve_session_dot_states(
            &st.sessions,
            &st.live_sessions,
            &st.unread_finished,
            active.map(String::as_str),
        );
        let unread_count = unread_chat_count(&st.sessions, &dot_states);
        let any_unread =
            !st.unread_finished.is_empty() || st.sessions.iter().any(|s| !s.archived && s.unread);
        if unread_count > 0 {
            self.inner.toggle_sidebar_btn.add_css_class("accent");
            let tip = match l {
                Lang::Ru => format!("{} (F9) · Непрочитанных: {unread_count}", tr(l, "sidebar")),
                Lang::En => format!("{} (F9) · {unread_count} unread", tr(l, "sidebar")),
                Lang::De => format!("{} (F9) · {unread_count} ungelesen", tr(l, "sidebar")),
            };
            self.inner.toggle_sidebar_btn.set_tooltip_text(Some(&tip));
        } else {
            self.inner.toggle_sidebar_btn.remove_css_class("accent");
            self.inner
                .toggle_sidebar_btn
                .set_tooltip_text(Some(&format!("{} (F9)", tr(l, "sidebar"))));
        }
        let sig = format!(
            "{l:?}{desktop}{density:?}{sort:?}{:?}{:?}{pins:?}{colors:?}{todo_progress:?}{dot_states:?}{any_unread}{collapsed:?}{active:?}{query}{:?}",
            backend.active_instance_id, backend.group_projects, st.sessions
        );
        if self.inner.last_sessions_sig.borrow().as_str() == sig {
            return;
        }
        self.inner.last_sessions_sig.replace(sig);
        let list = &self.inner.session_list;
        while let Some(c) = list.first_child() {
            list.remove(&c)
        }
        let groups = session_groups(
            &st.sessions,
            desktop,
            backend.group_projects,
            pins.map(Vec::as_slice),
            active.map(String::as_str),
            &query,
            sort,
            &dot_states,
        );
        if !query.is_empty() && groups.is_empty() {
            let panel = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(6)
                .margin_start(10)
                .margin_end(10)
                .margin_top(12)
                .margin_bottom(12)
                .build();
            let lab = gtk4::Label::builder()
                .label(l.t(
                    "Ничего не найдено",
                    "No matching chats",
                    "Keine passenden Chats",
                ))
                .wrap(true)
                .build();
            panel.append(&lab);
            let clear = gtk4::Button::builder()
                .label(l.t("Очистить поиск", "Clear search", "Suche leeren"))
                .css_classes(["flat"])
                .build();
            let entry = self.inner.search_entry.downgrade();
            clear.connect_clicked(move |_| {
                if let Some(e) = entry.upgrade() {
                    e.set_text("");
                    e.grab_focus();
                }
            });
            panel.append(&clear);
            list.append(
                &gtk4::ListBoxRow::builder()
                    .child(&panel)
                    .activatable(false)
                    .selectable(false)
                    .build(),
            );
            return;
        }
        for ((idx, path), sessions) in groups {
            if desktop {
                let name = match idx {
                    0 => l.t("Закреплённые", "Pinned", "Angeheftet"),
                    1 => std::path::Path::new(&path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&path),
                    2 => desktop::Route::Cron.label(l),
                    3 => desktop::Route::Messaging.label(l),
                    _ => l.t("Недавние", "Recent", "Zuletzt"),
                };
                let group = format!("{idx}/{path}");
                let folded = query.is_empty() && collapsed.is_some_and(|v| v.contains(&group));
                let header = gtk4::ListBoxRow::builder()
                    .activatable(false)
                    .selectable(false)
                    .css_classes(["section-row"])
                    .build();
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                let (toggle, lab) = desktop::labeled_button(
                    if folded {
                        "pan-end-symbolic"
                    } else {
                        "pan-down-symbolic"
                    },
                    &name.to_uppercase(),
                );
                toggle.add_css_class("section-label");
                toggle.set_hexpand(true);
                lab.set_xalign(0.);
                lab.set_hexpand(true);
                let tip = if path.is_empty() {
                    name.to_string()
                } else {
                    crate::ui::display_path::display_path(&path, None)
                };
                toggle.set_tooltip_text(Some(&tip));
                let mw = self.clone();
                toggle.connect_clicked(move |_| {
                    let mut st = mw.state().borrow_mut();
                    let h = &mut st.config.hermes;
                    let keys = h
                        .collapsed_groups
                        .entry(h.active_instance_id.clone())
                        .or_default();
                    if folded {
                        keys.retain(|v| v != &group)
                    } else if !keys.contains(&group) {
                        keys.push(group.clone())
                    }
                    let res = st.config.save();
                    drop(st);
                    if let Err(e) = res {
                        mw.show_error(&e)
                    }
                    mw.refresh_sessions()
                });
                row.append(&toggle);
                let count = gtk4::Label::builder()
                    .label(sessions.len().to_string())
                    .css_classes(["section-count", "caption"])
                    .build();
                row.append(&count);
                if idx == 4 {
                    let group = gtk4::Button::builder()
                        .icon_name("folder-symbolic")
                        .tooltip_text(l.t(
                            "Группировать по проектам",
                            "Group by project",
                            "Nach Projekt gruppieren",
                        ))
                        .css_classes(["flat", "group-button"])
                        .build();
                    if backend.group_projects {
                        group.add_css_class("accent")
                    }
                    let mw = self.clone();
                    group.connect_clicked(move |_| {
                        let mut st = mw.state().borrow_mut();
                        st.config.hermes.group_projects = !st.config.hermes.group_projects;
                        let res = st.config.save();
                        drop(st);
                        if let Err(e) = res {
                            mw.show_error(&e)
                        }
                        mw.refresh_sessions()
                    });
                    row.append(&group);
                    row.append(&self.list_options_button(l, sort, density, any_unread));
                    let history = gtk4::Button::builder()
                        .icon_name("document-open-recent-symbolic")
                        .tooltip_text(desktop::Route::History.label(l))
                        .css_classes(["flat", "group-button"])
                        .build();
                    let mw = self.clone();
                    history.connect_clicked(move |_| desktop::Route::History.open(&mw));
                    row.append(&history)
                }
                header.set_child(Some(&row));
                list.append(&header);
                if folded {
                    continue;
                }
                if idx == 0 && sessions.is_empty() {
                    let tip = gtk4::Label::builder()
                        .label(l.t(
                            "Shift + щелчок по чату",
                            "Shift-click a chat to pin it",
                            "Umschalt + Klick zum Anheften",
                        ))
                        .xalign(0.)
                        .css_classes(["caption", "dim-label", "pin-hint"])
                        .build();
                    list.append(
                        &gtk4::ListBoxRow::builder()
                            .child(&tip)
                            .activatable(false)
                            .selectable(false)
                            .css_classes(["section-row"])
                            .build(),
                    );
                }
            }
            for sess in sessions {
                let view = RowView {
                    desktop,
                    pinned: idx == 0,
                    density,
                    color: colors
                        .and_then(|m| m.get(&sess.stored_id))
                        .map(String::as_str)
                        .filter(|c| crate::config::valid_session_color(c)),
                    todo_badge: todo_progress.get(&sess.stored_id).map(String::as_str),
                    dot_state: dot_states
                        .get(&sess.stored_id)
                        .copied()
                        .unwrap_or(SessionDotState::Idle),
                };
                let row = self.session_row(l, sess, view);
                list.append(&row);
                if active == Some(&sess.stored_id) {
                    list.select_row(Some(&row))
                }
            }
        }
    }

    fn list_options_button(
        &self,
        l: Lang,
        current_sort: SidebarSort,
        current_density: SidebarDensity,
        any_unread: bool,
    ) -> gtk4::MenuButton {
        let pop = gtk4::Popover::new();
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .margin_start(4)
            .margin_end(4)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        let header = |text: &str| {
            gtk4::Label::builder()
                .label(text)
                .xalign(0.)
                .margin_start(8)
                .margin_top(4)
                .margin_bottom(2)
                .css_classes(["caption", "dim-label"])
                .build()
        };
        body.append(&header(l.t("Сортировка", "Sort by", "Sortieren nach")));
        for sort in SIDEBAR_SORTS {
            let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let lab = gtk4::Label::builder()
                .label(sort_label(sort, l))
                .xalign(0.)
                .hexpand(true)
                .build();
            line.append(&lab);
            if sort == current_sort {
                line.append(&gtk4::Image::from_icon_name("object-select-symbolic"));
            }
            let btn = gtk4::Button::builder()
                .child(&line)
                .css_classes(["flat"])
                .build();
            let mw = self.clone();
            let weak = pop.downgrade();
            btn.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.popdown();
                }
                let res = {
                    let mut st = mw.state().borrow_mut();
                    st.config.appearance.sidebar_sort = sort;
                    st.config.save()
                };
                if let Err(e) = res {
                    mw.show_error(&e);
                }
                mw.refresh_sessions();
            });
            body.append(&btn);
        }
        body.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        body.append(&header(l.t("Плотность", "Density", "Dichte")));
        for density in SIDEBAR_DENSITIES {
            let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let lab = gtk4::Label::builder()
                .label(density_label(density, l))
                .xalign(0.)
                .hexpand(true)
                .build();
            line.append(&lab);
            if density == current_density {
                line.append(&gtk4::Image::from_icon_name("object-select-symbolic"));
            }
            let btn = gtk4::Button::builder()
                .child(&line)
                .css_classes(["flat"])
                .build();
            let mw = self.clone();
            let weak = pop.downgrade();
            btn.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.popdown();
                }
                let res = {
                    let mut st = mw.state().borrow_mut();
                    st.config.appearance.sidebar_density = density;
                    st.config.save()
                };
                if let Err(e) = res {
                    mw.show_error(&e);
                }
                mw.refresh_sessions();
            });
            body.append(&btn);
        }
        if any_unread {
            body.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
            let mark_btn = gtk4::Button::builder()
                .label(l.t(
                    "Отметить все прочитанными",
                    "Mark all read",
                    "Alle als gelesen markieren",
                ))
                .css_classes(["flat"])
                .halign(gtk4::Align::Fill)
                .build();
            let mw = self.clone();
            let weak = pop.downgrade();
            mark_btn.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.popdown();
                }
                mw.mark_all_chats_read();
            });
            body.append(&mark_btn);
        }
        pop.set_child(Some(&body));
        let btn = gtk4::MenuButton::builder()
            .icon_name("view-sort-descending-symbolic")
            .tooltip_text(l.t("Вид списка", "List options", "Listenansicht"))
            .popover(&pop)
            .css_classes(["flat", "group-button"])
            .build();
        if current_density != SidebarDensity::Compact || current_sort != SidebarSort::Recent {
            btn.add_css_class("accent");
        }
        btn
    }

    fn session_row(&self, l: Lang, s: &SessionSummary, view: RowView<'_>) -> gtk4::ListBoxRow {
        let RowView {
            desktop,
            pinned,
            density,
            color,
            todo_badge,
            dot_state,
        } = view;
        let row = gtk4::ListBoxRow::new();
        row.set_widget_name(&s.stored_id);
        row.add_css_class("session-row");
        let title = if s.title.is_empty() {
            tr(l, "new_chat")
        } else {
            &s.title
        };
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let time = format_timestamp(s.last_active.max(s.started_at));
        if desktop {
            let dot = gtk4::Box::builder()
                .valign(gtk4::Align::Center)
                .css_classes(["session-marker"])
                .build();
            if let Some(c) = color {
                dot.add_css_class(&format!("session-color-{c}"));
            }
            match dot_state {
                SessionDotState::NeedsInput => dot.add_css_class("needs-input"),
                SessionDotState::Working => dot.add_css_class("running"),
                SessionDotState::Unread => dot.add_css_class("unread"),
                SessionDotState::Idle => {}
            }
            top.append(&dot);
        } else {
            if let Some(c) = color {
                let dot = gtk4::Box::builder()
                    .valign(gtk4::Align::Center)
                    .css_classes(["session-marker", &format!("session-color-{c}")])
                    .build();
                top.append(&dot);
            }
            if pinned {
                top.append(&gtk4::Image::from_icon_name("starred-symbolic"))
            }
        }
        let label = gtk4::Label::builder()
            .label(title)
            .xalign(0.)
            .hexpand(true)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["session-title"])
            .build();
        if dot_state == SessionDotState::Unread || s.unread {
            label.add_css_class("unread")
        }
        if s.title.is_empty() {
            label.add_css_class("dim-label")
        }
        top.append(&label);
        if let Some(badge) = todo_badge {
            let tip = match l {
                Lang::Ru => format!("Задачи: {badge}"),
                Lang::En => format!("Tasks: {badge}"),
                Lang::De => format!("Aufgaben: {badge}"),
            };
            top.append(
                &gtk4::Label::builder()
                    .label(badge)
                    .valign(gtk4::Align::Center)
                    .tooltip_text(&tip)
                    .css_classes(["caption", "todo-pill"])
                    .build(),
            );
        }
        if desktop {
            let tip_time = if time.is_empty() {
                String::new()
            } else {
                format!("\n{time}")
            };
            let detail = if s.cwd.is_empty() {
                String::new()
            } else {
                format!("\n{}", crate::ui::display_path::display_path(&s.cwd, None))
            };
            row.set_tooltip_text(Some(&format!("{title}{tip_time}{detail}")));
            if !s.parent_id.is_empty() {
                top.append(&gtk4::Image::from_icon_name("go-next-symbolic"))
            }
            match density {
                SidebarDensity::Compact => row.set_child(Some(&top)),
                SidebarDensity::Comfortable => {
                    let col = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .spacing(2)
                        .build();
                    col.append(&top);
                    let mut parts = Vec::new();
                    if !time.is_empty() {
                        parts.push(time.as_str());
                    }
                    if !s.model.trim().is_empty() {
                        parts.push(s.model.trim());
                    }
                    let meta = if !parts.is_empty() {
                        parts.join(" · ")
                    } else {
                        s.preview.trim().to_string()
                    };
                    if !meta.is_empty() {
                        col.append(
                            &gtk4::Label::builder()
                                .label(&meta)
                                .xalign(0.)
                                .single_line_mode(true)
                                .ellipsize(gtk4::pango::EllipsizeMode::End)
                                .css_classes(["dim-label", "caption", "session-meta"])
                                .build(),
                        );
                    }
                    row.set_child(Some(&col));
                }
                SidebarDensity::Detailed => {
                    let col = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Vertical)
                        .spacing(2)
                        .build();
                    col.append(&top);
                    if !s.preview.trim().is_empty() {
                        col.append(
                            &gtk4::Label::builder()
                                .label(s.preview.trim())
                                .xalign(0.)
                                .single_line_mode(true)
                                .ellipsize(gtk4::pango::EllipsizeMode::End)
                                .css_classes(["dim-label", "caption", "session-preview"])
                                .build(),
                        );
                    }
                    let mut parts = Vec::new();
                    if !time.is_empty() {
                        parts.push(time);
                    }
                    if !s.model.trim().is_empty() {
                        parts.push(s.model.trim().to_string());
                    }
                    if s.message_count > 0 {
                        parts.push(match l {
                            Lang::Ru => format!("{} сообщ.", s.message_count),
                            Lang::En => format!("{} msgs", s.message_count),
                            Lang::De => format!("{} Nachr.", s.message_count),
                        });
                    }
                    if !parts.is_empty() {
                        col.append(
                            &gtk4::Label::builder()
                                .label(parts.join(" · "))
                                .xalign(0.)
                                .single_line_mode(true)
                                .ellipsize(gtk4::pango::EllipsizeMode::End)
                                .css_classes(["dim-label", "caption", "session-meta"])
                                .build(),
                        );
                    }
                    row.set_child(Some(&col));
                }
            }
        } else {
            top.append(
                &gtk4::Label::builder()
                    .label(&time)
                    .css_classes(["dim-label", "caption", "session-time"])
                    .build(),
            );
            let col = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(2)
                .margin_start(10)
                .margin_end(10)
                .margin_top(7)
                .margin_bottom(7)
                .build();
            col.append(&top);
            if !s.preview.trim().is_empty() {
                col.append(
                    &gtk4::Label::builder()
                        .label(s.preview.trim())
                        .xalign(0.)
                        .single_line_mode(true)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .css_classes(["dim-label", "caption", "session-preview"])
                        .build(),
                );
            }
            row.set_child(Some(&col))
        }
        let menu_name = format!(
            "{}: {title}",
            l.t("Действия с чатом", "Chat actions", "Chat-Aktionen")
        );
        let mut description = vec![];
        if pinned {
            description.push(l.t("Закреплён", "Pinned", "Angeheftet"));
        }
        match dot_state {
            SessionDotState::NeedsInput => {
                description.push(l.t("Требует ответа", "Needs input", "Eingabe erforderlich"))
            }
            SessionDotState::Working => description.push(l.t("Идёт ответ", "Running", "Läuft")),
            SessionDotState::Unread => description.push(l.t("Не прочитан", "Unread", "Ungelesen")),
            SessionDotState::Idle => {}
        }
        row.update_property(&[
            gtk4::accessible::Property::Label(title),
            gtk4::accessible::Property::Description(&description.join(", ")),
            gtk4::accessible::Property::KeyShortcuts("Shift+F10"),
        ]);
        let group = gio::SimpleActionGroup::new();
        let options = gio::SimpleAction::new("options", None);
        let mw = self.clone();
        let target = s.clone();
        let weak = row.downgrade();
        options.connect_activate(move |_, _| {
            if let Some(row) = weak.upgrade() {
                mw.session_menu(&row, Some((8., row.height() as f64)), Some(target.clone()));
            }
        });
        group.add_action(&options);
        row.insert_action_group("chat", Some(&group));
        let menu_keys = gtk4::ShortcutController::new();
        menu_keys.set_scope(gtk4::ShortcutScope::Local);
        for key in ["Menu", "<Shift>F10"] {
            menu_keys.add_shortcut(gtk4::Shortcut::new(
                gtk4::ShortcutTrigger::parse_string(key),
                Some(gtk4::NamedAction::new("chat.options")),
            ));
        }
        row.add_controller(menu_keys);
        if desktop {
            let options = gtk4::Button::builder()
                .icon_name("view-more-symbolic")
                .tooltip_text(&menu_name)
                .action_name("chat.options")
                .css_classes(["flat", "row-actions"])
                .build();
            options.update_property(&[
                gtk4::accessible::Property::Label(&menu_name),
                gtk4::accessible::Property::HasPopup(true),
            ]);
            top.append(&options);
        }
        let click = gtk4::GestureClick::builder()
            .button(0)
            .propagation_phase(gtk4::PropagationPhase::Capture)
            .build();
        let mw = self.clone();
        let weak = row.downgrade();
        let chat = s.clone();
        click.connect_pressed(move |g, _, x, y| {
            if g.current_button() == 3 {
                g.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(row) = weak.upgrade() {
                    mw.session_menu(&row, Some((x, y)), Some(chat.clone()))
                }
            } else if g.current_button() == 1
                && g.current_event_state()
                    .contains(gdk::ModifierType::SHIFT_MASK)
            {
                g.set_state(gtk4::EventSequenceState::Claimed);
                mw.pin_chat(&chat.stored_id, !pinned)
            }
        });
        row.add_controller(click);
        row
    }
}

#[cfg(test)]
impl MainWindow {
    pub(in crate::ui) async fn exercise_sidebar_filter(&self) {
        use std::time::Duration;
        let settle = || gtk4::glib::timeout_future(Duration::from_millis(330));
        self.inner.shell.set_show_sidebar(true);
        self.inner.desktop_search.emit_clicked();
        settle().await;
        assert!(self.inner.search_toggle_btn.is_active());
        assert!(self.inner.search_entry.is_mapped());
        assert!(self.window.visible_dialog().is_none());
        let target = self
            .state()
            .borrow()
            .sessions
            .iter()
            .find(|r| r.title == "Ревью изменений")
            .unwrap()
            .clone();
        self.inner.search_entry.set_text("РЕВЬЮ");
        settle().await;
        let mut visible = vec![];
        let mut row = self.inner.session_list.first_child();
        while let Some(w) = row {
            row = w.next_sibling();
            if w.has_css_class("session-row") {
                visible.push(w);
            }
        }
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].widget_name(), target.stored_id);
        visible[0].activate_action("chat.options", None).unwrap();
        settle().await;
        let pop = visible[0]
            .last_child()
            .and_downcast::<gtk4::Popover>()
            .expect("row's keyboard actions");
        assert!(pop.is_mapped());
        pop.popdown();
        self.inner.search_entry.set_text("фраза которой здесь нет");
        settle().await;
        let row = self.inner.session_list.first_child().unwrap();
        assert!(row.next_sibling().is_none());
        let row = row.downcast::<gtk4::ListBoxRow>().unwrap();
        let panel = row.child().unwrap().downcast::<gtk4::Box>().unwrap();
        let clear = panel.last_child().and_downcast::<gtk4::Button>().unwrap();
        clear.emit_clicked();
        settle().await;
        assert!(self.inner.search_entry.text().is_empty());
        self.inner.search_entry.set_text("РЕВЬЮ");
        self.inner.desktop_search.emit_clicked();
        settle().await;
        assert!(!self.inner.search_toggle_btn.is_active());
        assert!(
            self.inner.search_entry.text().is_empty(),
            "a hidden filter must not silently remove chats"
        );
    }
}
fn welcome_hints(l: Lang) -> &'static str {
    l.t(
        "Ctrl+K Палитра команд  ·  Ctrl+P Перейти к чату  ·  Ctrl+F Поиск  ·  F1 Все клавиши",
        "Ctrl+K Command palette  ·  Ctrl+P Go to chat  ·  Ctrl+F Find  ·  F1 All shortcuts",
        "Strg+K Befehlspalette  ·  Strg+P Zu Chat wechseln  ·  Strg+F Suchen  ·  F1 Alle Kürzel",
    )
}

/// Fit the display lettering to the chat column without giving a narrow window
/// a minimum width equal to the heading's unscaled text.
pub(super) fn welcome(l: Lang) -> adw::Clamp {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(14)
        .valign(gtk4::Align::Center)
        .vexpand(true)
        .build();
    col.append(&crate::ui::wordmark::lettering());
    let hints = gtk4::Label::builder()
        .label(welcome_hints(l))
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .justify(gtk4::Justification::Center)
        .halign(gtk4::Align::Center)
        .margin_start(16)
        .margin_end(16)
        .css_classes(["caption", "dim-label", "welcome-hints"])
        .build();
    col.append(&hints);
    adw::Clamp::builder()
        .maximum_size(560)
        .tightening_threshold(380)
        .vexpand(true)
        .child(&col)
        .build()
}

#[cfg(test)]
mod projection_tests {
    use super::*;

    fn chat(id: &str, source: &str, cwd: &str) -> SessionSummary {
        SessionSummary {
            stored_id: id.into(),
            source: source.into(),
            cwd: cwd.into(),
            message_count: 1,
            ..Default::default()
        }
    }

    fn empty_chat(id: &str) -> SessionSummary {
        SessionSummary {
            stored_id: id.into(),
            preview: "  \t\n".into(),
            ..Default::default()
        }
    }

    fn layout<'a>(groups: &'a SessionGroups<'_>) -> Vec<(u8, &'a str, Vec<&'a str>)> {
        groups
            .iter()
            .map(|((kind, path), rows)| {
                let ids = rows.iter().map(|row| row.stored_id.as_str()).collect();
                (*kind, path.as_str(), ids)
            })
            .collect()
    }

    #[test]
    fn desktop_sidebar_keeps_group_keys_order_pins_and_the_empty_current_chat() {
        let mut pinned = chat("server-pin", "telegram", "/fixture/z");
        pinned.pinned = true;
        let mut archived = chat("archived", "gui", "/fixture/a");
        archived.archived = true;
        archived.pinned = true;
        let sessions = [
            chat("project-z-first", "gui", "/fixture/z"),
            chat("recent-first", "gui", ""),
            chat("local-pin", "cron", "/fixture/z"),
            chat("project-a", "telegram", "/fixture/a"),
            pinned,
            chat("project-z-second", "cron", "/fixture/z"),
            chat("scheduled", "cron", ""),
            chat("messaging", "telegram", ""),
            chat("recent-second", "gui", ""),
            archived,
            empty_chat("empty-inactive"),
            empty_chat("empty-current"),
        ];
        let pins = ["local-pin".into()];
        let groups = session_groups(
            &sessions,
            true,
            true,
            Some(&pins),
            Some("empty-current"),
            "",
            SidebarSort::Recent,
            &BTreeMap::new(),
        );
        assert_eq!(
            layout(&groups),
            [
                (0, "", vec!["local-pin", "server-pin"]),
                (1, "/fixture/a", vec!["project-a"]),
                (1, "/fixture/z", vec!["project-z-first", "project-z-second"]),
                (2, "", vec!["scheduled"]),
                (3, "", vec!["messaging"]),
                (
                    4,
                    "",
                    vec!["recent-first", "recent-second", "empty-current"]
                ),
            ]
        );
    }

    #[test]
    fn classic_sidebar_keeps_pins_but_not_project_or_source_groups() {
        let sessions = [
            chat("newest", "gui", ""),
            chat("project", "gui", "/fixture/z"),
            chat("scheduled", "cron", ""),
            chat("local-pin", "telegram", "/fixture/a"),
            chat("messaging", "telegram", ""),
        ];
        let pins = ["local-pin".into()];
        for group_projects in [false, true] {
            let groups = session_groups(
                &sessions,
                false,
                group_projects,
                Some(&pins),
                None,
                "",
                SidebarSort::Recent,
                &BTreeMap::new(),
            );
            assert_eq!(
                layout(&groups),
                [
                    (0, "", vec!["local-pin"]),
                    (4, "", vec!["newest", "project", "scheduled", "messaging"]),
                ]
            );
        }
        assert!(session_groups(
            &[],
            false,
            true,
            None,
            None,
            "",
            SidebarSort::Recent,
            &BTreeMap::new()
        )
        .is_empty());
        assert_eq!(
            layout(&session_groups(
                &[],
                true,
                true,
                None,
                None,
                "",
                SidebarSort::Recent,
                &BTreeMap::new(),
            )),
            [(0, "", Vec::<&str>::new()), (4, "", Vec::<&str>::new())]
        );
    }

    #[test]
    fn sidebar_search_matches_each_whole_literal_field_and_omits_empty_groups() {
        let mut title = chat("title", "gui", "/fixture/project");
        title.title = "Открыть КЭШ [A].".into();
        let mut preview = chat("preview", "gui", "/fixture/project");
        preview.preview = "Ранее: кэш [A].".into();
        let mut split = chat("split", "gui", "/fixture/project");
        split.title = "КЭШ".into();
        split.preview = "[A].".into();
        let sessions = [
            title,
            chat("id-КЭШ [a].", "gui", "/fixture/project"),
            preview,
            chat("cwd", "gui", "/fixture/КЭШ [A]."),
            split,
            chat("recent", "gui", ""),
        ];
        let query = "кэш [a].";
        assert_eq!(
            layout(&session_groups(
                &sessions,
                true,
                true,
                None,
                None,
                query,
                SidebarSort::Recent,
                &BTreeMap::new(),
            )),
            [
                (
                    1,
                    "/fixture/project",
                    vec!["title", "id-КЭШ [a].", "preview"]
                ),
                (1, "/fixture/КЭШ [A].", vec!["cwd"]),
            ]
        );
        assert_eq!(
            layout(&session_groups(
                &sessions,
                false,
                true,
                None,
                None,
                query,
                SidebarSort::Recent,
                &BTreeMap::new(),
            )),
            [(4, "", vec!["title", "id-КЭШ [a].", "preview", "cwd"])]
        );
        assert!(session_groups(
            &sessions,
            true,
            true,
            None,
            None,
            "кэш a",
            SidebarSort::Recent,
            &BTreeMap::new(),
        )
        .is_empty());
        assert_eq!(
            layout(&session_groups(
                &sessions,
                true,
                true,
                None,
                None,
                "",
                SidebarSort::Recent,
                &BTreeMap::new(),
            )),
            [
                (0, "", vec![]),
                (
                    1,
                    "/fixture/project",
                    vec!["title", "id-КЭШ [a].", "preview", "split"]
                ),
                (1, "/fixture/КЭШ [A].", vec!["cwd"]),
                (4, "", vec!["recent"]),
            ]
        );
    }

    #[test]
    fn sort_orders_apply_within_groups() {
        let mut a = chat("a", "gui", "");
        a.title = "Beta".into();
        a.started_at = 200.0;
        a.last_active = 250.0;

        let mut b = chat("b", "gui", "");
        b.title = "alpha".into();
        b.started_at = 100.0;
        b.last_active = 500.0;
        b.unread = true;

        let mut c = chat("c", "gui", "");
        c.title = "Gamma".into();
        c.started_at = 300.0;
        c.last_active = 150.0;
        c.running = true;

        let sessions = [a, b, c];
        let ids_for = |sort| {
            let groups = session_groups(
                &sessions,
                true,
                false,
                None,
                None,
                "",
                sort,
                &BTreeMap::new(),
            );
            groups
                .get(&(4, String::new()))
                .unwrap()
                .iter()
                .map(|s| s.stored_id.as_str())
                .collect::<Vec<_>>()
        };

        assert_eq!(ids_for(SidebarSort::Recent), vec!["a", "b", "c"]);
        assert_eq!(ids_for(SidebarSort::Created), vec!["c", "a", "b"]);
        assert_eq!(ids_for(SidebarSort::Status), vec!["c", "b", "a"]);
        assert_eq!(ids_for(SidebarSort::Title), vec!["b", "a", "c"]);
    }

    #[test]
    fn todo_progress_by_stored_id_maps_active_and_completed_lists() {
        use crate::state::SessionState;
        use crate::todos::{TodoItem, TodoList, TodoStatus};

        let mut live = HashMap::new();
        live.insert(
            "l1".into(),
            SessionState {
                live_id: "l1".into(),
                stored_id: "s1".into(),
                todos: TodoList {
                    items: vec![
                        TodoItem {
                            id: "1".into(),
                            content: "One".into(),
                            status: TodoStatus::Completed,
                            parent: None,
                        },
                        TodoItem {
                            id: "2".into(),
                            content: "Two".into(),
                            status: TodoStatus::Pending,
                            parent: None,
                        },
                    ],
                    revision: Some(1),
                },
                ..Default::default()
            },
        );
        live.insert(
            "l2".into(),
            SessionState {
                live_id: "l2".into(),
                stored_id: String::new(),
                todos: TodoList {
                    items: vec![TodoItem {
                        id: "1".into(),
                        content: "Done".into(),
                        status: TodoStatus::Completed,
                        parent: None,
                    }],
                    revision: Some(1),
                },
                ..Default::default()
            },
        );
        live.insert("l3".into(), SessionState::default());

        let mapped = todo_progress_by_stored_id(&live);
        assert_eq!(mapped.get("s1").map(String::as_str), Some("1/2"));
        assert_eq!(mapped.get("l2").map(String::as_str), Some("1/1"));
        assert_eq!(mapped.len(), 2);
    }

    #[test]
    fn welcome_hints_use_localized_modifier_names() {
        assert!(welcome_hints(Lang::Ru).contains("Ctrl+K"));
        assert!(welcome_hints(Lang::Ru).contains("F1"));
        assert!(welcome_hints(Lang::En).contains("Ctrl+K"));
        assert!(welcome_hints(Lang::En).contains("F1"));
        assert!(welcome_hints(Lang::De).contains("Strg+K"));
        assert!(welcome_hints(Lang::De).contains("F1"));
    }

    #[test]
    fn resolve_session_dot_states_enforces_priority_and_status_sort() {
        use crate::prompts::{Key, Kind, Prompt};
        use crate::state::SessionState;

        let mut needs_input = chat("needs", "gui", "");
        needs_input.unread = true;
        let working = chat("work", "gui", "");
        let mut stale_running = chat("stale", "gui", "");
        stale_running.running = true;
        stale_running.unread = true;
        let bg_unread = chat("bg", "gui", "");
        let active_bg = chat("active-bg", "gui", "");
        let mut active_server_unread = chat("active-unread", "gui", "");
        active_server_unread.unread = true;

        let sessions = [
            needs_input,
            working,
            stale_running,
            bg_unread,
            active_bg,
            active_server_unread,
        ];
        let mut live = HashMap::new();
        live.insert(
            "needs".into(),
            SessionState {
                live_id: "needs".into(),
                stored_id: "needs".into(),
                is_generating: true,
                prompts: vec![Prompt {
                    key: Key {
                        session: "needs".into(),
                        generation: Some(1),
                        id: "p1".into(),
                        rpc: None,
                    },
                    kind: Kind::Clarify {
                        questions: vec![],
                        locked: serde_json::Value::Null,
                    },
                    busy: false,
                    error: None,
                }],
                ..Default::default()
            },
        );
        live.insert(
            "work".into(),
            SessionState {
                live_id: "work".into(),
                stored_id: "work".into(),
                is_generating: true,
                ..Default::default()
            },
        );
        live.insert(
            "stale".into(),
            SessionState {
                live_id: "stale".into(),
                stored_id: "stale".into(),
                is_generating: false,
                ..Default::default()
            },
        );

        let mut unread_finished = HashSet::new();
        unread_finished.insert("bg".into());
        unread_finished.insert("active-bg".into());

        let states =
            resolve_session_dot_states(&sessions, &live, &unread_finished, Some("active-bg"));
        assert_eq!(states.get("needs"), Some(&SessionDotState::NeedsInput));
        assert_eq!(states.get("work"), Some(&SessionDotState::Working));
        // Live idle overrides stale summary.running; unread still applies.
        assert_eq!(states.get("stale"), Some(&SessionDotState::Unread));
        assert_eq!(states.get("bg"), Some(&SessionDotState::Unread));
        assert_eq!(states.get("active-bg"), Some(&SessionDotState::Idle));

        let active_server =
            resolve_session_dot_states(&sessions, &live, &unread_finished, Some("active-unread"));
        assert_eq!(
            active_server.get("active-unread"),
            Some(&SessionDotState::Unread)
        );

        let groups = session_groups(
            &sessions[..4],
            true,
            false,
            None,
            None,
            "",
            SidebarSort::Status,
            &states,
        );
        let ordered: Vec<&str> = groups
            .get(&(4, String::new()))
            .unwrap()
            .iter()
            .map(|s| s.stored_id.as_str())
            .collect();
        assert_eq!(ordered[0], "needs");
        assert_eq!(ordered[1], "work");
    }

    #[test]
    fn unread_chat_count_excludes_cron_archived_and_non_unread_states() {
        let mut unread = chat("u1", "gui", "");
        unread.unread = true;
        let mut cron_unread = chat("c1", "cron", "");
        cron_unread.unread = true;
        let mut archived_unread = chat("a1", "gui", "");
        archived_unread.unread = true;
        archived_unread.archived = true;
        let working = chat("w1", "gui", "");
        let needs = chat("n1", "gui", "");
        let idle = chat("i1", "gui", "");

        let sessions = [unread, cron_unread, archived_unread, working, needs, idle];
        let mut states = BTreeMap::new();
        states.insert("u1".into(), SessionDotState::Unread);
        states.insert("c1".into(), SessionDotState::Unread);
        states.insert("a1".into(), SessionDotState::Unread);
        states.insert("w1".into(), SessionDotState::Working);
        states.insert("n1".into(), SessionDotState::NeedsInput);
        states.insert("i1".into(), SessionDotState::Idle);

        assert_eq!(unread_chat_count(&sessions, &states), 1);
    }
}
