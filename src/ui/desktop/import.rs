//! Foreign history is discovered by the connected Hermes host. A local
//! file is only uploaded after the user previews it and chooses to import.
use super::*;
use crate::desktop_api::sessions::conversation_text;
use crate::ui::markdown::render_markdown_into;

pub(super) fn show(p: &Page) {
    let l = p.l;
    let file = icon(
        "document-open-symbolic",
        l.t("Открыть файл JSON", "Open JSON file", "JSON-Datei öffnen"),
    );
    p.header(&file);
    p.action(&file, |p| async move {
        let file = match gtk4::FileDialog::new()
            .open_future(Some(p.mw.window()))
            .await
        {
            Ok(f) => f,
            Err(e) if e.matches(gtk4::DialogError::Dismissed) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let info = file
            .query_info_future(
                "standard::size",
                gtk4::gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
            )
            .await
            .map_err(|e| e.to_string())?;
        if info.size() > 32 * 1024 * 1024 {
            return Err(p
                .l
                .t(
                    "Файл больше 32 МБ",
                    "File exceeds 32 MB",
                    "Datei größer als 32 MB",
                )
                .into());
        }
        let (bytes, _) = file
            .load_contents_future()
            .await
            .map_err(|e| e.to_string())?;
        let data = gtk4::gio::spawn_blocking(move || serde_json::from_slice::<Value>(&bytes))
            .await
            .map_err(|_| "JSON")?
            .map_err(|e| e.to_string())?;
        local(&p, &data)?;
        Ok(())
    });
    let source = gtk4::DropDown::from_strings(&[l.t("Все", "All", "Alle"), "Claude Code", "Codex"]);
    p.header(&source);
    let offset = Rc::new(Cell::new(0u64));
    let idx = offset.clone();
    let page = p.clone();
    source.connect_selected_notify(move |_| {
        idx.set(0);
        page.refresh()
    });
    let source = source.downgrade();
    let idx = offset.clone();
    p.load(move|api|{
        let src=match source.upgrade().map(|s|s.selected()){
            Some(1)=>Some("claude"),Some(2)=>Some("codex"),_=>None,
        };
        let start=idx.get();
        async move{api.rpc("session.foreign.list",json!({"source":src,"offset":start})).await}
    },move|p,v|{
        let host=txt(v,"host");
        let bad=v["unreadable"].as_u64().unwrap_or_default();
        let tools=line(8);
        let note=if bad>0{format!("{host} · {} {bad}",l.t("Не прочитано","Unreadable","Nicht lesbar"))}else{host.into()};
        tools.append(&caption(&note));
        let start=offset.get();
        for (next,symbol,tip) in [
            ((start>0).then_some(start.saturating_sub(25)), "go-previous-symbolic",l.t("Назад","Back","Zurück")),
            (v["next_offset"].as_u64(),"go-next-symbolic",l.t("Далее","Next","Weiter")),
        ]{
            if let Some(next)=next{
                let b=icon(symbol,tip);
                let idx=offset.clone();
                let page=p.clone();
                b.connect_clicked(move |_|{idx.set(next);page.refresh()});
                tools.append(&b);
            }
        }
        p.append(&tools);
        let mut items=Vec::new();
        for chat in rows(&v["sessions"]){
            let id=txt(chat,"id").to_owned();
            if id.is_empty(){continue}
            let title=txt(chat,"title").to_owned();
            let subtitle=format!("{} · {} · {}\n{}\n{}",txt(chat,"label"),timestamp(&chat["mtime"]),chat["turn_count"],txt(chat,"cwd"),txt(chat,"excerpt"));
            let row=item("chat-message-new-symbolic",&title,&subtitle);
            let b=icon("go-next-symbolic",l.t("Предпросмотр","Preview","Vorschau"));
            row.append(&b);
            items.push((format!("{title} {subtitle}"),row));
            let list=p.clone();
            b.connect_clicked(move |_| {
                let page=list.child(&title);
                let key=id.clone();
                let id=id.clone();
                let title=title.clone();
                let parent=list.clone();
                page.load(move|api|{
                    let id=key.clone();
                    async move{api.rpc("session.foreign.preview",json!({"id":id})).await}
                },move|p,v|preview(p,&parent,&title,Some(id.clone()),v))
            });
        }
        if items.is_empty(){
            p.empty(Route::Import.icon(),l.t("Чатов не найдено","No conversations found","Keine Chats gefunden"),
                l.t("Здесь появятся чаты Claude Code и Codex на этом устройстве Hermes. Также можно выбрать файл JSON.","Claude Code and Codex chats on the Hermes host appear here. You can also open a JSON file.","Hier erscheinen Claude-Code- und Codex-Chats des Hermes-Hosts. Auch JSON-Dateien können geöffnet werden."));
        }else{p.searchable(items)}
    });
}

fn local(p: &Page, v: &Value) -> Result<()> {
    let l = p.l;
    let fallback = l.t("Из файла", "From file", "Aus Datei");
    let list = if v["sessions"].is_array() {
        rows(&v["sessions"])
    } else if v.is_array() && v[0]["messages"].is_array() {
        rows(v)
    } else {
        std::slice::from_ref(v)
    };
    let mut chats = Vec::new();
    for row in list {
        let messages = conversation_text(if row.is_array() {
            row
        } else {
            &row["messages"]
        });
        if messages.is_empty() {
            continue;
        }
        let title = row["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback)
            .to_owned();
        chats.push((title, json!({"total":messages.len(),"messages":messages})));
    }
    if chats.is_empty() {
        return Err(l
            .t(
                "В файле нет текста переписки",
                "No conversation text in this file",
                "Kein Chattext in dieser Datei",
            )
            .into());
    }
    if chats.len() == 1 {
        let (title, data) = chats.pop().unwrap();
        preview(&p.child(&title), p, &title, None, &data)
    } else {
        let page = p.child(fallback);
        let mut items = vec![];
        for (title, v) in chats {
            let row = item("text-x-generic-symbolic", &title, &v["total"].to_string());
            let b = icon(
                "go-next-symbolic",
                l.t("Предпросмотр", "Preview", "Vorschau"),
            );
            row.append(&b);
            items.push((title.clone(), row));
            let child = page.clone();
            b.connect_clicked(move |_| preview(&child.child(&title), &child, &title, None, &v));
        }
        page.searchable(items)
    }
    Ok(())
}

async fn archive_id(api: &Api, key: &str, old: &str) -> Result<String> {
    if !old.is_empty() {
        return Ok(old.into());
    }
    let result = api.rpc("session.foreign.import", json!({"id":key})).await?;
    result["session_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "Hermes did not return a session ID".into())
}

fn preview(p: &Page, list: &Page, title: &str, key: Option<String>, v: &Value) {
    let l = p.l;
    let old = txt(v, "already_imported").to_owned();
    // Preview the same projection that the copy actually sends; never promote
    // a Hermes internal wake to a user prompt (or an executable snippet).
    let messages = conversation_text(&v["messages"]);
    let truncated = flag(v, "truncated") || messages.len() > 40;
    p.append(&heading(&format!("{} · {}", title, v["total"])));
    p.append(&caption(l.t(
        "В новый чат попадут только реплики. Файлы, рассуждения, результаты инструментов и настройки останутся в источнике.",
        "The copy includes only conversation text. Files, reasoning, tool output and settings stay at the source.",
        "Nur der Gesprächsverlauf wird kopiert. Dateien, Gedanken, Werkzeugausgaben und Einstellungen bleiben in der Quelle.")));
    if truncated {
        p.append(&caption(l.t(
            "Предпросмотр сокращён. Импортируется весь диалог.",
            "Shortened preview. Imports the full conversation.",
            "Gekürzte Vorschau. Der ganze Chat wird importiert.",
        )))
    }
    let buttons = line(6);
    if let Some(key) = key.clone() {
        let open = button(if old.is_empty() {
            l.t("В историю", "Save to history", "Im Verlauf speichern")
        } else {
            l.t("Открыть в истории", "View in history", "Im Verlauf öffnen")
        });
        let parent = list.clone();
        let old = old.clone();
        p.action(&open, move |p| {
            let (key, old, parent) = (key.clone(), old.clone(), parent.clone());
            async move {
                let sid = archive_id(&p.api, &key, &old).await?;
                finish(&p, &parent, &sid);
                Ok(())
            }
        });
        buttons.append(&open);
    }
    let import = button(l.t("В новый чат", "Continue in new chat", "Neuer Chat"));
    import.add_css_class("suggested-action");
    import.set_sensitive(!messages.is_empty());
    let parent = list.clone();
    let title = title.to_owned();
    let complete = if flag(v, "truncated") {
        None
    } else {
        Some(Rc::new(v["messages"].clone()))
    };
    let id = format!("gtk-{}", uuid::Uuid::new_v4().simple());
    p.action(&import, move |p| {
        let (key, old, parent, complete, id, title) = (
            key.clone(),
            old.clone(),
            parent.clone(),
            complete.clone(),
            id.clone(),
            title.clone(),
        );
        async move {
            let model = p.mw.state().borrow().current_model.clone();
            let text = match complete {
                Some(text) => text,
                None => {
                    let sid = archive_id(&p.api, &key.unwrap_or_default(), &old).await?;
                    let mut data = p
                        .api
                        .get(&format!("/api/sessions/{}/export", enc(&sid)))
                        .await?;
                    Rc::new(Value::Array(crate::desktop_api::sessions::copy_text(
                        &data["messages"].take(),
                        true,
                    )))
                }
            };
            p.api.import_transcript(&id, &title, &model, &text).await?;
            finish(&p, &parent, &id);
            Ok(())
        }
    });
    buttons.append(&import);
    p.append(&buttons);
    for msg in messages.iter().take(40) {
        let user = msg["role"] == "user";
        let title = if user {
            l.t("Вы", "You", "Du")
        } else {
            l.t("Ассистент", "Assistant", "Assistent")
        };
        let section = column(5);
        let text = txt(msg, "content");
        section.add_css_class("desktop-item");
        section.append(&caption(title));
        // Never load local paths or remote images from an import preview.
        if user || text.contains("![") {
            let body = label(text);
            body.set_selectable(true);
            section.append(&body);
        } else {
            render_markdown_into(&section, text, l)
        }
        p.append(&section)
    }
}
fn finish(p: &Page, list: &Page, id: &str) {
    if !p.mw.owns(&p.api) {
        return;
    }
    p.mw.reload_history();
    if p.dialog.upgrade().is_some_and(|d| d.is_mapped()) && p.mw.resume_from(&p.api, id) {
        p.close();
        list.close();
    }
}
