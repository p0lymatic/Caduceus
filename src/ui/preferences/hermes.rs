use super::*;
use crate::{
    desktop_api::{
        settings::{
            fields::{HermesKind, HERMES_SPECS},
            Edit, Refresh, Settings,
        },
        Api,
    },
    i18n::ResolvedLang as Lang,
};
use gtk4::glib;
use serde_json::{json, Value};

type State = Rc<RefCell<AppState>>;
type Sender = async_channel::Sender<UiCommand>;

fn current(st: &AppState) -> Option<&Api> {
    st.desktop_api.as_ref().filter(|api| {
        st.connection == ConnectionStatus::Connected && api.matches_settings(&st.config)
    })
}

pub fn connection_changed(state: &State) {
    if current(&state.borrow()).is_some() {
        refresh(state);
    } else {
        state.borrow_mut().hermes_settings = Settings::Disconnected;
        notify_hermes_config_loaded();
    }
}

fn refresh(state: &State) {
    let Some(api) = current(&state.borrow()).cloned() else {
        return;
    };
    {
        let mut st = state.borrow_mut();
        match &mut st.hermes_settings {
            Settings::Loading => return,
            Settings::Ready {
                saving, refresh, ..
            } => {
                if !saving.is_empty() || *refresh == Refresh::Updating {
                    return;
                }
                *refresh = Refresh::Updating;
            }
            _ => st.hermes_settings = Settings::Loading,
        }
    }
    notify_hermes_config_loaded();
    let weak = Rc::downgrade(state);
    glib::spawn_future_local(async move {
        let result = api.load_settings().await;
        let Some(state) = weak.upgrade() else { return };
        {
            let mut st = state.borrow_mut();
            if !current(&st).is_some_and(|a| a.same_connection(&api) && a.profile == api.profile) {
                return;
            }
            if let Some(values) = result {
                st.hermes_settings = Settings::Ready {
                    values,
                    refresh: Refresh::Idle,
                    saving: Default::default(),
                    failed: None,
                };
            } else if let Settings::Ready { refresh, .. } = &mut st.hermes_settings {
                // A failed manual reload must not destroy the last good view or
                // unsaved entry text. The snapshot is read-only until retried.
                *refresh = Refresh::Stale;
            } else {
                st.hermes_settings = Settings::Failed;
            }
        }
        notify_hermes_config_loaded();
    });
}

#[derive(Clone)]
struct Form {
    state: State,
    tx: Sender,
    syncing: Rc<Cell<bool>>,
    lang: Lang,
}

impl Form {
    fn save(&self, key: &'static str, value: Value) {
        self.submit(Edit::Field(key, value), || {});
    }

