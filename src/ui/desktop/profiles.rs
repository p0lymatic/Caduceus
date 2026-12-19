use super::*;

pub(super) fn show(p: &Page) {
    let l = p.l;
    let add = button(l.t("Создать", "New profile", "Neues Profil"));
    add.add_css_class("suggested-action");
    let list = p.clone();
    add.connect_clicked(move |_| create(&list, None));
    p.header(&add);
    let load = icon(
        "document-open-symbolic",
        l.t("Импорт архива", "Import archive", "Archiv importieren"),
    );
    let list = p.clone();
    load.connect_clicked(move |_| import(&list));
    p.header(&load);
    p.load(|api| async move { api.get("/api/profiles").await }, render);
}

fn render(p: &Page, v: &Value) {
    let l = p.l;
    let mut result = vec![];
    let default = p.mw.default_profile();
    for profile in rows(&v["profiles"]) {
        let key = txt(profile, "name");
        if key.is_empty() {
            continue;
        }
        let display = txt(profile, "display_name");
        let name = if display.is_empty() || display == key {
            key.to_string()
        } else {
            format!("{display}   ·   {key}")
        };
        let mut meta = vec![];
        if key == p.api.profile {
            meta.push(l.t("Текущий", "Current", "Aktuell"));
        }
        for k in ["provider", "model", "description"] {
            let text = txt(profile, k);
            if !text.is_empty() {
                meta.push(text);
            }
        }
        let row = item("avatar-default-symbolic", &name, &meta.join("   ·   "));
        if p.api.native() {
            let star = default.as_deref() == Some(key);
            let default_btn = icon(
                if star {
                    "starred-symbolic"
                } else {
                    "non-starred-symbolic"
                },
                if star {
                    l.t(
                        "Запоминать последнее подключение",
                        "Remember last connection",
                        "Letzte Verbindung merken",
                    )
                } else {
                    l.t(
                        "Выбрать для запуска",
                        "Use at startup",
                        "Beim Start verwenden",
                    )
                },
            );
            let id = key.to_string();
            let page = p.clone();
            default_btn.connect_clicked(move |_| match page.mw.select_profile(&id, true) {
                Ok(()) => page.refresh(),
                Err(e) => page.error(&e),
            });
            row.append(&default_btn);
            let peer = icon(
                "window-new-symbolic",
                l.t(
                    "Открыть в новом окне",
                    "Open in new window",
                    "In neuem Fenster öffnen",
                ),
            );
            let id = key.to_string();
            let page = p.clone();
            peer.connect_clicked(move |_| {
                if let Err(e) = page.mw.new_window(Some(&id), None) {
                    page.error(&e)
                }
            });
            row.append(&peer);
            if key != p.api.profile {
                let use_profile = icon(
                    "go-jump-symbolic",
                    l.t("Переключиться", "Switch profile", "Profil wechseln"),
                );
                let id = key.to_string();
                let page = p.clone();
                use_profile.connect_clicked(move |_| {
                    if !page.api.is_active() {
                        return;
                    }
                    match page.mw.select_profile(&id, false) {
                        Ok(()) => page.close(),
                        Err(e) => page.error(&e),
                    }
                });
                row.append(&use_profile);
            }
        }
        let more = icon(
            "go-next-symbolic",
            l.t("Управление профилем", "Manage profile", "Profil verwalten"),
        );
        let page = p.clone();
        let profile = profile.clone();
        more.connect_clicked(move |_| manage(&page, &profile));
        row.append(&more);
        result.push((format!("{} {}", name, meta.join(" ")), row));
    }
    if result.is_empty() {
        p.empty(
            "avatar-default-symbolic",
            l.t(
                "Нет доступных профилей",
                "No profiles available",
                "Keine Profile verfügbar",
            ),
            "",
        );
    } else {
        p.searchable(result);
    }
}

