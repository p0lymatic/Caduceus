use crate::i18n::{tr, ResolvedLang};
use crate::state::{ToolCallItem, ToolStatus};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub type ExpandedCards = Rc<RefCell<HashSet<String>>>;

pub fn new_expanded_cards() -> ExpandedCards {
    Rc::new(RefCell::new(HashSet::new()))
}

thread_local! {
    static THUMB_CACHE: RefCell<HashMap<(String, i32, i32), gdk::Texture>> =
        RefCell::new(HashMap::new());
}

/// Render an attachment as a fixed-size thumbnail. Decoding/scaling happens
/// once per attachment and size, then the texture is cached across chat
/// rebuilds so streaming updates stay cheap.
pub fn attachment_thumbnail(
    attachment_id: &str,
    raw_bytes: &[u8],
    width: i32,
    height: i32,
) -> Option<gtk4::Widget> {
    let key = (attachment_id.to_string(), width, height);
    let tex = if let Some(cached) = THUMB_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        cached
    } else {
        let img = image::load_from_memory(raw_bytes).ok()?;
        let thumb = img
            .resize_to_fill(
                width as u32,
                height as u32,
                image::imageops::FilterType::Lanczos3,
            )
            .to_rgba8();
        let (tw, th) = thumb.dimensions();
        let bytes = glib::Bytes::from(&thumb.into_raw());
        let tex: gdk::Texture = gdk::MemoryTexture::new(
            tw as i32,
            th as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            (tw * 4) as usize,
        )
        .upcast();
        THUMB_CACHE.with(|c| c.borrow_mut().insert(key, tex.clone()));
        tex
    };
    let pic = gtk4::Picture::builder()
        .paintable(&tex)
        .content_fit(gtk4::ContentFit::Cover)
        .can_shrink(true)
        .width_request(width)
        .height_request(height)
        .build();
    let frame = gtk4::Box::builder()
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Start)
        .overflow(gtk4::Overflow::Hidden)
        .css_classes(["attachment-thumb"])
        .build();
    frame.append(&pic);
    Some(frame.upcast())
}

pub fn tool_icon_name(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if n.contains("bash")
        || n.contains("terminal")
        || n.contains("shell")
        || n.contains("exec")
        || n.contains("command")
    {
        "utilities-terminal-symbolic"
    } else if n.contains("read")
        || n.contains("write")
        || n.contains("edit")
        || n.contains("file")
        || n.contains("patch")
    {
        "document-edit-symbolic"
    } else if n.contains("search") || n.contains("grep") || n.contains("find") || n.contains("glob")
    {
        "system-search-symbolic"
    } else if n.contains("web")
        || n.contains("http")
        || n.contains("fetch")
        || n.contains("browser")
        || n.contains("url")
    {
        "web-browser-symbolic"
    } else if n.contains("screen")
        || n.contains("image")
        || n.contains("vision")
        || n.contains("photo")
    {
        "camera-photo-symbolic"
    } else if n.contains("click")
        || n.contains("mouse")
        || n.contains("type")
        || n.contains("cua")
        || n.contains("window")
    {
        "input-mouse-symbolic"
    } else if n.contains("mcp") || n.contains("network") || n.contains("socket") {
        "network-server-symbolic"
    } else if n.contains("todo") || n.contains("memory") || n.contains("list") {
        "view-list-symbolic"
    } else {
        "emblem-system-symbolic"
    }
}

