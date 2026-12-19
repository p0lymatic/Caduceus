use super::*;
use crate::{i18n::ResolvedLang as Lang, state::SessionSummary};
use std::collections::BTreeMap;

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

/// Project the ordinary sidebar from its already loaded session rows.
/// The caller uses the same normalized query for the render key and fold state.
fn session_groups<'a>(
    sessions: &'a [SessionSummary],
    desktop: bool,
    group_projects: bool,
    pins: Option<&[String]>,
    active: Option<&str>,
    query: &str,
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
    groups
}

impl MainWindow {
    pub fn refresh_sessions(&self) {
        self.refresh_quick_switch();
        let st = self.state().borrow();
        let l = self.lang();
        let desktop = st.config.appearance.ui_style != "classic";
        let backend = &st.config.hermes;
        let pins = backend.pins.get(&backend.active_instance_id);
        let collapsed = backend.collapsed_groups.get(&backend.active_instance_id);
        let query = self.inner.search_entry.text().trim().to_lowercase();
        let active = st
            .main_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id))
            .map(|s| &s.stored_id);
        let sig = format!(
            "{l:?}{desktop}{:?}{:?}{pins:?}{collapsed:?}{active:?}{query}{:?}",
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
                toggle.set_tooltip_text(Some(if path.is_empty() { name } else { &path }));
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
                let row = self.session_row(l, sess, desktop, idx == 0);
                list.append(&row);
                if active == Some(&sess.stored_id) {
                    list.select_row(Some(&row))
                }
            }
        }
    }

    fn session_row(
        &self,
        l: Lang,
        s: &SessionSummary,
        desktop: bool,
        pinned: bool,
    ) -> gtk4::ListBoxRow {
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
            if s.running {
                dot.add_css_class("running")
            } else if s.unread {
                dot.add_css_class("unread")
            }
            top.append(&dot);
        } else if pinned {
            top.append(&gtk4::Image::from_icon_name("starred-symbolic"))
        }
        let label = gtk4::Label::builder()
            .label(title)
            .xalign(0.)
            .hexpand(true)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["session-title"])
            .build();
        if s.unread {
            label.add_css_class("unread")
        }
        if s.title.is_empty() {
            label.add_css_class("dim-label")
        }
        top.append(&label);
        if desktop {
            let time = if time.is_empty() {
                String::new()
            } else {
                format!("\n{time}")
            };
            let detail = if s.cwd.is_empty() {
                String::new()
            } else {
                format!("\n{}", s.cwd)
            };
            row.set_tooltip_text(Some(&format!("{title}{time}{detail}")));
            if !s.parent_id.is_empty() {
                top.append(&gtk4::Image::from_icon_name("go-next-symbolic"))
            }
            row.set_child(Some(&top));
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
        if s.running {
            description.push(l.t("Идёт ответ", "Running", "Läuft"));
        }
        if s.unread {
            description.push(l.t("Не прочитан", "Unread", "Ungelesen"));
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
/// Fit the display lettering to the chat column without giving a narrow window
/// a minimum width equal to the heading's unscaled text.
pub(super) fn welcome(l: Lang) -> adw::Clamp {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .valign(gtk4::Align::Center)
        .vexpand(true)
        .build();
    col.append(&crate::ui::wordmark::lettering());
    col.append(&gtk4::Label::builder().label(l.t(
        "Опишите задачу своими словами. Я подберу инструменты, объясню план и уточню детали перед важными шагами.",
        "Describe the task in your own words. I’ll pick the right tools, explain my plan, and check in before risky steps.",
        "Beschreibe deine Aufgabe. Ich wähle passende Werkzeuge, erkläre meinen Plan und frage vor kritischen Schritten nach.",
    )).wrap(true).justify(gtk4::Justification::Center).css_classes(["hermes-intro"]).build());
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
            let groups = session_groups(&sessions, false, group_projects, Some(&pins), None, "");
            assert_eq!(
                layout(&groups),
                [
                    (0, "", vec!["local-pin"]),
                    (4, "", vec!["newest", "project", "scheduled", "messaging"]),
                ]
            );
        }
        assert!(session_groups(&[], false, true, None, None, "").is_empty());
        assert_eq!(
            layout(&session_groups(&[], true, true, None, None, "")),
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
            layout(&session_groups(&sessions, true, true, None, None, query)),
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
            layout(&session_groups(&sessions, false, true, None, None, query)),
            [(4, "", vec!["title", "id-КЭШ [a].", "preview", "cwd"])]
        );
        assert!(session_groups(&sessions, true, true, None, None, "кэш a").is_empty());
        assert_eq!(
            layout(&session_groups(&sessions, true, true, None, None, "")),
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
}
