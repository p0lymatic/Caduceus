use crate::i18n::{resolve_lang, tr};
use crate::state::AppState;
use crate::ui::widgets::tool_icon_name;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub fn open_tools_manager(parent: &adw::ApplicationWindow, state: Rc<RefCell<AppState>>) {
    let lang = resolve_lang(&state.borrow().config.language);

    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(tr(lang, "tools"))
        .default_width(540)
        .default_height(580)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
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

    let render = {
        let state = state.clone();
        let list_box = list_box.clone();
        let search_entry = search_entry.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let q = search_entry.text().trim().to_lowercase();
            let tools = state.borrow().agent_tools.clone();
            if tools.is_empty() {
                let lbl = gtk4::Label::builder()
                    .label("—")
                    .css_classes(["dim-label"])
                    .margin_top(24)
                    .build();
                list_box.append(&lbl);
                return;
            }
            for (cat, items) in tools {
                let filtered: Vec<String> = items
                    .into_iter()
                    .filter(|t| {
                        q.is_empty()
                            || t.to_lowercase().contains(&q)
                            || cat.to_lowercase().contains(&q)
                    })
                    .collect();
                if filtered.is_empty() {
                    continue;
                }
                let group = adw::PreferencesGroup::builder().title(&cat).build();
                for t in filtered {
                    let row = adw::ActionRow::builder().title(&t).build();
                    row.add_prefix(&gtk4::Image::from_icon_name(tool_icon_name(&t)));
                    group.add(&row);
                }
                list_box.append(&group);
            }
        })
    };

    let r_c = render.clone();
    search_entry.connect_search_changed(move |_| r_c());

    render();
    win.present();
}
