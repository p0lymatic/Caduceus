use super::*;
use crate::{i18n::ResolvedLang as Lang, state::SessionSummary};
use std::collections::BTreeMap;

impl MainWindow {
    pub fn refresh_sessions(&self) {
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
        let mut groups = BTreeMap::<(u8, String), Vec<&SessionSummary>>::new();
        if desktop {
            groups.entry((0, String::new())).or_default();
        }
        for sess in &st.sessions {
            if sess.archived {
                continue;
            }
            if !query.is_empty()
                && ![&sess.title, &sess.stored_id, &sess.preview, &sess.cwd]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&query))
            {
                continue;
            }
            if sess.title.is_empty()
                && sess.preview.trim().is_empty()
                && sess.message_count == 0
                && active != Some(&sess.stored_id)
            {
                continue;
            }
            let pinned = sess.pinned || pins.is_some_and(|ids| ids.contains(&sess.stored_id));
            let (idx, group) = if pinned {
                (0, "")
            } else if !desktop {
                (4, "")
            } else if backend.group_projects && !sess.cwd.is_empty() {
                (1, sess.cwd.as_str())
            } else if sess.source == "cron" {
                (2, "")
            } else if matches!(
                sess.source.as_str(),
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
            ) {
                (3, "")
            } else {
                (4, "")
            };
            groups.entry((idx, group.into())).or_default().push(sess);
        }
        if desktop {
            groups.entry((4, String::new())).or_default();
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

/// Fit the display lettering to the chat column without giving a narrow window
/// a minimum width equal to the heading's unscaled text.
pub(super) fn welcome(l: Lang) -> adw::Clamp {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .valign(gtk4::Align::Center)
        .vexpand(true)
        .build();
    let wordmark = gtk4::DrawingArea::builder()
        .content_height(74)
        .hexpand(true)
        .css_classes(["hermes-wordmark"])
        .accessible_role(gtk4::AccessibleRole::Heading)
        .build();
    wordmark.update_property(&[gtk4::accessible::Property::Label("Hermes Agent")]);
    wordmark.set_draw_func(|area, cr, width, height| {
        use gtk4::cairo::{FontSlant, FontWeight};
        let color = area.color();
        cr.set_source_rgba(
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
            1.,
        );
        cr.select_font_face("Nimbus Roman", FontSlant::Normal, FontWeight::Bold);
        cr.set_font_size(80.);
        let Ok(bounds) = cr.text_extents("HERMES AGENT") else {
            return;
        };
        let scale = (width as f64 * 0.9 / bounds.width()).min(0.94);
        if scale <= 0. {
            return;
        }
        cr.translate(width as f64 / 2., height as f64 / 2.);
        cr.scale(scale, scale * 1.15);
        cr.move_to(
            -bounds.x_bearing() - bounds.width() / 2.,
            -bounds.y_bearing() - bounds.height() / 2.,
        );
        let _ = cr.show_text("HERMES AGENT");
    });
    col.append(&wordmark);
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
