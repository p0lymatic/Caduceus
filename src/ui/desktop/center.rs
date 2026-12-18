use super::*;

fn num(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(0)
}
fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}
fn metrics(p: &Page, items: &[(&str, String)]) {
    let row = line(8);
    row.set_homogeneous(true);
    for (name, value) in items {
        let col = column(4);
        col.add_css_class("desktop-metric");
        col.append(&caption(name));
        let number = label(value);
        number.add_css_class("title-3");
        col.append(&number);
        row.append(&col);
    }
    p.append(&row);
}
pub fn show(p: &Page) {
    let l = p.l;
    for route in [Route::Logs, Route::Analytics, Route::Updates] {
        let b = icon(route.icon(), route.label(l));
        p.header(&b);
        let mw = p.mw.clone();
        b.connect_clicked(move |_| route.open(&mw));
    }
    p.load(
        |api| async move { api.get("/api/status").await },
        |p, v| {
            let l = p.l;
            let version = format!("Hermes  {}", txt(v, "version"));
            let live = flag(v, "gateway_running");
            let detail = if live {
                tr(l, "connected")
            } else {
                tr(l, "disconnected")
            };
            let row = item(
                "network-server-symbolic",
                &version,
                &format!("{}   ·   {}", detail, human(txt(v, "gateway_state"))),
            );
            let restart = button(l.t("Перезапустить", "Restart", "Neu starten"));
            row.append(&restart);
            operation(
                p,
                &restart,
                "/api/gateway/restart",
                l.t(
                    "Перезапустить шлюз",
                    "Restart gateway",
                    "Gateway neu starten",
                ),
                l.t(
                    "Подключения к Hermes временно прервутся.",
                    "Hermes connections will be interrupted.",
                    "Verbindungen zu Hermes werden kurz unterbrochen.",
                ),
            );
            p.append(&row);
            let ram = &v["memory"];
            metrics(
                p,
                &[
                    (
                        l.t("Активные чаты", "Live sessions", "Aktive Chats"),
                        compact(num(v, "active_sessions")),
                    ),
                    (
                        l.t("Агенты", "Agents", "Agenten"),
                        compact(num(v, "active_agents")),
                    ),
                    (
                        l.t("Память шлюза", "Gateway memory", "Gateway-Speicher"),
                        format!("{} MB", num(ram, "gateway_rss_mb")),
                    ),
                ],
            );
            if num(ram, "system_total_mb") > 0 {
                let total = num(ram, "system_total_mb");
                let free = num(ram, "system_available_mb");
                let scale = gtk4::ProgressBar::new();
                scale.set_fraction(total.saturating_sub(free) as f64 / total as f64);
                p.append(&scale);
                p.append(&caption(&format!(
                    "{}   {:.1} / {:.1} GiB",
                    l.t(
                        "Доступная память",
                        "Available memory",
                        "Verfügbarer Speicher"
                    ),
                    free as f64 / 1024.,
                    total as f64 / 1024.
                )));
            }
            let row = line(6);
            for route in [Route::Analytics, Route::Logs, Route::Updates] {
                let b = button(route.label(l));
                b.set_hexpand(true);
                let mw = p.mw.clone();
                b.connect_clicked(move |_| route.open(&mw));
                row.append(&b);
            }
            p.append(&row);
            if let Some(platforms) = v["gateway_platforms"].as_object() {
                p.append(&heading(Route::Messaging.label(l)));
                for (name, status) in platforms {
                    let row = item(
                        "chat-message-new-symbolic",
                        &human(name),
                        &format!(
                            "{}  {}",
                            super::messaging::state(status, l),
                            txt(status, "error_message")
                        ),
                    );
                    p.append(&row);
                }
            }
            p.append(&heading(l.t("Обслуживание", "Maintenance", "Wartung")));
            for (symbol, title, detail, url) in [
                (
                    "dialog-information-symbolic",
                    l.t("Диагностика", "Doctor", "Diagnose"),
                    l.t(
                        "Проверить установку и зависимости",
                        "Check installation and dependencies",
                        "Installation und Abhängigkeiten prüfen",
                    ),
                    "/api/ops/doctor",
                ),
                (
                    "channel-secure-symbolic",
                    l.t("Аудит безопасности", "Security audit", "Sicherheitsprüfung"),
                    l.t(
                        "Проверить конфигурацию этого профиля",
                        "Review this profile’s configuration",
                        "Konfiguration dieses Profils prüfen",
                    ),
                    "/api/ops/security-audit",
                ),
                (
                    "document-save-as-symbolic",
                    l.t("Резервная копия", "Backup", "Sicherung"),
                    l.t(
                        "Сохранить архив на сервере Hermes",
                        "Save an archive on the Hermes server",
                        "Archiv auf dem Hermes-Server speichern",
                    ),
                    "/api/ops/backup",
                ),
            ] {
                let row = item(symbol, title, detail);
                let b = button(l.t("Запустить", "Run", "Ausführen"));
                operation(p, &b, url, title, detail);
                row.append(&b);
                p.append(&row);
            }
        },
    );
}

