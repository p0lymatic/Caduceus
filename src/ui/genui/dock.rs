//! Per-session GenUI panel docked right above the composer input box.
//!
//! Features:
//! - Strictly scoped to each chat session (`HashMap<String, SessionDock>`).
//! - Expanded by default (body capped at ~220px with vertical scrolling).
//! - Collapse/expand toggle switches between `pan-down-symbolic` (↓ collapse)
//!   and `pan-up-symbolic` (↑ expand) with a smooth `SlideUp` revealer.
//! - Clicking `[×]` dismisses the current dock version (unmounting widgets and
//!   dropping `ScopedCss`). Any newer dock update from the agent re-opens it.
//! - Supports live incremental `UiPatch` updates without flickering.

use super::render::{render_document_live, LiveNodes};
use super::GenUiHost;
use crate::genui::{apply_patch, parse_document, UiDocument, UiPatch};
use crate::i18n::{tr, ResolvedLang};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const MAX_DOCK_HEIGHT: i32 = 220;

struct SessionDock {
    key: String,
    ui_id: Option<String>,
    doc: UiDocument,
    source: String,
    expanded: bool,
    dismissed_key: Option<String>,
    explicit: bool,
}

struct DockInner {
    sessions: HashMap<String, SessionDock>,
    active_session: Option<String>,
    active_live: Option<LiveNodes>,
    active_title: String,
    active_source: String,
    lang: ResolvedLang,
    host: Option<GenUiHost>,
    root: gtk4::Box,
    title_lbl: gtk4::Label,
    subtitle_lbl: gtk4::Label,
    toggle_btn: gtk4::Button,
    revealer: gtk4::Revealer,
    body_slot: gtk4::Box,
}

#[derive(Clone)]
pub(crate) struct GenUiDock {
    pub root: gtk4::Box,
    inner: Rc<RefCell<DockInner>>,
}

impl GenUiDock {
    pub fn new(lang: ResolvedLang) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .visible(false)
            .css_classes(["card", "genui-dock"])
            .build();

