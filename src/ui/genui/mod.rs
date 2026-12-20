//! GTK4 / libadwaita UI integration for Generative UI (`caduceus-ui`).

mod chart;
pub(crate) mod dock;
mod render;
pub(crate) mod surfaces;

use crate::genui::{parse_document, UiPlacement};
use crate::i18n::{tr, ResolvedLang};
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
pub(crate) struct GenUiHost {
    pub on_draft: Rc<dyn Fn(String)>,
    pub on_send: Rc<dyn Fn(String)>,
    pub on_open_panel: Option<Rc<dyn Fn(String, String)>>,
    pub on_open_window: Rc<dyn Fn(String, String)>,
    pub on_pin_dock: Option<Rc<dyn Fn(String, String)>>,
    pub on_toggle_collapsed: Option<Rc<dyn Fn(bool)>>,
    pub compact: bool,
}

/// Build an inline card for a ```caduceus-ui``` Markdown block.
///
/// States:
/// - `unclosed == true`: streaming placeholder with spinner.
/// - `initially_collapsed == true`: compact pill ("Show interface"); neither body
///   widgets nor `ScopedCss` are allocated until the user expands it.
/// - Expanded: header (`title`, Source toggle, Side Panel, Window, `[×]`) + rendered UI.
///   Clicking `[×]` destroys the expanded child (dropping `ScopedCss` and removing its
///   `CssProvider` from `gdk::Display`) and switches to the compact pill.
pub(crate) fn render_inline_card(
    source: &str,
    unclosed: bool,
    initially_collapsed: bool,
    lang: ResolvedLang,
    host: GenUiHost,
) -> gtk4::Box {
    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["genui-outer"])
        .build();

    if unclosed {
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["card", "genui-card", "genui-streaming"])
            .build();
        let spinner = gtk4::Spinner::new();
        spinner.start();
        let label = gtk4::Label::builder()
            .label(tr(lang, "genui_building"))
            .xalign(0.0)
            .css_classes(["dim-label"])
            .build();
        card.append(&spinner);
        card.append(&label);
        outer.append(&card);
        return outer;
    }

    let doc = match parse_document(source) {
        Ok(doc) => doc,
        Err(err) => {
            outer.append(&build_error_card(source, &err.to_string(), lang));
            return outer;
        }
    };

    let title = if doc.meta.title.is_empty() {
        tr(lang, "genui_default_title").to_string()
    } else {
        doc.meta.title.clone()
    };

    // Blocks marked placement="dock" render as a compact pill in the chat feed
    // to avoid duplicating the live card shown right above the composer.
    if doc.meta.placement == UiPlacement::Dock {
        if let Some(on_pin) = host.on_pin_dock.clone() {
            let pill = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(8)
                .halign(gtk4::Align::Start)
                .css_classes(["card", "genui-pill"])
                .build();
            let icon = gtk4::Image::from_icon_name("view-pin-symbolic");
            icon.add_css_class("accent");
            let lbl = gtk4::Label::builder()
                .label(format!("{} · {title}", tr(lang, "genui_pinned_badge")))
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(46)
                .css_classes(["caption", "heading"])
                .build();
            let show_btn = gtk4::Button::builder()
                .label(tr(lang, "genui_show"))
                .css_classes(["flat", "caption"])
                .build();
            let t = title.clone();
            let s = source.to_string();
            show_btn.connect_clicked(move |_| on_pin(t.clone(), s.clone()));
            pill.append(&icon);
            pill.append(&lbl);
            pill.append(&show_btn);
            outer.append(&pill);
            return outer;
        }
    }

    let source_rc = Rc::new(source.to_string());
    let doc_rc = Rc::new(doc);
    let collapsed = Rc::new(Cell::new(initially_collapsed));

    type MountSlot = Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>>;
    let mount_fn: MountSlot = Rc::new(std::cell::RefCell::new(None));
    let outer_ref = outer.clone();
    let mount_self = mount_fn.clone();
    let mount = Rc::new(move || {
        while let Some(child) = outer_ref.first_child() {
            outer_ref.remove(&child);
        }
        if collapsed.get() {
            let pill = build_collapsed_pill(&title, lang, {
                let collapsed = collapsed.clone();
                let on_toggle = host.on_toggle_collapsed.clone();
                let mount_self = mount_self.clone();
                Rc::new(move || {
                    collapsed.set(false);
                    if let Some(cb) = &on_toggle {
                        cb(false);
                    }
                    if let Some(f) = mount_self.borrow().as_ref() {
                        f();
                    }
                })
            });
            outer_ref.append(&pill);
        } else {
            let expanded = build_expanded_card(&title, &doc_rc, &source_rc, lang, &host, {
                let collapsed = collapsed.clone();
                let on_toggle = host.on_toggle_collapsed.clone();
                let mount_self = mount_self.clone();
                Rc::new(move || {
                    collapsed.set(true);
                    if let Some(cb) = &on_toggle {
                        cb(true);
                    }
                    if let Some(f) = mount_self.borrow().as_ref() {
                        f();
                    }
                })
            });
            outer_ref.append(&expanded);
        }
    });
    *mount_fn.borrow_mut() = Some(mount.clone());
    mount();

    outer
}

