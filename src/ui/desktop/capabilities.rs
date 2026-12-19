use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Skills,
    Tools,
    Connectors,
    Plugins,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Skills, Self::Tools, Self::Connectors, Self::Plugins];

    fn title(self, l: Lang) -> &'static str {
        match self {
            Self::Skills => tr(l, "skills"),
            Self::Tools => l.t("Наборы инструментов", "Toolsets", "Werkzeugsätze"),
            Self::Connectors => l.t("Подключения", "Connectors", "Konnektoren"),
            Self::Plugins => tr(l, "plugins"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Skills => "accessories-dictionary-symbolic",
            Self::Tools => "applications-engineering-symbolic",
            Self::Connectors => "network-server-symbolic",
            Self::Plugins => "application-x-addon-symbolic",
        }
    }

    async fn list(self, api: Api) -> Result<Value> {
        let v = match self {
            Self::Skills => api.get("/api/skills").await?,
            Self::Tools => api.get("/api/tools/toolsets").await?,
            Self::Connectors => api.get("/api/mcp/servers").await?["servers"].take(),
            Self::Plugins => api
                .rpc(
                    "plugins.manage",
                    json!({"action":"list","profile":api.profile}),
                )
                .await?["plugins"]
                .take(),
        };
        if !v.is_array() {
            return Err("Hermes did not return this capability list".into());
        }
        Ok(v)
    }
}

pub(super) fn show(p: &Page) {
    let l = p.l;
    let labels = Tab::ALL.map(|tab| tab.title(l));
    let tabs = gtk4::DropDown::from_strings(&labels);
    tabs.set_tooltip_text(Some(l.t("Раздел", "Section", "Bereich")));
    p.header(&tabs);
    let current = Rc::new(Cell::new(Tab::Skills));
    let page = p.clone();
    let chosen = current.clone();
    tabs.connect_selected_notify(move |picker| {
        if let Some(&next) = Tab::ALL.get(picker.selected() as usize) {
            if chosen.replace(next) != next {
                page.refresh();
            }
        }
    });
    p.load_typed(
        move |api| {
            let tab = current.get();
            async move { tab.list(api).await.map(|result| (tab, result)) }
        },
        |p, (tab, items)| render(p, *tab, items),
    );
}

fn render(p: &Page, tab: Tab, items: &Value) {
    let l = p.l;
    p.append(&heading(tab.title(l)));
    if tab == Tab::Connectors {
        let add = button(l.t(
            "Добавить MCP-сервер",
            "Add MCP server",
            "MCP-Server hinzufügen",
        ));
        let page = p.clone();
        add.connect_clicked(move |_| add_connector(&page));
        p.append(&add);
    }
    let mut list = Vec::new();
    for row in rows(items) {
        let name = txt(row, "name");
        if name.trim().is_empty() {
            continue;
        }
        if tab == Tab::Plugins
            && txt(row, "source") == "bundled"
            && !matches!(txt(row, "key"), "disk-cleanup" | "security-guidance")
        {
            continue;
        }
        let title = row["label"].as_str().unwrap_or(name);
        let enabled = if tab == Tab::Plugins {
            match txt(row, "status") {
                "enabled" => Some(true),
                "disabled" | "not enabled" => Some(false),
                _ => None,
            }
        } else {
            row["enabled"].as_bool()
        };
        let status = match enabled {
            Some(true) => l.t("Включено", "Enabled", "Aktiviert"),
            Some(false) => l.t("Выключено", "Disabled", "Deaktiviert"),
            None => l.t("Статус неизвестен", "Status unknown", "Status unbekannt"),
        };
        let tools = joined(&row["tools"]);
        let desc = txt(row, "description");
        let subtitle = [
            status,
            txt(row, "category"),
            txt(row, "platform_label"),
            txt(row, "transport"),
            txt(row, "version"),
            desc,
        ]
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let entry = item(tab.icon(), title, &subtitle);
        match tab {
            Tab::Skills => {
                let detail = icon(
                    "document-open-symbolic",
                    l.t("Открыть навык", "Open skill", "Skill öffnen"),
                );
                let page = p.clone();
                let id = name.to_string();
                let locked = row["locked"].as_bool();
                detail.connect_clicked(move |_| skill(&page, &id, locked));
                entry.append(&detail);
            }
            Tab::Tools => {
                let detail = icon(
                    "emblem-system-symbolic",
                    l.t(
                        "Настройка инструментов",
                        "Configure toolset",
                        "Werkzeugsatz konfigurieren",
                    ),
                );
                let page = p.clone();
                let (name, title, tools) = (name.to_string(), title.to_string(), tools.clone());
                detail.connect_clicked(move |_| toolset(&page, &name, &title, &tools));
                entry.append(&detail);
            }
            Tab::Connectors => {
                let detail = icon(
                    "network-server-symbolic",
                    l.t("Открыть подключение", "Open connector", "Konnektor öffnen"),
                );
                let page = p.clone();
                let v = row.clone();
                detail.connect_clicked(move |_| connector(&page, &v));
                entry.append(&detail);
            }
            Tab::Plugins => {}
        }
        let key = txt(row, "key");
        let writable = !(tab == Tab::Plugins && key.is_empty()
            || tab == Tab::Connectors && txt(row, "source") == "plugin");
        if let Some(enabled) = enabled.filter(|_| writable) {
            let toggle = button(if enabled {
                l.t("Отключить", "Disable", "Deaktivieren")
            } else {
                l.t("Включить", "Enable", "Aktivieren")
            });
            let id = if tab == Tab::Plugins { key } else { name }.to_owned();
            p.action(&toggle, move |p| flip(p, tab, id.clone(), !enabled));
            entry.append(&toggle);
        }
        list.push((format!("{title} {name} {subtitle} {tools}"), entry));
    }
    if list.is_empty() {
        p.empty(
            tab.icon(),
            tab.title(l),
            l.t(
                "В этом профиле пока ничего нет.",
                "Nothing is configured here in this profile yet.",
                "Für dieses Profil ist hier noch nichts eingerichtet.",
            ),
        );
    } else {
        p.searchable(list);
    }
}