    fn submit(&self, edit: Edit, applied: impl FnOnce() + 'static) {
        if self.syncing.get() {
            return;
        }
        let key = edit.key();
        let api = {
            let mut st = self.state.borrow_mut();
            let Some(api) = current(&st).cloned() else {
                return;
            };
            let Settings::Ready {
                values,
                saving,
                refresh: Refresh::Idle,
                ..
            } = &mut st.hermes_settings
            else {
                return;
            };
            if matches!(&edit, Edit::Field(_, v) if values.get(key) == Some(v)) {
                applied();
                return;
            }
            if !saving.insert(key) {
                return;
            }
            api
        };
        notify_hermes_config_loaded();
        let state = Rc::downgrade(&self.state);
        let tx = self.tx.clone();
        glib::spawn_future_local(async move {
            let result = api.save_setting(edit).await;
            let Some(state) = state.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                if !current(&st)
                    .is_some_and(|a| a.same_connection(&api) && a.profile == api.profile)
                {
                    return;
                }
                let Settings::Ready {
                    values,
                    saving,
                    failed,
                    ..
                } = &mut st.hermes_settings
                else {
                    return;
                };
                saving.remove(key);
                if let Ok(changes) = result {
                    values.extend(changes);
                    applied();
                    if *failed == Some(key) {
                        *failed = None;
                    }
                    if key == "model" {
                        let _ = tx.try_send(UiCommand::FetchModels);
                    }
                } else {
                    *failed = Some(key);
                }
            }
            notify_hermes_config_loaded();
        });
    }

    fn entry(&self, key: &'static str, title: &str, description: &str, numeric: bool) -> Field {
        let paired = matches!(key, "provider" | "model");
        let row = adw::EntryRow::builder()
            .title(title)
            .show_apply_button(!paired)
            .build();
        if !description.is_empty() {
            row.set_tooltip_text(Some(description));
        }
        let default = gtk4::Label::builder()
            .label(self.lang.t("По умолчанию", "Default", "Standard"))
            .css_classes(["dim-label"])
            .build();
        row.add_suffix(&default);
        let dirty = Rc::new(Cell::new(false));
        let changed = dirty.clone();
        let syncing = self.syncing.clone();
        row.connect_changed(move |row| {
            default.set_visible(row.text().is_empty());
            if !syncing.get() {
                changed.set(true);
                row.remove_css_class("error");
            }
        });
        let f = self.clone();
        let applied = dirty.clone();
        row.connect_apply(move |row| {
            if paired || f.syncing.get() {
                return;
            }
            let text = row.text();
            let text = text.trim();
            if text.is_empty() {
                return;
            }
            let value = if numeric {
                let Some(v) = parse_number(text) else {
                    row.add_css_class("error");
                    return;
                };
                v
            } else {
                json!(text)
            };
            let dirty = applied.clone();
            f.submit(Edit::Field(key, value), move || dirty.set(false));
        });
        Field {
            key,
            kind: Control::Entry(row, dirty),
        }
    }

    fn bind_assignment(
        &self,
        group: &adw::PreferencesGroup,
        provider: &Field,
        model: &Field,
    ) -> Rc<dyn Fn()> {
        let (Control::Entry(provider, p_dirty), Control::Entry(model, m_dirty)) =
            (&provider.kind, &model.kind)
        else {
            unreachable!()
        };
        let apply = gtk4::Button::builder()
            .label(self.lang.t(
                "Сохранить провайдера и модель",
                "Save provider and model",
                "Anbieter und Modell speichern",
            ))
            .css_classes(["flat"])
            .build();
        group.set_header_suffix(Some(&apply));
        let form = self.clone();
        let dirty = (p_dirty.clone(), m_dirty.clone());
        let rows = (provider.clone(), model.clone());
        apply.connect_clicked(move |_| {
            let edit = Edit::Model {
                provider: rows.0.text().trim().to_owned(),
                model: rows.1.text().trim().to_owned(),
            };
            let dirty = dirty.clone();
            form.submit(edit, move || {
                dirty.0.set(false);
                dirty.1.set(false);
            });
        });
        let state = self.state.clone();
        let sync = {
            let apply = apply.downgrade();
            let provider = provider.downgrade();
            let model = model.downgrade();
            Rc::new(move || {
                let (Some(button), Some(p), Some(m)) =
                    (apply.upgrade(), provider.upgrade(), model.upgrade())
                else {
                    return;
                };
                let st = state.borrow();
                let Settings::Ready { values, saving, .. } = &st.hermes_settings else {
                    button.set_visible(false);
                    return;
                };
                let p = p.text();
                let m = m.text();
                let saved = |key| values.get(key).and_then(Value::as_str).unwrap_or_default();
                button.set_visible(p.trim() != saved("provider") || m.trim() != saved("model"));
                button.set_sensitive(
                    !saving.contains("model") && !p.trim().is_empty() && !m.trim().is_empty(),
                );
            })
        };
        for row in [provider, model] {
            let sync = sync.clone();
            row.connect_changed(move |_| sync());
        }
        sync
    }

    fn toggle(&self, key: &'static str, title: &str, desc: &str) -> Field {
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(desc)
            .build();
        let f = self.clone();
        row.connect_active_notify(move |r| f.save(key, json!(r.is_active())));
        Field {
            key,
            kind: Control::Toggle(row),
        }
    }

    fn choice(
        &self,
        key: &'static str,
        title: &str,
        desc: &str,
        values: &'static [&'static str],
        labels: &[&str],
    ) -> Field {
        let row = adw::ComboRow::builder()
            .title(title)
            .subtitle(desc)
            .model(&gtk4::StringList::new(labels))
            .build();
        let f = self.clone();
        row.connect_selected_notify(move |r| {
            if let Some(v) = values.get(r.selected() as usize) {
                f.save(key, json!(v));
            }
        });
        Field {
            key,
            kind: Control::Choice(row, values),
        }
    }
}

