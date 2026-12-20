use super::*;
use crate::{desktop_api::Api, state::SessionSummary};
use serde_json::{json, Value};

struct Menu {
    popup: gtk4::Popover,
    body: gtk4::Box,
}
impl Menu {
    fn new(anchor: &impl IsA<gtk4::Widget>, point: Option<(f64, f64)>) -> Self {
        let popup = gtk4::Popover::new();
        popup.set_parent(anchor);
        popup.set_has_arrow(false);
        popup.set_halign(gtk4::Align::Start);
        if let Some((x, y)) = point {
            popup.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)))
        }
        popup.connect_closed(|p| p.unparent());
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        body.add_css_class("session-menu");
        Self { popup, body }
    }
    fn add(&self, icon: &str, title: &str, handler: impl Fn() + 'static) {
        let (btn, lab) = desktop::labeled_button(icon, title);
        lab.set_xalign(0.);
        lab.set_hexpand(true);
        if icon == "user-trash-symbolic" {
            btn.add_css_class("destructive-action")
        }
        let weak = self.popup.downgrade();
        btn.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.popdown()
            }
            handler();
        });
        self.body.append(&btn)
    }
    fn divider(&self) {
        self.body
            .append(&gtk4::Separator::new(gtk4::Orientation::Horizontal))
    }
}

impl MainWindow {
    /// The previous conversation stays readable while a slow history request
    /// runs. Its draft may not be submitted accidentally to that old chat.
    pub(in crate::ui) fn request_history(&self, id: &str) -> bool {
        self.request_history_with(id, None)
    }

    fn request_history_with(
        &self,
        id: &str,
        guard: Option<crate::desktop_api::sessions::ResumeGuard>,
    ) -> bool {
        if id.is_empty() || self.state().borrow().connection != ConnectionStatus::Connected {
            return false;
        }
        let owned_only = guard.is_some();
        let selection = self.inner.opening_serial.get().wrapping_add(1);
        if self
            .inner
            .ui_tx
            .try_send(UiCommand::ResumeSession {
                selection,
                stored_id: id.into(),
                for_spotlight: false,
                guard: guard.clone(),
            })
            .is_err()
        {
            return false;
        }
        if let Some(previous) = self.inner.opening_guard.replace(guard) {
            previous.retire();
        }
        self.inner.opening_serial.set(selection);
        self.inner.opening.set(Some(selection));
        self.sync_chat_find();
        self.refresh_saved_history();
        self.refresh_first_submit();
        self.refresh_model_selector();
        let st = self.state().borrow();
        let name = st
            .sessions
            .iter()
            .find(|r| r.stored_id == id)
            .map(|r| r.title.as_str())
            .filter(|s| !s.is_empty());
        let l = self.lang();
        let label = if owned_only {
            super::quick_switch::display_title(name.unwrap_or_default(), l)
        } else {
            name.unwrap_or(id).into()
        };
        self.inner.opening_banner.set_title(&format!(
            "{}: {label}",
            l.t("Открываю чат", "Opening chat", "Chat wird geöffnet")
        ));
        drop(st);
        self.inner.opening_banner.set_revealed(true);
        self.inner.input_view.set_editable(false);
        self.inner.add_menu_btn.set_sensitive(false);
        self.refresh_workspace();
        self.update_send_button(self.is_current_generating());
        true
    }

    pub(in crate::ui) fn finish_opening(&self, selection: u64) -> bool {
        if self.inner.opening.get() != Some(selection) {
            return false;
        }
        self.cancel_opening();
        true
    }

    pub(in crate::ui) fn cancel_opening(&self) {
        if let Some(guard) = self.inner.opening_guard.take() {
            guard.retire();
        }
        if self.inner.opening.take().is_none() {
            return;
        }
        self.inner.opening_banner.set_revealed(false);
        self.sync_chat_find();
        self.refresh_saved_history();
        self.refresh_first_submit();
        self.refresh_model_selector();
        self.inner.input_view.set_editable(true);
        self.inner.add_menu_btn.set_sensitive(true);
        self.refresh_workspace();
        self.update_send_button(self.is_current_generating());
    }

    pub(super) fn select_history(&self, stored: &str) {
        let _ = self.select_history_with(stored, None);
    }

