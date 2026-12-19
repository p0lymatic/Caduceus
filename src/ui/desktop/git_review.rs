//! A read-only native review for the selected chat's Hermes workspace.
//! Porcelain flags come from /status; /review/list only confirms exact review
//! support and names. Its single staged bit cannot identify a mixed file.
use super::*;
use crate::desktop_api::sessions::ChatRoute;
use crate::ui::main_window::workspace::GitSummary;
use glib::Unichar;
use std::collections::BTreeMap;

const MAX_FILES: usize = 200;
const DIFF_LIMIT: usize = 512 * 1024;
const MAX_REVIEW_REPLY: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Side {
    Index,
    Worktree,
    Untracked,
    Conflict,
    Combined,
}

impl Side {
    fn title(self, l: Lang) -> &'static str {
        match self {
            Self::Index => l.t("В индексе", "Index", "Vorgemerkt"),
            Self::Worktree => l.t("Рабочее дерево", "Working tree", "Arbeitsbaum"),
            Self::Untracked => l.t(
                "Новые файлы",
                "Untracked files",
                "Nicht versionierte Dateien",
            ),
            Self::Conflict => l.t("Конфликты", "Conflicts", "Konflikte"),
            Self::Combined => l.t(
                "Общий diff относительно HEAD",
                "Combined diff against HEAD",
                "Gesamtdiff gegen HEAD",
            ),
        }
    }

    fn detail(self, l: Lang) -> &'static str {
        match self {
            Self::Index => l.t(
                "Индекс относительно HEAD",
                "Index vs HEAD",
                "Index gegen HEAD",
            ),
            Self::Worktree => l.t(
                "Рабочее дерево относительно индекса",
                "Working tree vs index",
                "Arbeitsbaum gegen Index",
            ),
            Self::Untracked => l.t(
                "Новый файл целиком",
                "Entire untracked file",
                "Gesamte nicht versionierte Datei",
            ),
            Self::Conflict => l.t(
                "Нет точного сравнения по областям для конфликта",
                "No per-side diff for a conflicted file",
                "Kein getrenntes Diff bei Konflikten",
            ),
            Self::Combined => l.t(
                "Без разделения индекса и рабочих изменений",
                "Staged and unstaged changes are not split",
                "Vorgemerkte und andere Änderungen sind nicht getrennt",
            ),
        }
    }

    fn endpoint(self, root: &str, path: &str) -> Option<String> {
        let path = format!("path={}&file={}", enc(root), enc(path));
        match self {
            Self::Index | Self::Worktree | Self::Untracked => Some(format!(
                "/api/git/review/diff?{path}&scope=uncommitted&staged={}",
                self == Self::Index
            )),
            Self::Combined => Some(format!("/api/git/file-diff?{path}")),
            Self::Conflict => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Flags {
    index: Option<bool>,
    worktree: Option<bool>,
    untracked: Option<bool>,
    conflict: Option<bool>,
}

impl Flags {
    fn from_row(row: &Value) -> Self {
        Self {
            index: row["staged"].as_bool(),
            worktree: row["unstaged"].as_bool(),
            untracked: row["untracked"].as_bool(),
            conflict: row["conflicted"].as_bool(),
        }
    }
    fn has(self, side: Side) -> bool {
        match side {
            Side::Index => {
                self.index == Some(true)
                    && self.conflict != Some(true)
                    && self.untracked != Some(true)
            }
            Side::Worktree => {
                self.worktree == Some(true)
                    && self.untracked == Some(false)
                    && self.conflict == Some(false)
            }
            Side::Untracked => self.untracked == Some(true) && self.conflict != Some(true),
            Side::Conflict => self.conflict == Some(true),
            Side::Combined => true,
        }
    }
}

#[derive(Debug)]
struct File {
    path: String,
    side: Side,
    renamed: bool,
    nonconflict: bool,
}
#[derive(Debug)]
struct Files {
    rows: Vec<File>,
    shown: usize,
    incomplete: bool,
    combined: bool,
}

fn verified_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.contains('\0')
        && !path.as_bytes().get(1).is_some_and(|b| *b == b':')
        && !path
            .split(['/', '\\'])
            .any(|s| matches!(s, "" | "." | ".."))
}

fn status_rows(status: &Value) -> Result<BTreeMap<&str, Flags>> {
    let source = status["files"]
        .as_array()
        .ok_or("Invalid Hermes Git status response")?;
    let mut rows = BTreeMap::new();
    for row in source.iter().take(MAX_FILES) {
        let path = row["path"]
            .as_str()
            .filter(|s| verified_path(s))
            .ok_or("Invalid Hermes Git file path")?;
        if rows.insert(path, Flags::from_row(row)).is_some() {
            return Err("Duplicate Hermes Git file path".into());
        }
    }
    Ok(rows)
}

fn files(status: &Value, review: Option<&Value>) -> Result<Files> {
    let flags = status_rows(status)?;
    let total = status["changed"].as_u64().unwrap_or(flags.len() as u64);
    if total < flags.len() as u64 {
        return Err("Invalid Hermes Git changed-file total".into());
    }
    let expected = flags.len();
    let limited = total > flags.len() as u64
        || status["files"]
            .as_array()
            .is_some_and(|r| r.len() > MAX_FILES);
    let Some(review) = review else {
        return Ok(Files {
            shown: flags.len(),
            incomplete: limited,
            combined: true,
            rows: flags
                .iter()
                .map(|(&path, flags)| File {
                    path: path.into(),
                    side: Side::Combined,
                    renamed: false,
                    nonconflict: flags.conflict == Some(false),
                })
                .collect(),
        });
    };
    if review.get("base") != Some(&Value::Null) {
        return Err("Invalid Hermes uncommitted review scope".into());
    }
    let source = review["files"]
        .as_array()
        .ok_or("Invalid Hermes Git review response")?;
    let mut by_path = BTreeMap::new();
    for row in source {
        let path = row["path"]
            .as_str()
            .ok_or("Invalid Hermes Git review path")?;
        if !flags.contains_key(path) {
            continue;
        }
        let status = row["status"]
            .as_str()
            .filter(|s| s.chars().count() == 1)
            .ok_or("Invalid Hermes Git review status")?;
        let staged = row["staged"]
            .as_bool()
            .ok_or("Invalid Hermes Git review stage")?;
        if by_path.insert(path, (status, staged)).is_some() {
            return Err("Duplicate Hermes Git review path".into());
        }
    }
    let mut shown = 0;
    let mut rows = Vec::new();
    for (path, f) in flags {
        let Some((kind, staged)) = by_path.get(path).copied() else {
            continue;
        };
        let renamed = kind == "R";
        let add = |side| File {
            path: path.into(),
            side,
            renamed,
            nonconflict: f.conflict == Some(false),
        };
        let before = rows.len();
        if f.has(Side::Conflict) && kind == "U" && !staged {
            rows.push(add(Side::Conflict));
        } else if f.has(Side::Untracked) && kind == "?" && !staged {
            rows.push(add(Side::Untracked));
        } else if !matches!(kind, "?" | "U")
            && f.index == Some(staged)
            && f.untracked == Some(false)
            && f.conflict == Some(false)
        {
            for side in [Side::Index, Side::Worktree] {
                if f.has(side) {
                    rows.push(add(side));
                }
            }
        }
        shown += usize::from(rows.len() > before);
    }
    Ok(Files {
        incomplete: limited
            || shown < expected
            || shown < by_path.len()
            || shown < source.len()
            || (shown as u64) < total,
        rows,
        shown,
        combined: false,
    })
}

#[derive(Clone)]
struct Read {
    page: Page,
    serial: u64,
    generation: u64,
}
impl Read {
    fn new(page: &Page) -> Result<Self> {
        page.require_workspace()?;
        let scope = page
            .workspace_scope
            .as_ref()
            .ok_or("Missing Git review scope")?;
        let generation = page
            .mw
            .workspace_generation(scope)
            .ok_or("Git review owner is gone")?;
        Ok(Self {
            page: page.clone(),
            serial: page.serial.get(),
            generation,
        })
    }
    fn ensure(&self) -> Result<()> {
        self.page.require_workspace()?;
        if self.serial != self.page.serial.get()
            || self
                .page
                .workspace_scope
                .as_ref()
                .and_then(|s| self.page.mw.workspace_generation(s))
                != Some(self.generation)
        {
            return Err(stale(self.page.l).into());
        }
        Ok(())
    }
}

fn stale(l: Lang) -> &'static str {
    l.t(
        "Состояние Git изменилось. Обновите просмотр.",
        "Git state changed. Refresh review.",
        "Der Git-Stand hat sich geändert. Aktualisiere die Ansicht.",
    )
}