fn create(parent: &Page, source: Option<&str>) {
    let l = parent.l;
    let page = parent.child(if source.is_some() {
        l.t("Копия профиля", "Clone profile", "Profil kopieren")
    } else {
        l.t("Новый профиль", "New profile", "Neues Profil")
    });
    let mut f = Form::new(&page);
    f.line("name", tr(l, "name"), "", "research");
    f.line(
        "description",
        l.t("Описание", "Description", "Beschreibung"),
        "",
        "",
    );
    f.multi(
        "soul",
        l.t(
            "Инструкции и характер",
            "Personality & instructions",
            "Persönlichkeit und Anweisungen",
        ),
        "",
    );
    f.line("provider", l.t("Провайдер", "Provider", "Anbieter"), "", "");
    f.line("model", tr(l, "model"), "", "");
    if let Some(name) = source {
        page.append(&heading(&format!(
            "{} · {name}",
            l.t("Источник", "Source", "Quelle")
        )));
        f.check(
            "clone_all",
            l.t(
                "Копировать всё состояние",
                "Copy full state",
                "Gesamten Zustand kopieren",
            ),
            false,
        );
        f.check(
            "clone_channels",
            l.t(
                "Копировать ключи мессенджеров и доступы",
                "Include channel credentials and access lists",
                "Kanalzugänge und Berechtigungen kopieren",
            ),
            false,
        );
    } else {
        f.check(
            "no_skills",
            l.t(
                "Начать без навыков",
                "Start without skills",
                "Ohne Skills beginnen",
            ),
            false,
        );
    }
    f.line(
        "hub_skills",
        l.t(
            "Установить навыки из каталога",
            "Install skills from the hub",
            "Skills aus dem Katalog installieren",
        ),
        "",
        "owner/repo/skill",
    );
    f.check(
        "mirror_credentials",
        l.t(
            "Копировать ключи провайдеров",
            "Copy provider credentials",
            "Anbieterschlüssel kopieren",
        ),
        false,
    );
    f.check(
        "share_auth",
        l.t(
            "Использовать общие учётные записи",
            "Share accounts",
            "Konten gemeinsam nutzen",
        ),
        false,
    );
    let list = parent.clone();
    let source = source.map(String::from);
    f.submit(
        l.t("Создать", "Create", "Erstellen"),
        move |page, mut fields, _| {
            let list = list.clone();
            let source = source.clone();
            async move {
                if txt(&fields, "name").is_empty() {
                    return Err(l
                        .t("Введите название", "Name required", "Name erforderlich")
                        .into());
                }
                if let Some(from) = source {
                    fields["clone_from"] = json!(from);
                }
                fields["hub_skills"] = json!(csv(txt(&fields, "hub_skills")));
                if let Some(fields) = fields.as_object_mut() {
                    fields.retain(|_, v| v != "");
                }
                let res = page.api.post("/api/profiles", fields).await?;
                page.close();
                list.refresh();
                let warnings = format!("{} {}", txt(&res, "model_error"), joined(&res["warnings"]));
                if !warnings.trim().is_empty() {
                    list.toast(&warnings);
                }
                Ok(())
            }
        },
    );
}

fn manage(parent: &Page, v: &Value) {
    let l = parent.l;
    let id = txt(v, "name");
    let page = Page::new(&parent.mw, parent.api.for_profile(id), id);
    let url = format!("/api/profiles/{}", enc(id));
    let toolbar = line(6);
    let rename = button(tr(l, "rename"));
    toolbar.append(&rename);
    let name = id.to_owned();
    let view = page.clone();
    let list = parent.clone();
    rename.connect_clicked(move |_| {
        let editor = view.child(tr(l, "rename"));
        let mut form = Form::new(&editor);
        form.line("new_name", tr(l, "name"), &name, "");
        let view = view.clone();
        let list = list.clone();
        let old = name.clone();
        form.submit(tr(l, "save"), move |p, fields, _| {
            let view = view.clone();
            let list = list.clone();
            let old = old.clone();
            async move {
                let res = p
                    .api
                    .patch(&format!("/api/profiles/{}", enc(&old)), fields)
                    .await?;
                let next = txt(&res, "name");
                if !next.is_empty() && old != next && p.api.native() {
                    p.mw.profile_changed(&old, Some(next));
                }
                p.close();
                view.close();
                list.refresh();
                Ok(())
            }
        });
    });
    let clone = button(l.t("Дублировать", "Clone", "Duplizieren"));
    toolbar.append(&clone);
    let id_copy = id.to_string();
    let list = parent.clone();
    clone.connect_clicked(move |_| create(&list, Some(&id_copy)));
    let export = button(l.t("Экспорт", "Export", "Exportieren"));
    toolbar.append(&export);
    let path = format!("{url}/export");
    page.action(&export,move|p|{
        let path=path.clone();
        async move{
            if p.confirm(l.t("Создать архив","Create archive","Archiv erstellen"),l.t("Архив профиля может содержать ключи и историю. Hermes сохранит его на сервере.","The archive may include credentials and history. Hermes will save it on the server.","Das Archiv kann Schlüssel und Verlauf enthalten und wird auf dem Server gespeichert.")).await{
                let res=p.api.post(&path,json!({"extra_files":{},"output":""})).await?;
                let output=p.child(l.t("Архив сохранён","Archive saved","Archiv gespeichert"));output.text(txt(&res,"archive"),true);
            }Ok(())
        }
    });
    let setup = icon(
        "utilities-terminal-symbolic",
        l.t("Команда настройки", "Setup command", "Einrichtungsbefehl"),
    );
    toolbar.append(&setup);
    let path = format!("{url}/setup-command");
    page.action(&setup, move |p| {
        let path = path.clone();
        async move {
            let command = p.api.get(&path).await?;
            let child = p.child("Hermes CLI");
            child.text(txt(&command, "command"), true);
            Ok(())
        }
    });
    if id != "default" && !flag(v, "is_default") {
        let del = icon("user-trash-symbolic", tr(l, "delete"));
        del.add_css_class("error");
        toolbar.append(&del);
        let id = id.to_string();
        let path = url.clone();
        let list = parent.clone();
        page.action(&del,move |p|{
            let id=id.clone();let path=path.clone();let list=list.clone();
            async move{
                let warning=format!("{}\n\n{id}",l.t("Будут удалены все чаты, настройки и файлы профиля. Это действие необратимо.","This permanently deletes the profile, its chats, files and settings.","Profil, Chats, Dateien und Einstellungen werden endgültig gelöscht."));
                if p.confirm(tr(l,"delete"),&warning).await{
                    let res=p.api.delete(&path).await?;
                    if p.api.native(){p.mw.profile_changed(&id,None);}
                    p.close();list.refresh();
                    if flag(&res,"settlement_pending"){list.toast(txt(&res,"retry_command"));}
                }Ok(())
            }
        });
    }
    page.append(&toolbar);
    page.text(txt(v, "path"), true);
    let soul = button(l.t(
        "Открыть инструкции · SOUL.md",
        "Open instructions · SOUL.md",
        "Anweisungen öffnen · SOUL.md",
    ));
    page.append(&soul);
    let path = format!("{url}/soul");
    page.action(&soul, move |p| {
        let path = path.clone();
        async move {
            let res = p.api.get(&path).await?;
            let editor = p.child("SOUL.md");
            let mut f = Form::new(&editor);
            let original = txt(&res, "content").to_owned();
            f.multi(
                "content",
                l.t(
                    "Инструкции профиля",
                    "Profile instructions",
                    "Profilanweisungen",
                ),
                &original,
            );
            f.submit(tr(l, "save"), move |p, fields, _| {
                let path = path.clone();
                let original = original.clone();
                async move {
                    if txt(&p.api.get(&path).await?, "content") != original {
                        return Err(l
                            .t(
                                "Инструкции уже изменены. Откройте их заново.",
                                "Instructions changed elsewhere. Reopen to review.",
                                "Anweisungen wurden extern geändert. Bitte erneut öffnen.",
                            )
                            .into());
                    }
                    p.api.put(&path, fields).await?;
                    p.close();
                    Ok(())
                }
            });
            Ok(())
        }
    });
}