fn parse_number(s: &str) -> Option<Value> {
    s.parse::<i64>().ok().map(|n| json!(n)).or_else(|| {
        s.replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| json!(n))
    })
}

struct Field {
    key: &'static str,
    kind: Control,
}
enum Control {
    Entry(adw::EntryRow, Rc<Cell<bool>>),
    Toggle(adw::SwitchRow),
    Choice(adw::ComboRow, &'static [&'static str]),
}

impl Field {
    fn row(&self) -> &adw::PreferencesRow {
        match &self.kind {
            Control::Entry(r, _) => r.upcast_ref(),
            Control::Toggle(r) => r.upcast_ref(),
            Control::Choice(r, _) => r.upcast_ref(),
        }
    }

    fn sync(&self, settings: &Settings, lang: Lang) {
        let r = self.row();
        let v = match settings {
            Settings::Ready {
                values,
                saving,
                failed,
                ..
            } => {
                let key = if self.key == "provider" {
                    "model"
                } else {
                    self.key
                };
                let busy = saving.contains(key);
                r.set_sensitive(!busy);
                if busy {
                    return;
                }
                if *failed == Some(key) {
                    r.add_css_class("error");
                } else {
                    r.remove_css_class("error");
                }
                values.get(self.key)
            }
            Settings::Loading => return,
            _ => None,
        };
        match &self.kind {
            Control::Entry(row, dirty) => {
                if !matches!(settings, Settings::Ready { .. }) {
                    dirty.set(false);
                }
                if !dirty.get() {
                    let text = match v {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Number(n)) => n.to_string(),
                        _ => String::new(),
                    };
                    if row.text() != text {
                        row.set_text(&text);
                    }
                }
            }
            Control::Toggle(row) => row.set_active(v.and_then(Value::as_bool).unwrap_or_default()),
            Control::Choice(row, values) => {
                let index = v
                    .and_then(Value::as_str)
                    .and_then(|s| values.iter().position(|v| *v == s));
                // AdwComboRow falls back to the first option for an invalid
                // index. Never imply the server chose it in a partial reply.
                let list = row.model().and_downcast::<gtk4::StringList>().unwrap();
                let end = values.len() as u32;
                if let Some(index) = index {
                    row.set_selected(index as u32);
                    if list.n_items() > end {
                        list.remove(end);
                    }
                } else {
                    if list.n_items() == end {
                        list.append(lang.t("По умолчанию", "Default", "Standard"));
                    }
                    row.set_selected(end);
                }
            }
        }
    }
}