#[derive(Default)]
struct Preview {
    selected: Cell<u64>,
    dialog: std::cell::RefCell<glib::WeakRef<adw::Dialog>>,
}

enum Snapshot {
    NoRepo,
    Review {
        root: String,
        status: Value,
        files: Files,
        read: Box<Read>,
    },
}

pub(super) fn show(p: &Page, cwd: String, backend: &str) {
    if backend != "local" {
        p.empty(
            "document-properties-symbolic",
            Route::Git.label(p.l),
            p.l.t(
                "Просмотр Git доступен только для локальных рабочих папок шлюза Hermes.",
                "Git review requires a workspace on the Hermes gateway host.",
                "Die Git-Ansicht erfordert einen Arbeitsordner auf dem Hermes-Gateway-Host.",
            ),
        );
        return;
    }
    let mut p = p.clone();
    p.loading_label = Some(p.l.t("Проверяю Git…", "Checking Git…", "Git wird geprüft…"));
    let workspace = p.clone();
    let preview = Rc::new(Preview::default());
    p.load_typed(
        move |api| {
            let cwd = cwd.clone();
            let read = Read::new(&workspace);
            async move {
                let read = read?;
                read.ensure()?;
                workspace::check_file_scope(&api, read.page.l, &cwd, "local").await?;
                read.ensure()?;
                let root = api
                    .get(&format!("/api/fs/git-root?path={}", enc(&cwd)))
                    .await?;
                read.ensure()?;
                let Some(root) = root.get("root") else {
                    return Err("Invalid Hermes Git root response".into());
                };
                let root = match root {
                    Value::Null => return Ok(Snapshot::NoRepo),
                    Value::String(p) if !p.is_empty() => p.clone(),
                    _ => return Err("Invalid Hermes Git root response".into()),
                };
                let status = api
                    .get(&format!("/api/git/status?path={}", enc(&root)))
                    .await?;
                read.ensure()?;
                // Validate status before considering a legacy fallback.
                status_rows(&status)?;
                let review = api
                    .get_optional_route(
                        &format!("/api/git/review/list?path={}&scope=uncommitted", enc(&root)),
                        MAX_REVIEW_REPLY,
                    )
                    .await?;
                read.ensure()?;
                let files = files(&status, review.as_ref())?;
                Ok(Snapshot::Review {
                    root,
                    status,
                    files,
                    read: Box::new(read),
                })
            }
        },
        move |p, snapshot| draw(p, snapshot, &preview),
    );
}