fn check_ok(value: Value) -> Result<Value> {
    if value["ok"] == true {
        Ok(value)
    } else {
        Err("Hermes did not confirm the change".into())
    }
}

async fn flip(p: Page, tab: Tab, id: String, enable: bool) -> Result<()> {
    let l = p.l;
    if enable && matches!(tab, Tab::Plugins | Tab::Tools | Tab::Connectors) {
        let prompt = adw::AlertDialog::new(
            Some(l.t("Включить возможность?", "Enable capability?", "Funktion aktivieren?")),
            Some(&format!("{id}\n{}", l.t(
                "Hermes может запустить подключение или установить компоненты для этой возможности.",
                "Hermes may start the connection or install components for this capability.",
                "Hermes kann für diese Funktion eine Verbindung starten oder Komponenten installieren.",
            ))),
        );
        prompt.add_responses(&[
            ("cancel", tr(l, "cancel")),
            ("ok", l.t("Включить", "Enable", "Aktivieren")),
        ]);
        prompt.set_close_response("cancel");
        prompt.set_default_response(Some("cancel"));
        prompt.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        if prompt.choose_future(p.mw.window()).await != "ok" {
            return Ok(());
        }
    }
    let result = match tab {
        Tab::Skills => {
            p.api
                .put("/api/skills/toggle", json!({"name":id,"enabled":enable}))
                .await?
        }
        Tab::Tools => {
            p.api
                .put(
                    &format!("/api/tools/toolsets/{}", enc(&id)),
                    json!({"enabled":enable}),
                )
                .await?
        }
        Tab::Connectors => {
            p.api
                .put(
                    &format!("/api/mcp/servers/{}/enabled", enc(&id)),
                    json!({"enabled":enable}),
                )
                .await?
        }
        Tab::Plugins => {
            p.api
                .rpc(
                    "plugins.manage",
                    json!({"action":"toggle","key":id,"enable":enable,"profile":p.api.profile}),
                )
                .await?
        }
    };
    let receipt = check_ok(result)?;
    if receipt["post_setup_started"].is_string() {
        p.toast(l.t(
            "Hermes начал установку компонентов",
            "Hermes started installing components",
            "Hermes installiert die Komponenten",
        ));
    }
    if receipt["restart_required"] == true {
        p.toast(l.t(
            "Для применения перезапустите шлюз Hermes",
            "Restart the Hermes gateway to apply this change",
            "Starte das Hermes-Gateway neu, um die Änderung anzuwenden",
        ));
    }
    p.refresh();
    Ok(())
}

