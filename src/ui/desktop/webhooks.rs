use super::*;

pub(super) fn show(p: &Page) {
    p.load(|api| async move { api.get("/api/webhooks").await }, render);
}
fn render(p: &Page, v: &Value) {
    let l = p.l;
    if !flag(v, "enabled") {
        p.empty(
            "insert-link-symbolic",
            l.t(
                "Вебхуки выключены",
                "Webhooks are off",
                "Webhooks sind deaktiviert",
            ),
            l.t(
                "Принимайте подписанные события от внешних сервисов.",
                "Accept signed events from external services.",
                "Signierte Ereignisse externer Dienste empfangen.",
            ),
        );
        let action = l.t("Включить вебхуки", "Enable webhooks", "Webhooks aktivieren");
        let b = button(action);
        b.add_css_class("suggested-action");
        b.set_halign(gtk4::Align::Center);
        p.append(&b);
        p.action(&b, move |p| async move {
            if p.confirm(
                action,
                l.t(
                    "Hermes запустит обработчик и может перезапустить шлюз.",
                    "Hermes will start the listener and may restart the gateway.",
                    "Hermes startet den Listener und möglicherweise das Gateway neu.",
                ),
            )
            .await
            {
                let result = p.api.post("/api/webhooks/enable", json!({})).await?;
                if flag(&result, "needs_restart") {
                    p.toast(l.t(
                        "Перезапустите шлюз",
                        "Restart the gateway",
                        "Gateway neu starten",
                    ));
                }
                p.refresh();
            }
            Ok(())
        });
        return;
    }
    let row = item(
        "insert-link-symbolic",
        l.t("Подписки", "Subscriptions", "Abonnements"),
        txt(v, "base_url"),
    );
    let add = button(l.t("Создать", "Create", "Erstellen"));
    add.add_css_class("suggested-action");
    row.append(&add);
    let list = p.clone();
    let names: Vec<_> = rows(&v["subscriptions"])
        .iter()
        .map(|r| txt(r, "name").to_lowercase())
        .collect();
    add.connect_clicked(move |_| create(&list, &names));
    p.append(&row);
    let mut list = vec![];
    for route in rows(&v["subscriptions"]) {
        let enabled = flag(route, "enabled");
        let name = txt(route, "name").to_owned();
        let info = format!(
            "{}   ·   {}\n{}",
            txt(route, "deliver"),
            joined(&route["events"]),
            txt(route, "url")
        );
        let row = item(
            if enabled {
                "network-transmit-receive-symbolic"
            } else {
                "media-playback-pause-symbolic"
            },
            &name,
            &info,
        );
        let copy = icon("edit-copy-symbolic", tr(l, "copy"));
        row.append(&copy);
        let url = txt(route, "url").to_string();
        let page = p.clone();
        copy.connect_clicked(move |b| {
            b.clipboard().set_text(&url);
            page.toast(l.t("Адрес скопирован", "URL copied", "Adresse kopiert"));
        });
        let details = icon(
            "dialog-information-symbolic",
            l.t("Подробности", "Details", "Details"),
        );
        let route = route.clone();
        let page = p.clone();
        details.connect_clicked(move |_| {
            let view = page.child(txt(&route, "name"));
            for (name, value) in [
                (
                    l.t("Описание", "Description", "Beschreibung"),
                    txt(&route, "description").to_string(),
                ),
                ("URL", txt(&route, "url").to_string()),
                (
                    l.t("Подпись", "Signature", "Signatur"),
                    txt(&route, "signature").to_string(),
                ),
                (
                    l.t("События", "Events", "Ereignisse"),
                    joined(&route["events"]),
                ),
                (tr(l, "skills"), joined(&route["skills"])),
                (
                    l.t("Задание", "Prompt", "Aufgabe"),
                    txt(&route, "prompt").to_string(),
                ),
                (
                    l.t("Скрипт", "Script", "Skript"),
                    txt(&route, "script").to_string(),
                ),
            ] {
                if !value.is_empty() {
                    view.append(&heading(name));
                    view.text(&value, false);
                }
            }
        });
        row.append(&details);
        let toggle = if enabled {
            icon(
                "media-playback-pause-symbolic",
                l.t("Отключить", "Disable", "Deaktivieren"),
            )
        } else {
            icon(
                "media-playback-start-symbolic",
                l.t("Включить", "Enable", "Aktivieren"),
            )
        };
        let path = format!("/api/webhooks/{}", enc(&name));
        let url = format!("{path}/enabled");
        p.action(&toggle, move |p| {
            let url = url.clone();
            async move {
                p.api.put(&url, json!({"enabled":!enabled})).await?;
                p.refresh();
                Ok(())
            }
        });
        row.append(&toggle);
        let delete = icon("user-trash-symbolic", tr(l, "delete"));
        row.append(&delete);
        let id = name.clone();
        p.action(&delete, move |p| {
            let url = path.clone();
            let id = id.clone();
            async move {
                if p.confirm(tr(l, "delete"), &id).await {
                    p.api.delete(&url).await?;
                    p.refresh();
                }
                Ok(())
            }
        });
        list.push((format!("{name} {info}"), row));
    }
    if !list.is_empty() {
        p.searchable(list);
    }
}

