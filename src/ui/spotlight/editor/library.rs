use super::*;
use gtk4::gio;

const MAX_PRESET_SIZE: usize = 64 * 1024;

#[cfg(test)]
thread_local! {
    static FILE_PICKER_FIXTURE: RefCell<Option<gio::File>> = const { RefCell::new(None) };
}

/// Exercise the GTK buttons and actual file I/O without controlling the
/// platform file chooser or any visible desktop.
#[cfg(test)]
pub(in crate::ui::spotlight) fn choose_fixture(path: &std::path::Path) {
    FILE_PICKER_FIXTURE.with(|slot| {
        assert!(slot.replace(Some(gio::File::for_path(path))).is_none());
    });
}

impl Editor {
    pub(super) fn library(
        self: &Rc<Self>,
        add: &gtk4::Button,
        reset: &gtk4::Button,
        remove: &gtk4::Button,
        more: &gtk4::MenuButton,
    ) {
        let e = self.clone();
        add.connect_clicked(move |_| {
            let look = e.cfg.borrow().look();
            e.copy(look, false)
        });
        let e = self.clone();
        reset.connect_clicked(move |_| {
            e.cfg.borrow_mut().reset();
            e.rebuild()
        });
        let e = self.clone();
        remove.connect_clicked(move |_| {
            let Some(win) = e.win.upgrade() else { return };
            let l = e.l;
            let name = e.cfg.borrow().look().name;
            let dialog = adw::AlertDialog::new(
                Some(l.t("Удалить пресет?", "Delete preset?", "Vorlage löschen?")),
                Some(&name),
            );
            dialog.add_response("cancel", tr(l, "cancel"));
            dialog.add_response("ok", tr(l, "delete"));
            dialog.set_close_response("cancel");
            dialog.set_default_response(Some("cancel"));
            dialog.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
            let e = e.clone();
            glib::spawn_future_local(async move {
                if dialog.choose_future(&win).await == "ok" {
                    e.cfg.borrow_mut().delete_copy();
                    e.rebuild();
                }
            });
        });
        let l = self.l;
        let pop = gtk4::Popover::new();
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let rename = gtk4::Button::with_label(tr(l, "rename"));
        let import = gtk4::Button::with_label(l.t(
            "Импорт пресета…",
            "Import preset…",
            "Vorlage importieren…",
        ));
        let export = gtk4::Button::with_label(l.t(
            "Экспорт пресета…",
            "Export preset…",
            "Vorlage exportieren…",
        ));
        for b in [&rename, &import, &export] {
            b.add_css_class("flat");
            let weak = pop.downgrade();
            b.connect_clicked(move |_| {
                if let Some(pop) = weak.upgrade() {
                    pop.popdown()
                }
            });
            body.append(b)
        }
        let e = self.clone();
        let b = rename.downgrade();
        pop.connect_show(move |_| {
            if let Some(b) = b.upgrade() {
                b.set_sensitive(e.cfg.borrow().preset.starts_with("user-"))
            }
        });
        let e = self.clone();
        rename.connect_clicked(move |_| {
            let look = e.cfg.borrow().look();
            e.copy(look, true)
        });
        for (b, saving) in [(&import, false), (&export, true)] {
            let e = self.clone();
            b.connect_clicked(move |_| {
                let e = e.clone();
                glib::spawn_future_local(async move {
                    if let Err(message) = e.transfer(saving).await {
                        e.error(&message)
                    }
                });
            });
        }
        pop.set_child(Some(&body));
        more.set_popover(Some(&pop));
    }