pub(super) fn operation(
    p: &Page,
    b: &gtk4::Button,
    path: &'static str,
    title: &'static str,
    detail: &'static str,
) {
    p.action(b, move |p| async move {
        if !p.confirm(title, detail).await {
            return Ok(());
        }
        let start = p.api.post(path, json!({})).await?;
        watch(&p, title, &start);
        Ok(())
    });
}

pub(super) fn watch(parent: &Page, title: &str, start: &Value) {
    let p = parent.child(title);
    let id = txt(start, "name").to_owned();
    let action = txt(start, "action_id").to_owned();
    let archive = txt(start, "archive").to_owned();
    if id.is_empty() {
        p.text(
            &start["message"].as_str().unwrap_or(p.l.t(
                "Запрос принят",
                "Request accepted",
                "Anfrage angenommen",
            )),
            false,
        );
        return;
    }
    p.load(
        move |api| {
            let path = format!("/api/actions/{}/status?lines=200", enc(&id));
            async move { api.get(&path).await }
        },
        move |p, v| {
            let l = p.l;
            if !action.is_empty()
                && !txt(v, "action_id").is_empty()
                && txt(v, "action_id") != action
            {
                p.text(
                    l.t(
                        "Уже запущено другое действие",
                        "Another operation started",
                        "Eine andere Aktion wurde gestartet",
                    ),
                    false,
                );
                return;
            }
            let running = flag(v, "running");
            let result = if running {
                l.t("Выполняется…", "Running…", "Läuft…")
            } else if v["exit_code"] == 0 {
                l.t("Готово", "Completed", "Fertig")
            } else {
                l.t("Проверьте журнал", "Check the log", "Protokoll prüfen")
            };
            p.append(&heading(result));
            if !running && v["exit_code"] == 0 && !archive.is_empty() {
                p.text(&archive, true);
            }
            log_text(p, &v["lines"]);
            if running {
                let p = p.clone();
                let serial = p.serial.get();
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                    if p.serial.get() == serial && p.dialog.upgrade().is_some_and(|d| d.is_mapped())
                    {
                        p.refresh();
                    }
                });
            }
        },
    );
}

fn log_text(p: &Page, lines: &Value) {
    let text = rows(lines)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        p.append(&caption(p.l.t(
            "Нет записей",
            "No entries",
            "Keine Einträge",
        )));
        return;
    }
    let view = gtk4::TextView::builder()
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(10)
        .right_margin(10)
        .top_margin(10)
        .bottom_margin(10)
        .build();
    let buffer = view.buffer();
    buffer.set_text(&text);
    let copy = icon("edit-copy-symbolic", tr(p.l, "copy"));
    let line = line(6);
    line.append(&caption(&format!(
        "{} {}",
        rows(lines).len(),
        p.l.t("строк", "lines", "Zeilen")
    )));
    line.append(&copy);
    copy.connect_clicked(move |b| b.clipboard().set_text(&text));
    p.append(&line);
    p.append(
        &gtk4::ScrolledWindow::builder()
            .child(&view)
            .height_request(340)
            .css_classes(["desktop-editor"])
            .build(),
    );
    view.scroll_to_iter(&mut buffer.end_iter(), 0., false, 0., 0.);
}

