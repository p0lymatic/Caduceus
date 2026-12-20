use crate::i18n::{tr, ResolvedLang};
use crate::state::{ToolCallItem, ToolStatus};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

mod tool_details;
mod tool_format;
mod tool_steps;
#[cfg(test)]
pub(super) use tool_details::CopyTest as ToolCopyTest;
pub(super) use tool_details::{ToolSource, ToolSurface};
pub(super) use tool_steps::{StepDisclosures, ToolSteps};
pub(super) fn tool_signature(state: &crate::state::AppState, digest: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    tool_details::ToolOwner::from_state(state).hash(digest);
}
pub(super) fn tool_fingerprint(tool: &ToolCallItem, digest: &mut impl std::hash::Hasher) {
    tool_details::fingerprint_tool(tool, digest);
}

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
        let tex = thumbnail_texture(raw_bytes, width, height)?;
        THUMB_CACHE.with(|c| c.borrow_mut().insert(key, tex.clone()));
        tex
    };
    Some(thumbnail_frame(&tex, width, height))
}

pub(super) fn thumbnail_texture(raw_bytes: &[u8], width: i32, height: i32) -> Option<gdk::Texture> {
    let img = image::load_from_memory(raw_bytes).ok()?;
    let thumb = img
        .resize_to_fill(
            width as u32,
            height as u32,
            image::imageops::FilterType::Lanczos3,
        )
        .to_rgba8();
    let (tw, th) = thumb.dimensions();
    let bytes = glib::Bytes::from_owned(thumb.into_raw());
    Some(
        gdk::MemoryTexture::new(
            tw as i32,
            th as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            (tw * 4) as usize,
        )
        .upcast(),
    )
}

pub(super) fn thumbnail_frame(tex: &gdk::Texture, width: i32, height: i32) -> gtk4::Widget {
    let pic = gtk4::Picture::builder()
        .paintable(tex)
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
    frame.upcast()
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
    } else if n.contains("a2a")
        || n.contains("send_message")
        || n.contains("message_agent")
        || n.contains("delegate")
        || n.contains("call_agent")
        || n.contains("sessions_send")
    {
        "mail-send-symbolic"
    } else if n.contains("mcp") || n.contains("network") || n.contains("socket") {
        "network-server-symbolic"
    } else if n.contains("todo") || n.contains("memory") || n.contains("list") {
        "view-list-symbolic"
    } else {
        "emblem-system-symbolic"
    }
}

pub(super) use tool_details::header_name as status_tool_name;

fn tool_label(
    tool: &ToolCallItem,
    lang: ResolvedLang,
) -> (&'static str, &'static str, &'static str, &'static str) {
    match tool.status {
        ToolStatus::Running => {
            let text = lang.t("Выполняется", "Running", "Läuft");
            (text, text, "", "")
        }
        ToolStatus::Done => {
            let text = lang.t("Успешно", "Succeeded", "Erfolgreich");
            (text, text, "object-select-symbolic", "tool-status-ok")
        }
        ToolStatus::Error | ToolStatus::LegacyError => {
            let text = lang.t("Ошибка", "Failed", "Fehlgeschlagen");
            (text, text, "dialog-error-symbolic", "tool-status-err")
        }
        ToolStatus::Unverified if tool.result_text.is_none() => (
            lang.t(
                "Результат не получен",
                "No result received",
                "Kein Ergebnis empfangen",
            ),
            lang.t("Нет результата", "No result", "Kein Ergebnis"),
            "dialog-information-symbolic",
            "tool-status-neutral",
        ),
        ToolStatus::Unverified => (
            lang.t(
                "Результат получен, исход неизвестен",
                "Result received, outcome unconfirmed",
                "Ergebnis empfangen, Ausgang unbestätigt",
            ),
            lang.t("Не подтверждён", "Unconfirmed", "Unbestätigt"),
            "dialog-information-symbolic",
            "tool-status-neutral",
        ),
        ToolStatus::Unknown => (
            lang.t(
                "Состояние вызова неизвестно",
                "Tool status unknown",
                "Werkzeugstatus unbekannt",
            ),
            lang.t("Неизвестно", "Unknown", "Unbekannt"),
            "dialog-question-symbolic",
            "tool-status-unknown",
        ),
    }
}

