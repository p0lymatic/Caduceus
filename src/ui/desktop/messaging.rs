use super::*;

pub(super) fn state(v: &Value, l: Lang) -> String {
    match txt(v, "state") {
        "connected" | "running" => tr(l, "connected"),
        "disabled" => l.t("Отключено", "Disabled", "Deaktiviert"),
        "not_configured" => l.t("Не настроено", "Not configured", "Nicht eingerichtet"),
        "pending_restart" => l.t(
            "Нужен перезапуск",
            "Restart required",
            "Neustart erforderlich",
        ),
        "gateway_stopped" => l.t("Шлюз остановлен", "Gateway stopped", "Gateway gestoppt"),
        "connecting" => tr(l, "connecting"),
        "fatal" | "error" | "startup_failed" => l.t(
            "Ошибка подключения",
            "Connection error",
            "Verbindungsfehler",
        ),
        "" => "—",
        s => return human(s),
    }
    .into()
}

pub fn platforms(page: &Page) {
    let l = page.l;
    let hooks = icon(Route::Webhooks.icon(), Route::Webhooks.label(l));
    page.header(&hooks);
    let mw = page.mw.clone();
    hooks.connect_clicked(move |_| Route::Webhooks.open(&mw));
    let access = icon(Route::Pairing.icon(), Route::Pairing.label(l));
    page.header(&access);
    let mw = page.mw.clone();
    access.connect_clicked(move |_| Route::Pairing.open(&mw));
    let relay = icon(
        "network-workgroup-symbolic",
        l.t("Общие боты", "Team gateway", "Gemeinsame Bots"),
    );
    page.header(&relay);
    let parent = page.clone();
    relay.connect_clicked(move |_| links(&parent));
    page.load(
        |api| async move { api.get("/api/messaging/platforms").await },
        |p, v| {
            let l = p.l;
            let mut list = vec![];
            let mut platforms: Vec<_> = rows(&v["platforms"]).iter().collect();
            platforms.sort_by_key(|row| (!flag(row, "configured"), !flag(row, "enabled")));
            for platform in platforms {
                let name = txt(platform, "name");
                let id = txt(platform, "id");
                let detail = [
                    state(platform, l),
                    txt(platform, "error_message").to_string(),
                    txt(&platform["home_channel"], "name").to_string(),
                ]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join("   ·   ");
                let row = item(
                    if flag(platform, "configured") {
                        "chat-message-new-symbolic"
                    } else {
                        "list-add-symbolic"
                    },
                    name,
                    &detail,
                );
                if flag(platform, "configured") {
                    let test = icon(
                        "network-transmit-receive-symbolic",
                        l.t(
                            "Проверить подключение",
                            "Test connection",
                            "Verbindung testen",
                        ),
                    );
                    let url = format!("/api/messaging/platforms/{}/test", enc(id));
                    p.action(&test, move |p| {
                        let url = url.clone();
                        async move {
                            let res = p.api.post(&url, json!({})).await?;
                            p.toast(txt(&res, "message"));
                            p.refresh();
                            Ok(())
                        }
                    });
                    row.append(&test);
                }
                let edit = icon(
                    "go-next-symbolic",
                    l.t("Настроить", "Configure", "Einrichten"),
                );
                let platform = platform.clone();
                let parent = p.clone();
                edit.connect_clicked(move |_| configure(&parent, &platform));
                row.append(&edit);
                list.push((format!("{name} {id} {detail}"), row));
            }
            for entry in rows(&v["available"]) {
                let name = txt(entry, "title");
                let row = item("folder-download-symbolic", name, txt(entry, "summary"));
                let install = button(l.t("Установить", "Install", "Installieren"));
                if !txt(entry, "blocked_reason").is_empty() {
                    install.set_sensitive(false);
                    install.set_tooltip_text(Some(txt(entry, "blocked_reason")));
                }
                let detail = format!("{}\n{}", name, txt(entry, "disclosure"));
                let url = format!("/api/messaging/catalog/{}/install", enc(txt(entry, "name")));
                p.action(&install, move |p| {
                    let detail = detail.clone();
                    let url = url.clone();
                    async move {
                        if p.confirm(
                            l.t(
                                "Установить расширение",
                                "Install extension",
                                "Erweiterung installieren",
                            ),
                            &detail,
                        )
                        .await
                        {
                            p.api.post(&url, json!({})).await?;
                            p.refresh();
                        }
                        Ok(())
                    }
                });
                row.append(&install);
                list.push((name.into(), row));
            }
            if list.is_empty() {
                p.empty(
                    "chat-message-new-symbolic",
                    l.t(
                        "Каналы недоступны",
                        "Channels unavailable",
                        "Keine Kanäle verfügbar",
                    ),
                    "",
                );
            } else {
                p.searchable(list);
            }
        },
    );
}

