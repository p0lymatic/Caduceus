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

// ── MCP servers manager ────────────────────────────────────────────────────

pub fn open_mcp_manager(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<crate::state::UiCommand>,
) {
    use crate::state::UiCommand;
    let lang = resolve_lang(&state.borrow().config.language);

    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(tr(lang, "mcp_servers"))
        .default_width(620)
        .default_height(560)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let refresh_btn = gtk4::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(tr(lang, "refresh"))
        .build();
    let add_btn = gtk4::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(tr(lang, "add"))
        .build();
    header.pack_start(&add_btn);
    header.pack_end(&refresh_btn);
    toolbar.add_top_bar(&header);

    let list_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(16)
        .build();
    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&list_box)
        .build();
    toolbar.set_content(Some(&scroll));
    win.set_content(Some(&toolbar));

    let render = {
        let state = state.clone();
        let ui_tx = ui_tx.clone();
        let list_box = list_box.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let rows = state.borrow().mcp_servers.clone();
            if rows.is_empty() {
                list_box.append(
                    &gtk4::Label::builder()
                        .label("—")
                        .css_classes(["dim-label"])
                        .margin_top(24)
                        .build(),
                );
                return;
            }
            for row in rows {
                let subtitle = {
                    let target = row
                        .url
                        .clone()
                        .or_else(|| row.command.clone())
                        .unwrap_or_default();
                    let mut s = format!(
                        "{} · {} · {}: {}",
                        row.transport,
                        row.status,
                        tr(lang, "tools_count"),
                        row.tools_count
                    );
                    if !target.is_empty() {
                        s = format!("{target} — {s}");
                    }
                    s
                };
                let group_row = adw::ActionRow::builder()
                    .title(&row.name)
                    .subtitle(&subtitle)
                    .build();
                group_row.add_prefix(&gtk4::Image::from_icon_name("network-server-symbolic"));

                let name_t = row.name.clone();
                let tx_t = ui_tx.clone();
                let test_btn = gtk4::Button::builder()
                    .icon_name("object-select-symbolic")
                    .tooltip_text(tr(lang, "check"))
                    .valign(gtk4::Align::Center)
                    .css_classes(["flat", "circular"])
                    .build();
                let name_t2 = name_t.clone();
                test_btn.connect_clicked(move |_| {
                    let _ = tx_t.send_blocking(UiCommand::TestMcpServer {
                        name: name_t2.clone(),
                    });
                });
                group_row.add_suffix(&test_btn);

                let name_r = row.name.clone();
                let tx_r = ui_tx.clone();
                let del_btn = gtk4::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text(tr(lang, "delete"))
                    .valign(gtk4::Align::Center)
                    .css_classes(["flat", "circular"])
                    .build();
                del_btn.connect_clicked(move |_| {
                    let _ = tx_r.send_blocking(UiCommand::RemoveMcpServer {
                        name: name_r.clone(),
                    });
                });
                group_row.add_suffix(&del_btn);

                let group = adw::PreferencesGroup::new();
                group.add(&group_row);
                list_box.append(&group);
            }
        })
    };

    let tx_ref = ui_tx.clone();
    let render_ref = render.clone();
    refresh_btn.connect_clicked(move |_| {
        let _ = tx_ref.send_blocking(UiCommand::FetchMcpServers);
        let r = render_ref.clone();
        gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || r());
    });

    let tx_add = ui_tx.clone();
    let state_add = state.clone();
    let win_add = win.clone();
    let render_add = render.clone();
    add_btn.connect_clicked(move |_| {
        open_add_mcp_dialog(
            &win_add,
            state_add.clone(),
            tx_add.clone(),
            render_add.clone(),
        );
    });

    render();
    let _ = ui_tx.send_blocking(UiCommand::FetchMcpServers);
    win.present();
}