fn build_collapsed_pill(title: &str, lang: ResolvedLang, on_expand: Rc<dyn Fn()>) -> gtk4::Box {
    let pill = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk4::Align::Start)
        .css_classes(["card", "genui-pill"])
        .build();

    let icon = gtk4::Image::from_icon_name("applications-graphics-symbolic");
    icon.add_css_class("dim-label");
    let lbl = gtk4::Label::builder()
        .label(title)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(40)
        .css_classes(["caption", "heading"])
        .build();
    let show_btn = gtk4::Button::builder()
        .label(tr(lang, "genui_show"))
        .css_classes(["flat", "caption"])
        .build();
    show_btn.connect_clicked(move |_| on_expand());

    pill.append(&icon);
    pill.append(&lbl);
    pill.append(&show_btn);
    pill
}

fn build_expanded_card(
    title: &str,
    doc: &crate::genui::UiDocument,
    source: &str,
    lang: ResolvedLang,
    host: &GenUiHost,
    on_collapse: Rc<dyn Fn()>,
) -> gtk4::Box {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(0)
        .css_classes(["card", "genui-card"])
        .build();

    let header = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .css_classes(["genui-header"])
        .build();

    let title_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(1)
        .hexpand(true)
        .build();
    let title_lbl = gtk4::Label::builder()
        .label(title)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    title_box.append(&title_lbl);
    if let Some(sub) = &doc.meta.subtitle {
        title_box.append(
            &gtk4::Label::builder()
                .label(sub)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(["caption", "dim-label"])
                .build(),
        );
    }

    let source_btn = gtk4::ToggleButton::builder()
        .icon_name("text-x-generic-symbolic")
        .css_classes(["flat"])
        .tooltip_text(tr(lang, "genui_source"))
        .build();

    header.append(&gtk4::Image::from_icon_name(
        "applications-graphics-symbolic",
    ));
    header.append(&title_box);
    header.append(&source_btn);

    if let Some(on_pin) = &host.on_pin_dock {
        let pin_btn = gtk4::Button::builder()
            .icon_name("view-pin-symbolic")
            .css_classes(["flat"])
            .tooltip_text(tr(lang, "genui_pin_dock"))
            .build();
        let on_pin = on_pin.clone();
        let t = title.to_string();
        let s = source.to_string();
        pin_btn.connect_clicked(move |_| on_pin(t.clone(), s.clone()));
        header.append(&pin_btn);
    }

    if let Some(on_panel) = &host.on_open_panel {
        let panel_btn = gtk4::Button::builder()
            .icon_name("sidebar-show-right-symbolic")
            .css_classes(["flat"])
            .tooltip_text(tr(lang, "genui_open_panel"))
            .build();
        let on_panel = on_panel.clone();
        let t = title.to_string();
        let s = source.to_string();
        panel_btn.connect_clicked(move |_| on_panel(t.clone(), s.clone()));
        header.append(&panel_btn);
    }

    let win_btn = gtk4::Button::builder()
        .icon_name("window-new-symbolic")
        .css_classes(["flat"])
        .tooltip_text(tr(lang, "genui_open_window"))
        .build();
    {
        let on_window = host.on_open_window.clone();
        let t = title.to_string();
        let s = source.to_string();
        win_btn.connect_clicked(move |_| on_window(t.clone(), s.clone()));
    }
    header.append(&win_btn);

    let close_btn = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .css_classes(["flat"])
        .tooltip_text(tr(lang, "genui_collapse"))
        .build();
    close_btn.connect_clicked(move |_| on_collapse());
    header.append(&close_btn);

    card.append(&header);
    card.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

    let (rendered_body, _css_holder) = render::render_document(doc, lang, host);
    rendered_body.add_css_class("genui-body");

    let content_widget: gtk4::Widget = if host.compact {
        gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(320)
            .child(&rendered_body)
            .build()
            .upcast()
    } else {
        rendered_body.upcast()
    };

    let source_box = build_source_view(source, lang);
    source_box.set_visible(false);

    let content_toggle = content_widget.clone();
    let source_toggle = source_box.clone();
    source_btn.connect_toggled(move |btn| {
        let show_src = btn.is_active();
        source_toggle.set_visible(show_src);
        content_toggle.set_visible(!show_src);
    });

    card.append(&content_widget);
    card.append(&source_box);
    card
}