        let header = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["genui-dock-header"])
            .build();

        let pin_icon = gtk4::Image::from_icon_name("view-pin-symbolic");
        pin_icon.add_css_class("dim-label");

        let title_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .hexpand(true)
            .build();
        let title_lbl = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["heading", "caption"])
            .build();
        let subtitle_lbl = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .visible(false)
            .build();
        title_box.append(&title_lbl);
        title_box.append(&subtitle_lbl);

        let toggle_btn = gtk4::Button::builder()
            .icon_name("pan-down-symbolic")
            .css_classes(["flat"])
            .tooltip_text(tr(lang, "genui_dock_collapse"))
            .build();
        let win_btn = gtk4::Button::builder()
            .icon_name("window-new-symbolic")
            .css_classes(["flat"])
            .tooltip_text(tr(lang, "genui_open_window"))
            .build();
        let close_btn = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat"])
            .tooltip_text(tr(lang, "genui_close"))
            .build();

        header.append(&pin_icon);
        header.append(&title_box);
        header.append(&toggle_btn);
        header.append(&win_btn);
        header.append(&close_btn);

        let body_slot = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["genui-dock-body"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(MAX_DOCK_HEIGHT)
            .child(&body_slot)
            .build();
        let revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideUp)
            .transition_duration(180)
            .reveal_child(true)
            .child(&scroller)
            .build();

        root.append(&header);
        root.append(&revealer);

        let inner = Rc::new(RefCell::new(DockInner {
            sessions: HashMap::new(),
            active_session: None,
            active_live: None,
            active_title: String::new(),
            active_source: String::new(),
            lang,
            host: None,
            root: root.clone(),
            title_lbl,
            subtitle_lbl,
            toggle_btn: toggle_btn.clone(),
            revealer,
            body_slot,
        }));

        let dock = Self { root, inner };

        let d_toggle = dock.clone();
        toggle_btn.connect_clicked(move |_| d_toggle.toggle_expanded());

        let d_win = dock.clone();
        win_btn.connect_clicked(move |_| {
            let (host, title, source) = {
                let st = d_win.inner.borrow();
                (
                    st.host.clone(),
                    st.active_title.clone(),
                    st.active_source.clone(),
                )
            };
            if let Some(h) = host {
                if !source.is_empty() {
                    (h.on_open_window)(title, source);
                }
            }
        });

        let d_close = dock.clone();
        close_btn.connect_clicked(move |_| d_close.dismiss_current());

        dock
    }

    /// Synchronize the dock with the currently active chat session and its
    /// latest completed `<ui placement="dock">` message (plus subsequent patches).
    pub fn sync_session(
        &self,
        session_id: Option<&str>,
        latest_from_chat: Option<(String, String, Vec<UiPatch>)>,
        lang: ResolvedLang,
        host: GenUiHost,
    ) {
        let mut st = self.inner.borrow_mut();
        st.lang = lang;
        st.host = Some(host.clone());
        st.active_session = session_id.map(str::to_string);

        let Some(sid) = session_id else {
            st.hide_and_clear();
            return;
        };

        // Keep explicit MCP/manual pin if no newer chat dock block overrides it.
        if let Some((key, source, patches)) = latest_from_chat {
            let should_update = match st.sessions.get(sid) {
                None => true,
                Some(existing) => !existing.explicit && existing.key != key,
            };
            if should_update {
                if let Ok(mut doc) = parse_document(&source) {
                    for p in &patches {
                        let _ = apply_patch(&mut doc, p);
                    }
                    let dismissed = st.sessions.get(sid).and_then(|e| e.dismissed_key.clone());
                    let prev_expanded = st.sessions.get(sid).map(|e| e.expanded).unwrap_or(true);
                    let ui_id = doc.meta.id.clone();
                    st.sessions.insert(
                        sid.to_string(),
                        SessionDock {
                            key,
                            ui_id,
                            doc,
                            source,
                            expanded: prev_expanded,
                            dismissed_key: dismissed,
                            explicit: false,
                        },
                    );
                }
            } else if let Some(existing) = st.sessions.get_mut(sid) {
                if !existing.explicit && existing.key == key && !patches.is_empty() {
                    if let Ok(mut doc) = parse_document(&source) {
                        for p in &patches {
                            let _ = apply_patch(&mut doc, p);
                        }
                        existing.doc = doc;
                    }
                }
            }
        }

        let Some(entry) = st.sessions.get(sid) else {
            st.hide_and_clear();
            return;
        };

        if entry.dismissed_key.as_deref() == Some(entry.key.as_str()) {
            st.hide_and_clear();
            return;
        }

        let doc = entry.doc.clone();
        let source = entry.source.clone();
        let expanded = entry.expanded;
        st.mount_doc(&doc, &source, expanded, lang, &host);
    }

    /// Explicitly pin or update a dock (from the Pin button or MCP `show_ui(surface="dock")`).
    pub fn pin_explicit(
        &self,
        session_id: &str,
        key: String,
        ui_id: Option<String>,
        source: String,
        lang: ResolvedLang,
        host: GenUiHost,
    ) -> bool {
        let Ok(doc) = parse_document(&source) else {
            return false;
        };
        let mut st = self.inner.borrow_mut();
        st.lang = lang;
        st.host = Some(host.clone());
        let resolved_id = ui_id.or_else(|| doc.meta.id.clone());
        st.sessions.insert(
            session_id.to_string(),
            SessionDock {
                key,
                ui_id: resolved_id,
                doc: doc.clone(),
                source: source.clone(),
                expanded: true,
                dismissed_key: None,
                explicit: true,
            },
        );
        if st.active_session.as_deref() == Some(session_id) {
            st.mount_doc(&doc, &source, true, lang, &host);
        }
        true
    }

    /// Apply an incremental `UiPatch` to a session's dock. Updates live GTK
    /// widgets in place for non-structural ops (`set_text`, `set_attrs`).
    pub fn apply_patch(
        &self,
        session_id: &str,
        target_ui_id: Option<&str>,
        patch: &UiPatch,
        lang: ResolvedLang,
        host: GenUiHost,
    ) -> bool {
        let mut st = self.inner.borrow_mut();
        let Some(entry) = st.sessions.get_mut(session_id) else {
            return false;
        };
        if let Some(wanted) = target_ui_id {
            if entry.ui_id.as_deref() != Some(wanted) {
                return false;
            }
        }
        let Ok(outcome) = apply_patch(&mut entry.doc, patch) else {
            return false;
        };
        // A new patch un-dismisses so live progress becomes visible again.
        entry.dismissed_key = None;
        let doc = entry.doc.clone();
        let source = entry.source.clone();
        let expanded = entry.expanded;
        let is_active = st.active_session.as_deref() == Some(session_id);
        if !is_active {
            return true;
        }
        if !outcome.structural_change && st.root.is_visible() {
            if let Some(live) = st.active_live.as_ref() {
                for op in &patch.ops {
                    live.apply_op(op);
                }
                return true;
            }
        }
        st.mount_doc(&doc, &source, expanded, lang, &host);
        true
    }

    pub fn toggle_expanded(&self) {
        let mut st = self.inner.borrow_mut();
        let lang = st.lang;
        let Some(sid) = st.active_session.clone() else {
            return;
        };
        let next = if let Some(entry) = st.sessions.get_mut(&sid) {
            entry.expanded = !entry.expanded;
            entry.expanded
        } else {
            return;
        };
        st.apply_expanded_chrome(next, lang);
    }

    pub fn dismiss_current(&self) {
        let mut st = self.inner.borrow_mut();
        if let Some(sid) = st.active_session.clone() {
            if let Some(entry) = st.sessions.get_mut(&sid) {
                entry.dismissed_key = Some(entry.key.clone());
            }
        }
        st.hide_and_clear();
    }

    pub fn close_by_id(&self, target_ui_id: Option<&str>) {
        let mut st = self.inner.borrow_mut();
        let active = st.active_session.clone();
        let mut cleared_active = false;
        st.sessions.retain(|sid, entry| {
            let matches = match target_ui_id {
                Some(wanted) => entry.ui_id.as_deref() == Some(wanted),
                None => true,
            };
            if matches && active.as_deref() == Some(sid.as_str()) {
                cleared_active = true;
            }
            !matches
        });
        if cleared_active {
            st.hide_and_clear();
        }
    }
}

