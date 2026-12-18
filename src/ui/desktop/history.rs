use super::*;
use std::collections::BTreeMap;

pub(super) fn show(p: &Page) {
    browser(p, false)
}
pub(super) fn archive(p: &Page) {
    browser(p, true)
}

fn browser(p: &Page, archived: bool) {
    let l = p.l;
    let q = gtk4::SearchEntry::builder()
        .placeholder_text(l.t(
            "Поиск по тексту и ID",
            "Search messages and IDs",
            "Nach Inhalt und ID suchen",
        ))
        .search_delay(300)
        .hexpand(true)
        .build();
    let filter = gtk4::DropDown::from_strings(&[
        l.t("Все", "All", "Alle"),
        l.t("Архив", "Archived", "Archiviert"),
        l.t("Непрочитанные", "Unread", "Ungelesen"),
        l.t("Закреплённые", "Pinned", "Angeheftet"),
        l.t("Ветки", "Branches", "Zweige"),
    ]);
    if archived {
        filter.set_selected(1)
    }
    if let Some(h) = p.header.upgrade() {
        h.set_title_widget(Some(&q))
    }
    p.header(&filter);
    let offset = Rc::new(Cell::new(0));
    let page = p.clone();
    let idx = offset.clone();
    q.connect_search_changed(move |_| {
        idx.set(0);
        page.refresh()
    });
    let page = p.clone();
    let idx = offset.clone();
    filter.connect_selected_notify(move |_| {
        idx.set(0);
        page.refresh()
    });
    let idx = offset.clone();
    let q = q.downgrade();
    let filter = filter.downgrade();
    p.load(move|api|{
        let query=q.upgrade().map(|q|q.text().trim().to_string()).unwrap_or_default();
        let kind=filter.upgrade().map(|f|f.selected()).unwrap_or(0);
        let start=idx.get();
        async move{
            let mut result=if query.is_empty(){
                let view=if kind==1{"only"}else{"include"};
                api.get(&format!("/api/sessions?offset={start}&limit=50&min_messages=0&archived={view}&order=recent")).await?
            }else{
                let results=api.get(&format!("/api/sessions/search?q={}&limit=100",enc(&query))).await?;
                json!({"sessions":results["results"]})
            };
            result["filter"]=json!(kind);
            Ok(result)
        }
    },move|p,v|{
        let kind=v["filter"].as_u64().unwrap_or_default();
        let start=offset.get();
        let page=crate::protocol::parse_session_list(v);
        if start>0 || v["total"].as_u64().unwrap_or_default()>start+50{
            let controls=line(8);
            for (sym,to,tip) in [("go-previous-symbolic",start.saturating_sub(50),l.t("Назад","Back","Zurück")),("go-next-symbolic",start+50,l.t("Далее","Next","Weiter"))]{
                let b=icon(sym,tip);let p=p.clone();let offset=offset.clone();
                b.set_sensitive(to!=start && to<v["total"].as_u64().unwrap_or_default());
                b.connect_clicked(move |_|{offset.set(to);p.refresh()});
                controls.append(&b);
            }
            controls.append(&caption(&format!("{}–{} / {}",start+1,start+page.len() as u64,v["total"])));
            p.append(&controls);
        }
        let mut count=0;
        for s in page{
            if !(match kind{1=>s.archived,2=>s.unread,3=>s.pinned,4=>!s.parent_id.is_empty(),_=>true}){continue}
            count+=1;
            let subtitle=format!("{} · {} · {}\n{}",timestamp(&json!(s.last_active)),s.source,s.model,s.preview);
            let title=if s.title.is_empty(){tr(l,"new_session")}else{&s.title};
            let row=item(if s.pinned{"starred-symbolic"}else if s.unread{"mail-unread-symbolic"}else{"chat-message-new-symbolic"},title,&subtitle);
            let archive=icon(if s.archived{"edit-undo-symbolic"}else{"folder-symbolic"},if s.archived{l.t("Вернуть из архива","Restore","Wiederherstellen")}else{l.t("В архив","Archive","Archivieren")});
            let id=s.stored_id.clone();
            p.action(&archive,move|p|{let id=id.clone();let archived=s.archived;async move{
                p.api.edit_session(&id,"archive",if archived{json!({"archived":false})}else{json!({"archived":true,"pinned":false})}).await?;
                p.mw.reload_history();p.refresh();Ok(())
            }});
            row.append(&archive);
            let other=icon("window-new-symbolic",l.t("Открыть в новом окне","Open in new window","In neuem Fenster öffnen"));
            let mw=p.mw.clone();let id=s.stored_id.clone();
            other.connect_clicked(move |_|{if let Err(e)=mw.new_window(None,Some(&id)){mw.show_error(&e)}});
            row.append(&other);
            row.append(&open(p,s.stored_id,None));
            p.append(&row)
        }
        if count==0{p.empty(Route::History.icon(),l.t("Ничего не найдено","No matches","Keine Treffer"),"")}
    })
}

fn open(p: &Page, id: String, parent: Option<Page>) -> gtk4::Button {
    let b = icon(
        "go-next-symbolic",
        p.l.t("Открыть чат", "Open chat", "Chat öffnen"),
    );
    let p = p.clone();
    b.connect_clicked(move |_| {
        if p.mw.resume_from(&p.api, &id) {
            p.close();
            if let Some(ref parent) = parent {
                parent.close()
            }
        }
    });
    b
}