pub fn build_tool_card(
    tool: &ToolCallItem,
    lang: ResolvedLang,
    key: &str,
    expanded: &ExpandedCards,
) -> gtk4::Box {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["tool-card"])
        .build();

    let header_btn = gtk4::Button::builder()
        .css_classes(["flat", "tool-card-header"])
        .build();

    let hbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();

    let is_open = expanded.borrow().contains(key);
    let chevron = gtk4::Image::builder()
        .icon_name("pan-end-symbolic")
        .css_classes(["tool-chevron"])
        .build();
    if is_open {
        chevron.add_css_class("expanded");
    }

    let icon = gtk4::Image::builder()
        .icon_name(tool_icon_name(&tool.name))
        .css_classes(["tool-icon"])
        .build();

    let name_lbl = gtk4::Label::builder()
        .label(&tool.name)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["tool-name"])
        .build();

    hbox.append(&chevron);
    hbox.append(&icon);
    hbox.append(&name_lbl);

    if let Some(d) = tool.duration_s {
        let dur_lbl = gtk4::Label::builder()
            .label(format!("{d:.1} {}", tr(lang, "seconds_short")))
            .css_classes(["dim-label", "caption"])
            .build();
        hbox.append(&dur_lbl);
    }

    match tool.status {
        ToolStatus::Running => {
            let spinner = gtk4::Spinner::new();
            spinner.start();
            hbox.append(&spinner);
        }
        ToolStatus::Done => {
            let ok_icon = gtk4::Image::builder()
                .icon_name("object-select-symbolic")
                .css_classes(["tool-status-ok"])
                .build();
            hbox.append(&ok_icon);
        }
        ToolStatus::Error => {
            let err_icon = gtk4::Image::builder()
                .icon_name("dialog-error-symbolic")
                .css_classes(["tool-status-err"])
                .build();
            hbox.append(&err_icon);
        }
    }

    header_btn.set_child(Some(&hbox));
    card.append(&header_btn);

    let revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(220)
        .reveal_child(is_open)
        .build();

    let details = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .css_classes(["tool-card-body"])
        .build();

    // Build the (potentially very large) detail labels only while the card is
    // open. A closed GtkRevealer still participates in layout, so eagerly
    // creating labels for every historical tool call made long chats take
    // seconds to lay out on session switch.
    let args_text = tool.args_text.trim().to_string();
    let result_text = tool
        .result_text
        .as_deref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let populate_details = {
        let details = details.clone();
        Rc::new(move || {
            while let Some(child) = details.first_child() {
                details.remove(&child);
            }
            if !args_text.is_empty() {
                let args_lbl = gtk4::Label::builder()
                    .label(&args_text)
                    .wrap(true)
                    .wrap_mode(gtk4::pango::WrapMode::WordChar)
                    .selectable(true)
                    .xalign(0.0)
                    .css_classes(["code-content"])
                    .build();
                details.append(&args_lbl);
            }
            if let Some(res) = &result_text {
                let res_lbl = gtk4::Label::builder()
                    .label(res)
                    .wrap(true)
                    .wrap_mode(gtk4::pango::WrapMode::WordChar)
                    .selectable(true)
                    .xalign(0.0)
                    .css_classes(["code-content"])
                    .build();
                details.append(&res_lbl);
            }
        })
    };
    if is_open {
        populate_details();
    }

    revealer.set_child(Some(&details));
    card.append(&revealer);

    let rev_c = revealer.clone();
    let chev_c = chevron.clone();
    let key_owned = key.to_string();
    let expanded_owned = expanded.clone();
    let details_c = details.clone();
    let populate_c = populate_details.clone();
    header_btn.connect_clicked(move |_| {
        let next = !rev_c.reveals_child();
        if next {
            populate_c();
            rev_c.set_reveal_child(true);
            chev_c.add_css_class("expanded");
            expanded_owned.borrow_mut().insert(key_owned.clone());
        } else {
            rev_c.set_reveal_child(false);
            chev_c.remove_css_class("expanded");
            expanded_owned.borrow_mut().remove(&key_owned);
            let rev_clear = rev_c.clone();
            let details_clear = details_c.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(240), move || {
                if !rev_clear.reveals_child() {
                    while let Some(child) = details_clear.first_child() {
                        details_clear.remove(&child);
                    }
                }
            });
        }
    });

    card
}

pub fn build_thinking_card(
    text: &str,
    lang: ResolvedLang,
    duration_s: Option<f64>,
    key: &str,
    expanded: &ExpandedCards,
) -> gtk4::Box {
    build_thinking_card_with_label(text, lang, duration_s, key, expanded).0
}