fn display_path(path: &str) -> String {
    path.chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .collect()
}

fn copyable_path(path: &str, displayed: &str) -> bool {
    // Don't put hidden formatting or a display substitute on the clipboard.
    // Normal spaces inside the path (unlike edge padding) remain literal.
    verified_path(path)
        && path == displayed
        && path.trim() == path
        && path.chars().all(|c| {
            c == ' '
                || (c.is_graphical()
                    && !c.is_whitespace()
                    && !c.is_zero_width()
                    && !matches!(
                        c.unicode_type(),
                        glib::UnicodeType::Control
                            | glib::UnicodeType::Format
                            | glib::UnicodeType::PrivateUse
                            | glib::UnicodeType::Unassigned
                    )
                    && !matches!(
                        c,
                        '\u{115f}'..='\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}' | '\u{fffd}'
                    ))
        })
}

fn copy_hint(l: Lang) -> &'static str {
    l.t(
        "Ctrl+C: копировать относительный путь",
        "Ctrl+C: copy relative path",
        "Strg+C: relativen Pfad kopieren",
    )
}

struct PathCopy {
    read: Read,
    route: ChatRoute,
    filter: glib::WeakRef<gtk4::SearchEntry>,
}

impl PathCopy {
    fn install(
        self: &Rc<Self>,
        button: &gtk4::Button,
        title: &gtk4::Label,
        path: Rc<str>,
        tip: &str,
    ) {
        let hint = copy_hint(self.read.page.l);
        button.set_tooltip_text(Some(&format!("{tip}\n{hint}")));
        button.update_property(&[
            gtk4::accessible::Property::Description(hint),
            gtk4::accessible::Property::KeyShortcuts("Control+C"),
        ]);
        let keys = gtk4::ShortcutController::new();
        keys.set_name(Some("git-review-copy-path"));
        keys.set_scope(gtk4::ShortcutScope::Local);
        let source = self.clone();
        let title = title.downgrade();
        let action = gtk4::CallbackAction::new(move |widget, _| {
            title
                .upgrade()
                .is_some_and(|title| source.copy(widget, &title, &path))
                .into()
        });
        keys.add_shortcut(gtk4::Shortcut::new(
            gtk4::ShortcutTrigger::parse_string("<Control>c"),
            Some(action),
        ));
        button.add_controller(keys);
    }