pub(super) fn build_tool_card(
    tool: &ToolCallItem,
    lang: ResolvedLang,
    source: ToolSource,
    expanded: &ExpandedCards,
) -> gtk4::Box {
    let key = source.key();
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["tool-card", "tool-call-card"])
        .build();
    card.set_widget_name(&key);
    let raw_mode = source.raw_tool_calls();
    let head = tool_format::format_header(tool, lang, raw_mode);
    let (status, short_status, icon, style) = tool_label(tool, lang);
    let tooltip = head.tooltip(status, raw_mode);
    let header = gtk4::Button::builder()
        .tooltip_text(&tooltip)
        .css_classes(["flat", "tool-card-header", "tool-disclosure"])
        .build();
    header.update_property(&[
        gtk4::accessible::Property::Label(&head.display_name),
        gtk4::accessible::Property::Description(status),
    ]);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let is_open = expanded.borrow().contains(&key);
    let chevron = gtk4::Image::builder()
        .icon_name("pan-end-symbolic")
        .css_classes(["tool-chevron"])
        .build();
    if is_open {
        chevron.add_css_class("expanded");
    }
    header.update_state(&[gtk4::accessible::State::Expanded(Some(is_open))]);
    row.append(&chevron);
    row.append(
        &gtk4::Image::builder()
            .icon_name(tool_icon_name(&tool.name))
            .css_classes(["tool-icon"])
            .build(),
    );
    row.append(
        &gtk4::Label::builder()
            .label(&head.display_name)
            .use_markup(false)
            .xalign(0.0)
            .hexpand(head.summary.is_none())
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["tool-name"])
            .build(),
    );
    if let Some(summary) = &head.summary {
        let mut classes = vec!["caption", "tool-summary"];
        if head.summary_mono {
            classes.push("tool-summary-mono");
        }
        row.append(
            &gtk4::Label::builder()
                .label(summary)
                .use_markup(false)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(classes)
                .build(),
        );
    }

    if let Some(d) = tool.duration_s {
        row.append(
            &gtk4::Label::builder()
                .label(format!("{d:.1} {}", tr(lang, "seconds_short")))
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(9)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
    }
    row.append(
        &gtk4::Label::builder()
            .label(short_status)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(17)
            .css_classes(["caption", "tool-status-label"])
            .build(),
    );
    if icon.is_empty() {
        let spinner = gtk4::Spinner::new();
        spinner.add_css_class("tool-status-running");
        spinner.start();
        row.append(&spinner);
    } else {
        row.append(
            &gtk4::Image::builder()
                .icon_name(icon)
                .css_classes([style])
                .build(),
        );
    }
    header.set_child(Some(&row));
    card.append(&header);
    let rev = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(180)
        .build();
    card.append(&rev);

    let source = Rc::new(source);
    let status = tool.status;
    if is_open {
        rev.set_child(Some(&tool_details::body(&source, lang, &status)));
        rev.set_reveal_child(true);
    }
    rev.connect_child_revealed_notify(|revealer| {
        if !revealer.reveals_child() && !revealer.is_child_revealed() {
            revealer.set_child(None::<&gtk4::Widget>);
        }
    });
    let expanded = expanded.clone();
    let rev_weak = rev.downgrade();
    header.connect_clicked(move |header| {
        let Some(rev) = rev_weak.upgrade() else {
            return;
        };
        let open = !rev.reveals_child();
        if open {
            if let Some(body) = rev.child() {
                body.set_sensitive(true);
            } else {
                rev.set_child(Some(&tool_details::body(&source, lang, &status)));
            }
            expanded.borrow_mut().insert(key.clone());
            chevron.add_css_class("expanded");
        } else {
            // Esc from an inner copy/preview returns to the disclosure.
            header.grab_focus();
            if let Some(body) = rev.child() {
                body.set_sensitive(false);
            }
            expanded.borrow_mut().remove(&key);
            chevron.remove_css_class("expanded");
        }
        header.update_state(&[gtk4::accessible::State::Expanded(Some(open))]);
        rev.set_reveal_child(open);
        if !open && !rev.is_child_revealed() {
            rev.set_child(None::<&gtk4::Widget>);
        }
    });

    card
}

/// Remember only tool-card focus across an existing render, never move focus
/// out of the composer. Match the same received tool even if its status changed.
pub(super) struct ToolFocus {
    key: glib::GString,
    action: &'static str,
}

impl ToolFocus {
    pub fn capture(container: &impl IsA<gtk4::Widget>) -> Option<Self> {
        let (card, action) = focused_tool(container)?;
        Some(Self {
            key: card.widget_name(),
            action,
        })
    }

    /// Before unparenting a focused card, park focus on a persistent
    /// control. GTK's scroller can otherwise snapshot the outgoing focus
    /// target during the next frame, especially on fast session changes.
    pub fn park(
        container: &impl IsA<gtk4::Widget>,
        focus_draft: impl FnOnce() -> bool,
    ) -> Option<Self> {
        let focused = Self::capture(container)?;
        if !focus_draft() {
            if let Some(root) = container.root() {
                root.set_focus(None::<&gtk4::Widget>);
            }
        }
        Some(focused)
    }