pub fn logs(p: &Page) {
    let l = p.l;
    let filters = line(6);
    let files = ["agent", "errors", "gateway", "desktop"];
    let file = gtk4::DropDown::from_strings(&[
        "Agent",
        l.t("Ошибки", "Errors", "Fehler"),
        "Gateway",
        "Desktop",
    ]);
    let levels = ["ALL", "INFO", "WARNING", "ERROR"];
    let level = gtk4::DropDown::from_strings(&levels);
    let search = gtk4::SearchEntry::builder()
        .placeholder_text(tr(l, "search_placeholder"))
        .hexpand(true)
        .build();
    for w in [
        file.upcast_ref::<gtk4::Widget>(),
        level.upcast_ref(),
        search.upcast_ref(),
    ] {
        filters.append(w);
    }
    let page = p.clone();
    file.connect_selected_notify(move |_| page.refresh());
    let page = p.clone();
    level.connect_selected_notify(move |_| page.refresh());
    let page = p.clone();
    search.connect_search_changed(move |_| page.refresh());
    p.header(&filters);
    p.load(
        move |api| {
            let url = format!(
                "/api/logs?file={}&level={}&lines=200&search={}",
                files[file.selected() as usize],
                levels[level.selected() as usize],
                enc(&search.text())
            );
            async move { api.get(&url).await }
        },
        |p, v| log_text(p, &v["lines"]),
    );
}

pub fn updates(p: &Page) {
    p.load(|api|async move{api.get("/api/hermes/update/check?force=true").await},|p,v|{
        let l=p.l;
        let available=flag(v,"update_available");
        let title=if available{l.t("Доступно обновление","Update available","Update verfügbar")}
            else if !v["behind"].is_null(){l.t("Установлена последняя версия","Up to date","Auf dem neuesten Stand")}
            else{l.t("Версия Hermes","Hermes version","Hermes-Version")};
        let row=item("system-software-install-symbolic",title,&format!("{}   {}   {}",txt(v,"current_version"),txt(v,"channel"),txt(v,"install_method")));
        if available&&flag(v,"can_apply"){
            let update=button(l.t("Установить","Install","Installieren"));update.add_css_class("suggested-action");
            operation(p,&update,"/api/hermes/update",l.t("Обновить Hermes","Update Hermes","Hermes aktualisieren"),
                l.t("Будет обновлён агент на выбранном устройстве. Подключение может прерваться.","The selected device’s agent will be updated. The connection may drop.","Der Agent auf dem ausgewählten Gerät wird aktualisiert. Die Verbindung kann abbrechen."));
            row.append(&update);
        }
        p.append(&row);
        for key in ["message","update_command"]{if !txt(v,key).is_empty(){p.text(txt(v,key),key=="update_command");}}
        for commit in rows(&v["commits"]){
            p.append(&item("",txt(commit,"summary"),&format!("{}   {}",txt(commit,"author"),timestamp(&commit["at"]))));
        }
    });
}

