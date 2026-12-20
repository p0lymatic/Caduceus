//! Native Desktop destinations. Pages keep an immutable connection handle,
//! so changing a device cannot silently retarget an open editor.
use crate::desktop_api::{enc, Api, Result};
use crate::i18n::{tr, ResolvedLang as Lang};
use crate::ui::main_window::MainWindow;
use gtk4::{glib, prelude::*};
use libadwaita::{self as adw, prelude::*};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;

mod agents;
mod artifacts;
pub(super) use artifacts::decode_image;
mod capabilities;
mod center;
mod git_review;
mod history;
pub(super) use history::choose_workspace;
mod forms;
mod import;
use forms::Form;
mod cron;
mod messaging;
mod profiles;
mod starmap;
mod voice;
mod webhooks;
mod workspace;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Artifacts,
    Capabilities,
    Workspace,
    Starmap,
    Voice,
    Git,
    Import,
    Archive,
    Projects,
    History,
    Agents,
    Updates,
    Logs,
    Analytics,
    Center,
    Cron,
    Profiles,
    Webhooks,
    Messaging,
    Pairing,
    Inbox,
}

impl Route {
    pub fn label(self, l: Lang) -> &'static str {
        match self {
            Self::Profiles => l.t("Профили", "Profiles", "Profile"),
            Self::Webhooks => l.t("Вебхуки", "Webhooks", "Webhooks"),
            Self::Messaging => l.t("Мессенджеры", "Messaging", "Messenger"),
            Self::Pairing => l.t("Доступ к боту", "Bot access", "Bot-Zugriff"),
            Self::Center => l.t("Центр управления", "Command center", "Kontrollzentrum"),
            Self::Analytics => l.t("Статистика", "Usage", "Nutzung"),
            Self::Logs => l.t("Журнал", "Logs", "Protokolle"),
            Self::Updates => l.t("Обновления Hermes", "Hermes updates", "Hermes-Updates"),
            Self::Agents => l.t("Агенты", "Agents", "Agenten"),
            Self::History => l.t("История и поиск", "History and search", "Verlauf und Suche"),
            Self::Projects => l.t("Проекты", "Projects", "Projekte"),
            Self::Archive => l.t("Архив", "Archive", "Archiv"),
            Self::Artifacts => tr(l, "artifacts"),
            Self::Capabilities => l.t("Возможности", "Capabilities", "Funktionen"),
            Self::Workspace => l.t("Файлы проекта", "Workspace files", "Projektdateien"),
            Self::Git => l.t("Изменения Git", "Git changes", "Git-Änderungen"),
            Self::Starmap => l.t("Звёздная карта", "Star map", "Sternkarte"),
            Self::Voice => l.t("Голос", "Voice", "Sprache"),
            Self::Import => l.t("Импорт чатов", "Import chats", "Chats importieren"),
            Self::Cron => l.t("Расписание", "Scheduled jobs", "Zeitpläne"),
            Self::Inbox => l.t("Входящие", "Inbox", "Posteingang"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Profiles => "avatar-default-symbolic",
            Self::Webhooks => "insert-link-symbolic",
            Self::Messaging => "chat-message-new-symbolic",
            Self::Pairing => "system-users-symbolic",
            Self::Center => "preferences-system-details-symbolic",
            Self::Analytics => "view-list-symbolic",
            Self::Logs => "utilities-terminal-symbolic",
            Self::Updates => "system-software-install-symbolic",
            Self::Agents => "system-users-symbolic",
            Self::History => "system-search-symbolic",
            Self::Projects => "folder-symbolic",
            Self::Archive => "folder-documents-symbolic",
            Self::Artifacts => "folder-documents-symbolic",
            Self::Capabilities => "preferences-system-symbolic",
            Self::Workspace => "folder-symbolic",
            Self::Git => "vcs-normal-symbolic",
            Self::Starmap => "starred-symbolic",
            Self::Voice => "audio-input-microphone-symbolic",
            Self::Import => "document-open-symbolic",
            Self::Cron => "alarm-symbolic",
            Self::Inbox => "mail-unread-symbolic",
        }
    }

