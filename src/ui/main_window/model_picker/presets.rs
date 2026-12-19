use super::*;
use crate::config::models::{Preset, EFFORTS, SPEEDS};

impl MainWindow {
    pub(super) fn load_model_presets(&self) {
        if let Ok(library) = Library::load(&Library::path()) {
            self.state().borrow_mut().model_presets = library.into();
        }
    }

    pub(super) fn preset_button(&self, key: &RenderKey, choice: &Choice) -> gtk4::Button {
        let l = key.lang;
        let action = l.t(
            "Настроить модель",
            "Edit model preset",
            "Modellvorgabe bearbeiten",
        );
        let title = format!("{action} · {} · {}", choice.provider, choice.model);
        let button = gtk4::Button::builder()
            .icon_name("document-edit-symbolic")
            .css_classes(["flat", "model-preset-edit"])
            .tooltip_text(&title)
            .valign(gtk4::Align::Center)
            .build();
        button.update_property(&[gtk4::accessible::Property::Label(&title)]);
        let choice = choice.clone();
        let scope = key.scope.clone();
        let inner = Rc::downgrade(&self.inner);
        let win = self.window.downgrade();
        button.connect_clicked(move |btn| {
            let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) else {
                return;
            };
            let mw = MainWindow { inner, window };
            if !btn.is_mapped()
                || !mw
                    .inner
                    .model_picker
                    .view
                    .borrow()
                    .as_ref()
                    .is_some_and(|v| v.accepts_clicks.get() && btn.is_ancestor(&v.list))
                || Scope::new(&mw.state().borrow().config) != scope
            {
                return;
            }
            mw.close_model_popover();
            mw.edit_model_preset(scope.clone(), choice.clone());
        });
        button
    }

    fn edit_model_preset(&self, scope: Scope, choice: Choice) {
        let l = self.lang();
        let old = self
            .state()
            .borrow()
            .model_presets
            .get(&scope, &choice.provider, &choice.model)
            .cloned()
            .unwrap_or_default();
        let title = l.t("Пресет модели", "Model preset", "Modellvorgabe");
        let hint = l.t(
            "Настройки применяются при выборе модели в чате. Ускоренные режимы могут стоить дороже.",
            "Settings apply when you select this model in a chat. Faster tiers may cost more.",
            "Die Vorgaben gelten bei der Modellwahl im Chat. Schnellere Stufen können mehr kosten.",
        );
        let dialog = adw::AlertDialog::new(Some(title), Some(hint));
        dialog.add_css_class("model-preset-dialog");
        let group = adw::PreferencesGroup::new();
        let target = gtk4::Label::builder()
            .label(format!("{} · {}", choice.provider, choice.model))
            .use_markup(false)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(32)
            .css_classes(["heading"])
            .margin_bottom(12)
            .build();
        target.set_tooltip_text(Some(&target.text()));
        let alias = adw::EntryRow::builder()
            .title(l.t("Алиас", "Alias", "Alias"))
            .text(&old.alias)
            .activates_default(true)
            .build();
        group.add(&alias);
        let unchanged = l.t("Без изменений", "Unchanged", "Unverändert");
        let effort = option_row(
            l.t("Рассуждения", "Reasoning effort", "Denkaufwand"),
            &[
                unchanged,
                l.t("Выкл.", "Off", "Aus"),
                l.t("Минимальные", "Minimal", "Minimal"),
                l.t("Низкие", "Low", "Niedrig"),
                l.t("Средние", "Medium", "Mittel"),
                l.t("Высокие", "High", "Hoch"),
                l.t("Очень высокие", "Extra high", "Sehr hoch"),
                l.t("Максимум", "Max", "Maximum"),
                l.t("Ультра", "Ultra", "Ultra"),
            ],
            EFFORTS,
            &old.effort,
        );
        group.add(&effort);
        let speed = option_row(
            l.t("Скорость", "Speed", "Tempo"),
            &[
                unchanged,
                l.t("Обычная", "Normal", "Normal"),
                l.t("Быстрая", "Fast", "Schnell"),
                l.t("Ультра", "Ultrafast", "Ultraschnell"),
            ],
            SPEEDS,
            &old.speed,
        );
        group.add(&speed);
        let pin = adw::SwitchRow::builder()
            .title(l.t("Закрепить сверху", "Pin to top", "Oben anheften"))
            .active(old.pinned)
            .build();
        group.add(&pin);
        let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        content.append(&target);
        content.append(&group);
        dialog.set_extra_child(Some(&content));
        if old != Preset::default() {
            dialog.add_response("reset", l.t("Сбросить", "Reset", "Zurücksetzen"));
        }
        dialog.add_responses(&[
            ("cancel", tr(l, "cancel")),
            ("save", l.t("Сохранить", "Save", "Speichern")),
        ]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let weak = dialog.downgrade();
        alias.connect_changed(move |row| {
            let valid = Preset {
                alias: row.text().trim().into(),
                ..Default::default()
            }
            .valid();
            if let Some(dialog) = weak.upgrade() {
                dialog.set_response_enabled("save", valid);
            }
            if valid {
                row.remove_css_class("error");
            } else {
                row.add_css_class("error");
            }
        });
        let inner = Rc::downgrade(&self.inner);
        let win = self.window.downgrade();
        dialog.connect_response(None, move |_, response| {
            let preset = match response {
                "save" => Preset {
                    alias: alias.text().trim().into(),
                    effort: EFFORTS[effort.selected() as usize].into(),
                    speed: SPEEDS[speed.selected() as usize].into(),
                    pinned: pin.is_active(),
                },
                "reset" => Preset::default(),
                _ => return,
            };
            let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) else {
                return;
            };
            let mw = MainWindow { inner, window };
            if Scope::new(&mw.state().borrow().config) != scope {
                mw.show_backend_notice(l.t(
                    "Профиль изменился. Пресет не сохранён.",
                    "Profile changed. Preset not saved.",
                    "Profil gewechselt. Vorgabe nicht gespeichert.",
                ));
                return;
            }
            match Library::save(&Library::path(), &scope, &choice, preset) {
                Ok(library) => {
                    mw.state().borrow_mut().model_presets = library.into();
                    mw.refresh_model_selector();
                }
                Err(_) => mw.show_backend_notice(l.t(
                    "Не удалось сохранить пресет модели.",
                    "Could not save the model preset.",
                    "Modellvorgabe konnte nicht gespeichert werden.",
                )),
            }
        });
        dialog.present(Some(&self.window));
    }
}

fn option_row(title: &str, labels: &[&str], values: &[&str], selected: &str) -> adw::ComboRow {
    debug_assert_eq!(labels.len(), values.len());
    adw::ComboRow::builder()
        .title(title)
        .model(&gtk4::StringList::new(labels))
        .selected(
            values
                .iter()
                .position(|v| *v == selected)
                .unwrap_or_default() as u32,
        )
        .build()
}