    fn copy(&self, row: &gtk4::Widget, title: &gtk4::Label, path: &str) -> bool {
        let p = &self.read.page;
        let (Some(body), Some(pane), Some(filter)) =
            (p.body.upgrade(), p.overlay.upgrade(), self.filter.upgrade())
        else {
            return false;
        };
        if !row.has_focus()
            || !row.is_sensitive()
            || !row.is_mapped()
            || !row.is_ancestor(&body)
            || !title.is_ancestor(row)
            || !title.is_mapped()
            || p.mw.window().visible_dialog().is_some()
            || !p.mw.workspace_pane_is_visible(&pane)
            || self.read.ensure().is_err()
            || !self.route.matches(&p.api, &p.mw.state().borrow().config)
        {
            return false;
        }

        // Focus may remain on a row while the user scrolls the viewport
        // away from it. Also check the current (possibly debounced) filter.
        let in_view = title
            .ancestor(gtk4::Viewport::static_type())
            .is_some_and(|viewport| {
                title.compute_bounds(&viewport).is_some_and(|r| {
                    r.width() > 0.
                        && r.height() > 0.
                        && r.x() + r.width() > 0.
                        && r.y() + r.height() > 0.
                        && r.x() < viewport.width() as f32
                        && r.y() < viewport.height() as f32
                })
            });
        let shown = title.text();
        if !in_view || shown != path || !shown.to_lowercase().contains(&filter_query(&filter)) {
            return false;
        }
        p.mw.write_main_copy(&shown);
        true
    }
}

fn filter_query(entry: &gtk4::SearchEntry) -> String {
    entry.text().trim().to_lowercase()
}

fn filter_text(l: Lang, inspector: bool) -> (&'static str, &'static str) {
    if inspector {
        (
            l.t(
                "Фильтр загруженных изменений",
                "Filter loaded changes",
                "Geladene Änderungen filtern",
            ),
            l.t(
                "Нет совпадений среди загруженных файлов",
                "No matches among loaded files",
                "Keine Treffer unter den geladenen Dateien",
            ),
        )
    } else {
        (
            l.t("Найти файл", "Find a file", "Datei suchen"),
            l.t(
                "Нет совпадений",
                "No matching files",
                "Keine passenden Dateien",
            ),
        )
    }
}