fn skill(parent: &Page, name: &str, locked: Option<bool>) {
    let p = parent.child(name);
    let l = p.l;
    let name = name.to_string();
    let route = format!("/api/skills/content?name={}", enc(&name));
    if let Some(locked) = locked {
        let lock = button(if locked {
            l.t(
                "Разрешить правки агента",
                "Allow agent edits",
                "Agentenänderungen erlauben",
            )
        } else {
            l.t(
                "Запретить правки агента",
                "Lock against agent edits",
                "Agentenänderungen sperren",
            )
        });
        let name = name.clone();
        let list = parent.clone();
        p.action(&lock, move |p| {
            let name = name.clone();
            let list = list.clone();
            async move {
                check_ok(
                    p.api
                        .put("/api/skills/lock", json!({"name":name,"locked":!locked}))
                        .await?,
                )?;
                p.close();
                list.refresh();
                Ok(())
            }
        });
        p.header(&lock);
    }
    let fetch = route.clone();
    let list = parent.clone();
    p.load(move |api| {
        let route = fetch.clone();
        async move {
            let v = api.get(&route).await?;
            if !v["content"].is_string() { return Err("Hermes did not return SKILL.md".into()); }
            Ok(v)
        }
    }, move |p, v| {
        let mut f = Form::new(p);
        let original = txt(v, "content").to_owned();
        f.multi("content", "SKILL.md", &original);
        let (list, name, route) = (list.clone(), name.clone(), route.clone());
        f.submit(tr(l, "save"), move |p, all, changed| {
            let (list, name, route, original) = (list.clone(), name.clone(), route.clone(), original.clone());
            async move {
                if changed.as_object().is_some_and(|o| o.is_empty()) {
                    p.close();
                    return Ok(());
                }
                let content = txt(&all, "content");
                if content.trim().is_empty() || content.len() > 512 * 1024 {
                    return Err(l.t("Проверьте размер и содержимое навыка.", "Check the skill size and content.", "Prüfe Größe und Inhalt des Skills.").into());
                }
                let latest = p.api.get(&route).await?;
                if latest["content"] != original {
                    return Err(l.t(
                        "Навык изменился на сервере. Скопируйте свои правки и откройте его заново.",
                        "The skill changed on the server. Copy your edits and reopen it.",
                        "Der Skill wurde auf dem Server geändert. Kopiere deine Änderungen und öffne ihn neu.",
                    ).into());
                }
                let receipt = p.api.put("/api/skills/content", json!({"name":name,"content":content})).await?;
                if receipt["success"] != true {
                    return Err("Hermes did not confirm the skill edit".into());
                }
                p.close();
                list.refresh();
                Ok(())
            }
        });
    });
}

fn toolset(parent: &Page, name: &str, title: &str, tools: &str) {
    let p = parent.child(title);
    let l = p.l;
    let route = format!("/api/tools/toolsets/{}/config", enc(name));
    let name = name.to_string();
    let tools = tools.to_owned();
    p.load(
        move |api| {
            let route = route.clone();
            async move {
                let v = api.get(&route).await?;
                if !v["has_category"].is_boolean() || !v["providers"].is_array() {
                    return Err("Hermes did not return toolset settings".into());
                }
                Ok(v)
            }
        },
        move |p, v| {
            if !tools.is_empty() {
                p.append(&heading(tr(l, "tools")));
                p.text(&tools, true);
            }
            if rows(&v["providers"]).is_empty() {
                p.append(&caption(l.t(
                    "У этого набора нет настроек провайдера.",
                    "This toolset has no configurable providers.",
                    "Für diesen Werkzeugsatz gibt es keine konfigurierbaren Anbieter.",
                )));
            }
            for provider in rows(&v["providers"]) {
                let id = txt(provider, "name");
                if id.is_empty() {
                    continue;
                }
                let status = txt(provider, "status");
                let active = flag(provider, "is_active");
                let details = if active {
                    l.t("Выбран", "Selected", "Ausgewählt")
                } else {
                    match status {
                        "ready" => l.t("Готов к работе", "Ready", "Bereit"),
                        "missing_keys" => l.t("Нет ключей", "Missing keys", "Schlüssel fehlen"),
                        _ => status,
                    }
                };
                let row = item("emblem-system-symbolic", id, details);
                if name != "web" && !active && !flag(provider, "requires_nous_auth") {
                    let select = button(l.t("Выбрать", "Select", "Auswählen"));
                    let (name, id) = (name.clone(), id.to_string());
                    p.action(&select, move |p| {
                        let (name, id) = (name.clone(), id.clone());
                        async move {
                            let result = check_ok(
                                p.api
                                    .put(
                                        &format!("/api/tools/toolsets/{}/provider", enc(&name)),
                                        json!({"provider":id}),
                                    )
                                    .await?,
                            )?;
                            if result["needs_nous_auth"] == true {
                                p.toast(l.t(
                                    "Для провайдера нужен вход в Nous Portal",
                                    "This provider needs Nous Portal sign-in",
                                    "Für diesen Anbieter ist die Nous-Portal-Anmeldung nötig",
                                ));
                            }
                            p.refresh();
                            Ok(())
                        }
                    });
                    row.append(&select);
                }
                p.append(&row);
            }
        },
    );
}