    pub(super) fn select_history_with(
        &self,
        stored: &str,
        scoped: Option<crate::desktop_api::sessions::ChatRoute>,
    ) -> bool {
        if stored.is_empty() {
            return false;
        }
        let owned_only = scoped.is_some();
        let cached = {
            let s = self.state().borrow();
            if let Some(route) = &scoped {
                if self.inner.opening.get().is_some()
                    || self.first_submit_pending()
                    || !s
                        .desktop_api
                        .as_ref()
                        .is_some_and(|a| route.matches(a, &s.config))
                {
                    return false;
                }
            }
            let mut candidates = s.live_sessions.values().filter(|c| {
                c.stored_id == stored
                    && scoped.as_ref().is_none_or(|route| {
                        c.stream_loss.is_none()
                            && c.model_connection
                                .as_ref()
                                .is_some_and(|p| p.matches(&route.api))
                    })
            });
            let one = candidates.next();
            if scoped.is_some() && candidates.next().is_some() {
                None // Let the exact existing stored-id resume resolve ambiguous live entries.
            } else {
                one.map(|c| c.live_id.clone())
            }
        };
        let switches_cached = cached
            .as_ref()
            .is_some_and(|id| self.active_id().as_ref() != Some(id));
        if switches_cached {
            self.remember_cached_reading();
        }
        if scoped.is_none() {
            self.return_to_chat();
        }
        let opened = if let Some(lid) = cached {
            if owned_only {
                self.return_to_chat();
            }
            self.cancel_opening();
            {
                let mut st = self.state().borrow_mut();
                st.main_session_id = Some(lid);
                st.unread_finished.remove(stored);
            }
            if switches_cached {
                self.prepare_cached_reading();
            }
            self.refresh_sessions();
            self.refresh_chat();
            self.refresh_model_selector();
            true
        } else {
            let guard = scoped.map(crate::desktop_api::sessions::ResumeGuard::new);
            let accepted = self.request_history_with(stored, guard);
            if accepted && owned_only {
                self.return_to_chat();
            }
            accepted
        };
        if self.inner.shell.is_collapsed() && (opened || !owned_only) {
            self.inner.shell.set_show_sidebar(false)
        }
        opened
    }