fn build_source_view(source: &str, lang: ResolvedLang) -> gtk4::Box {
    let wrap = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .css_classes(["genui-source"])
        .build();

    let bar = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .build();
    let badge = gtk4::Label::builder()
        .label("caduceus-ui")
        .hexpand(true)
        .xalign(0.0)
        .css_classes(["caption", "dim-label", "monospace"])
        .build();
    let copy_btn = gtk4::Button::builder()
        .icon_name("edit-copy-symbolic")
        .css_classes(["flat"])
        .tooltip_text(tr(lang, "copy"))
        .build();
    let src_copy = source.to_string();
    copy_btn.connect_clicked(move |b| b.clipboard().set_text(&src_copy));
    bar.append(&badge);
    bar.append(&copy_btn);
    wrap.append(&bar);

    let tv = gtk4::TextView::builder()
        .monospace(true)
        .editable(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(10)
        .right_margin(10)
        .build();
    tv.buffer().set_text(source);
    let sc = gtk4::ScrolledWindow::builder()
        .max_content_height(260)
        .propagate_natural_height(true)
        .child(&tv)
        .build();
    wrap.append(&sc);
    wrap
}

fn build_error_card(source: &str, err: &str, lang: ResolvedLang) -> gtk4::Box {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .css_classes(["card", "genui-card", "genui-error"])
        .build();

    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["genui-header"])
        .build();
    let icon = gtk4::Image::from_icon_name("dialog-warning-symbolic");
    icon.add_css_class("warning");
    let title = gtk4::Label::builder()
        .label(tr(lang, "genui_error_title"))
        .hexpand(true)
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    let toggle = gtk4::ToggleButton::builder()
        .label(tr(lang, "genui_source"))
        .css_classes(["flat", "caption"])
        .build();
    head.append(&icon);
    head.append(&title);
    head.append(&toggle);
    card.append(&head);

    let msg = gtk4::Label::builder()
        .label(err)
        .wrap(true)
        .xalign(0.0)
        .selectable(true)
        .css_classes(["caption", "dim-label", "monospace"])
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(10)
        .build();
    card.append(&msg);

    let src = build_source_view(source, lang);
    src.set_visible(false);
    let src_ref = src.clone();
    toggle.connect_toggled(move |b| src_ref.set_visible(b.is_active()));
    card.append(&src);
    card
}