    pub fn open(self, mw: &MainWindow) {
        let l = mw.lang();
        let Some(api) = mw.api() else {
            let alert = adw::AlertDialog::new(
                Some(self.label(l)),
                Some(l.t(
                    "Для этого раздела подключитесь к Hermes.",
                    "Connect to Hermes to use this page.",
                    "Verbinde dich mit Hermes, um diese Seite zu öffnen.",
                )),
            );
            alert.add_response("close", "OK");
            alert.present(Some(mw.window()));
            return;
        };
        if matches!(self, Self::Workspace | Self::Git) {
            let Some(scope) = mw.workspace_scope() else {
                // In particular, never fall back to the previous chat while
                // opening another one, or change profile on an old folder.
                workspace::no_workspace(&Page::new(mw, api, self.label(l)));
                return;
            };
            let page = Page::workspace(mw, scope.clone(), self);
            if self == Self::Workspace {
                workspace::browse(&page, scope.cwd, scope.session, scope.backend);
            } else {
                git_review::show(&page, scope.cwd, &scope.backend);
            }
            return;
        }
        let page = if matches!(self, Self::Artifacts | Self::Capabilities | Self::Starmap) {
            let page = Page::destination(mw, api, self.label(l));
            if mw.uses_desktop_shell() {
                mw.set_destination_route(Some(self));
            }
            page
        } else {
            Page::new(mw, api, self.label(l))
        };
        match self {
            Self::Profiles => profiles::show(&page),
            Self::Webhooks => webhooks::show(&page),
            Self::Messaging => messaging::platforms(&page),
            Self::Pairing => messaging::pairing(&page),
            Self::Center => center::show(&page),
            Self::Analytics => center::analytics(&page),
            Self::Logs => center::logs(&page),
            Self::Updates => center::updates(&page),
            Self::Agents => agents::show(&page),
            Self::History => history::show(&page),
            Self::Projects => history::projects(&page),
            Self::Archive => history::archive(&page),
            Self::Artifacts => artifacts::show(&page),
            Self::Capabilities => capabilities::show(&page),
            Self::Starmap => starmap::show(&page),
            Self::Voice => voice::show(&page),
            Self::Workspace | Self::Git => {
                unreachable!("workspace routes handled with a scoped view")
            }
            Self::Import => import::show(&page),
            Self::Cron => cron::jobs(&page),
            Self::Inbox => cron::inbox(&page),
        }
    }
}

pub(in crate::ui) fn container_workspace(path: &str) -> bool {
    workspace::container_path(path)
}

fn txt<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn flag(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or(false)
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn label(text: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .xalign(0.)
        .hexpand(true)
        .build()
}
fn caption(text: &str) -> gtk4::Label {
    let lab = label(text);
    lab.add_css_class("dim-label");
    lab.add_css_class("caption");
    lab
}
fn csv(s: &str) -> Vec<&str> {
    s.split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}
fn joined(v: &Value) -> String {
    rows(v)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}
fn human(s: &str) -> String {
    let name = s.replace(['_', '-'], " ");
    let mut chars = name.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => name,
    }
}
fn heading(text: &str) -> gtk4::Label {
    let lab = label(text);
    lab.add_css_class("heading");
    lab.set_margin_top(8);
    lab
}
fn line(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Horizontal, spacing)
}
fn column(spacing: i32) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Vertical, spacing)
}
fn clear(b: &gtk4::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}
fn icon(name: &str, tip: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .icon_name(name)
        .tooltip_text(tip)
        .valign(gtk4::Align::Center)
        .css_classes(["flat"])
        .build()
}
fn button(text: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .label(text)
        .valign(gtk4::Align::Center)
        .build()
}
fn item(symbol: &str, title: &str, subtitle: &str) -> gtk4::Box {
    item_with_title(symbol, title, subtitle).0
}
fn item_with_title(symbol: &str, title: &str, subtitle: &str) -> (gtk4::Box, gtk4::Label) {
    let row = line(10);
    row.add_css_class("desktop-item");
    if !symbol.is_empty() {
        let image = gtk4::Image::from_icon_name(symbol);
        image.set_pixel_size(18);
        row.append(&image);
    }
    let body = column(4);
    let name = label(title);
    name.add_css_class("heading");
    body.append(&name);
    if !subtitle.is_empty() {
        let sub = caption(subtitle);
        sub.set_lines(3);
        sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        sub.set_tooltip_text(Some(subtitle));
        body.append(&sub);
    }
    row.append(&body);
    (row, name)
}
fn timestamp(v: &Value) -> String {
    let dt = v
        .as_f64()
        .and_then(|n| chrono::DateTime::from_timestamp(n as i64, 0))
        .or_else(|| {
            chrono::DateTime::parse_from_rfc3339(v.as_str()?)
                .ok()
                .map(|d| d.to_utc())
        });
    dt.map(|d| {
        d.with_timezone(&chrono::Local)
            .format("%d.%m.%Y %H:%M")
            .to_string()
    })
    .unwrap_or_else(|| v.as_str().unwrap_or_default().into())
}