fn draw(p: &Page, snapshot: &Snapshot, preview: &Rc<Preview>) {
    let l = p.l;
    let Snapshot::Review {
        root,
        status,
        files,
        read,
    } = snapshot
    else {
        p.empty(
            "document-properties-symbolic",
            l.t(
                "Нет Git-репозитория",
                "No Git repository",
                "Kein Git-Repository",
            ),
            l.t(
                "Hermes не нашёл доступный репозиторий в этой рабочей папке.",
                "Hermes found no accessible repository for this workspace.",
                "Hermes hat kein zugängliches Repository für diesen Arbeitsordner gefunden.",
            ),
        );
        return;
    };
    let summary = GitSummary::from_status(status);
    if let Some(scope) = p.workspace_scope.as_ref() {
        p.mw.remember_git_summary(scope, Some(summary.clone()));
    }
    let branch = summary.branch_label(l);
    let name = match (status["ahead"].as_u64(), status["behind"].as_u64()) {
        (Some(a), Some(b)) if a > 0 || b > 0 => format!("{branch}   ↑{a} ↓{b}"),
        _ => branch.into(),
    };
    p.append(&heading(&name));
    let path = caption(root);
    path.set_single_line_mode(true);
    path.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    path.set_tooltip_text(Some(root));
    p.append(&path);
    if files.combined {
        p.append(&label(l.t(
            "Шлюз не поддерживает раздельный diff. Доступно только общее сравнение с HEAD.",
            "This gateway does not support separate diffs. Only a combined HEAD comparison is available.",
            "Dieses Gateway unterstützt keine getrennten Diffs. Nur ein Gesamtvergleich gegen HEAD ist verfügbar.",
        )));
    }
    if files.incomplete {
        let shown = files.shown;
        let msg = match summary.changed() {
            Some(total) if total > shown as u64 => format!(
                "{}: {shown} / {total}",
                l.t(
                    "Подтверждённые файлы",
                    "Confirmed files",
                    "Bestätigte Dateien"
                )
            ),
            _ => l
                .t(
                    "Часть списка не подтверждена.",
                    "Part of the listing could not be confirmed.",
                    "Ein Teil der Liste konnte nicht bestätigt werden.",
                )
                .into(),
        };
        p.append(&caption(&msg));
        p.append(&caption(l.t("Шлюз ограничил список или изменения успели обновиться.", "The gateway limited the list or changes moved while it loaded.", "Das Gateway hat die Liste begrenzt oder die Änderungen haben sich beim Laden verschoben.")));
    }
    if files.rows.is_empty() {
        if summary.changed() == Some(0) && !files.incomplete {
            p.empty(
                "object-select-symbolic",
                l.t(
                    "Нет незакоммиченных изменений",
                    "No uncommitted changes",
                    "Keine nicht eingecheckten Änderungen",
                ),
                "",
            );
        } else {
            p.empty(
                "dialog-information-symbolic",
                l.t(
                    "Нет подтверждённых записей",
                    "No confirmed entries",
                    "Keine bestätigten Einträge",
                ),
                stale(l),
            );
        }
        return;
    }

    let inspector = p.workspace_route == Some(Route::Git);
    let (filter_label, no_matches_label) = filter_text(l, inspector);
    let filter = gtk4::SearchEntry::builder()
        .placeholder_text(filter_label)
        .build();
    if inspector {
        filter.update_property(&[gtk4::accessible::Property::Label(filter_label)]);
    }
    let copy_source = if inspector {
        ChatRoute::capture(&p.api, &p.mw.state().borrow().config).map(|route| {
            Rc::new(PathCopy {
                read: read.as_ref().clone(),
                route,
                filter: filter.downgrade(),
            })
        })
    } else {
        None
    };
    p.append(&filter);
    let mut groups = Vec::new();
    for side in [
        Side::Index,
        Side::Worktree,
        Side::Untracked,
        Side::Conflict,
        Side::Combined,
    ] {
        let section = column(2);
        let header = heading(side.title(l));
        header.add_css_class("review-section-title");
        section.append(&header);
        let mut matches = Vec::new();
        for file in files.rows.iter().filter(|f| f.side == side) {
            let name = display_path(&file.path);
            let detail = if file.renamed {
                l.t(
                    "Переименование · новый путь",
                    "Rename · destination path",
                    "Umbenennung · Zielpfad",
                )
            } else if side == Side::Conflict {
                side.detail(l)
            } else {
                ""
            };
            let (row, title) = item_with_title("text-x-generic-symbolic", &name, detail);
            if side != Side::Conflict {
                row.add_css_class("review-file");
                let arrow = gtk4::Image::from_icon_name("go-next-symbolic");
                arrow.set_valign(gtk4::Align::Center);
                row.append(&arrow);
                let tip = format!("{} · {name}", side.title(l));
                let button = gtk4::Button::builder()
                    .child(&row)
                    .css_classes(["flat", "review-open"])
                    .tooltip_text(&tip)
                    .build();
                button.update_property(&[gtk4::accessible::Property::Label(&tip)]);
                let path: Rc<str> = Rc::from(file.path.as_str());
                if let Some(copy) = copy_source
                    .as_ref()
                    .filter(|_| file.nonconflict && copyable_path(&path, &name))
                {
                    copy.install(&button, &title, path.clone(), &tip);
                }
                let (read, root, preview) = (read.as_ref().clone(), root.clone(), preview.clone());
                button.connect_clicked(move |_| open_diff(&read, &root, &path, side, &preview));
                matches.push((
                    name.to_lowercase(),
                    button.upcast_ref::<gtk4::Widget>().downgrade(),
                ));
                section.append(&button);
            } else {
                matches.push((
                    name.to_lowercase(),
                    row.upcast_ref::<gtk4::Widget>().downgrade(),
                ));
                section.append(&row);
            }
        }
        if !matches.is_empty() {
            p.append(&section);
            groups.push((section.downgrade(), matches));
        }
    }
    let no_matches = caption(no_matches_label);
    no_matches.set_visible(false);
    p.append(&no_matches);
    filter.connect_search_changed(move |entry| {
        let query = filter_query(entry);
        let mut any = false;
        for (section, entries) in &groups {
            let mut shown = false;
            for (name, row) in entries {
                let visible = name.contains(&query);
                if let Some(row) = row.upgrade() {
                    row.set_visible(visible);
                }
                shown |= visible;
            }
            if let Some(section) = section.upgrade() {
                section.set_visible(shown);
            }
            any |= shown;
        }
        no_matches.set_visible(!any);
    });
}