    pub(super) fn active_menu(&self, button: &gtk4::Button) {
        let s = self.state().borrow();
        let chat = s
            .main_session_id
            .as_ref()
            .and_then(|id| s.live_sessions.get(id));
        let target = chat.map(|c| {
            s.sessions
                .iter()
                .find(|row| row.stored_id == c.stored_id)
                .cloned()
                .unwrap_or_else(|| SessionSummary {
                    stored_id: c.stored_id.clone(),
                    title: c.title.clone(),
                    ..Default::default()
                })
        });
        drop(s);
        self.session_menu(button, None, target);
    }
    pub(super) fn session_menu(
        &self,
        anchor: &impl IsA<gtk4::Widget>,
        point: Option<(f64, f64)>,
        target: Option<SessionSummary>,
    ) {
        let l = self.lang();
        let menu = Menu::new(anchor, point);
        if point.is_none() {
            let btn = self.inner.new_session_btn.downgrade();
            menu.add("list-add-symbolic", tr(l, "new_session"), move || {
                if let Some(b) = btn.upgrade() {
                    b.emit_clicked()
                }
            });
            for route in [
                desktop::Route::History,
                desktop::Route::Projects,
                desktop::Route::Import,
            ] {
                let mw = self.clone();
                menu.add(route.icon(), route.label(l), move || route.open(&mw))
            }
        }
        if let Some(chat) = target {
            if point.is_none() {
                menu.divider()
            }
            let id = chat.stored_id.as_str();
            let pinned = chat.pinned || self.is_pinned(id);
            let mw = self.clone();
            let sid = id.to_string();
            menu.add(
                if pinned {
                    "non-starred-symbolic"
                } else {
                    "starred-symbolic"
                },
                tr(l, if pinned { "unpin_chat" } else { "pin_chat" }),
                move || mw.pin_chat(&sid, !pinned),
            );
            let mw = self.clone();
            let sid = id.to_string();
            let title = chat.title.clone();
            menu.add("document-edit-symbolic", tr(l, "rename"), move || {
                mw.open_rename_dialog(&sid, &title)
            });
            let mw = self.clone();
            let sid = id.to_string();
            menu.add(
                "window-new-symbolic",
                l.t(
                    "Открыть в новом окне",
                    "Open in new window",
                    "In neuem Fenster öffnen",
                ),
                move || {
                    if let Err(e) = mw.new_window(None, Some(&sid)) {
                        mw.show_error(&e)
                    }
                },
            );
            if self.api().is_some() {
                let mw = self.clone();
                let sid = id.to_string();
                menu.add(
                    "edit-copy-symbolic",
                    l.t("Создать ветку", "Branch chat", "Chat verzweigen"),
                    move || mw.edit_chat(&sid, "branch", json!({})),
                );
                let mw = self.clone();
                let sid = id.to_string();
                menu.add(
                    "folder-open-symbolic",
                    l.t(
                        "Переместить в проект",
                        "Move to project",
                        "In Projekt verschieben",
                    ),
                    move || desktop::choose_workspace(&mw, &sid),
                );
                let mw = self.clone();
                let sid = id.to_string();
                let unread = !chat.unread;
                menu.add(
                    if unread {
                        "mail-unread-symbolic"
                    } else {
                        "mail-read-symbolic"
                    },
                    if unread {
                        l.t(
                            "Отметить непрочитанным",
                            "Mark unread",
                            "Als ungelesen markieren",
                        )
                    } else {
                        l.t("Отметить прочитанным", "Mark read", "Als gelesen markieren")
                    },
                    move || mw.edit_chat(&sid, "read", json!({"unread":unread})),
                );
                let mw = self.clone();
                let sid = id.to_string();
                let archive = !chat.archived;
                menu.add(
                    "folder-symbolic",
                    if archive {
                        l.t("В архив", "Archive", "Archivieren")
                    } else {
                        l.t("Вернуть из архива", "Unarchive", "Wiederherstellen")
                    },
                    move || {
                        mw.edit_chat(
                            &sid,
                            "archive",
                            if archive {
                                json!({"archived":true,"pinned":false})
                            } else {
                                json!({"archived":false})
                            },
                        )
                    },
                );
            }
            let mw = self.clone();
            let sid = id.to_string();
            menu.add(
                "edit-copy-symbolic",
                l.t(
                    "Копировать ID чата",
                    "Copy session ID",
                    "Sitzungs-ID kopieren",
                ),
                move || mw.window.clipboard().set_text(&sid),
            );
            if point.is_none() {
                let b = self.inner.artifacts_btn.downgrade();
                menu.add(
                    "document-save-symbolic",
                    l.t("Экспорт чата", "Export chat", "Chat exportieren"),
                    move || {
                        if let Some(b) = b.upgrade() {
                            b.emit_clicked()
                        }
                    },
                );
            }
            let current_color = self.session_color(id);
            let color_row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(4)
                .margin_start(8)
                .margin_end(8)
                .margin_top(4)
                .margin_bottom(4)
                .build();
            color_row.append(
                &gtk4::Label::builder()
                    .label(l.t("Цвет", "Color", "Farbe"))
                    .css_classes(["caption", "dim-label"])
                    .margin_end(4)
                    .build(),
            );
            for color in crate::config::SESSION_COLORS {
                let swatch = gtk4::Box::builder()
                    .halign(gtk4::Align::Center)
                    .valign(gtk4::Align::Center)
                    .css_classes(["session-color-swatch", &format!("session-color-{color}")])
                    .build();
                let tip_key = format!("accent_{color}");
                let btn = gtk4::Button::builder()
                    .child(&swatch)
                    .tooltip_text(tr(l, &tip_key))
                    .css_classes(["flat", "session-color-btn"])
                    .build();
                if current_color.as_deref() == Some(color) {
                    btn.add_css_class("active");
                }
                let mw = self.clone();
                let sid = id.to_string();
                let weak = menu.popup.downgrade();
                btn.connect_clicked(move |_| {
                    if let Some(p) = weak.upgrade() {
                        p.popdown();
                    }
                    mw.set_session_color(&sid, Some(color));
                });
                color_row.append(&btn);
            }
            if current_color.is_some() {
                let clear = gtk4::Button::builder()
                    .icon_name("edit-clear-symbolic")
                    .tooltip_text(l.t("Сбросить цвет", "Clear color", "Farbe zurücksetzen"))
                    .css_classes(["flat", "session-color-btn"])
                    .build();
                let mw = self.clone();
                let sid = id.to_string();
                let weak = menu.popup.downgrade();
                clear.connect_clicked(move |_| {
                    if let Some(p) = weak.upgrade() {
                        p.popdown();
                    }
                    mw.set_session_color(&sid, None);
                });
                color_row.append(&clear);
            }
            menu.body.append(&color_row);
            menu.divider();
            let mw = self.clone();
            let sid = id.to_string();
            let title = chat.title;
            menu.add("user-trash-symbolic", tr(l, "delete"), move || {
                mw.delete_chat(&sid, &title)
            });
        }
        let scroll = gtk4::ScrolledWindow::builder()
            .child(&menu.body)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height((self.window.height() - 100).max(190))
            .min_content_width(250)
            .build();
        menu.popup.set_child(Some(&scroll));
        menu.popup.popup();
    }
    pub(super) fn session_color(&self, sid: &str) -> Option<String> {
        let st = self.state().borrow();
        let h = &st.config.hermes;
        h.session_colors
            .get(&h.active_instance_id)
            .and_then(|map| map.get(sid))
            .filter(|c| crate::config::valid_session_color(c))
            .cloned()
    }