fn configure(parent: &Page, v: &Value) {
    let l = parent.l;
    let page = parent.child(txt(v, "name"));
    let id = txt(v, "id");
    page.text(txt(v, "description"), false);
    if !txt(v, "error_message").is_empty() {
        page.text(txt(v, "error_message"), false);
    }
    if txt(v, "docs_url").starts_with("https://") {
        page.append(&gtk4::LinkButton::with_label(
            txt(v, "docs_url"),
            l.t("Инструкция", "Setup guide", "Anleitung"),
        ));
    }
    if matches!(id, "telegram" | "whatsapp") {
        let start = button(l.t(
            "Подключить по QR-коду",
            "Connect with QR code",
            "Mit QR-Code verbinden",
        ));
        page.append(&start);
        let id = id.to_string();
        let parent = parent.clone();
        let edit = page.clone();
        start.connect_clicked(move |_| onboard(&parent, &edit, &id));
    }
    let mut form = Form::new(&page);
    form.check(
        "_enabled",
        l.t("Включено", "Enabled", "Aktiviert"),
        flag(v, "enabled"),
    );
    if !txt(v, "ingress_url").is_empty() {
        page.text(txt(v, "ingress_url"), true);
    }
    let mut advanced = false;
    let mut fields: Vec<_> = rows(&v["env_vars"]).iter().collect();
    fields.sort_by_key(|f| flag(f, "advanced"));
    for field in fields {
        if !advanced && flag(field, "advanced") {
            advanced = true;
            page.append(&heading(l.t("Дополнительно", "Advanced", "Erweitert")));
        }
        let key = txt(field, "key");
        let mut name = [txt(field, "prompt"), txt(field, "description")]
            .into_iter()
            .find(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| human(&key.to_lowercase()));
        if flag(field, "required") {
            name.push_str(" *");
        }
        let set = flag(field, "is_set");
        let hint = if set {
            l.t(
                "Сохранено. Оставьте пустым, чтобы не менять.",
                "Saved. Leave blank to keep.",
                "Gespeichert. Leer lassen zum Beibehalten.",
            )
        } else {
            ""
        };
        if flag(field, "is_password") {
            form.secret(key, &name, hint);
        } else {
            form.line(key, &name, txt(field, "value"), hint);
        }
        if !txt(field, "help").is_empty() {
            page.append(&caption(txt(field, "help")));
        }
        if set {
            form.check(
                &format!("_clear:{key}"),
                l.t(
                    "Удалить сохранённое значение",
                    "Clear saved value",
                    "Gespeicherten Wert löschen",
                ),
                false,
            );
        }
    }
    let url = format!("/api/messaging/platforms/{}", enc(id));
    let parent = parent.clone();
    form.submit(tr(l, "save"), move |page, _, changed| {
        let parent = parent.clone();
        let url = url.clone();
        async move {
            let payload = update(&changed);
            if !rows(&payload["clear_env"]).is_empty()
                && !page
                    .confirm(tr(l, "delete"), &joined(&payload["clear_env"]))
                    .await
            {
                return Ok(());
            }
            if changed != json!({}) {
                let result = page.api.put(&url, payload).await?;
                if result["live"]["applied"] == false || result["hot_served"] == false {
                    let detail = txt(&result["live"], "detail");
                    parent.toast(if detail.is_empty() {
                        l.t(
                            "Сохранено. Перезапустите шлюз.",
                            "Saved. Restart the gateway.",
                            "Gespeichert. Gateway neu starten.",
                        )
                    } else {
                        detail
                    });
                } else {
                    parent.toast(l.t(
                        "Настройки сохранены",
                        "Settings saved",
                        "Einstellungen gespeichert",
                    ));
                }
                parent.refresh();
            }
            page.close();
            Ok(())
        }
    });
}

