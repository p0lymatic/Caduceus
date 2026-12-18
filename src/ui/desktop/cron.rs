use super::*;

fn path(api: &Api, resource: &str) -> String {
    format!("/api/cron/{resource}?profile={}", enc(&api.profile))
}
fn job_path(api: &Api, id: &str, suffix: &str) -> String {
    path(api, &format!("jobs/{}{suffix}", enc(id)))
}
fn title(job: &Value) -> String {
    ["name", "prompt", "script", "id"]
        .iter()
        .map(|k| txt(job, k).trim())
        .find(|s| !s.is_empty())
        .unwrap_or("Cron")
        .chars()
        .take(80)
        .collect()
}
fn schedule(job: &Value) -> &str {
    [
        txt(&job["schedule"], "expr"),
        txt(job, "schedule_display"),
        txt(&job["schedule"], "display"),
        txt(job, "schedule"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("")
}
fn active(job: &Value) -> bool {
    matches!(txt(job, "state"), "running")
        || ["live_execution", "latest_execution"]
            .iter()
            .any(|k| matches!(txt(&job[k], "status"), "running" | "claimed"))
}
fn paused(job: &Value) -> bool {
    matches!(txt(job, "state"), "paused" | "disabled" | "completed") || job["enabled"] == false
}
fn status(job: &Value, l: Lang) -> String {
    let state = if active(job) {
        l.t("Выполняется", "Running", "Läuft")
    } else if txt(job, "state") == "completed" {
        l.t("Завершено", "Completed", "Abgeschlossen")
    } else if paused(job) {
        l.t("Пауза", "Paused", "Pausiert")
    } else if !txt(job, "last_error").is_empty() {
        l.t("Ошибка", "Error", "Fehler")
    } else {
        l.t("По расписанию", "Scheduled", "Geplant")
    };
    let mut parts = vec![state.to_string(), schedule(job).into()];
    if !paused(job) && !job["next_run_at"].is_null() {
        let next = timestamp(&job["next_run_at"]);
        let overdue = chrono::DateTime::parse_from_rfc3339(txt(job, "next_run_at"))
            .is_ok_and(|at| at.timestamp() + 900 < chrono::Utc::now().timestamp());
        let label = if overdue {
            l.t("Пропущено", "Overdue", "Überfällig")
        } else {
            l.t("Далее", "Next", "Nächster Lauf")
        };
        parts.push(format!("{label} {next}"));
    }
    parts.retain(|s| !s.is_empty());
    parts.join("   ·   ")
}

pub fn jobs(p: &Page) {
    let l = p.l;
    let add = button(l.t("Создать", "New job", "Neuer Auftrag"));
    add.add_css_class("suggested-action");
    p.header(&add);
    let templates = icon(
        "view-grid-symbolic",
        l.t("Шаблоны", "Blueprints", "Vorlagen"),
    );
    p.header(&templates);
    let parent = p.clone();
    add.connect_clicked(move |_| editor(&parent, &Value::Null));
    let parent = p.clone();
    templates.connect_clicked(move |_| blueprints(&parent));
    p.load(
        |api| async move { api.get(&path(&api, "jobs")).await },
        |p, v| {
            let l = p.l;
            if rows(v).is_empty() {
                p.empty(
                    "alarm-symbolic",
                    l.t("Пока нет задач", "No scheduled jobs", "Noch keine Aufträge"),
                    l.t(
                        "Создайте задачу или выберите готовый шаблон.",
                        "Create a job or start with a blueprint.",
                        "Erstelle einen Auftrag oder nutze eine Vorlage.",
                    ),
                );
                let b = button(l.t("Выбрать шаблон", "Browse blueprints", "Vorlagen ansehen"));
                b.set_halign(gtk4::Align::Center);
                let page = p.clone();
                b.connect_clicked(move |_| blueprints(&page));
                p.append(&b);
                return;
            }
            let mut items = vec![];
            for job in rows(v) {
                let name = title(job);
                let row = item(
                    if active(job) {
                        "media-playback-start-symbolic"
                    } else {
                        "alarm-symbolic"
                    },
                    &name,
                    &status(job, l),
                );
                let btn = icon(
                    "document-edit-symbolic",
                    l.t("Изменить", "Edit", "Bearbeiten"),
                );
                let edit = job.clone();
                let parent = p.clone();
                btn.connect_clicked(move |_| editor(&parent, &edit));
                row.append(&btn);
                let btn = if paused(job) {
                    command(
                        p,
                        job,
                        "resume",
                        "media-playback-start-symbolic",
                        l.t("Возобновить", "Resume", "Fortsetzen"),
                    )
                } else {
                    command(
                        p,
                        job,
                        "pause",
                        "media-playback-pause-symbolic",
                        l.t("Приостановить", "Pause", "Pausieren"),
                    )
                };
                row.append(&btn);
                let more = icon(
                    "go-next-symbolic",
                    l.t(
                        "Подробности и запуски",
                        "Details and runs",
                        "Details und Läufe",
                    ),
                );
                let j = job.clone();
                let parent = p.clone();
                more.connect_clicked(move |_| detail(&parent, &j));
                row.append(&more);
                items.push((
                    format!("{} {} {}", name, txt(job, "prompt"), schedule(job)),
                    row,
                ));
            }
            p.searchable(items);
        },
    );
}

fn command(
    p: &Page,
    job: &Value,
    op: &'static str,
    symbol: &str,
    action: &'static str,
) -> gtk4::Button {
    let b = icon(symbol, action);
    let id = txt(job, "id").to_string();
    let name = title(job);
    p.action(&b, move |page| {
        let url = job_path(&page.api, &id, &format!("/{op}"));
        let name = name.clone();
        async move {
            if matches!(op, "trigger" | "cancel") && !page.confirm(action, &name).await {
                return Ok(());
            }
            if op == "trigger" {
                page.toast(page.l.t(
                    "Запускаю задачу…",
                    "Starting job…",
                    "Auftrag wird gestartet…",
                ));
            }
            let value = page.api.post(&url, json!({})).await?;
            if !txt(&value, "last_error").is_empty() && op == "trigger" {
                page.error(txt(&value, "last_error"));
            }
            if op == "cancel" && value["cancelled"] == false {
                page.toast(
                    page.l
                        .t("Уже завершено", "Already finished", "Bereits beendet"),
                );
            }
            page.refresh();
            Ok(())
        }
    });
    b
}

fn detail(parent: &Page, job: &Value) {
    let page = parent.child(&title(job));
    let l = page.l;
    let id = txt(job, "id").to_string();
    let del = icon("user-trash-symbolic", tr(l, "delete"));
    del.add_css_class("error");
    page.header(&del);
    let name = title(job);
    let url = job_path(&page.api, &id, "");
    let list = parent.clone();
    page.action(&del, move |p| {
        let list = list.clone();
        let name = name.clone();
        let url = url.clone();
        async move {
            if p.confirm(tr(l, "delete"), &name).await {
                p.api.delete(&url).await?;
                p.close();
                list.refresh();
            }
            Ok(())
        }
    });
    let parent = parent.clone();
    page.load(
        move |api| {
            let job = job_path(&api, &id, "");
            let history = job_path(&api, &id, "/runs");
            async move {
                let info = api.get(&job).await?;
                let runs = api
                    .get(&history)
                    .await
                    .unwrap_or_else(|e| json!({"error":e}));
                Ok(json!({"info":info,"history":runs}))
            }
        },
        move |p, v| {
            let j = &v["info"];
            let row = item("alarm-symbolic", &title(j), &status(j, l));
            let b = if active(j) {
                command(
                    p,
                    j,
                    "cancel",
                    "media-playback-stop-symbolic",
                    l.t("Остановить", "Stop run", "Anhalten"),
                )
            } else {
                command(
                    p,
                    j,
                    "trigger",
                    "media-playback-start-symbolic",
                    l.t("Запустить сейчас", "Run now", "Jetzt ausführen"),
                )
            };
            row.append(&b);
            p.append(&row);
            for k in ["prompt", "script", "last_error"] {
                let value = txt(j, k);
                if !value.is_empty() {
                    p.text(value, k == "script");
                }
            }
            let last = timestamp(&j["last_run_at"]);
            let summary = [last.as_str(), txt(j, "deliver"), txt(j, "model")]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("   ·   ");
            p.append(&caption(&summary));
            p.append(&heading(l.t("История запусков", "Run history", "Verlauf")));
            if let Some(e) = v["history"]["error"].as_str() {
                p.append(&caption(e));
            } else if rows(&v["history"]["runs"]).is_empty() {
                p.append(&caption(l.t(
                    "Ещё нет запусков",
                    "No runs yet",
                    "Noch keine Läufe",
                )));
            }
            for run in rows(&v["history"]["runs"]) {
                let row = item(
                    "document-open-recent-symbolic",
                    &timestamp(&run["started_at"]),
                    txt(run, "preview"),
                );
                let id = txt(run, "id").to_string();
                if !id.is_empty() && !id.starts_with("cron_output:") {
                    let b = icon(
                        "go-next-symbolic",
                        l.t("Открыть чат", "Open chat", "Chat öffnen"),
                    );
                    let list = parent.clone();
                    let page = p.clone();
                    b.connect_clicked(move |_| {
                        if page.mw.resume_from(&page.api, &id) {
                            page.close();
                            list.close();
                        }
                    });
                    row.append(&b);
                }
                p.append(&row);
            }
            parent.refresh();
        },
    );
}

fn editor(parent: &Page, job: &Value) {
    let l = parent.l;
    let new = job.is_null();
    let page = parent.child(if new {
        l.t("Новая задача", "New job", "Neuer Auftrag")
    } else {
        l.t("Изменить задачу", "Edit job", "Auftrag bearbeiten")
    });
    let mut form = Form::new(&page);
    form.line("name", tr(l, "name"), txt(job, "name"), "");
    form.multi(
        "prompt",
        l.t("Что сделать", "Task", "Aufgabe"),
        txt(job, "prompt"),
    );
    let sched = form.line(
        "schedule",
        l.t("Расписание", "Schedule", "Zeitplan"),
        schedule(job),
        "0 9 * * 1-5",
    );
    let presets = line(6);
    for (name, value) in [
        (l.t("Через час", "In one hour", "In einer Stunde"), "1h"),
        (l.t("Ежедневно", "Daily", "Täglich"), "0 9 * * *"),
        (l.t("По будням", "Weekdays", "Werktags"), "0 9 * * 1-5"),
        (l.t("По понедельникам", "Mondays", "Montags"), "0 9 * * 1"),
    ] {
        let b = button(name);
        b.add_css_class("flat");
        let entry = sched.clone();
        b.connect_clicked(move |_| entry.set_text(value));
        presets.append(&b);
    }
    page.append(&presets);
    let deliver = form.line(
        "deliver",
        l.t("Доставка", "Delivery", "Zustellung"),
        if new { "local" } else { txt(job, "deliver") },
        "local",
    );
    let targets = line(6);
    page.append(&targets);
    let target_ref = targets.downgrade();
    let api = page.api.clone();
    glib::spawn_future_local(async move {
        let Ok(res) = api.get(&path(&api, "delivery-targets")).await else {
            return;
        };
        let Some(targets) = target_ref.upgrade() else {
            return;
        };
        for target in rows(&res["targets"]) {
            let id = txt(target, "id").to_string();
            let b = button(if id == "local" {
                l.t("Локально", "Local", "Lokal")
            } else {
                txt(target, "name")
            });
            b.add_css_class("flat");
            let e = deliver.clone();
            b.connect_clicked(move |_| {
                let mut selected: Vec<String> = e
                    .text()
                    .split(',')
                    .map(|s| s.trim().into())
                    .filter(|s: &String| !s.is_empty())
                    .collect();
                if selected.contains(&id) {
                    selected.retain(|s| s != &id);
                } else {
                    selected.push(id.clone());
                }
                e.set_text(
                    if selected.is_empty() {
                        "local".into()
                    } else {
                        selected.join(", ")
                    }
                    .as_str(),
                );
            });
            targets.append(&b);
        }
    });
    form.line(
        "timezone",
        l.t("Часовой пояс", "Time zone", "Zeitzone"),
        txt(job, "timezone"),
        "Europe/Kyiv",
    );
    form.line(
        "repeat",
        l.t("Количество запусков", "Repeat count", "Wiederholungen"),
        &repeat_value(job),
        "forever",
    );
    form.choice(
        "catch_up",
        l.t("При пропуске запуска", "Missed runs", "Verpasste Läufe"),
        &job["catch_up"],
        &[
            (
                Value::Null,
                l.t("Как в Hermes", "Hermes default", "Hermes-Standard"),
            ),
            (
                json!(true),
                l.t("Запустить один раз", "Run once", "Einmal nachholen"),
            ),
            (json!(false), l.t("Пропустить", "Skip", "Überspringen")),
        ],
    );
    form.line(
        "provider",
        l.t("Провайдер", "Provider", "Anbieter"),
        txt(job, "provider"),
        "",
    );
    form.line(
        "model",
        l.t("Модель", "Model", "Modell"),
        txt(job, "model"),
        "",
    );
    form.line(
        "workdir",
        l.t("Рабочая папка", "Working directory", "Arbeitsverzeichnis"),
        txt(job, "workdir"),
        "",
    );
    form.line(
        "script",
        l.t("Скрипт", "Script", "Skript"),
        txt(job, "script"),
        "",
    );
    form.check(
        "no_agent",
        l.t("Только скрипт", "Script only", "Nur Skript"),
        flag(job, "no_agent"),
    );
    if new {
        form.check(
            "paused",
            l.t("Создать на паузе", "Start paused", "Pausiert anlegen"),
            false,
        );
    }
    let id = txt(job, "id").to_string();
    let list = parent.clone();
    form.submit(tr(l, "save"), move |p, all, changed| {
        let id = id.clone();
        let list = list.clone();
        async move {
            if txt(&all, "schedule").is_empty()
                || (txt(&all, "prompt").trim().is_empty() && txt(&all, "script").is_empty())
                || (flag(&all, "no_agent") && txt(&all, "script").is_empty())
            {
                return Err(l
                    .t(
                        "Укажите расписание и задачу или скрипт.",
                        "Provide a schedule and a task or script.",
                        "Zeitplan und Aufgabe oder Skript angeben.",
                    )
                    .into());
            }
            let mut payload = if new { all } else { changed };
            if let Some(fields) = payload.as_object_mut() {
                if new {
                    fields.retain(|_, v| v != "" && !v.is_null());
                } else {
                    for k in [
                        "repeat", "timezone", "model", "provider", "script", "workdir",
                    ] {
                        if fields.get(k) == Some(&json!("")) {
                            fields.insert(k.into(), Value::Null);
                        }
                    }
                }
            }
            if new {
                p.api.post(&path(&p.api, "jobs"), payload).await?;
            } else if payload != json!({}) {
                p.api
                    .put(&job_path(&p.api, &id, ""), json!({"updates":payload}))
                    .await?;
            }
            p.close();
            list.refresh();
            Ok(())
        }
    });
}
fn repeat_value(job: &Value) -> String {
    let repeat = &job["repeat"];
    repeat["times"]
        .as_i64()
        .or_else(|| repeat.as_i64())
        .map(|n| n.to_string())
        .unwrap_or_default()
}

fn blueprints(parent: &Page) {
    let l = parent.l;
    let page = parent.child(l.t("Шаблоны задач", "Automation blueprints", "Auftragsvorlagen"));
    let list = parent.clone();
    page.load(
        |api| async move { api.get(&path(&api, "blueprints")).await },
        move |p, v| {
            let mut items = vec![];
            for template in rows(&v["blueprints"]) {
                let title = txt(template, "title");
                let row = item("document-new-symbolic", title, txt(template, "description"));
                let select = icon(
                    "go-next-symbolic",
                    l.t("Настроить", "Configure", "Einrichten"),
                );
                let parent = p.clone();
                let spec = template.clone();
                let list = list.clone();
                select.connect_clicked(move |_| {
                    let page = parent.child(txt(&spec, "title"));
                    let mut form = Form::new(&page);
                    page.text(txt(&spec, "description"), false);
                    for field in rows(&spec["fields"]) {
                        let key = txt(field, "name");
                        let label = txt(field, "label");
                        let options: Vec<_> = rows(&field["options"])
                            .iter()
                            .filter_map(|s| Some((s.clone(), s.as_str()?)))
                            .collect();
                        if !options.is_empty() {
                            form.choice(key, label, &field["default"], &options);
                        } else {
                            form.line(key, label, txt(field, "default"), "");
                        }
                        if !txt(field, "help").is_empty() {
                            page.append(&caption(txt(field, "help")));
                        }
                    }
                    let key = txt(&spec, "key").to_string();
                    let templates = parent.clone();
                    let list = list.clone();
                    form.submit(
                        l.t("Создать", "Schedule", "Erstellen"),
                        move |page, values, _| {
                            let key = key.clone();
                            let templates = templates.clone();
                            let list = list.clone();
                            async move {
                                page.api
                                    .post(
                                        &path(&page.api, "blueprints/instantiate"),
                                        json!({"blueprint":key,"values":values}),
                                    )
                                    .await?;
                                page.close();
                                templates.close();
                                list.refresh();
                                Ok(())
                            }
                        },
                    );
                });
                row.append(&select);
                items.push((format!("{title} {}", txt(template, "description")), row));
            }
            p.searchable(items);
        },
    );
}

pub fn inbox(page: &Page) {
    page.load(
        |api| async move { api.rpc("inbox.list", json!({"limit":200})).await },
        |p, v| {
            let l = p.l;
            let mut items = vec![];
            for result in rows(&v["items"]) {
                let unread = flag(result, "unread");
                let name = txt(result, "job_name");
                let preview = txt(result, "preview");
                let row = item(
                    if unread {
                        "mail-unread-symbolic"
                    } else {
                        "mail-read-symbolic"
                    },
                    name,
                    &format!("{}\n{preview}", timestamp(&result["delivered_at"])),
                );
                let id = txt(result, "session_id").to_string();
                let toggle = icon(
                    if unread {
                        "mail-read-symbolic"
                    } else {
                        "mail-unread-symbolic"
                    },
                    if unread {
                        l.t("Отметить прочитанным", "Mark read", "Als gelesen markieren")
                    } else {
                        l.t(
                            "Отметить непрочитанным",
                            "Mark unread",
                            "Als ungelesen markieren",
                        )
                    },
                );
                let sid = id.clone();
                p.action(&toggle, move |p| {
                    let sid = sid.clone();
                    async move {
                        p.api
                            .rpc("inbox.read", json!({"session_id":sid,"read":unread}))
                            .await?;
                        p.refresh();
                        Ok(())
                    }
                });
                row.append(&toggle);
                let open = icon(
                    "go-next-symbolic",
                    l.t("Открыть чат", "Open chat", "Chat öffnen"),
                );
                p.action(&open, move |p| {
                    let id = id.clone();
                    async move {
                        if unread {
                            p.api
                                .rpc("inbox.read", json!({"session_id":id,"read":true}))
                                .await?;
                        }
                        if p.mw.resume_from(&p.api, &id) {
                            p.close();
                        }
                        Ok(())
                    }
                });
                row.append(&open);
                items.push((format!("{name} {preview}"), row));
            }
            if items.is_empty() {
                p.empty(
                    "mail-inbox-symbolic",
                    l.t("Входящих нет", "Inbox zero", "Posteingang leer"),
                    l.t(
                        "Здесь появятся результаты задач.",
                        "Job results appear here.",
                        "Hier erscheinen die Ergebnisse deiner Aufträge.",
                    ),
                );
            } else {
                p.searchable(items);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn run_state_and_schedule_round_trip() {
        let job = json!({"name":"","script":"backup.sh","schedule":{"expr":"0 9 * * 1","display":"Monday"},"live_execution":{"status":"claimed"},"latest_execution":{"status":"refused"}});
        assert_eq!(title(&job), "backup.sh");
        assert_eq!(schedule(&job), "0 9 * * 1");
        assert!(active(&job));
        assert!(paused(&json!({"state":"paused","enabled":true})));
    }
}
