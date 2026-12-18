use super::*;
use crate::desktop_api::artifacts::{Artifact, Kind};
use serde::Deserialize;

#[derive(Clone, Deserialize)]
struct Entry {
    name: String,
    path: String,
    #[serde(rename = "isDirectory")]
    directory: bool,
}

#[derive(Deserialize)]
struct Listing {
    entries: Vec<Entry>,
    error: Option<String>,
}

pub(super) fn browse(p: &Page, cwd: String, session: String, backend: String) {
    if cwd.is_empty() || session.is_empty() {
        no_workspace(p);
        return;
    }
    let history = Rc::new(std::cell::RefCell::new(vec![cwd]));
    let fetch = history.clone();
    let l = p.l;
    let backend = Rc::new(backend);
    let list_backend = backend.clone();
    let workspace = p.clone();
    p.load_typed(
        move |api| {
            let workspace = workspace.clone();
            let at = fetch.borrow().last().cloned().unwrap_or_default();
            let backend = list_backend.clone();
            async move {
                // A workspace container path is session-specific. The current
                // directory-list endpoint has no session selector; don't show
                // a profile-wide sandbox as if it were the active chat's.
                check_file_scope(&api, l, &at, &backend).await?;
                workspace.require_workspace()?;
                let v = api.get(&format!("/api/fs/list?path={}", enc(&at))).await?;
                let list: Listing =
                    serde_json::from_value(v).map_err(|_| "Invalid Hermes directory response")?;
                if let Some(error) = list.error {
                    return Err(match error.as_str() {
                        "ENOENT" => l
                            .t(
                                "Папка не найдена.",
                                "Folder not found.",
                                "Ordner nicht gefunden.",
                            )
                            .into(),
                        "ENOTDIR" => l
                            .t(
                                "Это не папка.",
                                "This is not a folder.",
                                "Dies ist kein Ordner.",
                            )
                            .into(),
                        "EACCES" => l
                            .t(
                                "Нет доступа к папке.",
                                "Permission to read this folder was denied.",
                                "Keine Leseberechtigung für diesen Ordner.",
                            )
                            .into(),
                        _ => error,
                    });
                }
                Ok((at, list.entries))
            }
        },
        move |p, (at, entries)| {
            let l = p.l;
            let controls = line(6);
            let back = icon(
                "go-up-symbolic",
                l.t("На уровень выше", "Up one folder", "Eine Ebene nach oben"),
            );
            back.set_sensitive(history.borrow().len() > 1);
            let prev = history.clone();
            let page = p.clone();
            back.connect_clicked(move |b| {
                b.set_sensitive(false);
                let mut stack = prev.borrow_mut();
                if stack.len() > 1 {
                    stack.pop();
                }
                drop(stack);
                page.refresh();
            });
            controls.append(&back);
            let path = label(at);
            path.set_selectable(true);
            path.set_single_line_mode(true);
            path.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            path.set_tooltip_text(Some(at));
            controls.append(&path);
            p.append(&controls);
            let mut rows = Vec::new();
            for entry in entries.iter().take(500) {
                if entry.path.is_empty() || entry.name.is_empty() {
                    continue;
                }
                let row = item(
                    if entry.directory {
                        "folder-symbolic"
                    } else {
                        "text-x-generic-symbolic"
                    },
                    &entry.name,
                    "",
                );
                let open = icon("document-open-symbolic", l.t("Открыть", "Open", "Öffnen"));
                let page = p.clone();
                let next = history.clone();
                let e = entry.clone();
                let session = session.clone();
                let at = at.clone();
                let backend = backend.clone();
                open.connect_clicked(move |b| {
                    if !page.workspace_is_current() {
                        return;
                    }
                    if e.directory {
                        b.set_sensitive(false);
                        let mut stack = next.borrow_mut();
                        if stack.last() != Some(&at) {
                            return;
                        }
                        stack.push(e.path.clone());
                        drop(stack);
                        page.refresh();
                    } else {
                        let ext = e
                            .name
                            .rsplit_once('.')
                            .map(|(_, ext)| ext.to_ascii_lowercase())
                            .unwrap_or_default();
                        let kind = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                            Kind::Image
                        } else {
                            Kind::File
                        };
                        let artifact = Artifact {
                            kind,
                            target: e.path.clone(),
                            name: e.name.clone(),
                            session: session.clone(),
                            session_title: String::new(),
                            timestamp: 0.,
                        };
                        artifacts::preview_for_backend(&page, &artifact, Some((*backend).clone()));
                    }
                });
                row.append(&open);
                rows.push((entry.name.clone(), row));
            }
            if entries.len() > 500 {
                p.append(&caption(l.t(
                    "Показано не более 500 элементов.",
                    "Showing at most 500 entries.",
                    "Es werden höchstens 500 Einträge angezeigt.",
                )));
            }
            if rows.is_empty() {
                p.empty(
                    "folder-symbolic",
                    l.t("Папка пуста", "Folder is empty", "Ordner ist leer"),
                    "",
                );
            } else {
                p.searchable(rows);
            }
        },
    );
}

pub(super) fn no_workspace(p: &Page) {
    let l = p.l;
    p.empty(
        "folder-symbolic",
        l.t(
            "Рабочая папка недоступна",
            "Workspace unavailable",
            "Arbeitsordner nicht verfügbar",
        ),
        l.t(
            "Дождитесь открытия чата или выберите чат с рабочей папкой в текущем профиле.",
            "Wait for the chat to open, or choose one with a workspace in this profile.",
            "Warte, bis der Chat geöffnet ist, oder wähle einen Chat mit Arbeitsordner in diesem Profil.",
        ),
    );
}

pub(super) fn container_path(path: &str) -> bool {
    path == "/workspace" || path.starts_with("/workspace/")
}

pub(super) async fn check_file_scope(api: &Api, l: Lang, cwd: &str, backend: &str) -> Result<()> {
    if container_path(cwd) || !matches!(backend, "local" | "ssh") {
        return Err(l.t(
            "Шлюз не умеет перечислять файлы этой рабочей среды. Для созданных файлов откройте «Артефакты».",
            "This workspace cannot be listed by the gateway. Use Artifacts for generated files.",
            "Das Gateway kann diesen Arbeitsordner nicht auflisten. Erzeugte Dateien findest du unter Artefakte.",
        ).into());
    }
    if api.get("/api/tools/terminal/backends").await?["active"] != backend {
        return Err(l
            .t(
                "Среда терминала изменилась. Откройте рабочую папку заново.",
                "The terminal backend changed. Reopen the workspace.",
                "Die Terminalumgebung hat sich geändert. Öffne den Arbeitsordner erneut.",
            )
            .into());
    }
    Ok(())
}