pub(super) fn projects(p: &Page) {
    let l = p.l;
    let create = button(l.t("Выбрать папку", "Choose folder", "Ordner wählen"));
    p.header(&create);
    let page = p.clone();
    create.connect_clicked(move |_| {
        folder_form(
            &page.child(Route::Projects.label(l)),
            None,
            Some(page.clone()),
        )
    });
    p.load(
        |api| async move {
            let mut sessions = Vec::new();
            loop {
                let v = api
                    .get(&format!(
                        "/api/sessions?offset={}&limit=200&archived=exclude&order=recent",
                        sessions.len()
                    ))
                    .await?;
                let items = rows(&v["sessions"]);
                sessions.extend_from_slice(items);
                if items.is_empty()
                    || sessions.len() >= v["total"].as_u64().unwrap_or(0) as usize
                    || sessions.len() >= 5000
                {
                    break;
                }
            }
            Ok(json!({"sessions":sessions}))
        },
        move |p, v| {
            let mut groups = BTreeMap::<&str, Vec<&Value>>::new();
            for row in rows(&v["sessions"]) {
                let path = txt(row, "cwd");
                if !path.is_empty() {
                    groups.entry(path).or_default().push(row)
                }
            }
            if groups.is_empty() {
                p.empty(
                    Route::Projects.icon(),
                    l.t("Нет проектов", "No projects", "Keine Projekte"),
                    l.t(
                        "Выберите рабочую папку для нового чата.",
                        "Choose a workspace for a new chat.",
                        "Wähle einen Ordner für einen neuen Chat.",
                    ),
                );
                return;
            }
            let mut items = vec![];
            for (dir, group) in groups {
                let item = item(
                    "folder-symbolic",
                    dir,
                    &format!("{} · {}", l.t("Чаты", "Chats", "Chats"), group.len()),
                );
                let add = icon("list-add-symbolic", tr(l, "new_session"));
                let path = dir.to_string();
                p.action(&add, move |p| create_at(p, path.clone(), None));
                item.append(&add);
                let more = icon(
                    "go-next-symbolic",
                    l.t("Показать чаты", "Show chats", "Chats anzeigen"),
                );
                let p = p.clone();
                let path = dir.to_string();
                let group = group.into_iter().cloned().collect::<Vec<_>>();
                more.connect_clicked(move |_| {
                    let list = p.child(&path);
                    for chat in &group {
                        let row = self::item(
                            "chat-message-new-symbolic",
                            txt(chat, "title"),
                            txt(chat, "preview"),
                        );
                        row.append(&open(&list, txt(chat, "id").into(), Some(p.clone())));
                        list.append(&row)
                    }
                });
                item.append(&more);
                items.push((dir.to_string(), item))
            }
            p.searchable(items);
        },
    )
}

pub(in crate::ui) fn choose_workspace(mw: &MainWindow, sid: &str) {
    if let Some(api) = mw.api() {
        let l = mw.lang();
        let page = Page::new(
            mw,
            api,
            l.t(
                "Переместить в проект",
                "Move to project",
                "In Projekt verschieben",
            ),
        );
        folder_form(&page, Some(sid.into()), None)
    }
}
fn folder_form(p: &Page, sid: Option<String>, parent: Option<Page>) {
    let l = p.l;
    let path = sid
        .as_ref()
        .and_then(|id| {
            p.mw.state()
                .borrow()
                .sessions
                .iter()
                .find(|r| &r.stored_id == id)
                .map(|s| s.cwd.clone())
        })
        .unwrap_or_default();
    let mut f = Form::new(p);
    let entry = f.line(
        "cwd",
        l.t(
            "Рабочая папка на сервере",
            "Workspace on the gateway",
            "Arbeitsordner auf dem Gateway",
        ),
        &path,
        "/…",
    );
    if p.api.native() {
        let browse = button(l.t("Выбрать папку", "Choose folder", "Ordner wählen"));
        p.append(&browse);
        p.action(&browse, move |p| {
            let entry = entry.clone();
            async move {
                if let Ok(folder) = gtk4::FileDialog::new()
                    .select_folder_future(Some(p.mw.window()))
                    .await
                {
                    if let Some(path) = folder.path() {
                        entry.set_text(&path.to_string_lossy())
                    }
                }
                Ok(())
            }
        });
    }
    f.submit(
        if sid.is_some() {
            tr(l, "save")
        } else {
            tr(l, "new_session")
        },
        move |p, v, _| {
            let sid = sid.clone();
            let parent = parent.clone();
            async move {
                let cwd = txt(&v, "cwd").trim().to_string();
                if cwd.is_empty() {
                    return Err(l
                        .t("Укажите папку", "Enter a folder", "Ordner eingeben")
                        .into());
                }
                if let Some(id) = sid {
                    p.api
                        .edit_session(&id, "workspace", json!({"cwd":cwd}))
                        .await?;
                    if p.mw.owns(&p.api) {
                        p.mw.reload_history();
                        p.mw.resume_from(&p.api, &id);
                    }
                    p.close();
                    Ok(())
                } else {
                    create_at(p, cwd, parent).await
                }
            }
        },
    )
}
async fn create_at(p: Page, cwd: String, parent: Option<Page>) -> Result<()> {
    let created=p.api.rpc("session.create",json!({"request_id":uuid::Uuid::new_v4().to_string(),"source":"gui","cwd":cwd,"cwd_explicit":true})).await?;
    if p.mw.resume_from(&p.api, txt(&created, "session_id")) {
        p.mw.reload_history();
        p.close();
        if let Some(parent) = parent {
            parent.close()
        }
    }
    Ok(())
}
