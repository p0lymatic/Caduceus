//! Side-panel and standalone `adw::Window` surfaces for Generative UI.

use super::render::{render_document, render_document_live, LiveNodes};
use super::GenUiHost;
use crate::genui::{apply_patch, parse_document, UiDocument, UiPatch};
use crate::i18n::{tr, ResolvedLang};
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Build a side-panel view suitable for `Inspector::show_pane`.
pub(crate) fn build_panel_view(
    source: &str,
    lang: ResolvedLang,
    host: GenUiHost,
    on_close: Rc<dyn Fn()>,
) -> gtk4::Box {
    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .vexpand(true)
        .css_classes(["genui-panel"])
        .build();

    let (title, body_widget): (String, gtk4::Widget) = match parse_document(source) {
        Ok(doc) => {
            let t = if doc.meta.title.is_empty() {
                tr(lang, "genui_default_title").to_string()
            } else {
                doc.meta.title.clone()
            };
            let (body, _css) = render_document(&doc, lang, &host);
            body.add_css_class("genui-body");
            (t, body.upcast())
        }
        Err(err) => {
            let lbl = gtk4::Label::builder()
                .label(err.to_string())
                .wrap(true)
                .xalign(0.0)
                .selectable(true)
                .margin_top(12)
                .margin_start(12)
                .margin_end(12)
                .css_classes(["caption", "monospace"])
                .build();
            (tr(lang, "genui_error_title").to_string(), lbl.upcast())
        }
    };

    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(8)
        .build();

    let title_lbl = gtk4::Label::builder()
        .label(&title)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();

    let win_btn = gtk4::Button::builder()
        .icon_name("window-new-symbolic")
        .css_classes(["flat"])
        .tooltip_text(tr(lang, "genui_open_window"))
        .build();
    {
        let on_window = host.on_open_window.clone();
        let t = title.clone();
        let s = source.to_string();
        win_btn.connect_clicked(move |_| on_window(t.clone(), s.clone()));
    }

    let close_btn = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .css_classes(["flat"])
        .tooltip_text(tr(lang, "genui_close"))
        .build();
    close_btn.connect_clicked(move |_| on_close());

    head.append(&title_lbl);
    head.append(&win_btn);
    head.append(&close_btn);

    root.append(&head);
    root.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    root.append(
        &gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&body_widget)
            .build(),
    );

    root
}

struct WindowEntry {
    window: adw::Window,
    content_box: gtk4::Box,
    title_widget: adw::WindowTitle,
    doc: Option<UiDocument>,
    live: Option<LiveNodes>,
}

#[derive(Default, Clone)]
pub(crate) struct GenUiWindowManager {
    windows: Rc<RefCell<HashMap<String, WindowEntry>>>,
}

impl GenUiWindowManager {
    pub fn open_or_update(
        &self,
        parent: Option<&impl IsA<gtk4::Window>>,
        id: &str,
        title_hint: Option<&str>,
        source: &str,
        lang: ResolvedLang,
        host: GenUiHost,
    ) {
        let parsed = parse_document(source);
        let (title, subtitle, width, height, body_widget, doc_opt, live_opt): (
            String,
            Option<String>,
            i32,
            i32,
            gtk4::Widget,
            Option<UiDocument>,
            Option<LiveNodes>,
        ) = match parsed {
            Ok(doc) => {
                let t = if !doc.meta.title.is_empty() {
                    doc.meta.title.clone()
                } else {
                    title_hint
                        .filter(|s| !s.is_empty())
                        .unwrap_or(tr(lang, "genui_default_title"))
                        .to_string()
                };
                let w = doc.meta.width.unwrap_or(560).clamp(320, 1200);
                let h = doc.meta.height.unwrap_or(480).clamp(240, 900);
                let sub = doc.meta.subtitle.clone();
                let (body, _css, live) = render_document_live(&doc, lang, &host);
                body.add_css_class("genui-body");
                (t, sub, w, h, body.upcast(), Some(doc), Some(live))
            }
            Err(err) => {
                let lbl = gtk4::Label::builder()
                    .label(err.to_string())
                    .wrap(true)
                    .xalign(0.0)
                    .selectable(true)
                    .margin_top(16)
                    .margin_bottom(16)
                    .margin_start(16)
                    .margin_end(16)
                    .css_classes(["caption", "monospace"])
                    .build();
                (
                    tr(lang, "genui_error_title").to_string(),
                    None,
                    460,
                    240,
                    lbl.upcast(),
                    None,
                    None,
                )
            }
        };

        if let Some(existing) = self.windows.borrow_mut().get_mut(id) {
            existing.title_widget.set_title(&title);
            existing
                .title_widget
                .set_subtitle(subtitle.as_deref().unwrap_or(""));
            while let Some(child) = existing.content_box.first_child() {
                existing.content_box.remove(&child);
            }
            existing.content_box.append(&body_widget);
            existing.doc = doc_opt;
            existing.live = live_opt;
            existing.window.present();
            return;
        }

        let title_widget = adw::WindowTitle::new(&title, subtitle.as_deref().unwrap_or(""));
        let header = adw::HeaderBar::builder()
            .title_widget(&title_widget)
            .show_end_title_buttons(true)
            .build();

        let content_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .vexpand(true)
            .build();
        content_box.append(&body_widget);

        let scroller = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&content_box)
            .build();

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&scroller));

        let win = adw::Window::builder()
            .title(&title)
            .default_width(width)
            .default_height(height)
            .content(&toolbar)
            .build();
        if let Some(p) = parent {
            win.set_transient_for(Some(p));
        }

        let map = self.windows.clone();
        let key = id.to_string();
        win.connect_close_request(move |_| {
            map.borrow_mut().remove(&key);
            gtk4::glib::Propagation::Proceed
        });

        self.windows.borrow_mut().insert(
            id.to_string(),
            WindowEntry {
                window: win.clone(),
                content_box,
                title_widget,
                doc: doc_opt,
                live: live_opt,
            },
        );
        win.present();
        gtk4::prelude::GtkWindowExt::set_focus(&win, None::<&gtk4::Widget>);
    }

    pub fn apply_patch(
        &self,
        id: Option<&str>,
        patch: &UiPatch,
        lang: ResolvedLang,
        host: GenUiHost,
    ) -> bool {
        let mut map = self.windows.borrow_mut();
        let entry = match id {
            Some(target) => map.get_mut(target),
            None => map.values_mut().next(),
        };
        let Some(entry) = entry else {
            return false;
        };
        let Some(doc) = entry.doc.as_mut() else {
            return false;
        };
        let Ok(outcome) = apply_patch(doc, patch) else {
            return false;
        };
        if !outcome.structural_change {
            if let Some(live) = entry.live.as_ref() {
                for op in &patch.ops {
                    live.apply_op(op);
                }
                return true;
            }
        }
        let (body, _css, live) = render_document_live(doc, lang, &host);
        body.add_css_class("genui-body");
        while let Some(child) = entry.content_box.first_child() {
            entry.content_box.remove(&child);
        }
        entry.content_box.append(&body);
        entry.live = Some(live);
        true
    }

    pub fn close(&self, id: Option<&str>) {
        let to_close: Vec<adw::Window> = match id {
            Some(target) => self
                .windows
                .borrow_mut()
                .remove(target)
                .map(|e| vec![e.window])
                .unwrap_or_default(),
            None => self
                .windows
                .borrow_mut()
                .drain()
                .map(|(_, e)| e.window)
                .collect(),
        };
        for win in to_close {
            win.close();
        }
    }
}