enum Placement {
    Dialog,
    Destination,
    Workspace(crate::ui::main_window::workspace::Scope, Route),
}

#[derive(Clone)]
struct Page {
    mw: MainWindow,
    api: Api,
    l: Lang,
    dialog: glib::WeakRef<adw::Dialog>,
    header: glib::WeakRef<adw::HeaderBar>,
    body: glib::WeakRef<gtk4::Box>,
    reload: glib::WeakRef<gtk4::Button>,
    overlay: glib::WeakRef<adw::ToastOverlay>,
    serial: Rc<Cell<u64>>,
    workspace_scope: Option<crate::ui::main_window::workspace::Scope>,
    workspace_route: Option<Route>,
    closed: Rc<Cell<bool>>,
    loading_label: Option<&'static str>,
    submit_button: Rc<std::cell::RefCell<Option<glib::WeakRef<gtk4::Button>>>>,
}

impl Page {
    fn new(mw: &MainWindow, api: Api, title: &str) -> Self {
        Self::build(mw, api, title, Placement::Dialog)
    }
    fn destination(mw: &MainWindow, api: Api, title: &str) -> Self {
        let placement = if mw.uses_desktop_shell() {
            Placement::Destination
        } else {
            Placement::Dialog
        };
        Self::build(mw, api, title, placement)
    }
    fn workspace(
        mw: &MainWindow,
        scope: crate::ui::main_window::workspace::Scope,
        route: Route,
    ) -> Self {
        let title = route.label(mw.lang());
        if mw.uses_desktop_shell() {
            Self::build(
                mw,
                scope.api.clone(),
                title,
                Placement::Workspace(scope, route),
            )
        } else {
            let mut page = Self::new(mw, scope.api.clone(), title);
            page.bind_workspace_dialog(scope);
            page
        }
    }
    fn build(mw: &MainWindow, api: Api, title: &str, placement: Placement) -> Self {
        let pane = matches!(placement, Placement::Workspace(..));
        let l = mw.lang();
        let header = adw::HeaderBar::new();
        let reload = icon(
            "view-refresh-symbolic",
            l.t("Обновить", "Refresh", "Aktualisieren"),
        );
        if pane {
            header.set_centering_policy(adw::CenteringPolicy::Loose);
            header.pack_end(&reload);
        } else {
            header.pack_start(&reload);
        }
        reload.set_visible(false);
        header.set_title_widget(Some(&adw::WindowTitle::new(
            title,
            if pane { "" } else { &api.profile },
        )));
        let body = column(10);
        body.add_css_class(if pane {
            "workspace-pane-body"
        } else {
            "desktop-page-body"
        });
        let clamp = adw::Clamp::builder().maximum_size(820).child(&body).build();
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&scroll));
        let overlay = adw::ToastOverlay::new();
        overlay.set_child(Some(&toolbar));
        let mut workspace_scope = None;
        let mut workspace_route = None;
        let dialog = match placement {
            Placement::Destination => {
                let back = icon(
                    "go-previous-symbolic",
                    l.t("Назад в чат", "Back to chat", "Zurück zum Chat"),
                );
                header.pack_start(&back);
                let host = mw.clone();
                let surface = overlay.downgrade();
                back.connect_clicked(move |_| {
                    if let Some(surface) = surface.upgrade() {
                        host.close_destination(&surface);
                    }
                });
                mw.show_destination(&overlay);
                None
            }
            Placement::Workspace(scope, route) => {
                header.set_show_start_title_buttons(false);
                header.set_show_end_title_buttons(false);
                let back = icon(
                    "go-previous-symbolic",
                    l.t(
                        "Назад в инспектор",
                        "Back to inspector",
                        "Zurück zum Inspektor",
                    ),
                );
                let close = icon(
                    "window-close-symbolic",
                    l.t("Закрыть панель", "Close pane", "Bereich schließen"),
                );
                let host = mw.clone();
                let surface = overlay.downgrade();
                back.connect_clicked(move |_| {
                    if let Some(surface) = surface.upgrade() {
                        host.back_to_inspector(&surface, route);
                    }
                });
                let host = mw.clone();
                let surface = overlay.downgrade();
                close.connect_clicked(move |_| {
                    if let Some(surface) = surface.upgrade() {
                        host.close_workspace_pane(&surface);
                    }
                });
                header.pack_start(&back);
                header.pack_end(&close);
                mw.show_workspace_pane(&overlay, &scope);
                back.grab_focus();
                workspace_scope = Some(scope);
                workspace_route = Some(route);
                None
            }
            Placement::Dialog => {
                let dialog = adw::Dialog::builder()
                    .title(title)
                    .content_width(780)
                    .content_height(640)
                    .css_classes(["desktop-page"])
                    .child(&overlay)
                    .build();
                dialog.present(Some(mw.window()));
                Some(dialog)
            }
        };
        let closed = Rc::new(Cell::new(false));
        let surface_closed = closed.clone();
        overlay.connect_unrealize(move |_| surface_closed.set(true));
        if let Some(dialog) = &dialog {
            let dialog_closed = closed.clone();
            dialog.connect_closed(move |_| dialog_closed.set(true));
        }
        Self {
            mw: mw.clone(),
            api,
            l,
            dialog: dialog
                .as_ref()
                .map(ObjectExt::downgrade)
                .unwrap_or_default(),
            header: header.downgrade(),
            body: body.downgrade(),
            reload: reload.downgrade(),
            overlay: overlay.downgrade(),
            serial: Rc::new(Cell::new(0)),
            workspace_scope,
            workspace_route,
            closed,
            loading_label: None,
            submit_button: Default::default(),
        }
    }
    fn bind_workspace_dialog(&mut self, scope: crate::ui::main_window::workspace::Scope) {
        if let Some(dialog) = self.dialog.upgrade() {
            self.mw.track_workspace_dialog(&dialog, &scope);
        }
        self.workspace_scope = Some(scope);
    }
    fn child(&self, title: &str) -> Self {
        let mut child = Self::new(&self.mw, self.api.clone(), title);
        if let Some(scope) = self.workspace_scope.clone() {
            child.bind_workspace_dialog(scope);
        }
        child
    }
    fn workspace_is_current(&self) -> bool {
        self.workspace_scope
            .as_ref()
            .is_none_or(|scope| !self.closed.get() && self.mw.workspace_is_current(scope))
    }
    fn require_workspace(&self) -> Result<()> {
        if self.workspace_is_current() {
            Ok(())
        } else {
            Err(self
                .l
                .t(
                    "Рабочая папка изменилась.",
                    "Workspace changed.",
                    "Arbeitsordner geändert.",
                )
                .into())
        }
    }
    fn append(&self, w: &impl IsA<gtk4::Widget>) {
        if let Some(b) = self.body.upgrade() {
            b.append(w);
        }
    }
    fn header(&self, w: &impl IsA<gtk4::Widget>) {
        if let Some(h) = self.header.upgrade() {
            h.pack_end(w);
        }
    }
    fn close(&self) {
        if let Some(d) = self.dialog.upgrade() {
            d.close();
        } else if let Some(surface) = self.overlay.upgrade() {
            if self.workspace_route.is_some() {
                self.mw.close_workspace_pane(&surface);
            } else {
                self.mw.close_destination(&surface);
            }
        }
    }
    fn refresh(&self) {
        if let Some(b) = self.reload.upgrade() {
            b.emit_clicked();
        }
    }
    fn toast(&self, msg: &str) {
        if let Some(o) = self.overlay.upgrade() {
            let toast = adw::Toast::new(msg);
            toast.set_use_markup(false);
            o.add_toast(toast);
        }
    }
    fn error(&self, msg: &str) {
        if !self.overlay.upgrade().is_some_and(|o| o.is_mapped()) {
            return;
        }
        let alert = adw::AlertDialog::new(
            Some(self.l.t(
                "Не удалось выполнить действие",
                "Action failed",
                "Aktion fehlgeschlagen",
            )),
            Some(msg),
        );
        alert.add_response("close", "OK");
        alert.present(Some(self.mw.window()));
    }
    async fn confirm(&self, action: &str, detail: &str) -> bool {
        let dialog = adw::AlertDialog::new(Some(action), Some(detail));
        dialog.add_responses(&[("cancel", tr(self.l, "cancel")), ("ok", action)]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("ok", adw::ResponseAppearance::Destructive);
        dialog.choose_future(self.mw.window()).await == "ok"
    }
    fn empty(&self, symbol: &str, title: &str, detail: &str) {
        if self.workspace_route.is_some() {
            let status = column(7);
            status.set_margin_top(16);
            let image = gtk4::Image::from_icon_name(symbol);
            image.set_pixel_size(32);
            image.add_css_class("dim-label");
            status.append(&image);
            let title = label(title);
            title.set_justify(gtk4::Justification::Center);
            title.set_xalign(0.5);
            title.add_css_class("heading");
            status.append(&title);
            if !detail.is_empty() {
                let detail = label(detail);
                detail.set_justify(gtk4::Justification::Center);
                detail.set_xalign(0.5);
                detail.set_selectable(true);
                status.append(&detail);
            }
            self.append(&status);
            return;
        }
        let status = adw::StatusPage::builder().icon_name(symbol).build();
        status.set_title(&glib::markup_escape_text(title));
        status.set_description(Some(&glib::markup_escape_text(detail)));
        self.append(&status);
    }
    // Navigation and controls stay usable while a request is in flight.
    // A delayed refresh cannot paint over a newer result.
    fn load<F, Fut, R>(&self, fetch: F, render: R)
    where
        F: Fn(Api) -> Fut + 'static,
        Fut: Future<Output = Result<Value>> + 'static,
        R: Fn(&Page, &Value) + 'static,
    {
        self.load_typed(fetch, render);
    }
    fn load_typed<F, Fut, R, T>(&self, fetch: F, render: R)
    where
        F: Fn(Api) -> Fut + 'static,
        Fut: Future<Output = Result<T>> + 'static,
        R: Fn(&Page, &T) + 'static,
        T: 'static,
    {
        let Some(reload) = self.reload.upgrade() else {
            return;
        };
        let page = self.clone();
        let render = Rc::new(render);
        reload.set_visible(true);
        reload.connect_clicked(move |_| {
            let Some(body) = page.body.upgrade() else {
                return;
            };
            if !page.workspace_is_current() {
                return;
            }
            let serial = page.serial.get() + 1;
            page.serial.set(serial);
            if page.workspace_route.is_some() || page.loading_label.is_some() {
                if let Some(scope) = page
                    .workspace_scope
                    .as_ref()
                    .filter(|_| page.workspace_route == Some(Route::Git))
                {
                    page.mw.remember_git_summary(scope, None);
                }
                clear(&body);
                let loading = column(10);
                loading.set_margin_top(32);
                let spinner = gtk4::Spinner::builder()
                    .spinning(true)
                    .height_request(26)
                    .build();
                loading.append(&spinner);
                let lab = label(page.loading_label.unwrap_or_else(|| {
                    match page.workspace_route {
                        Some(Route::Workspace) => page.l.t(
                            "Загружаю файлы…",
                            "Loading files…",
                            "Dateien werden geladen…",
                        ),
                        _ => page
                            .l
                            .t("Проверяю Git…", "Checking Git…", "Git wird geprüft…"),
                    }
                }));
                lab.set_justify(gtk4::Justification::Center);
                lab.set_xalign(0.5);
                loading.append(&lab);
                body.append(&loading);
            } else if body.first_child().is_none() {
                let spinner = gtk4::Spinner::builder()
                    .spinning(true)
                    .margin_top(64)
                    .height_request(28)
                    .build();
                body.append(&spinner);
            }
            let page = page.clone();
            let render = render.clone();
            let result = fetch(page.api.clone());
            glib::spawn_future_local(async move {
                let result = result.await;
                if page.serial.get() != serial {
                    return;
                }
                let Some(body) = page.body.upgrade() else {
                    return;
                };
                clear(&body);
                if !page.workspace_is_current() {
                    page.empty(
                        "dialog-information-symbolic",
                        page.l.t(
                            "Рабочая папка изменилась",
                            "Workspace changed",
                            "Arbeitsordner geändert",
                        ),
                        page.l.t(
                            "Вернитесь в чат и откройте текущую папку.",
                            "Return to chat and reopen the current workspace.",
                            "Kehre zum Chat zurück und öffne den aktuellen Arbeitsordner.",
                        ),
                    );
                    return;
                }
                match result {
                    Ok(v) => render(&page, &v),
                    Err(e) => page.empty(
                        "dialog-warning-symbolic",
                        page.l.t(
                            "Не удалось загрузить",
                            "Could not load",
                            "Laden fehlgeschlagen",
                        ),
                        &e,
                    ),
                }
            });
        });
        reload.emit_clicked();
    }
    // Keep the content visible until the next reply. A closed or replaced
    // view retires its watcher, even if an old request finishes late.
    fn watch(&self, seconds: u64, changed: impl Fn(&Page) -> bool + 'static) {
        let p = self.clone();
        let serial = p.serial.get();
        glib::timeout_add_local(std::time::Duration::from_secs(seconds), move || {
            if !p.api.is_active() || p.serial.get() != serial || p.body.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            if p.overlay.upgrade().is_some_and(|w| w.is_mapped()) && changed(&p) {
                p.refresh();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
    fn run<F>(&self, btn: &gtk4::Button, task: F)
    where
        F: Future<Output = Result<()>> + 'static,
    {
        if !btn.is_sensitive() {
            return;
        }
        btn.set_sensitive(false);
        let btn = btn.downgrade();
        let page = self.clone();
        glib::spawn_future_local(async move {
            let result = task.await;
            if let Some(b) = btn.upgrade() {
                b.set_sensitive(true);
            }
            if let Err(e) = result {
                page.error(&e);
            }
        });
    }
    fn action<F, Fut>(&self, btn: &gtk4::Button, task: F)
    where
        F: Fn(Page) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        let p = self.clone();
        btn.connect_clicked(move |b| p.run(b, task(p.clone())));
    }
    fn search_entry(&self) -> gtk4::SearchEntry {
        gtk4::SearchEntry::builder()
            .placeholder_text(tr(self.l, "search_placeholder"))
            .build()
    }
    fn searchable(&self, items: Vec<(String, gtk4::Box)>) {
        self.searchable_with(&self.search_entry(), items);
    }
    fn searchable_with(&self, search: &gtk4::SearchEntry, items: Vec<(String, gtk4::Box)>) {
        let rows: Vec<_> = items
            .iter()
            .map(|(name, row)| (name.to_lowercase(), row.downgrade()))
            .collect();
        let no_match = caption(self.l.t("Ничего не найдено", "No matches", "Keine Treffer"));
        no_match.set_visible(false);
        let status = no_match.clone();
        let filter = move |s: &gtk4::SearchEntry| {
            let query = s.text().trim().to_lowercase();
            let mut found = false;
            for (name, row) in &rows {
                let show = name.contains(&query);
                if let Some(row) = row.upgrade() {
                    row.set_visible(show);
                }
                found |= show;
            }
            status.set_visible(!found);
        };
        // Apply a restored query to the new rows before mapping them, not
        // after GtkSearchEntry's ordinary debounced typing signal.
        if !search.text().is_empty() {
            filter(search);
        }
        self.append(search);
        for (_, row) in items {
            self.append(&row);
        }
        self.append(&no_match);
        search.connect_search_changed(filter);
    }
    fn text(&self, value: &str, mono: bool) {
        let lab = label(value);
        lab.set_selectable(true);
        if mono {
            lab.add_css_class("monospace");
        }
        self.append(&lab);
    }
}

pub const ROUTES: &[Route] = &[
    Route::Artifacts,
    Route::Capabilities,
    Route::Starmap,
    Route::Workspace,
    Route::Git,
    Route::Voice,
    Route::Import,
    Route::Archive,
    Route::Projects,
    Route::History,
    Route::Agents,
    Route::Updates,
    Route::Logs,
    Route::Analytics,
    Route::Center,
    Route::Cron,
    Route::Inbox,
    Route::Messaging,
    Route::Pairing,
    Route::Webhooks,
    Route::Profiles,
];

pub struct StatusBar {
    pub root: gtk4::Box,
    pub palette: gtk4::Button,
    pub host: gtk4::Button,
    pub connection: gtk4::Label,
    pub usage: gtk4::Button,
    pub model: gtk4::Button,
    pub model_label: gtk4::Label,
    links_box: gtk4::Box,
    more_wrap: gtk4::Box,
    more: gtk4::MenuButton,
    compact_links: Vec<(Route, gtk4::Button)>,
    links: Vec<(Route, gtk4::Button, gtk4::Label)>,
    has_usage: Cell<bool>,
    context_menu: Rc<RefCell<Option<gtk4::Popover>>>,
}

fn route_item_id(route: Route) -> &'static str {
    match route {
        Route::Agents => "agents",
        Route::Cron => "cron",
        Route::Inbox => "inbox",
        Route::Center => "center",
        _ => "",
    }
}

fn statusbar_item_label(id: &str, l: Lang) -> &'static str {
    match id {
        "agents" => Route::Agents.label(l),
        "cron" => Route::Cron.label(l),
        "inbox" => Route::Inbox.label(l),
        "center" => Route::Center.label(l),
        "usage" => tr(l, "context_label"),
        "model" => tr(l, "model"),
        _ => "",
    }
}

pub fn labeled_button(symbol: &str, text: &str) -> (gtk4::Button, gtk4::Label) {
    let row = line(6);
    row.append(&gtk4::Image::from_icon_name(symbol));
    let lab = gtk4::Label::builder()
        .label(text)
        .single_line_mode(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    row.append(&lab);
    let b = gtk4::Button::builder()
        .child(&row)
        .css_classes(["flat"])
        .build();
    (b, lab)
}
impl StatusBar {
    pub fn new(l: Lang) -> Self {
        let root = line(2);
        root.add_css_class("desktop-status");
        let palette = icon("system-run-symbolic", tr(l, "command_palette"));
        root.append(&palette);
        let (host, connection) =
            labeled_button("network-transmit-receive-symbolic", tr(l, "connecting"));
        connection.set_max_width_chars(28);
        root.append(&host);
        let links_box = line(2);
        let mut links = vec![];
        for route in [Route::Agents, Route::Cron, Route::Inbox, Route::Center] {
            let (btn, lab) = labeled_button(route.icon(), route.label(l));
            links_box.append(&btn);
            links.push((route, btn, lab));
        }
        root.append(&links_box);
        let menu = gtk4::Popover::new();
        let items = column(2);
        let mut compact_links = Vec::new();
        for (route, original, _) in &links {
            let b = button(route.label(l));
            b.set_halign(gtk4::Align::Fill);
            let r = original.downgrade();
            let pop = menu.downgrade();
            b.connect_clicked(move |_| {
                if let Some(pop) = pop.upgrade() {
                    pop.popdown()
                }
                if let Some(r) = r.upgrade() {
                    r.emit_clicked()
                }
            });
            items.append(&b);
            compact_links.push((*route, b));
        }
        menu.set_child(Some(&items));
        let more = gtk4::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .popover(&menu)
            .tooltip_text(l.t("Разделы", "Navigation", "Navigation"))
            .visible(false)
            .build();
        let more_wrap = line(0);
        more_wrap.append(&more);
        root.append(&more_wrap);
        let space = line(0);
        space.set_hexpand(true);
        root.append(&space);
        let usage = button("");
        usage.add_css_class("flat");
        usage.set_visible(false);
        root.append(&usage);
        let (model, model_label) =
            labeled_button("applications-engineering-symbolic", tr(l, "model"));
        model_label.set_max_width_chars(32);
        root.append(&model);
        Self {
            root,
            palette,
            host,
            connection,
            usage,
            model,
            model_label,
            links_box,
            more_wrap,
            more,
            compact_links,
            links,
            has_usage: Cell::new(false),
            context_menu: Rc::new(RefCell::new(None)),
        }
    }
    pub fn compact_at(&self, bp: &adw::Breakpoint) {
        bp.add_setter(&self.links_box, "visible", Some(&false.to_value()));
        bp.add_setter(&self.more, "visible", Some(&true.to_value()));
        bp.add_setter(&self.connection, "visible", Some(&false.to_value()));
        bp.add_setter(&self.model_label, "max-width-chars", Some(&15.to_value()));
    }
    pub fn set_usage_available(&self, available: bool, hidden: &[String]) {
        self.has_usage.set(available);
        self.usage
            .set_visible(available && !crate::config::statusbar_item_hidden(hidden, "usage"));
    }
    pub fn apply_prefs(&self, hidden: &[String]) {
        let mut any_link_visible = false;
        for (route, button, _) in &self.links {
            let show = !crate::config::statusbar_item_hidden(hidden, route_item_id(*route));
            button.set_visible(show);
            any_link_visible |= show;
        }
        for (route, button) in &self.compact_links {
            let show = !crate::config::statusbar_item_hidden(hidden, route_item_id(*route));
            button.set_visible(show);
        }
        self.more_wrap.set_visible(any_link_visible);
        self.usage.set_visible(
            self.has_usage.get() && !crate::config::statusbar_item_hidden(hidden, "usage"),
        );
        self.model
            .set_visible(!crate::config::statusbar_item_hidden(hidden, "model"));
    }
    pub fn bind(&self, mw: &MainWindow) {
        for (route, button, _) in &self.links {
            let mw = mw.clone();
            let route = *route;
            button.connect_clicked(move |_| route.open(&mw));
        }
        let gesture = gtk4::GestureClick::builder().button(3).build();
        let root_weak = self.root.downgrade();
        let context_menu = self.context_menu.clone();
        let mw = mw.clone();
        gesture.connect_released(move |_, _, x, y| {
            let Some(root) = root_weak.upgrade() else {
                return;
            };
            if let Some(prev) = context_menu.borrow_mut().take() {
                prev.popdown();
                if prev.parent().is_some() {
                    prev.unparent();
                }
            }
            let l = mw.lang();
            let hidden = mw
                .state()
                .borrow()
                .config
                .appearance
                .statusbar_hidden_items
                .clone();
            let popover = gtk4::Popover::new();
            let body = column(4);
            body.set_margin_top(6);
            body.set_margin_bottom(6);
            body.set_margin_start(8);
            body.set_margin_end(8);
            let header = caption(l.t(
                "Элементы строки состояния",
                "Status bar items",
                "Elemente der Statusleiste",
            ));
            header.set_margin_bottom(2);
            body.append(&header);
            let reset_btn = gtk4::Button::builder()
                .label(l.t(
                    "Сбросить панель состояния",
                    "Reset status bar layout",
                    "Statusleiste zurücksetzen",
                ))
                .css_classes(["flat"])
                .halign(gtk4::Align::Fill)
                .sensitive(!hidden.is_empty())
                .build();
            for id in crate::config::STATUSBAR_ITEMS {
                let cb = gtk4::CheckButton::builder()
                    .label(statusbar_item_label(id, l))
                    .active(!crate::config::statusbar_item_hidden(&hidden, id))
                    .build();
                let mw_cb = mw.clone();
                let reset_weak = reset_btn.downgrade();
                cb.connect_toggled(move |cb| {
                    let (save_err, is_empty) = {
                        let mut st = mw_cb.state().borrow_mut();
                        crate::config::set_statusbar_item_visible(
                            &mut st.config.appearance.statusbar_hidden_items,
                            id,
                            cb.is_active(),
                        );
                        let empty = st.config.appearance.statusbar_hidden_items.is_empty();
                        (st.config.save().err(), empty)
                    };
                    if let Some(err) = save_err {
                        mw_cb.show_error(&err);
                    }
                    if let Some(btn) = reset_weak.upgrade() {
                        btn.set_sensitive(!is_empty);
                    }
                    mw_cb.refresh_appearance();
                });
                body.append(&cb);
            }
            body.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
            let mw_reset = mw.clone();
            let pop_weak = popover.downgrade();
            reset_btn.connect_clicked(move |_| {
                let save_err = {
                    let mut st = mw_reset.state().borrow_mut();
                    st.config.appearance.statusbar_hidden_items.clear();
                    st.config.save().err()
                };
                if let Some(err) = save_err {
                    mw_reset.show_error(&err);
                }
                mw_reset.refresh_appearance();
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
            });
            body.append(&reset_btn);
            let hide_btn = gtk4::Button::builder()
                .label(l.t(
                    "Скрыть строку состояния",
                    "Hide status bar",
                    "Statusleiste ausblenden",
                ))
                .css_classes(["flat"])
                .halign(gtk4::Align::Fill)
                .build();
            let mw_hide = mw.clone();
            let pop_weak = popover.downgrade();
            hide_btn.connect_clicked(move |_| {
                if let Some(pop) = pop_weak.upgrade() {
                    pop.popdown();
                }
                mw_hide.toggle_statusbar();
            });
            body.append(&hide_btn);
            popover.set_child(Some(&body));
            popover.set_parent(&root);
            popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            let slot = context_menu.clone();
            popover.connect_closed(move |pop| {
                let matches = slot.borrow().as_ref().is_some_and(|cur| cur == pop);
                if matches {
                    slot.borrow_mut().take();
                }
                if pop.parent().is_some() {
                    pop.unparent();
                }
            });
            *context_menu.borrow_mut() = Some(popover.clone());
            popover.popup();
        });
        self.root.add_controller(gesture);
    }
    pub fn agent_count(&self, l: Lang, n: usize) {
        if let Some((r, _, lab)) = self.links.iter().find(|(r, _, _)| *r == Route::Agents) {
            if n > 0 {
                lab.set_label(&format!("{} · {n}", r.label(l)));
                lab.add_css_class("accent");
            } else {
                lab.set_label(r.label(l));
                lab.remove_css_class("accent");
            }
        }
    }
    pub fn translate(&self, l: Lang) {
        self.more
            .set_tooltip_text(Some(l.t("Разделы", "Navigation", "Navigation")));
        for (r, b) in &self.compact_links {
            b.set_label(r.label(l));
        }
        self.palette
            .set_tooltip_text(Some(&format!("{}  Ctrl+K", tr(l, "command_palette"))));
        for (route, button, lab) in &self.links {
            lab.set_label(route.label(l));
            button.set_tooltip_text(Some(route.label(l)));
        }
    }
}

#[cfg(test)]
mod tests;