fn update(changed: &Value) -> Value {
    let mut env = json!({});
    let mut clear = vec![];
    if let Some(fields) = changed.as_object() {
        for (k, v) in fields {
            if let Some(key) = k.strip_prefix("_clear:") {
                if v == true {
                    clear.push(key);
                }
            } else if k != "_enabled" && v != "" && changed[format!("_clear:{k}")] != true {
                env[k] = v.clone();
            }
        }
    }
    let mut payload = json!({"env":env,"clear_env":clear});
    if changed["_enabled"].is_boolean() {
        payload["enabled"] = changed["_enabled"].clone();
    }
    payload
}

pub fn pairing(page: &Page) {
    page.load(|api|async move{api.get("/api/pairing").await},|p,v|{
        let l=p.l;
        for (key,section) in [("pending",l.t("Запросы","Pending requests","Anfragen")),("approved",l.t("Доступ разрешён","Approved","Zugelassen"))] {
            p.append(&heading(section));
            if rows(&v[key]).is_empty(){p.append(&caption(l.t("Список пуст","No entries","Keine Einträge")));}
            for user in rows(&v[key]){
                let pending=key=="pending";
                let platform=txt(user,"platform");
                let name=format!("{}   {}",txt(user,"user_name"),txt(user,"user_id"));
                let row=item("avatar-default-symbolic",&name,human(platform).as_str());
                let action=if pending{l.t("Разрешить","Approve","Zulassen")}else{l.t("Отозвать","Revoke","Entziehen")};
                let b=button(action);let payload=if pending{
                    json!({"platform":platform,"profile":p.api.profile,"request_id":txt(user,"request_id")})
                }else{json!({"platform":platform,"profile":p.api.profile,"user_id":txt(user,"user_id")})};
                let detail=format!("{} · {}",human(platform),name);
                p.action(&b,move|p|{
                    let payload=payload.clone();let detail=detail.clone();
                    async move{
                        if p.confirm(action,&detail).await {
                            p.api.post(if pending{"/api/pairing/approve"}else{"/api/pairing/revoke"},payload).await?;
                            p.refresh();
                        }Ok(())
                    }
                });row.append(&b);p.append(&row);
            }
        }
    });
}

fn links(parent: &Page) {
    let l = parent.l;
    let page = parent.child(l.t("Общие боты", "Team gateway", "Gemeinsame Bots"));
    page.load(
        |api| async move { api.get("/api/messaging/relay").await },
        |p, v| {
            let l = p.l;
            if txt(v, "managed_by") == "portal" && txt(v, "portal_url").starts_with("https://") {
                p.append(&gtk4::LinkButton::with_label(
                    txt(v, "portal_url"),
                    l.t(
                        "Управление в портале",
                        "Manage in portal",
                        "Im Portal verwalten",
                    ),
                ));
                return;
            }
            if rows(&v["platforms"]).is_empty() {
                p.empty(
                    "network-workgroup-symbolic",
                    l.t(
                        "Нет общих каналов",
                        "No shared channels",
                        "Keine gemeinsamen Kanäle",
                    ),
                    "",
                );
            }
            for platform in rows(&v["platforms"]) {
                let key = txt(platform, "platform");
                let row = item("network-workgroup-symbolic", &human(key), "");
                let add = button(l.t("Привязать", "Link account", "Verknüpfen"));
                let path = format!("/api/messaging/relay/{}/link", enc(key));
                p.action(&add, move |page| {
                    let path = path.clone();
                    async move {
                        let link = page.api.post(&path, json!({})).await?;
                        let child = page.child(l.t(
                            "Привязка аккаунта",
                            "Link account",
                            "Konto verknüpfen",
                        ));
                        child.text(
                            l.t(
                                "Отправьте боту эту команду",
                                "Send this command to the bot",
                                "Sende dem Bot diesen Befehl",
                            ),
                            false,
                        );
                        child.text(txt(&link, "command"), true);
                        if txt(&link, "bot_url").starts_with("https://") {
                            child.append(&gtk4::LinkButton::with_label(
                                txt(&link, "bot_url"),
                                l.t("Открыть бота", "Open bot", "Bot öffnen"),
                            ));
                        }
                        let check = button(tr(l, "refresh"));
                        child.append(&check);
                        let url = format!("/api/messaging/relay/link/{}", enc(txt(&link, "code")));
                        child.action(&check, move |child| {
                            let url = url.clone();
                            let page = page.clone();
                            async move {
                                let res = child.api.get(&url).await?;
                                child.toast(&format!(
                                    "{} {}",
                                    human(txt(&res, "state")),
                                    txt(&res, "reason")
                                ));
                                page.refresh();
                                Ok(())
                            }
                        });
                        Ok(())
                    }
                });
                row.append(&add);
                p.append(&row);
                for account in rows(&platform["accounts"]) {
                    let id = txt(account, "platformUserId");
                    let name = format!(
                        "{}  {}",
                        txt(account, "displayName"),
                        txt(account, "handle")
                    );
                    let row = item("avatar-default-symbolic", &name, id);
                    let remove = icon("list-remove-symbolic", tr(l, "delete"));
                    row.append(&remove);
                    let url = format!("/api/messaging/relay/{}/accounts/{}", enc(key), enc(id));
                    p.action(&remove, move |p| {
                        let url = url.clone();
                        let name = name.clone();
                        async move {
                            if p.confirm(tr(p.l, "delete"), &name).await {
                                p.api.delete(&url).await?;
                                p.refresh();
                            }
                            Ok(())
                        }
                    });
                    p.append(&row);
                }
            }
        },
    );
}