fn exact_patch(side: Side, value: &str, l: Lang) -> Result<()> {
    // Older review_diff falls through to a synthesized all-add when the
    // tracked worktree diff became empty. With no immutable FS revision from
    // Hermes, do not mislabel that patch as a tracked Index → Worktree edit.
    let all_add = value
        .lines()
        .any(|line| line.starts_with("new file mode ") || line == "--- /dev/null");
    if (side == Side::Worktree && all_add)
        || (side == Side::Untracked && !value.trim().is_empty() && !all_add)
    {
        return Err(l
            .t(
                "Шлюз не подтвердил точный diff. Обновите просмотр.",
                "The gateway did not confirm an exact diff. Refresh review.",
                "Das Gateway hat kein genaues Diff bestätigt. Aktualisiere die Ansicht.",
            )
            .into());
    }
    Ok(())
}

async fn confirm_side(api: &Api, root: &str, path: &str, side: Side, l: Lang) -> Result<()> {
    let status = api
        .get(&format!("/api/git/status?path={}", enc(root)))
        .await?;
    if !status_rows(&status)?.get(path).is_some_and(|f| f.has(side)) {
        return Err(stale(l).into());
    }
    Ok(())
}

fn open_diff(read: &Read, root: &str, path: &str, side: Side, preview: &Rc<Preview>) {
    let parent = &read.page;
    let l = parent.l;
    if let Err(message) = read.ensure() {
        parent.toast(&message);
        return;
    }
    let Some(route) = side.endpoint(root, path) else {
        return;
    };
    let selection = preview.selected.get().wrapping_add(1);
    preview.selected.set(selection);
    let old = preview.dialog.borrow().upgrade();
    if let Some(old) = old.filter(|old| parent.mw.window().visible_dialog().as_ref() == Some(old)) {
        old.close();
        glib::idle_add_local_once(move || drop(old));
    }
    let mut p = parent.child(&format!("{} · {}", side.title(l), display_path(path)));
    preview.dialog.replace(p.dialog.clone());
    if let Some(dialog) = p.dialog.upgrade() {
        let slot = Rc::downgrade(preview);
        dialog.connect_closed(move |_| {
            if let Some(slot) = slot.upgrade().filter(|s| s.selected.get() == selection) {
                slot.dialog.replace(glib::WeakRef::new());
            }
        });
    }
    let preview = preview.clone();
    p.loading_label = Some(l.t("Загружаю diff…", "Loading diff…", "Diff wird geladen…"));
    let child = p.clone();
    let (review, root, path) = (read.clone(), root.to_owned(), path.to_owned());
    p.load_typed(
        move |api| {
            let (child, review, route, root, path) = (
                child.clone(),
                review.clone(),
                route.clone(),
                root.clone(),
                path.clone(),
            );
            let child_serial = child.serial.get();
            let preview = preview.clone();
            async move {
                let ensure = || -> Result<()> {
                    review.ensure()?;
                    child.require_workspace()?;
                    if child.serial.get() != child_serial || preview.selected.get() != selection {
                        return Err(stale(l).into());
                    }
                    Ok(())
                };
                ensure()?;
                workspace::check_file_scope(&api, l, &root, "local").await?;
                ensure()?;
                if matches!(side, Side::Worktree | Side::Untracked) {
                    confirm_side(&api, &root, &path, side, l).await?;
                    ensure()?;
                }
                let result = if side == Side::Combined {
                    api.get(&route).await?
                } else {
                    api.get_optional_route(&route, MAX_REVIEW_REPLY)
                        .await?
                        .ok_or_else(|| {
                            l.t(
                                "Шлюз не поддерживает точный diff для этой области.",
                                "The gateway does not support an exact diff for this side.",
                                "Das Gateway unterstützt für diese Seite kein genaues Diff.",
                            )
                        })?
                };
                ensure()?;
                let value = result["diff"]
                    .as_str()
                    .ok_or("Invalid Hermes Git diff response")?;
                exact_patch(side, value, l)?;
                if side == Side::Untracked && !value.trim().is_empty() {
                    // The false endpoint can synthesize an all-add even
                    // after this path became tracked. Verify both sides of
                    // the read; Hermes does not provide an atomic revision.
                    confirm_side(&api, &root, &path, side, l).await?;
                    ensure()?;
                }
                Ok(value.to_owned())
            }
        },
        move |p, value| draw_diff(p, side, value),
    );
}