    fn copy(self: &Rc<Self>, look: Look, rename: bool) {
        let Some(win) = self.win.upgrade() else {
            return;
        };
        let l = self.l;
        let title = if rename {
            tr(l, "rename")
        } else {
            l.t("Сохранить копию", "Save a copy", "Kopie speichern")
        };
        let prompt = adw::AlertDialog::new(Some(title), None);
        let input = gtk4::Entry::builder()
            .placeholder_text(l.t("Название пресета", "Preset name", "Name der Vorlage"))
            .max_length(52)
            .activates_default(true)
            .build();
        prompt.add_response("cancel", tr(l, "cancel"));
        prompt.add_response("save", tr(l, "save"));
        prompt.set_default_response(Some("save"));
        prompt.set_close_response("cancel");
        prompt.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        prompt.set_extra_child(Some(&input));
        prompt.set_response_enabled("save", false);
        let cfg = self.cfg.borrow();
        let names = cfg
            .ids()
            .iter()
            .filter(|id| !rename || **id != cfg.preset)
            .map(|id| design::name(&cfg, id, l).to_lowercase())
            .collect::<Vec<_>>();
        let weak = prompt.downgrade();
        input.connect_changed(move |entry| {
            let text = entry.text().trim().to_lowercase();
            if let Some(dialog) = weak.upgrade() {
                dialog.set_response_enabled("save", !text.is_empty() && !names.contains(&text))
            }
        });
        if rename || !look.name.is_empty() {
            input.set_text(&look.name);
            input.select_region(0, -1)
        }
        drop(cfg);
        let e = self.clone();
        glib::spawn_future_local(async move {
            let choice = prompt.choose_future(&win);
            let weak = input.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(i) = weak.upgrade() {
                    i.grab_focus();
                }
            });
            if choice.await != "save" {
                return;
            }
            let name = input.text().trim().to_string();
            if rename {
                e.cfg.borrow_mut().change(|v| v.name = name)
            } else if !e.cfg.borrow_mut().save_copy(&name, look) {
                e.error(l.t(
                    "Это название занято",
                    "This name is in use",
                    "Name bereits vergeben",
                ));
                return;
            }
            e.rebuild();
        });
    }

    async fn transfer(self: &Rc<Self>, saving: bool) -> Result<(), String> {
        #[cfg(test)]
        if let Some(file) = FILE_PICKER_FIXTURE.with(|slot| slot.take()) {
            return self.transfer_file(file, saving).await;
        }
        let Some(win) = self.win.upgrade() else {
            return Ok(());
        };
        let picker = gtk4::FileDialog::new();
        let file = if saving {
            picker.set_initial_name(Some("spotlight.toml"));
            picker.save_future(Some(&win)).await
        } else {
            picker.open_future(Some(&win)).await
        };
        let file = match file {
            Ok(f) => f,
            Err(e) if e.matches(gtk4::DialogError::Dismissed) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        self.transfer_file(file, saving).await
    }

    async fn transfer_file(self: &Rc<Self>, file: gio::File, saving: bool) -> Result<(), String> {
        if saving {
            // Only export visual fields. The application config also contains credentials.
            let look = self.cfg.borrow().look();
            let text = toml::to_string_pretty(&look).map_err(|e| e.to_string())?;
            file.replace_contents_future(
                text.into_bytes(),
                None,
                false,
                gio::FileCreateFlags::PRIVATE,
            )
            .await
            .map_err(|(_, e)| e.to_string())?;
        } else {
            let invalid = self.l.t(
                "Выберите пресет Spotlight в формате TOML",
                "Choose a Spotlight TOML preset",
                "Spotlight-Vorlage im TOML-Format auswählen",
            );
            let data = file
                .read_future(glib::Priority::DEFAULT)
                .await
                .map_err(|e| e.to_string())?;
            let mut bytes = Vec::new();
            loop {
                // GIO reads may legally return fewer bytes than requested.
                let chunk = data
                    .read_bytes_future(
                        (MAX_PRESET_SIZE + 1 - bytes.len()).min(4096),
                        glib::Priority::DEFAULT,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                if chunk.is_empty() {
                    break;
                }
                bytes.extend_from_slice(&chunk);
                if bytes.len() > MAX_PRESET_SIZE {
                    return Err(invalid.into());
                }
            }
            let input = std::str::from_utf8(&bytes).map_err(|_| invalid)?;
            let settings = toml::from_str::<toml::Table>(input).map_err(|_| invalid)?;
            if !settings
                .get("base")
                .and_then(toml::Value::as_str)
                .is_some_and(|base| BUILTINS.contains(&base))
                || !settings
                    .get("mark")
                    .and_then(toml::Value::as_str)
                    .is_some_and(|mark| MARKS.contains(&mark))
            {
                return Err(invalid.into());
            }
            let mut look = toml::from_str::<Look>(input).map_err(|_| invalid)?;
            look.normalize();
            self.copy(look, false);
        }
        Ok(())
    }
}