fn create(list: &Page, existing: &[String]) {
    let l = list.l;
    let page = list.child(l.t("Новый вебхук", "New webhook", "Neuer Webhook"));
    let mut form = Form::new(&page);
    form.line("name", tr(l, "name"), "", "release-events");
    form.line(
        "description",
        l.t("Описание", "Description", "Beschreibung"),
        "",
        "",
    );
    form.choice(
        "signature",
        l.t("Формат подписи", "Signature format", "Signaturformat"),
        &json!("generic"),
        &[
            (json!("generic"), "HMAC"),
            (json!("github"), "GitHub"),
            (json!("gitlab"), "GitLab"),
            (json!("linear"), "Linear"),
        ],
    );
    form.line(
        "events",
        l.t(
            "События через запятую",
            "Events, comma separated",
            "Ereignisse, durch Kommas getrennt",
        ),
        "",
        "push, pull_request",
    );
    form.multi(
        "prompt",
        l.t(
            "Инструкция для агента",
            "Agent instructions",
            "Agentenanweisung",
        ),
        "",
    );
    form.line("skills", tr(l, "skills"), "", "");
    form.line(
        "deliver",
        l.t("Куда отправить результат", "Delivery target", "Ziel"),
        "log",
        "",
    );
    form.line(
        "deliver_chat_id",
        l.t("ID чата", "Chat ID", "Chat-ID"),
        "",
        "",
    );
    form.check(
        "deliver_only",
        l.t(
            "Пересылать без обработки агентом",
            "Forward without agent processing",
            "Ohne Agent weiterleiten",
        ),
        false,
    );
    form.secret(
        "secret",
        l.t("Секрет подписи", "Signing secret", "Signaturschlüssel"),
        l.t(
            "Создать автоматически",
            "Generate automatically",
            "Automatisch erstellen",
        ),
    );
    let list = list.clone();
    let existing = existing.to_vec();
    form.submit(tr(l, "save"), move |page, mut fields, _| {
        let list = list.clone();
        let existing = existing.clone();
        async move {
            let name = txt(&fields, "name").to_lowercase().replace(' ', "-");
            if name.is_empty() || existing.contains(&name) {
                return Err(l
                    .t(
                        "Выберите уникальное название.",
                        "Choose a unique name.",
                        "Eindeutigen Namen wählen.",
                    )
                    .into());
            }
            for key in ["events", "skills"] {
                fields[key] = json!(csv(txt(&fields, key)));
            }
            if let Some(obj) = fields.as_object_mut() {
                obj.retain(|_, v| v != "");
            }
            let res = page.api.post("/api/webhooks", fields).await?;
            page.close();
            list.refresh();
            let receipt = list.child(&name);
            receipt.text(txt(&res, "url"), true);
            receipt.append(&heading(l.t(
                "Сохраните секрет сейчас. Он показывается один раз.",
                "Save this secret now. It is shown only once.",
                "Schlüssel jetzt sichern. Er wird nur einmal angezeigt.",
            )));
            let secret = gtk4::PasswordEntry::builder()
                .text(txt(&res, "secret"))
                .editable(false)
                .show_peek_icon(true)
                .hexpand(true)
                .build();
            let row = line(8);
            row.append(&secret);
            let copy = icon("edit-copy-symbolic", tr(l, "copy"));
            row.append(&copy);
            receipt.append(&row);
            copy.connect_clicked(move |b| {
                b.clipboard().set_text(&secret.text());
                receipt.toast(l.t("Скопировано", "Copied", "Kopiert"));
            });
            Ok(())
        }
    });
}
