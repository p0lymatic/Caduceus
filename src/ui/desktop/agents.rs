use super::*;
use crate::agents::Agent;

pub(super) fn show(p: &Page) {
    let l = p.l;
    let Some(sid) = p.mw.active_id() else {
        p.empty(
            Route::Agents.icon(),
            l.t("Выберите чат", "Choose a chat", "Chat wählen"),
            l.t(
                "Здесь появятся его агенты и процессы.",
                "Its agents and processes will appear here.",
                "Hier erscheinen die Agenten und Prozesse des Chats.",
            ),
        );
        return;
    };
    let stop = button(l.t("Остановить все", "Stop all", "Alle stoppen"));
    let session = sid.clone();
    p.action(&stop, move |p| {
        let session = session.clone();
        async move {
            if p.confirm(
                l.t("Остановить все", "Stop all", "Alle stoppen"),
                l.t(
                    "Остановить фоновые процессы и поручения этого чата?",
                    "Stop this chat’s background processes and delegations?",
                    "Hintergrundprozesse und Aufträge dieses Chats stoppen?",
                ),
            )
            .await
            {
                let r = p
                    .api
                    .rpc("process.stop", json!({"session_id":session}))
                    .await?;
                p.toast(&format!(
                    "{} · {}",
                    l.t("Остановлено", "Stopped", "Gestoppt"),
                    r["killed"].as_u64().unwrap_or_default()
                        + r["delegations"].as_u64().unwrap_or_default()
                ));
                p.refresh()
            }
            Ok(())
        }
    });
    p.header(&stop);
    let mw = p.mw.clone();
    let session = sid.clone();
    p.load(move|api|{
        let session=session.clone();
        let rev=mw.state().borrow().rosters.get(&session).map(|r|r.revision).unwrap_or_default();
        async move {
            let args=json!({"session_id":session});
            let (agents,processes)=futures_util::join!(api.rpc("subagent.list",args.clone()),api.rpc("process.list",args));
            Ok(json!({"rev":rev,"agents":agents.unwrap_or_else(|e|json!({"error":e})),"processes":processes.unwrap_or_else(|e|json!({"error":e}))}))
        }
    },move|p,v|{
        if !p.api.is_active(){return}
        let mut st=p.mw.state().borrow_mut();
        let roster=st.rosters.entry(sid.clone()).or_default();
        roster.reconcile(v["rev"].as_u64().unwrap_or(0),&v["agents"]);
        let children=roster.agents.clone();
        let rev=roster.revision;
        drop(st);
        p.mw.refresh_agents_count();
        for key in ["agents","processes"] {
            if let Some(e)=v[key]["error"].as_str(){p.append(&caption(e));}
        }
        let processes=rows(&v["processes"]["processes"]);
        let running=children.iter().any(Agent::active)||processes.iter().any(|r|r["status"]=="running");
        stop.set_sensitive(running);
        if processes.is_empty() && children.is_empty() && v["agents"]["subagents"].is_array() && v["processes"]["processes"].is_array(){
            p.empty(Route::Agents.icon(),l.t("Нет фоновых задач","No background tasks","Keine Hintergrundaufgaben"),l.t("Здесь появятся поручения и процессы текущего чата.","Delegations and processes in the current chat will appear here.","Hier erscheinen Aufträge und Prozesse des aktuellen Chats."));
        }
        if !children.is_empty() {
            p.append(&heading(Route::Agents.label(l)));
            for a in &children {
                let d=&a.data;
                let text=[status(l,txt(d,"status")),txt(d,"model"),txt(d,"tool_name"),txt(d,"last_tool"),a.log.back().map(|s|s.as_str()).unwrap_or_default()].into_iter().filter(|s|!s.is_empty()).collect::<Vec<_>>().join("  ·  ");
                let row=item(if a.active(){"media-playback-start-symbolic"} else if d["status"]=="completed"{"object-select-symbolic"}else{"dialog-warning-symbolic"},goal(d,l),&text);
                let mut depth=d["depth"].as_i64().unwrap_or_default().clamp(0,5) as i32;
                if depth==0 && children.iter().any(|c|c.id==txt(d,"parent_id")) {depth=1}
                row.set_margin_start(14*depth);
                if a.active() && !txt(d,"subagent_id").is_empty() {
                    let args=json!({"session_id":sid,"subagent_id":a.id});
                    if d["accepting_steer"]!=false {
                        let btn=icon("mail-send-symbolic",l.t("Уточнить задачу","Steer","Anweisung senden"));
                        let p=p.clone();let args=args.clone();
                        btn.connect_clicked(move |_|steer(&p,args.clone()));
                        row.append(&btn);
                    }
                    row.append(&interrupt(p,"subagent.interrupt",args,goal(d,l)));
                }
                let more=icon("go-next-symbolic",l.t("Подробнее","Details","Details"));
                let parent=p.clone();let sid=sid.clone();let a=a.clone();
                more.connect_clicked(move |_|details(&parent,&sid,&a));
                row.append(&more);p.append(&row)
            }
        }
        if !processes.is_empty(){p.append(&heading(l.t("Процессы","Processes","Prozesse")))}
        for r in processes {
            let id=txt(r,"session_id");
            let title=txt(r,"command");
            let exit=r["exit_code"].as_i64().map(|n|format!(" · exit {n}")).unwrap_or_default();
            let row=item("utilities-terminal-symbolic",title,&format!("{}{} · {}",status(l,txt(r,"status")),exit,timestamp(&r["started_epoch"])));
            if r["status"]=="running" && !id.is_empty() {
                row.append(&interrupt(p,"process.kill",json!({"session_id":sid,"process_id":id}),title));
            }
            let btn=icon("go-next-symbolic",l.t("Показать вывод","Show output","Ausgabe zeigen"));
            let parent=p.clone();let sid=sid.clone();let r=r.clone();
            btn.connect_clicked(move |_|process_log(&parent,&sid,&r));
            row.append(&btn);p.append(&row);
        }
        let sid=sid.clone();
        p.watch(2,move |p| running || p.mw.state().borrow().rosters.get(&sid).is_some_and(|r|r.revision!=rev));
    });
}
fn status(l: Lang, s: &str) -> &str {
    match s {
        "completed" => l.t("Готово", "Completed", "Fertig"),
        "failed" => l.t("Ошибка", "Failed", "Fehlgeschlagen"),
        "interrupted" => l.t("Остановлен", "Interrupted", "Unterbrochen"),
        "exited" => l.t("Завершён", "Exited", "Beendet"),
        "queued" => l.t("В очереди", "Queued", "Wartet"),
        "running" => l.t("Работает", "Running", "Läuft"),
        other => other,
    }
}
fn goal(d: &Value, l: Lang) -> &str {
    d["goal"].as_str().unwrap_or(l.t("Агент", "Agent", "Agent"))
}
fn interrupt(p: &Page, method: &'static str, args: Value, title: &str) -> gtk4::Button {
    let l = p.l;
    let title = title.to_string();
    let action = l.t("Остановить", "Stop", "Stoppen");
    let btn = icon("media-playback-stop-symbolic", action);
    p.action(&btn, move |p| {
        let args = args.clone();
        let title = title.clone();
        async move {
            if p.confirm(action, &title).await {
                let v = p.api.rpc(method, args).await?;
                p.refresh();
                if v["found"] == false || v["success"] == false || v["error"].is_string() {
                    return Err(v["error"]
                        .as_str()
                        .unwrap_or(l.t(
                            "Задача уже завершена",
                            "The task has ended",
                            "Aufgabe schon beendet",
                        ))
                        .to_string());
                }
            }
            Ok(())
        }
    });
    btn
}
fn steer(p: &Page, args: Value) {
    let l = p.l;
    let page = p.child(l.t("Уточнить задачу", "Steer agent", "Agent anweisen"));
    let mut form = Form::new(&page);
    form.multi("text", l.t("Указания", "Instructions", "Anweisungen"), "");
    form.submit(
        l.t("Отправить", "Send", "Senden"),
        move |p, all, _| {
            let mut args = args.clone();
            async move {
                if txt(&all, "text").trim().is_empty() {
                    return Err(l
                        .t(
                            "Введите указания",
                            "Enter instructions",
                            "Anweisungen eingeben",
                        )
                        .into());
                }
                args["text"] = all["text"].clone();
                let v = p.api.rpc("subagent.steer", args).await?;
                if v["status"] != "queued" {
                    return Err(l
                        .t(
                            "Агент больше не принимает указания.",
                            "The agent no longer accepts instructions.",
                            "Der Agent nimmt keine Anweisungen mehr an.",
                        )
                        .into());
                }
                p.close();
                Ok(())
            }
        },
    )
}
fn details(p: &Page, sid: &str, a: &Agent) {
    let l = p.l;
    let page = p.child(l.t("Ход работы", "Agent activity", "Aktivität"));
    let sid = sid.to_string();
    let id = a.id.clone();
    let fallback = a.clone();
    page.load(
        move |api| {
            let args = json!({"session_id":sid,"subagent_id":id});
            let live = fallback.active() && !txt(&fallback.data, "subagent_id").is_empty();
            async move {
                let result = if live {
                    api.rpc("subagent.tail", args.clone())
                        .await
                        .unwrap_or_else(|e| json!({"error":e}))
                } else {
                    Value::Null
                };
                Ok(json!({"args":args,"tail":result}))
            }
        },
        {
            let fallback = a.clone();
            move |p, r| {
                let sid = txt(&r["args"], "session_id");
                let a =
                    p.mw.state()
                        .borrow()
                        .rosters
                        .get(sid)
                        .and_then(|row| row.agents.iter().find(|i| i.id == fallback.id))
                        .unwrap_or(&fallback)
                        .clone();
                let d = &a.data;
                p.append(&heading(goal(d, l)));
                p.text(
                    &format!("{}  {}", status(l, txt(d, "status")), txt(d, "model")),
                    false,
                );
                for (key, title) in [
                    ("tool_count", l.t("Вызовы", "Tool calls", "Aufrufe")),
                    ("duration_seconds", l.t("Секунды", "Seconds", "Sekunden")),
                    ("cost_usd", "USD"),
                    (
                        "input_tokens",
                        l.t("Входящие токены", "Input tokens", "Eingabetokens"),
                    ),
                    (
                        "output_tokens",
                        l.t("Исходящие токены", "Output tokens", "Ausgabetokens"),
                    ),
                    ("files_read", l.t("Прочитано", "Files read", "Gelesen")),
                    (
                        "files_written",
                        l.t("Записано", "Files written", "Geschrieben"),
                    ),
                ] {
                    if !d[key].is_null() {
                        p.text(
                            &format!(
                                "{} · {}",
                                title,
                                if d[key].is_array() {
                                    joined(&d[key])
                                } else {
                                    d[key].to_string()
                                }
                            ),
                            false,
                        )
                    }
                }
                let child = txt(d, "child_session_id").to_string();
                if !child.is_empty() {
                    let btn = button(l.t(
                        "Открыть в новом окне",
                        "Open in new window",
                        "In neuem Fenster öffnen",
                    ));
                    let parent = p.clone();
                    btn.connect_clicked(move |_| {
                        if let Err(e) = parent
                            .mw
                            .new_window(Some(&parent.api.profile), Some(&child))
                        {
                            parent.error(&e)
                        }
                    });
                    p.append(&btn);
                }
                for s in &a.log {
                    p.text(s, false)
                }
                let tail = &r["tail"];
                if flag(tail, "available") {
                    p.append(&heading(l.t("Журнал", "Live output", "Live-Ausgabe")));
                    if flag(tail, "truncated") {
                        p.append(&caption("…"))
                    }
                    p.text(txt(tail, "text"), true);
                } else if tail["error"].is_string() {
                    p.append(&caption(txt(tail, "error")))
                }
                if a.active() {
                    p.watch(3, |_| true)
                }
            }
        },
    );
}
fn process_log(p: &Page, sid: &str, r: &Value) {
    let l = p.l;
    let page = p.child(l.t("Вывод процесса", "Process output", "Prozessausgabe"));
    let sid = sid.to_string();
    let id = txt(r, "session_id").to_string();
    let r = r.clone();
    page.load(
        move |api| {
            let sid = sid.clone();
            async move { api.rpc("process.list", json!({"session_id":sid})).await }
        },
        move |p, v| {
            let found = rows(&v["processes"])
                .iter()
                .find(|v| txt(v, "session_id") == id);
            let d = found.unwrap_or(&r);
            p.append(&heading(txt(d, "command")));
            p.text(txt(d, "output_tail"), true);
            if found.is_some() && d["status"] == "running" {
                p.watch(3, |_| true)
            }
        },
    );
}