/// Like `build_thinking_card`, but also returns the thinking text label so
/// streaming reasoning deltas can update it in place instead of rebuilding
/// the whole chat (which caused scroll lag on long conversations).
pub fn build_thinking_card_with_label(
    text: &str,
    lang: ResolvedLang,
    duration_s: Option<f64>,
    key: &str,
    expanded: &ExpandedCards,
) -> (gtk4::Box, gtk4::Label) {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["tool-card"])
        .build();

    let header_btn = gtk4::Button::builder()
        .css_classes(["flat", "tool-card-header"])
        .build();

    let hbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();

    let is_open = expanded.borrow().contains(key);
    let chevron = gtk4::Image::builder()
        .icon_name("pan-end-symbolic")
        .css_classes(["tool-chevron"])
        .build();
    if is_open {
        chevron.add_css_class("expanded");
    }

    let icon = gtk4::Image::builder()
        .icon_name("system-search-symbolic")
        .css_classes(["tool-icon"])
        .build();

    let title = match duration_s {
        Some(d) => format!(
            "{} · {d:.1} {}",
            tr(lang, "thinking"),
            tr(lang, "seconds_short")
        ),
        None => tr(lang, "thinking").to_string(),
    };
    let lbl = gtk4::Label::builder()
        .label(&title)
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["tool-name"])
        .build();

    hbox.append(&chevron);
    hbox.append(&icon);
    hbox.append(&lbl);
    header_btn.set_child(Some(&hbox));
    card.append(&header_btn);

    let revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(220)
        .reveal_child(is_open)
        .build();

    let body = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["tool-card-body"])
        .build();

    let t_lbl = gtk4::Label::builder()
        .label(text.trim())
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .selectable(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    // Same lazy-body rule as tool cards: keep collapsed reasoning out of
    // layout until the user opens the card.
    if is_open {
        body.append(&t_lbl);
    }
    revealer.set_child(Some(&body));
    card.append(&revealer);

    let rev_c = revealer.clone();
    let chev_c = chevron.clone();
    let key_owned = key.to_string();
    let expanded_owned = expanded.clone();
    let body_c = body.clone();
    let lbl_c = t_lbl.clone();
    header_btn.connect_clicked(move |_| {
        let next = !rev_c.reveals_child();
        if next {
            if lbl_c.parent().is_none() {
                body_c.append(&lbl_c);
            }
            rev_c.set_reveal_child(true);
            chev_c.add_css_class("expanded");
            expanded_owned.borrow_mut().insert(key_owned.clone());
        } else {
            rev_c.set_reveal_child(false);
            chev_c.remove_css_class("expanded");
            expanded_owned.borrow_mut().remove(&key_owned);
            let rev_clear = rev_c.clone();
            let lbl_clear = lbl_c.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(240), move || {
                if !rev_clear.reveals_child() {
                    if let Some(parent) = lbl_clear.parent() {
                        if let Some(box_parent) = parent.downcast_ref::<gtk4::Box>() {
                            box_parent.remove(&lbl_clear);
                        }
                    }
                }
            });
        }
    });

    (card, t_lbl)
}

/// Machine output is inert, including when it contains markup, URLs or image tags.
pub(super) fn notice_card(
    n: &crate::transcript::Notice,
    body: &str,
    l: crate::i18n::ResolvedLang,
) -> gtk4::Box {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .css_classes(["gateway-notice"])
        .build();
    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    top.append(&gtk4::Image::from_icon_name("dialog-information-symbolic"));
    let label = gtk4::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .selectable(true)
        .label(format!("Hermes · {}", n.kind.label(l)))
        .build();
    top.append(&label);
    card.append(&top);
    if !n.title.is_empty() {
        let title = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .selectable(true)
            .label(&n.title)
            .build();
        card.append(&title);
    }
    if !body.trim().is_empty() && body != n.title {
        let details = gtk4::Expander::new(Some(l.t("Подробности", "Details", "Details")));
        details.set_child(Some(
            &gtk4::Label::builder()
                .label(body)
                .selectable(true)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .xalign(0.0)
                .build(),
        ));
        card.append(&details);
    }
    card
}
