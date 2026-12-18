//! Native Desktop destinations. Pages keep an immutable connection handle,
//! so changing a device cannot silently retarget an open editor.
use crate::desktop_api::{enc, Api, Result};
use crate::i18n::{tr, ResolvedLang as Lang};
use crate::ui::main_window::MainWindow;
use gtk4::{glib, prelude::*};
use libadwaita::{self as adw, prelude::*};
use serde_json::{json, Value};
use std::cell::Cell;
use std::future::Future;
use std::rc::Rc;

mod agents;
mod artifacts;
mod capabilities;
mod center;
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
            Self::Workspace => {
                let (cwd, session, backend) = mw.workspace();
                workspace::browse(&page, cwd, session, backend);
            }
            Self::Git => {
                let (cwd, _, backend) = mw.workspace();
                workspace::git(&page, cwd, &backend);
            }
            Self::Import => import::show(&page),
            Self::Cron => cron::jobs(&page),
            Self::Inbox => cron::inbox(&page),
        }
    }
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
    row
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
    submit_button: Rc<std::cell::RefCell<Option<glib::WeakRef<gtk4::Button>>>>,
}

impl Page {
    fn new(mw: &MainWindow, api: Api, title: &str) -> Self {
        Self::build(mw, api, title, false)
    }
    fn destination(mw: &MainWindow, api: Api, title: &str) -> Self {
        Self::build(mw, api, title, mw.uses_desktop_shell())
    }
    fn build(mw: &MainWindow, api: Api, title: &str, embedded: bool) -> Self {
        let l = mw.lang();
        let header = adw::HeaderBar::new();
        let reload = icon(
            "view-refresh-symbolic",
            l.t("Обновить", "Refresh", "Aktualisieren"),
        );
        header.pack_start(&reload);
        reload.set_visible(false);
        header.set_title_widget(Some(&adw::WindowTitle::new(title, &api.profile)));
        let body = column(10);
        body.add_css_class("desktop-page-body");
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
        let dialog = if embedded {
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
        } else {
            let dialog = adw::Dialog::builder()
                .title(title)
                .content_width(780)
                .content_height(640)
                .css_classes(["desktop-page"])
                .child(&overlay)
                .build();
            dialog.present(Some(mw.window()));
            Some(dialog)
        };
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
            submit_button: Default::default(),
        }
    }
    fn child(&self, title: &str) -> Self {
        Self::new(&self.mw, self.api.clone(), title)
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
            self.mw.close_destination(&surface);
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
            let serial = page.serial.get() + 1;
            page.serial.set(serial);
            if body.first_child().is_none() {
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
    fn searchable(&self, items: Vec<(String, gtk4::Box)>) {
        let search = gtk4::SearchEntry::builder()
            .placeholder_text(tr(self.l, "search_placeholder"))
            .build();
        self.append(&search);
        let items: Vec<_> = items
            .into_iter()
            .map(|(name, w)| {
                self.append(&w);
                (name.to_lowercase(), w.downgrade())
            })
            .collect();
        let no_match = caption(self.l.t("Ничего не найдено", "No matches", "Keine Treffer"));
        no_match.set_visible(false);
        self.append(&no_match);
        search.connect_search_changed(move |s| {
            let query = s.text().trim().to_lowercase();
            let mut found = false;
            for (name, row) in &items {
                let show = name.contains(&query);
                if let Some(row) = row.upgrade() {
                    row.set_visible(show);
                }
                found |= show;
            }
            no_match.set_visible(!found);
        });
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
    more: gtk4::MenuButton,
    compact_links: Vec<(Route, gtk4::Button)>,
    links: Vec<(Route, gtk4::Button, gtk4::Label)>,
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
        let mut links = vec![];
        for route in [Route::Agents, Route::Cron, Route::Inbox, Route::Center] {
            let (btn, lab) = labeled_button(route.icon(), route.label(l));
            root.append(&btn);
            links.push((route, btn, lab));
        }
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
        root.append(&more);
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
            more,
            compact_links,
            links,
        }
    }
    pub fn compact_at(&self, bp: &adw::Breakpoint) {
        for (_, button, _) in &self.links {
            bp.add_setter(button, "visible", Some(&false.to_value()));
        }
        bp.add_setter(&self.more, "visible", Some(&true.to_value()));
        bp.add_setter(&self.connection, "visible", Some(&false.to_value()));
        bp.add_setter(&self.model_label, "max-width-chars", Some(&15.to_value()));
    }
    pub fn bind(&self, mw: &MainWindow) {
        for (route, button, _) in &self.links {
            let mw = mw.clone();
            let route = *route;
            button.connect_clicked(move |_| route.open(&mw));
        }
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