fn draw_diff(p: &Page, side: Side, value: &str) {
    p.append(&heading(side.detail(p.l)));
    if value.trim().is_empty() {
        p.append(&caption(p.l.t(
            "Нет текстового diff.",
            "No text diff available.",
            "Kein Text-Diff verfügbar.",
        )));
        return;
    }
    let text = gtk4::TextView::builder()
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .build();
    let end = value.floor_char_boundary(value.len().min(DIFF_LIMIT));
    text.buffer().set_text(&value[..end]);
    p.append(
        &gtk4::ScrolledWindow::builder()
            .min_content_height(230)
            .max_content_height(480)
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&text)
            .build(),
    );
    if end < value.len() {
        p.append(&caption(p.l.t(
            "Показано начало diff.",
            "Showing the start of the diff.",
            "Nur der Anfang des Diffs wird angezeigt.",
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(path: &str, staged: bool, unstaged: bool, untracked: bool, conflicted: bool) -> Value {
        json!({"path":path,"staged":staged,"unstaged":unstaged,"untracked":untracked,"conflicted":conflicted})
    }
    fn info(path: &str, stage: bool, status: &str) -> Value {
        json!({"path":path,"status":status,"staged":stage,"added":77,"removed":33})
    }

    #[test]
    fn list_does_not_confuse_combined_counts_or_mixed_flags() {
        let status = json!({"changed":5,"files":[row("mixed",true,true,false,false),row("new",false,true,true,false),
            row("conflict",false,false,false,true),row("renamed",true,false,false,false),row("raced",false,true,false,false)]});
        let review = json!({"base":null,"files":[info("mixed",true,"M"),info("new",false,"?"),
            info("conflict",false,"U"),info("renamed",true,"R"),info("raced",true,"M")]});
        let parsed = files(&status, Some(&review)).unwrap();
        assert_eq!(parsed.shown, 4);
        assert!(parsed.incomplete && !parsed.combined);
        assert_eq!(
            parsed
                .rows
                .iter()
                .map(|r| (r.path.as_str(), r.side, r.renamed))
                .collect::<Vec<_>>(),
            [
                ("conflict", Side::Conflict, false),
                ("mixed", Side::Index, false),
                ("mixed", Side::Worktree, false),
                ("new", Side::Untracked, false),
                ("renamed", Side::Index, true)
            ]
        );
        let parsed = files(&status, None).unwrap();
        assert_eq!(parsed.shown, 5);
        assert!(parsed.combined && !parsed.incomplete);
        assert!(parsed.rows.into_iter().all(|r| r.side == Side::Combined));
    }

    #[test]
    fn malformed_empty_duplicate_and_bounded_changes_are_not_clean() {
        let typed = json!({"files":[row("one",true,false,false,false)],"changed":1});
        for bad in [
            Value::Null,
            json!({"files":[]}),
            json!({"base":"wrong","files":[]}),
            json!({"base":null,"files":[info("one",true,"M"),info("one",true,"M")]}),
            json!({"base":null,"files":[{"path":"one","staged":"false","status":"M"}]}),
        ] {
            assert!(files(&typed, Some(&bad)).is_err());
        }
        let no_match = files(&typed, Some(&json!({"files":[],"base":null}))).unwrap();
        assert_eq!(no_match.shown, 0);
        assert!(no_match.incomplete);
        assert!(files(
            &json!({"changed":0,"files":[row("one",true,false,false,false)]}),
            None
        )
        .is_err());
        let status = |n| json!({"changed":n,"files":(0..n).map(|i|row(&format!("f{i}"),true,true,false,false)).collect::<Vec<_>>()});
        let review = json!({"base":null,"files":(0..221).map(|i|info(&format!("f{i}"),true,"M")).collect::<Vec<_>>()});
        let parsed = files(&status(221), Some(&review)).unwrap();
        assert_eq!(parsed.shown, MAX_FILES);
        assert_eq!(parsed.rows.len(), 2 * MAX_FILES);
        assert!(parsed.incomplete);
        let clean = files(&status(0), Some(&json!({"files":[],"base":null}))).unwrap();
        assert!(clean.rows.is_empty() && !clean.incomplete);
    }

    #[test]
    fn relative_copy_requires_the_unmodified_visible_name() {
        for visible in [
            "Notes/План 100%23 #.txt",
            "résumé/Straße <notes>.md",
            "models/🦊_alpha.txt",
        ] {
            assert!(
                copyable_path(visible, &display_path(visible)),
                "{visible:?}"
            );
        }
        for hidden in [
            "/absolute",
            "../parent",
            "notes/../hidden",
            "notes\tcontrol",
            "notes\nstill-a-control",
            "notes\u{85}line",
            "notes\u{2028}separator",
            "notes\u{202e}direction",
            "notes\u{200b}width",
            "notes\u{ad}soft-hyphen",
            "notes\u{fe0f}variation",
            "notes\u{2800}blank",
            "notes\u{fffd}untrusted",
            " leading-space",
            "trailing-space ",
        ] {
            assert!(!copyable_path(hidden, &display_path(hidden)), "{hidden:?}");
        }
        assert!(!copyable_path("notes/a%20b", "notes/a b"));
        assert!(!copyable_path("unshown/name", "shown/name"));
    }

    #[test]
    fn read_urls_encode_literal_files_and_keep_the_sides_separate() {
        for p in [
            "/absolute",
            "..",
            "p/../file",
            "p//file",
            "./foo",
            "C:\\file",
            "",
            "nul\0name",
        ] {
            assert!(!verified_path(p), "{p}");
        }
        let p = "Notes/план 100%23 #.txt";
        assert!(verified_path(p));
        let index = Side::Index.endpoint("/work", p).unwrap();
        assert_eq!(
            index,
            format!(
                "/api/git/review/diff?path=%2Fwork&file={}&scope=uncommitted&staged=true",
                enc(p)
            )
        );
        let work = Side::Worktree.endpoint("/work", p).unwrap();
        assert_eq!(work, index.replace("staged=true", "staged=false"));
        assert_eq!(Side::Untracked.endpoint("/work", p).unwrap(), work);
        let old = Side::Combined.endpoint("/work", p).unwrap();
        assert!(old.starts_with("/api/git/file-diff?") && !old.contains("staged="));
        assert!(Side::Conflict.endpoint("/work", p).is_none());
    }

    #[test]
    fn not_a_synthetic_whole_file_under_a_tracked_working_diff() {
        let added = "diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n+fixture\n";
        let changed = "diff --git a/x b/x\n--- a/x\n+++ b/x\n+new file mode is text\n";
        assert!(exact_patch(Side::Worktree, added, Lang::En).is_err());
        assert!(exact_patch(Side::Index, added, Lang::En).is_ok());
        assert!(exact_patch(Side::Untracked, added, Lang::En).is_ok());
        assert!(exact_patch(Side::Worktree, changed, Lang::En).is_ok());
        assert!(exact_patch(Side::Untracked, changed, Lang::En).is_err());
        assert!(exact_patch(Side::Untracked, "", Lang::En).is_ok());
    }
}

#[cfg(test)]
mod filter_tests;