fn daily_chart(p: &Page, series: &[Value]) {
    if series.is_empty() {
        return;
    }
    let max = series
        .iter()
        .map(|d| num(d, "input_tokens") + num(d, "output_tokens"))
        .max()
        .unwrap_or(0)
        .max(1);
    let chart = line(if series.len() > 40 { 1 } else { 3 });
    chart.set_homogeneous(true);
    chart.set_height_request(114);
    for day in series {
        let input = num(day, "input_tokens");
        let output = num(day, "output_tokens");
        let bar = column(0);
        bar.set_valign(gtk4::Align::End);
        let info = format!(
            "{}\n{} ↓  {} ↑",
            txt(day, "day"),
            compact(input),
            compact(output)
        );
        bar.set_tooltip_text(Some(&info));
        for (value, class) in [(output, "usage-output"), (input, "usage-input")] {
            if value == 0 {
                continue;
            }
            let segment = column(0);
            segment.add_css_class(class);
            segment.set_height_request(((value as f64 / max as f64 * 110.) as i32).max(1));
            bar.append(&segment);
        }
        chart.append(&bar);
    }
    p.append(&chart);
    let dates = line(6);
    dates.append(&caption(txt(&series[0], "day")));
    let last = caption(txt(&series[series.len() - 1], "day"));
    last.set_xalign(1.);
    dates.append(&last);
    p.append(&dates);
}

pub fn analytics(p: &Page) {
    let l = p.l;
    let periods = [7, 30, 90];
    let select = gtk4::DropDown::from_strings(&[
        l.t("7 дней", "7 days", "7 Tage"),
        l.t("30 дней", "30 days", "30 Tage"),
        l.t("90 дней", "90 days", "90 Tage"),
    ]);
    let page = p.clone();
    select.connect_selected_notify(move |_| page.refresh());
    p.header(&select);
    p.load(
        move |api| {
            let days = periods[select.selected() as usize];
            async move { api.get(&format!("/api/analytics/usage?days={days}")).await }
        },
        |p, v| {
            let l = p.l;
            let totals = &v["totals"];
            metrics(
                p,
                &[
                    (tr(l, "sessions"), compact(num(totals, "total_sessions"))),
                    (
                        l.t("Вызовы API", "API calls", "API-Aufrufe"),
                        compact(num(totals, "total_api_calls")),
                    ),
                    (
                        l.t("Оценка расходов", "Estimated cost", "Geschätzte Kosten"),
                        format!(
                            "$ {:.3}",
                            totals["total_estimated_cost"].as_f64().unwrap_or_default()
                        ),
                    ),
                ],
            );
            p.append(&heading(l.t(
                "Токены по дням",
                "Daily tokens",
                "Token pro Tag",
            )));
            let legend = line(14);
            for (k, name, style) in [
                (
                    "total_input",
                    l.t("Входящие", "Input", "Eingabe"),
                    "usage-in-label",
                ),
                (
                    "total_output",
                    l.t("Исходящие", "Output", "Ausgabe"),
                    "usage-out-label",
                ),
                (
                    "total_cache_read",
                    l.t("Кэш", "Cache", "Cache"),
                    "dim-label",
                ),
            ] {
                let lab = label(&format!("{name}  {}", compact(num(totals, k))));
                lab.add_css_class(style);
                legend.append(&lab);
            }
            p.append(&legend);
            daily_chart(p, rows(&v["daily"]));
            for (key, col, title) in [
                ("by_model", "model", l.t("Модели", "Models", "Modelle")),
                ("by_task", "task", l.t("Задачи", "Tasks", "Aufgaben")),
                ("tools", "tool", tr(l, "tools")),
            ] {
                let entries = rows(&v[key]);
                if entries.is_empty() {
                    continue;
                }
                p.append(&heading(title));
                for entry in entries.iter().take(80) {
                    let detail = if key == "tools" {
                        format!(
                            "{}  ·  {:.1}%",
                            num(entry, "count"),
                            entry["percentage"].as_f64().unwrap_or_default()
                        )
                    } else {
                        format!(
                            "{} ↓    {} ↑     ·    $ {:.3}",
                            compact(num(entry, "input_tokens")),
                            compact(num(entry, "output_tokens")),
                            entry["estimated_cost"].as_f64().unwrap_or_default()
                        )
                    };
                    p.append(&item("", txt(entry, col), &detail));
                }
            }
        },
    );
}