fn qr(payload: &str) -> Result<gtk4::DrawingArea> {
    // Render in process. Pairing strings must not go to a QR web service.
    let code = qrcode::QrCode::new(payload).map_err(|e| e.to_string())?;
    let size = code.width();
    let cells = code.to_colors();
    let area = gtk4::DrawingArea::builder()
        .content_width(260)
        .content_height(260)
        .halign(gtk4::Align::Center)
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let step = (w.min(h) as usize / (size + 8)).max(1) as f64;
        let x = (w as f64 - size as f64 * step) / 2.;
        let y = (h as f64 - size as f64 * step) / 2.;
        cr.set_source_rgb(1., 1., 1.);
        let _ = cr.paint();
        cr.set_source_rgb(0., 0., 0.);
        for (i, c) in cells.iter().enumerate() {
            if *c == qrcode::Color::Dark {
                cr.rectangle(
                    x.floor() + (i % size) as f64 * step,
                    y.floor() + (i / size) as f64 * step,
                    step,
                    step,
                );
            }
        }
        let _ = cr.fill();
    });
    Ok(area)
}

fn onboard(list: &Page, edit: &Page, platform: &str) {
    let l = edit.l;
    let tg = platform == "telegram";
    let p = edit.child(if tg { "Telegram" } else { "WhatsApp" });
    let mut form = Form::new(&p);
    if tg {
        p.text(
            l.t(
                "Hermes запросит ссылку для нового бота у сервиса настройки Telegram.",
                "Hermes will request a new bot link from the Telegram setup service.",
                "Hermes fordert einen neuen Bot-Link beim Telegram-Einrichtungsdienst an.",
            ),
            false,
        );
        form.line(
            "bot_name",
            l.t("Имя бота", "Bot name", "Bot-Name"),
            "Hermes Agent",
            "",
        );
    } else {
        form.choice(
            "mode",
            l.t("Режим", "Mode", "Modus"),
            &json!("bot"),
            &[
                (json!("bot"), l.t("Бот", "Bot", "Bot")),
                (
                    json!("self-chat"),
                    l.t("Чат с собой", "Self chat", "Selbstchat"),
                ),
            ],
        );
        form.line(
            "allowed_users",
            l.t("Разрешённые номера", "Allowed numbers", "Erlaubte Nummern"),
            "",
            "+380…, +49…",
        );
    }
    let base = format!("/api/messaging/{platform}/onboarding");
    let list = list.clone();
    let edit = edit.clone();
    form.submit(l.t("Получить код","Get code","Code anfordern"),move|p,values,_|{
        let base=base.clone();let edit=edit.clone();let list=list.clone();
        async move{
            let start=p.api.post(&format!("{base}/start"),values.clone()).await?;
            let id=txt(&start,"pairing_id");
            if id.is_empty(){return Err(l.t("Сервис не выдал код","No pairing code returned","Kein Kopplungscode erhalten").into());}
            let pairing=format!("{base}/{}",enc(id));
            if let Some(dialog)=p.dialog.upgrade(){
                let url=pairing.clone();let api=p.api.clone();
                let completed=Rc::new(Cell::new(false));let done=completed.clone();
                dialog.connect_closed(move |_|{
                    if !done.get(){let api=api.clone();let url=url.clone();glib::spawn_future_local(async move{let _=api.delete(&url).await;});}
                });
                if let Some(submit)=p.submit_button.borrow().as_ref().and_then(|b|b.upgrade()){submit.set_visible(false);}
                let Some(body)=p.body.upgrade() else{return Ok(())};
                clear(&body);
                p.append(&heading(l.t("Сканируйте код на телефоне","Scan the code with your phone","Code mit dem Handy scannen")));
                let visual=column(6);p.append(&visual);
                let mut payload=txt(&start,"qr_payload").to_owned();
                if !payload.is_empty(){visual.append(&qr(&payload)?);}
                if txt(&start,"deep_link").starts_with("https://t.me/"){
                    p.append(&gtk4::LinkButton::with_label(txt(&start,"deep_link"),l.t("Открыть Telegram","Open Telegram","Telegram öffnen")));
                }
                let cancel=button(tr(l,"cancel"));let abort=p.clone();cancel.connect_clicked(move |_|abort.close());p.append(&cancel);
                let mut status=start;
                loop{
                    if matches!(txt(&status,"status"),"ready"|"connected"){break;}
                    if matches!(txt(&status,"status"),"expired"|"error"|"failed"){
                        return Err(format!("{} {}",human(txt(&status,"status")),txt(&status,"error")));
                    }
                    glib::timeout_future(std::time::Duration::from_secs(2)).await;
                    if !dialog.is_mapped(){return Ok(());}
                    status=p.api.get(&pairing).await?;
                    if !dialog.is_mapped(){return Ok(());}
                    let next=txt(&status,"qr_payload");
                    if !next.is_empty()&&next!=payload{clear(&visual);visual.append(&qr(next)?);payload=next.into();}
                }
                clear(&body);
                p.append(&heading(if tg{txt(&status,"bot_username")}else{txt(&status,"account_name")}));
                let mut finish=Form::new(&p);
                let key=if tg{"allowed_user_ids"}else{"allowed_users"};
                finish.line(key,l.t("Кому разрешён доступ","Allowed users","Zugelassene Nutzer"),if tg{txt(&status,"owner_user_id")}else{txt(&values,key)},"");
                p.append(&caption(l.t("Hermes сохранит настройки и может перезапустить шлюз.","Hermes will save these settings and may restart the gateway.","Hermes speichert die Einstellungen und kann das Gateway neu starten.")));

                finish.submit(l.t("Подключить","Connect","Verbinden"),move|p,fields,_|{
                    let pairing=pairing.clone();let list=list.clone();let edit=edit.clone();let completed=completed.clone();
                    async move{
                        let body=if tg{json!({"allowed_user_ids":csv(txt(&fields,key)),"profile":p.api.profile})}else{fields};
                        let res=p.api.post(&format!("{pairing}/apply"),body).await?;
                        completed.set(true);p.close();edit.close();list.refresh();
                        if flag(&res,"needs_restart"){list.toast(l.t("Перезапустите шлюз","Restart the gateway","Gateway neu starten"));}
                        Ok(())
                    }
                });
            }
            Ok(())
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unchanged_secrets_are_never_written_or_cleared() {
        assert_eq!(
            update(&json!({"_enabled":false,"TOKEN":"","CHATS":"1,2"})),
            json!({"env":{"CHATS":"1,2"},"clear_env":[],"enabled":false})
        );
        assert_eq!(
            update(&json!({"_clear:TOKEN":true,"TOKEN":"typed"})),
            json!({"env":{},"clear_env":["TOKEN"]})
        );
    }
}
