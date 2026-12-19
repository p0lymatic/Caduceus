use crate::i18n::{resolve_lang, tr};
use crate::state::{AppState, UiCommand};
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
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

fn hermes_skills_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".hermes").join("skills")
}

fn custom_skill_path(category: &str, name: &str) -> PathBuf {
    let safe_cat: String = category
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe_name: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let cat = if safe_cat.is_empty() {
        "custom".to_string()
    } else {
        safe_cat
    };
    hermes_skills_dir()
        .join(cat)
        .join(safe_name)
        .join("SKILL.md")
}

pub fn open_skills_manager(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<UiCommand>,
) {
    let lang = resolve_lang(&state.borrow().config.language);

    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(tr(lang, "skills"))
        .default_width(580)
        .default_height(620)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();

    let add_btn = gtk4::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(tr(lang, "add"))
        .build();
    let reload_btn = gtk4::Button::builder()
        .icon_name("view-refresh-symbolic")
        .build();
    header.pack_start(&add_btn);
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
        .placeholder_text(tr(lang, "search_placeholder"))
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
        let ui_tx = ui_tx.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let cats = state.borrow().skills.clone();
            if cats.is_empty() {
                let empty = gtk4::Label::builder()
                    .label("—")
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
                    row.add_prefix(&gtk4::Image::from_icon_name(
                        "accessories-dictionary-symbolic",
                    ));
                    let skill_dir = hermes_skills_dir().join(&cat.category).join(&sk);
                    if skill_dir.exists() {
                        let del_btn = gtk4::Button::builder()
                            .icon_name("user-trash-symbolic")
                            .tooltip_text(tr(lang, "delete"))
                            .valign(gtk4::Align::Center)
                            .css_classes(["flat", "destructive-action"])
                            .build();
                        let tx_d = ui_tx.clone();
                        let dir_d = skill_dir.clone();
                        del_btn.connect_clicked(move |_| {
                            if std::fs::remove_dir_all(&dir_d).is_ok() {
                                let _ = tx_d.send_blocking(UiCommand::ReloadSkills);
                            }
                        });
                        row.add_suffix(&del_btn);
                    }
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
                    .label("—")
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
                    .icon_name("list-add-symbolic")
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

    let win_add = win.clone();
    let tx_add = ui_tx.clone();
    add_btn.connect_clicked(move |_| {
        open_add_skill_dialog(&win_add, lang, tx_add.clone());
    });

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

fn open_add_skill_dialog(
    parent: &adw::Window,
    lang: crate::i18n::ResolvedLang,
    ui_tx: async_channel::Sender<UiCommand>,
) {
    let dialog = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(tr(lang, "create_skill"))
        .default_width(480)
        .default_height(460)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();

    let import_btn = gtk4::Button::builder()
        .icon_name("document-open-symbolic")
        .tooltip_text(tr(lang, "import_file"))
        .build();
    header.pack_start(&import_btn);
    toolbar.add_top_bar(&header);

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(16)
        .build();

    let name_entry = gtk4::Entry::builder()
        .placeholder_text("skill-name")
        .build();
    let cat_entry = gtk4::Entry::builder()
        .text("custom")
        .placeholder_text("category")
        .build();

    let content_view = gtk4::TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(8)
        .right_margin(8)
        .build();
    content_view
        .buffer()
        .set_text("---\nname: custom-skill\ndescription: Custom skill\n---\n\n");

    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .css_classes(["code-block"])
        .child(&content_view)
        .build();

    let hbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();
    let cancel_btn = gtk4::Button::with_label(tr(lang, "cancel"));
    let save_btn = gtk4::Button::builder()
        .label(tr(lang, "save"))
        .css_classes(["suggested-action"])
        .build();

    let dlg_i = dialog.clone();
    let n_i = name_entry.clone();
    let buf_i = content_view.buffer();
    import_btn.connect_clicked(move |_| {
        let fd = gtk4::FileDialog::builder()
            .title(tr(lang, "import_file"))
            .build();
        let n_cb = n_i.clone();
        let b_cb = buf_i.clone();
        fd.open(Some(&dlg_i), None::<&gio::Cancellable>, move |res| {
            if let Ok(file) = res {
                if let Some(path) = file.path() {
                    if let Ok(text) = std::fs::read_to_string(&path) {
                        b_cb.set_text(&text);
                        if n_cb.text().trim().is_empty() {
                            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                                let name = if stem.eq_ignore_ascii_case("SKILL") {
                                    path.parent()
                                        .and_then(|p| p.file_name())
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("imported-skill")
                                } else {
                                    stem
                                };
                                n_cb.set_text(name);
                            }
                        }
                    }
                }
            }
        });
    });

    let dlg_c = dialog.clone();
    cancel_btn.connect_clicked(move |_| dlg_c.close());

    let dlg_s = dialog.clone();
    let n_s = name_entry.clone();
    let c_s = cat_entry.clone();
    let cv_s = content_view.clone();
    save_btn.connect_clicked(move |_| {
        let name = n_s.text().trim().to_string();
        let cat = c_s.text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let buf = cv_s.buffer();
        let body = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let dest = custom_skill_path(&cat, &name);
        if let Some(parent_dir) = dest.parent() {
            if std::fs::create_dir_all(parent_dir).is_ok() && std::fs::write(&dest, body).is_ok() {
                let _ = ui_tx.send_blocking(UiCommand::ReloadSkills);
            }
        }
        dlg_s.close();
    });

    hbox.append(&cancel_btn);
    hbox.append(&save_btn);
    vbox.append(&name_entry);
    vbox.append(&cat_entry);
    vbox.append(&scroll);
    vbox.append(&hbox);
    toolbar.set_content(Some(&vbox));
    dialog.set_content(Some(&toolbar));
    dialog.present();
}
