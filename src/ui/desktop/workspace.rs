use super::*;
use crate::desktop_api::artifacts::{Artifact, Kind};
use serde::Deserialize;
use std::cell::RefCell;

const FILTER_DEPTH: usize = 64;
const FILTER_BYTES: usize = 4096;

struct Folder {
    path: String,
    parked_filter: Option<String>,
}

struct Trail {
    folders: Vec<Folder>,
    restore_on_request: Option<String>,
}

impl Trail {
    fn new(root: String) -> Self {
        Self {
            folders: vec![Folder {
                path: root,
                parked_filter: None,
            }],
            restore_on_request: None,
        }
    }

    fn can_go_up(&self) -> bool {
        self.folders.len() > 1
    }

    fn down(&mut self, path: &str, query: &str) {
        let depth = self.folders.len();
        self.folders[depth - 1].parked_filter =
            (!query.is_empty() && query.len() <= FILTER_BYTES).then(|| query.to_owned());
        // Keep only nearby parent snapshots. Directory navigation itself
        // has the existing depth and can still reach every listed folder.
        if depth > FILTER_DEPTH {
            self.folders[depth - FILTER_DEPTH - 1].parked_filter = None;
        }
        self.folders.push(Folder {
            path: path.into(),
            parked_filter: None,
        });
        self.restore_on_request = None;
    }

    fn up(&mut self) -> bool {
        if !self.can_go_up() {
            return false;
        }
        self.folders.pop();
        self.restore_on_request = self.folders.last_mut().unwrap().parked_filter.take();
        true
    }

    fn request(&mut self) -> (String, String) {
        // Only this Up request gets the snapshot; separate Refresh and a
        // later visit to the same textual path keep their normal blank filter.
        (
            self.folders.last().unwrap().path.clone(),
            self.restore_on_request.take().unwrap_or_default(),
        )
    }
}

fn current_listing(p: &Page, request: u64, control: &gtk4::Button) -> bool {
    if p.serial.get() != request
        || !control.is_mapped()
        || !control.is_sensitive()
        || !p
            .body
            .upgrade()
            .is_some_and(|body| control.is_ancestor(&body))
        || !p.workspace_is_current()
    {
        return false;
    }
    let modal = p.mw.window().visible_dialog();
    match p.workspace_route {
        Some(Route::Workspace) => {
            modal.is_none()
                && p.overlay
                    .upgrade()
                    .is_some_and(|pane| p.mw.workspace_pane_is_visible(&pane))
        }
        None => p
            .dialog
            .upgrade()
            .is_some_and(|dialog| modal.as_ref() == Some(&dialog)),
        _ => false,
    }
}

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
    let history = Rc::new(RefCell::new(Trail::new(cwd)));
    let fetch = history.clone();
    let l = p.l;
    let backend = Rc::new(backend);
    let list_backend = backend.clone();
    let workspace = p.clone();
    p.load_typed(
        move |api| {
            let workspace = workspace.clone();
            let (at, restore) = fetch.borrow_mut().request();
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
                Ok((at, list.entries, restore))
            }
        },
        move |p, (at, entries, restore)| {
            let l = p.l;
            let request = p.serial.get();
            let search = p.search_entry();
            if !restore.is_empty() {
                search.set_text(restore);
            }
            let controls = line(6);
            let back = icon(
                "go-up-symbolic",
                l.t("На уровень выше", "Up one folder", "Eine Ebene nach oben"),
            );
            back.set_sensitive(history.borrow().can_go_up());
            let prev = history.clone();
            let page = p.clone();
            back.connect_clicked(move |b| {
                if !current_listing(&page, request, b) {
                    return;
                }
                b.set_sensitive(false);
                let went_up = prev.borrow_mut().up();
                if went_up {
                    page.refresh();
                }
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
                let parent_search = search.downgrade();
                let backend = backend.clone();
                open.connect_clicked(move |b| {
                    if !current_listing(&page, request, b) {
                        return;
                    }
                    if e.directory {
                        let Some(search) = parent_search.upgrade() else {
                            return;
                        };
                        let query = search.text();
                        b.set_sensitive(false);
                        next.borrow_mut().down(&e.path, &query);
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
                p.searchable_with(&search, rows);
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

#[cfg(test)]
mod tests;