fn connector(parent: &Page, value: &Value) {
    let name = txt(value, "name").to_owned();
    let p = parent.child(&name);
    let l = p.l;
    let transport = txt(value, "transport");
    let provider = txt(value, "plugin");
    p.append(&item(
        "network-server-symbolic",
        &name,
        &format!("{transport} · {provider}"),
    ));
    let test = button(l.t(
        "Проверить подключение",
        "Test connection",
        "Verbindung testen",
    ));
    let name_test = name.clone();
    p.action(&test, move |p| {
        let name = name_test.clone();
        async move {
            let route = format!("/api/mcp/servers/{}/test", enc(&name));
            // An explicit probe, never auto-start a configured command on page load.
            let reply = p.api.post(&route, json!({})).await?;
            let tools = reply["tools"]
                .as_array()
                .ok_or("Hermes did not return connector test details")?;
            let details = p.child(l.t("Инструменты MCP", "MCP tools", "MCP-Werkzeuge"));
            if tools.is_empty() {
                details.append(&caption(l.t(
                    "Подключение работает, инструментов нет.",
                    "Connection works; no tools exposed.",
                    "Verbindung funktioniert; keine Werkzeuge verfügbar.",
                )));
            }
            for tool in tools {
                details.append(&item(
                    "applications-engineering-symbolic",
                    txt(tool, "name"),
                    txt(tool, "description"),
                ));
            }
            Ok(())
        }
    });
    p.append(&test);
    if provider.is_empty() {
        let remove = button(tr(l, "delete"));
        remove.add_css_class("destructive-action");
        let list = parent.clone();
        p.action(&remove, move |p| {
            let list = list.clone();
            let name = name.clone();
            async move {
                if p.confirm(tr(l, "delete"), &name).await {
                    check_ok(
                        p.api
                            .delete(&format!("/api/mcp/servers/{}", enc(&name)))
                            .await?,
                    )?;
                    p.close();
                    list.refresh();
                }
                Ok(())
            }
        });
        p.append(&remove);
    }
}

fn add_connector(parent: &Page) {
    let l = parent.l;
    let p = parent.child(l.t("Новый MCP-сервер", "New MCP server", "Neuer MCP-Server"));
    let mut form = Form::new(&p);
    form.line("name", tr(l, "name"), "", "my-server");
    form.line("url", "URL", "", "https://example.org/mcp");
    let list = parent.clone();
    form.submit(tr(l, "add"), move |p, val, _| {
        let list = list.clone();
        async move {
            let url = reqwest::Url::parse(txt(&val, "url")).ok().filter(|u| {
                matches!(u.scheme(), "http" | "https")
                    && u.host_str().is_some()
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.fragment().is_none()
            });
            let name = txt(&val, "name");
            if url.is_none() || name.trim().is_empty() {
                return Err(l
                    .t(
                        "Укажите имя и HTTP(S)-адрес без логина и пароля.",
                        "Provide a name and HTTP(S) URL without embedded credentials.",
                        "Gib einen Namen und eine HTTP(S)-URL ohne Zugangsdaten ein.",
                    )
                    .into());
            }
            let value = p.api.post("/api/mcp/servers", val.clone()).await?;
            if value["name"] != name {
                return Err("Hermes did not confirm the connector was added".into());
            }
            p.close();
            list.refresh();
            Ok(())
        }
    });
}