pub(super) fn page(state: &State, tx: &Sender, l: Lang) -> (adw::PreferencesPage, Rc<dyn Fn()>) {
    let page = adw::PreferencesPage::builder()
        .name("hermes")
        .title("Hermes")
        .icon_name("emblem-system-symbolic")
        .build();
    let form = Form {
        state: state.clone(),
        tx: tx.clone(),
        syncing: Default::default(),
        lang: l,
    };
    let status = adw::PreferencesGroup::new();
    let info = adw::ActionRow::builder().use_markup(false).build();
    let reload = gtk4::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(l.t(
            "Обновить настройки",
            "Reload settings",
            "Einstellungen neu laden",
        ))
        .valign(gtk4::Align::Center)
        .css_classes(["flat"])
        .build();
    let s = state.clone();
    reload.connect_clicked(move |_| refresh(&s));
    info.add_suffix(&reload);
    let spinner = gtk4::Spinner::new();
    info.add_suffix(&spinner);
    status.add(&info);
    page.add(&status);

    let agent = adw::PreferencesGroup::builder()
        .title(tr(l, "agent"))
        .build();
    page.add(&agent);
    let provider = form.entry("provider", tr(l, "provider"), "", false);
    let model = form.entry("model", tr(l, "model"), "", false);
    let sync_model_action = form.bind_assignment(&agent, &provider, &model);
    let labels = |keys: &[&str]| keys.iter().map(|k| tr(l, k)).collect::<Vec<_>>();
    let mut fields = vec![
        provider,
        model,
        form.choice(
            "reasoning",
            tr(l, "reasoning_effort"),
            "",
            &["none", "minimal", "low", "medium", "high", "xhigh", "max"],
            &labels(&[
                "effort_none",
                "effort_minimal",
                "effort_low",
                "effort_medium",
                "effort_high",
                "effort_xhigh",
                "effort_max",
            ]),
        ),
        form.choice(
            "approval_mode",
            tr(l, "approval_mode"),
            "",
            &["manual", "smart", "yolo"],
            &labels(&["approval_manual", "approval_smart", "approval_auto"]),
        ),
        form.toggle("fast", tr(l, "priority_inference"), ""),
        form.choice(
            "thinking_mode",
            tr(l, "thinking_mode"),
            "",
            &["collapsed", "truncated", "full"],
            &labels(&["thinking_collapsed", "thinking_truncated", "thinking_full"]),
        ),
        form.entry("cwd", tr(l, "working_dir"), "", false),
    ];
    for field in &fields {
        agent.add(field.row());
    }
    let mut groups = vec![agent];
    let mut previous = "";
    for spec in HERMES_SPECS {
        if spec.group != previous {
            let group = adw::PreferencesGroup::builder()
                .title(tr(l, spec.group))
                .build();
            page.add(&group);
            groups.push(group);
            previous = spec.group;
        }
        let (title, desc) = hermes_setting(l, spec.key).unwrap_or((spec.key, ""));
        let field = match spec.kind {
            HermesKind::Bool => form.toggle(spec.key, title, desc),
            HermesKind::Number => form.entry(spec.key, title, desc, true),
            HermesKind::Choice => {
                let labels = spec
                    .choices
                    .iter()
                    .map(|v| tr(l, &format!("choice_{v}")))
                    .collect::<Vec<_>>();
                form.choice(spec.key, title, desc, spec.choices, &labels)
            }
        };
        groups.last().unwrap().add(field.row());
        fields.push(field);
    }
    let sync = Rc::new(move || {
        let st = form.state.borrow();
        form.syncing.set(true);
        let loading = matches!(
            st.hermes_settings,
            Settings::Loading
                | Settings::Ready {
                    refresh: Refresh::Updating,
                    ..
                }
        ) || (st.connection == ConnectionStatus::Connecting
            && st.config.active_instance().kind == AgentKind::Hermes);
        let ready = matches!(st.hermes_settings, Settings::Ready { .. });
        spinner.set_spinning(loading);
        spinner.set_visible(loading);
        reload.set_visible(!loading && current(&st).is_some());
        reload.set_sensitive(
            !matches!(&st.hermes_settings, Settings::Ready{saving,..} if !saving.is_empty()),
        );
        let title = match &st.hermes_settings {
            Settings::Disconnected if loading => l.t(
                "Подключаемся к Hermes…",
                "Connecting to Hermes…",
                "Verbindung zu Hermes wird hergestellt…",
            ),
            Settings::Disconnected => l.t(
                "Нет подключения к Hermes",
                "Not connected to Hermes",
                "Keine Verbindung zu Hermes",
            ),
            Settings::Loading
            | Settings::Ready {
                refresh: Refresh::Updating,
                ..
            } => l.t(
                "Загружаем настройки…",
                "Loading settings…",
                "Einstellungen werden geladen…",
            ),
            Settings::Ready {
                refresh: Refresh::Stale,
                ..
            } => l.t(
                "Не удалось обновить настройки. Показаны предыдущие значения.",
                "Couldn’t refresh settings. Showing previous values.",
                "Aktualisierung fehlgeschlagen. Die bisherigen Werte werden angezeigt.",
            ),
            Settings::Failed => l.t(
                "Не удалось загрузить настройки",
                "Couldn’t load settings",
                "Einstellungen konnten nicht geladen werden",
            ),
            Settings::Ready {
                failed: Some(_), ..
            } => l.t(
                "Не удалось сохранить изменение",
                "Couldn’t save the change",
                "Änderung konnte nicht gespeichert werden",
            ),
            Settings::Ready { .. } => l.t(
                "Настройки профиля",
                "Profile settings",
                "Profileinstellungen",
            ),
        };
        info.set_title(title);
        info.set_subtitle(current(&st).map_or("", |api| &api.profile));
        for group in &groups {
            group.set_visible(ready);
            group.set_sensitive(matches!(
                st.hermes_settings,
                Settings::Ready {
                    refresh: Refresh::Idle,
                    ..
                }
            ));
        }
        for field in &fields {
            field.sync(&st.hermes_settings, l);
        }
        sync_model_action();
        form.syncing.set(false);
    });
    (page, sync)
}

#[cfg(test)]
mod tests;