fn open_add_mcp_dialog(
    parent: &adw::Window,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<crate::state::UiCommand>,
    render: Rc<dyn Fn()>,
) {
    use crate::state::UiCommand;
    let lang = resolve_lang(&state.borrow().config.language);

    let dialog = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(tr(lang, "new_mcp_server"))
        .default_width(440)
        .resizable(false)
        .build();

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_start(16)
        .margin_end(16)
        .margin_top(16)
        .margin_bottom(16)
        .build();

    let name_entry = adw::EntryRow::builder().title(tr(lang, "name")).build();
    let url_entry = adw::EntryRow::builder().title("URL").build();
    let cmd_entry = adw::EntryRow::builder().title(tr(lang, "command")).build();
    let group = adw::PreferencesGroup::new();
    group.add(&name_entry);
    group.add(&url_entry);
    group.add(&cmd_entry);
    vbox.append(&group);

    let hbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();
    let cancel_btn = gtk4::Button::with_label(tr(lang, "cancel"));
    let save_btn = gtk4::Button::builder()
        .label(tr(lang, "add"))
        .css_classes(["suggested-action"])
        .build();
    hbox.append(&cancel_btn);
    hbox.append(&save_btn);
    vbox.append(&hbox);
    dialog.set_content(Some(&vbox));

    let dlg_c = dialog.clone();
    cancel_btn.connect_clicked(move |_| dlg_c.close());

    let dlg_s = dialog.clone();
    save_btn.connect_clicked(move |_| {
        let name = name_entry.text().trim().to_string();
        let url = url_entry.text().trim().to_string();
        let cmd = cmd_entry.text().trim().to_string();
        if !name.is_empty() && (!url.is_empty() || !cmd.is_empty()) {
            let config = if !url.is_empty() {
                serde_json::json!({ "url": url, "transport": "http" })
            } else {
                serde_json::json!({ "command": cmd, "transport": "stdio" })
            };
            let _ = ui_tx.send_blocking(UiCommand::AddMcpServer { name, config });
            let r = render.clone();
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || r());
        }
        dlg_s.close();
    });

    dialog.present();
}

// ── Plugins manager ────────────────────────────────────────────────────────

pub fn open_plugins_manager(
    parent: &adw::ApplicationWindow,
    state: Rc<RefCell<AppState>>,
    ui_tx: async_channel::Sender<crate::state::UiCommand>,
) {
    use crate::state::UiCommand;
    let lang = resolve_lang(&state.borrow().config.language);

    let win = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(tr(lang, "plugins"))
        .default_width(620)
        .default_height(560)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let refresh_btn = gtk4::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(tr(lang, "refresh"))
        .build();
    header.pack_end(&refresh_btn);
    toolbar.add_top_bar(&header);

    let list_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(16)
        .build();
    let scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&list_box)
        .build();
    toolbar.set_content(Some(&scroll));
    win.set_content(Some(&toolbar));

    let render = {
        let state = state.clone();
        let ui_tx = ui_tx.clone();
        let list_box = list_box.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let rows = state.borrow().plugins.clone();
            if rows.is_empty() {
                list_box.append(
                    &gtk4::Label::builder()
                        .label("—")
                        .css_classes(["dim-label"])
                        .margin_top(24)
                        .build(),
                );
                return;
            }
            for row in rows {
                let subtitle = if row.description.is_empty() {
                    row.version.clone()
                } else if row.version.is_empty() {
                    row.description.clone()
                } else {
                    format!("{} · {}", row.version, row.description)
                };
                let entry = adw::SwitchRow::builder()
                    .title(&row.name)
                    .subtitle(&subtitle)
                    .active(row.enabled)
                    .build();
                entry.add_prefix(&gtk4::Image::from_icon_name(
                    "application-x-executable-symbolic",
                ));
                let tx = ui_tx.clone();
                let key = row.key.clone();
                entry.connect_active_notify(move |r| {
                    let _ = tx.send_blocking(UiCommand::TogglePlugin {
                        key: key.clone(),
                        enable: r.is_active(),
                    });
                });
                let group = adw::PreferencesGroup::new();
                group.add(&entry);
                list_box.append(&group);
            }
        })
    };

    let tx_ref = ui_tx.clone();
    let render_ref = render.clone();
    refresh_btn.connect_clicked(move |_| {
        let _ = tx_ref.send_blocking(UiCommand::FetchPlugins);
        let r = render_ref.clone();
        gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || r());
    });

    render();
    let _ = ui_tx.send_blocking(UiCommand::FetchPlugins);
    win.present();
}