impl DockInner {
    fn apply_expanded_chrome(&self, expanded: bool, lang: ResolvedLang) {
        self.revealer.set_reveal_child(expanded);
        if expanded {
            self.toggle_btn.set_icon_name("pan-down-symbolic");
            self.toggle_btn
                .set_tooltip_text(Some(tr(lang, "genui_dock_collapse")));
        } else {
            self.toggle_btn.set_icon_name("pan-up-symbolic");
            self.toggle_btn
                .set_tooltip_text(Some(tr(lang, "genui_dock_expand")));
        }
    }

    fn hide_and_clear(&mut self) {
        self.active_live = None;
        self.active_source.clear();
        self.active_title.clear();
        while let Some(child) = self.body_slot.first_child() {
            self.body_slot.remove(&child);
        }
        self.root.set_visible(false);
    }

    fn mount_doc(
        &mut self,
        doc: &UiDocument,
        source: &str,
        expanded: bool,
        lang: ResolvedLang,
        host: &GenUiHost,
    ) {
        let title = if doc.meta.title.is_empty() {
            tr(lang, "genui_default_title").to_string()
        } else {
            doc.meta.title.clone()
        };
        self.title_lbl.set_label(&title);
        if let Some(sub) = doc.meta.subtitle.as_deref().filter(|s| !s.is_empty()) {
            self.subtitle_lbl.set_label(sub);
            self.subtitle_lbl.set_visible(true);
        } else {
            self.subtitle_lbl.set_visible(false);
        }
        self.active_title = title;
        self.active_source = source.to_string();

        while let Some(child) = self.body_slot.first_child() {
            self.body_slot.remove(&child);
        }
        let (rendered, _css, live) = render_document_live(doc, lang, host);
        rendered.add_css_class("genui-body");
        self.body_slot.append(&rendered);
        self.active_live = Some(live);
        self.apply_expanded_chrome(expanded, lang);
        self.root.set_visible(true);
    }
}