    pub fn belongs_to(&self, excluding_group: &str, tool_key: impl FnOnce(&str) -> bool) -> bool {
        let key = self.key.as_str();
        key != excluding_group && tool_key(key.strip_prefix("steps-").unwrap_or(key))
    }

    pub fn restore(&self, container: &impl IsA<gtk4::Widget>) {
        fn find(
            w: &gtk4::Widget,
            condition: &impl Fn(&gtk4::Widget) -> bool,
        ) -> Option<gtk4::Widget> {
            if condition(w) {
                return Some(w.clone());
            }
            let mut item = w.first_child();
            while let Some(c) = item {
                if let Some(child) = find(&c, condition) {
                    return Some(child);
                }
                item = c.next_sibling();
            }
            None
        }
        let matches_key = |key: &str| {
            find(container.as_ref(), &|w| {
                is_tool_disclosure(w) && w.widget_name() == key
            })
        };
        if let Some(card) = matches_key(self.key.as_str()) {
            if let Some(action) =
                find(&card, &|w| w.has_css_class(self.action)).or_else(|| card.first_child())
            {
                action.grab_focus();
            }
        } else if let Some(first) = self.key.strip_prefix("steps-").and_then(matches_key) {
            // A run can dissolve (or join an earlier run) after a live
            // update. Its original first step is the nearest stable focus.
            if let Some(button) = first.first_child() {
                button.grab_focus();
            }
        }
    }
}

fn is_tool_disclosure(w: &gtk4::Widget) -> bool {
    w.has_css_class("tool-call-card") || w.has_css_class("tool-steps")
}

fn tool_focus_widget(container: &impl IsA<gtk4::Widget>) -> Option<gtk4::Widget> {
    let widget = container.root()?.focus()?;
    widget.is_ancestor(container).then_some(widget)
}

fn focused_tool(container: &impl IsA<gtk4::Widget>) -> Option<(gtk4::Widget, &'static str)> {
    let mut action = "tool-disclosure";
    let mut node = tool_focus_widget(container);
    while let Some(w) = node {
        if w.has_css_class("tool-steps") {
            return Some((w, "tool-steps-disclosure"));
        }
        if w.has_css_class("tool-call-card") {
            return Some((w, action));
        }
        if w.has_css_class("tool-copy-input") {
            action = "tool-copy-input";
        }
        if w.has_css_class("tool-copy-output") {
            action = "tool-copy-output";
        }
        node = w.parent();
    }
    None
}

/// Escape closes the deepest open disclosure that contains focus. Once an
/// individual card is closed, Escape from its header can close its group.
/// Outside a focused disclosure, the window's normal shortcut still wins.
pub(super) fn collapse_focused_tool(container: &impl IsA<gtk4::Widget>) -> bool {
    let mut node = tool_focus_widget(container);
    while let Some(w) = node {
        if is_tool_disclosure(&w) {
            let header = w.first_child().and_downcast::<gtk4::Button>();
            let revealer = w.last_child().and_downcast::<gtk4::Revealer>();
            if let (Some(header), Some(revealer)) = (header, revealer) {
                if revealer.reveals_child() {
                    header.emit_clicked();
                    return true;
                }
            }
        }
        node = w.parent();
    }
    false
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
fn thinking_is_open(default_expanded: bool, toggled: bool) -> bool {
    default_expanded ^ toggled
}

pub fn build_thinking_card_with_label(
    text: &str,
    lang: ResolvedLang,
    duration_s: Option<f64>,
    key: &str,
    expanded: &ExpandedCards,
) -> (gtk4::Box, gtk4::Label) {
    build_thinking_card_with_default(text, lang, duration_s, key, expanded, false)
}

pub fn build_thinking_card_with_default(
    text: &str,
    lang: ResolvedLang,
    duration_s: Option<f64>,
    key: &str,
    expanded: &ExpandedCards,
    default_expanded: bool,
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

    let is_open = thinking_is_open(default_expanded, expanded.borrow().contains(key));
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
        {
            let mut set = expanded_owned.borrow_mut();
            if set.contains(&key_owned) {
                set.remove(&key_owned);
            } else {
                set.insert(key_owned.clone());
            }
        }
        if next {
            if lbl_c.parent().is_none() {
                body_c.append(&lbl_c);
            }
            rev_c.set_reveal_child(true);
            chev_c.add_css_class("expanded");
        } else {
            rev_c.set_reveal_child(false);
            chev_c.remove_css_class("expanded");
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

#[cfg(test)]
mod thinking_tests {
    use super::thinking_is_open;

    #[test]
    fn thinking_disclosure_xor_handles_default_and_user_toggle() {
        assert!(!thinking_is_open(false, false));
        assert!(thinking_is_open(false, true));
        assert!(thinking_is_open(true, false));
        assert!(!thinking_is_open(true, true));
    }
}