fn import(list: &Page) {
    let l = list.l;
    let page = list.child(l.t("Импорт профиля", "Import profile", "Profil importieren"));
    let mut form = Form::new(&page);
    let entry = form.line(
        "archive",
        l.t(
            "Архив на сервере",
            "Archive on server",
            "Archiv auf dem Server",
        ),
        "",
        "/…/profile.tar.gz",
    );
    if page.api.native() {
        let browse = button(l.t("Выбрать файл", "Choose file", "Datei auswählen"));
        page.append(&browse);
        page.action(&browse, move |p| {
            let entry = entry.clone();
            async move {
                let file = gtk4::FileDialog::new()
                    .open_future(Some(p.mw.window()))
                    .await;
                if let Ok(file) = file {
                    if let Some(path) = file.path() {
                        entry.set_text(&path.to_string_lossy());
                    }
                }
                Ok(())
            }
        });
    }
    form.line(
        "name",
        tr(l, "name"),
        "",
        l.t(
            "Взять из архива",
            "Use archive name",
            "Aus Archiv übernehmen",
        ),
    );
    let list = list.clone();
    form.submit(
        l.t("Импортировать", "Import", "Importieren"),
        move |p, fields, _| {
            let list = list.clone();
            async move {
                let archive = txt(&fields, "archive");
                let name = txt(&fields, "name");
                if archive.is_empty() {
                    return Err(l
                        .t("Выберите архив", "Choose an archive", "Archiv auswählen")
                        .into());
                }
                if !p
                    .confirm(
                        l.t(
                            "Импортировать профиль",
                            "Import profile",
                            "Profil importieren",
                        ),
                        archive,
                    )
                    .await
                {
                    return Ok(());
                }
                if p.api.native() {
                    // The native gateway intentionally has no profile-import grant.
                    // Use the official CLI on a file explicitly chosen on this host.
                    if !std::path::Path::new(archive).is_absolute() {
                        return Err(l
                            .t(
                                "Укажите полный путь",
                                "Use an absolute path",
                                "Absoluten Pfad angeben",
                            )
                            .into());
                    }
                    let mut args = vec!["hermes", "profile", "import", archive];
                    if !name.is_empty() {
                        args.extend(["--name", name]);
                    }
                    let args: Vec<_> = args.iter().map(std::ffi::OsStr::new).collect();
                    let proc = gtk4::gio::Subprocess::newv(
                        &args,
                        gtk4::gio::SubprocessFlags::STDOUT_SILENCE
                            | gtk4::gio::SubprocessFlags::STDERR_PIPE,
                    )
                    .map_err(|e| e.to_string())?;
                    let (_, err) = proc
                        .communicate_utf8_future(None)
                        .await
                        .map_err(|e| e.to_string())?;
                    if !proc.is_successful() {
                        return Err(err.unwrap_or_default().chars().take(500).collect());
                    }
                } else {
                    p.api.post("/api/profiles/import", fields).await?;
                }
                p.close();
                list.refresh();
                Ok(())
            }
        },
    );
}