    pub(super) fn set_session_color(&self, sid: &str, color: Option<&str>) {
        if let Some(c) = color {
            if !crate::config::valid_session_color(c) {
                return;
            }
        }
        let res = {
            let mut st = self.state().borrow_mut();
            let h = &mut st.config.hermes;
            let inst = h.active_instance_id.clone();
            if let Some(c) = color {
                h.session_colors
                    .entry(inst)
                    .or_default()
                    .insert(sid.to_string(), c.to_string());
            } else if let Some(map) = h.session_colors.get_mut(&inst) {
                map.remove(sid);
                if map.is_empty() {
                    h.session_colors.remove(&inst);
                }
            }
            st.config.save()
        };
        if let Err(e) = res {
            self.show_error(&e);
        }
        self.refresh_sessions();
    }

    pub(super) fn is_pinned(&self, sid: &str) -> bool {
        let st = self.state().borrow();
        let h = &st.config.hermes;
        h.pins
            .get(&h.active_instance_id)
            .is_some_and(|pins| pins.iter().any(|id| id == sid))
            || st.sessions.iter().any(|c| c.stored_id == sid && c.pinned)
    }
    pub(super) fn pin_chat(&self, sid: &str, pin: bool) {
        if self.api().is_some() {
            self.edit_chat(sid, "pin", json!({"pinned":pin}));
        } else {
            self.local_pin(sid, pin)
        }
    }
    fn local_pin(&self, sid: &str, pin: bool) {
        let mut st = self.state().borrow_mut();
        let h = &mut st.config.hermes;
        let pins = h.pins.entry(h.active_instance_id.clone()).or_default();
        pins.retain(|v| v != sid);
        if pin {
            pins.push(sid.to_string())
        }
        let res = st.config.save();
        drop(st);
        if let Err(e) = res {
            self.show_error(&e)
        }
        self.refresh_sessions();
    }
    pub(in crate::ui) fn edit_chat(&self, sid: &str, op: &'static str, params: Value) {
        let Some(api) = self.api() else { return };
        let sid = sid.to_string();
        let mw = self.clone();
        let focus = self.active_id();
        glib::spawn_future_local(async move {
            let result = api.edit_session(&sid, op, params.clone()).await;
            if !mw.owns(&api) {
                return;
            }
            match result {
                Err(e) => mw.show_error(&e),
                Ok(v) => {
                    if op == "branch" && mw.active_id() == focus {
                        if let Some(id) = v["branched_session_id"]
                            .as_str()
                            .or_else(|| v["child_session_id"].as_str())
                        {
                            mw.resume_from(&api, id);
                        }
                    }
                    if op == "pin" || (op == "archive" && params["archived"] == true) {
                        mw.local_pin(&sid, false);
                    }
                    if params["unread"].as_bool() == Some(false) {
                        mw.state().borrow_mut().unread_finished.remove(&sid);
                    }
                    if let Some(row) = mw
                        .state()
                        .borrow_mut()
                        .sessions
                        .iter_mut()
                        .find(|r| r.stored_id == sid)
                    {
                        if let Some(b) = params["pinned"].as_bool() {
                            row.pinned = b
                        }
                        if let Some(b) = params["archived"].as_bool() {
                            row.archived = b
                        }
                        if let Some(b) = params["unread"].as_bool() {
                            row.unread = b
                        }
                    }
                    mw.refresh_sessions();
                    mw.reload_history();
                }
            }
        });
    }
    pub(in crate::ui) fn owns(&self, api: &Api) -> bool {
        self.api()
            .is_some_and(|current| current.same_connection(api))
    }
    fn delete_chat(&self, sid: &str, title: &str) {
        let l = self.lang();
        let alert = adw::AlertDialog::new(
            Some(l.t("Удалить чат?", "Delete chat?", "Chat löschen?")),
            Some(&format!(
                "{}\n{}",
                title,
                l.t(
                    "Эту историю нельзя восстановить.",
                    "This history cannot be recovered.",
                    "Der Verlauf kann nicht wiederhergestellt werden."
                )
            )),
        );
        alert.add_responses(&[("cancel", tr(l, "cancel")), ("delete", tr(l, "delete"))]);
        alert.set_default_response(Some("cancel"));
        alert.set_close_response("cancel");
        alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let sid = sid.to_owned();
        let mw = self.clone();
        let api = self.api();
        let instance = mw.state().borrow().config.hermes.active_instance_id.clone();
        alert.connect_response(Some("delete"), move |_, _| {
            if api.as_ref().is_some_and(|api| !mw.owns(api))
                || instance != mw.state().borrow().config.hermes.active_instance_id
            {
                return;
            }
            let live_id = mw
                .state()
                .borrow()
                .live_sessions
                .values()
                .find(|s| s.stored_id == sid)
                .map(|s| s.live_id.clone());
            let _ = mw.inner.ui_tx.try_send(UiCommand::DeleteSession {
                stored_id: sid.clone(),
                live_id,
            });
        });
        alert.present(Some(&self.window));
    }
}
