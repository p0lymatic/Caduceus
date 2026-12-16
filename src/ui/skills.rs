use crate::state::{AppState, UiCommand};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static ACTIVE_SKILLS_REFRESH: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    static ACTIVE_SEARCH_REFRESH: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

pub fn notify_skills_updated() {
    ACTIVE_SKILLS_REFRESH.with(|c| {
        if let Some(cb) = c.borrow().as_ref() {
            cb();
        }
    });
}

pub fn notify_search_updated() {
    ACTIVE_SEARCH_REFRESH.with(|c| {
        if let Some(cb) = c.borrow().as_ref() {
            cb();
        }
    });
}

pub fn open_skills_manager(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
) {
    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title("Скиллы")
        .default_width(560)
        .default_height(600)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();

    let reload_btn = gtk4::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Обновить")
        .build();
    header.pack_end(&reload_btn);
    toolbar.add_top_bar(&header);

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(16)
        .build();

    let search_entry = gtk4::SearchEntry::builder()
        .placeholder_text("Поиск в Hub...")
        .hexpand(true)
        .build();
    vbox.append(&search_entry);

    let list_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .build();

    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&list_box)
        .build();
    vbox.append(&scroll);

    toolbar.set_content(Some(&vbox));
    win.set_content(Some(&toolbar));

    let render_installed = {
        let state = state.clone();
        let list_box = list_box.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let cats = state.borrow().skills.clone();
            if cats.is_empty() {
                let empty = gtk4::Label::builder()
                    .label("Нет данных")
                    .css_classes(["dim-label"])
                    .margin_top(24)
                    .build();
                list_box.append(&empty);
                return;
            }
            for cat in cats {
                let group = adw::PreferencesGroup::builder()
                    .title(&cat.category)
                    .build();
                for sk in cat.skills {
                    let row = adw::ActionRow::builder().title(&sk).build();
                    row.add_prefix(&gtk4::Image::from_icon_name("starred-symbolic"));
                    group.add(&row);
                }
                list_box.append(&group);
            }
        })
    };

    let render_search = {
        let state = state.clone();
        let list_box = list_box.clone();
        let ui_tx = ui_tx.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let hits = state.borrow().skill_search_results.clone();
            if hits.is_empty() {
                let empty = gtk4::Label::builder()
                    .label("Ничего не найдено")
                    .css_classes(["dim-label"])
                    .margin_top(24)
                    .build();
                list_box.append(&empty);
                return;
            }
            let group = adw::PreferencesGroup::builder().title("Hub").build();
            for hit in hits {
                let row = adw::ActionRow::builder()
                    .title(&hit.name)
                    .subtitle(&hit.description)
                    .build();
                let inst_btn = gtk4::Button::builder()
                    .label("Установить")
                    .valign(gtk4::Align::Center)
                    .css_classes(["suggested-action"])
                    .build();
                let tx_i = ui_tx.clone();
                let name_i = hit.name.clone();
                inst_btn.connect_clicked(move |b| {
                    b.set_sensitive(false);
                    let _ = tx_i.send_blocking(UiCommand::InstallSkill(name_i.clone()));
                });
                row.add_suffix(&inst_btn);
                group.add(&row);
            }
            list_box.append(&group);
        })
    };

    ACTIVE_SKILLS_REFRESH.with(|c| *c.borrow_mut() = Some(render_installed.clone()));
    ACTIVE_SEARCH_REFRESH.with(|c| *c.borrow_mut() = Some(render_search.clone()));

    let tx_rel = ui_tx.clone();
    reload_btn.connect_clicked(move |_| {
        let _ = tx_rel.send_blocking(UiCommand::ReloadSkills);
    });

    let tx_s = ui_tx.clone();
    let ri = render_installed.clone();
    search_entry.connect_activate(move |e| {
        let q = e.text().trim().to_string();
        if q.is_empty() {
            ri();
        } else {
            let _ = tx_s.send_blocking(UiCommand::SearchSkills(q));
        }
    });

    let ri_clr = render_installed.clone();
    search_entry.connect_search_changed(move |e| {
        if e.text().trim().is_empty() {
            ri_clr();
        }
    });

    win.connect_close_request(move |_| {
        ACTIVE_SKILLS_REFRESH.with(|c| *c.borrow_mut() = None);
        ACTIVE_SEARCH_REFRESH.with(|c| *c.borrow_mut() = None);
        gtk4::glib::Propagation::Proceed
    });

    render_installed();
    let _ = ui_tx.send_blocking(UiCommand::FetchSkills);
    win.present();
}
