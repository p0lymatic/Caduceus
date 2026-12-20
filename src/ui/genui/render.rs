//! Recursive GTK4 / libadwaita widget builder for `UiDocument`.

use super::chart::build_chart;
use super::GenUiHost;
use crate::genui::{
    interpolate_payload, render_svg_rgba, sanitize_and_scope, ActionSpec, Align, AnimationPreset,
    ButtonStyle, CommonAttrs, Direction, PatchOp, TextStyle, Tone, UiDocument, UiNode,
};
use crate::i18n::ResolvedLang;
use gtk4::{gdk, glib, prelude::*};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Scoped CSS provider attached to a single GenUI root container.
/// Removing/destroying the root container drops this struct and removes
/// the provider from the `gdk::Display` immediately.
pub(super) struct ScopedCss {
    display: gdk::Display,
    provider: gtk4::CssProvider,
}

impl Drop for ScopedCss {
    fn drop(&mut self) {
        gtk4::style_context_remove_provider_for_display(&self.display, &self.provider);
    }
}

impl ScopedCss {
    pub fn attach(root: &gtk4::Box, raw_css: &str) -> (Self, Vec<String>) {
        static NEXT_SCOPE: AtomicUsize = AtomicUsize::new(1);
        let id = NEXT_SCOPE.fetch_add(1, Ordering::Relaxed);
        let scope_class = format!("genui-scope-{id}");
        root.add_css_class(&scope_class);

        let display = root.display();
        let provider = gtk4::CssProvider::new();
        let mut warnings = Vec::new();
        if !raw_css.trim().is_empty() {
            match sanitize_and_scope(raw_css, &scope_class) {
                Ok(sanitized) => {
                    warnings = sanitized.warnings;
                    if !sanitized.css.is_empty() {
                        provider.load_from_string(&sanitized.css);
                    }
                }
                Err(err) => warnings.push(err.message),
            }
        }
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 20,
        );
        (Self { display, provider }, warnings)
    }
}

enum FieldHandle {
    Entry(gtk4::Entry),
    Text(gtk4::TextBuffer),
    Switch(gtk4::Switch),
    Select(gtk4::DropDown, Vec<String>),
    Slider(gtk4::Scale),
}

impl FieldHandle {
    fn value_string(&self) -> String {
        match self {
            Self::Entry(e) => e.text().to_string(),
            Self::Text(b) => b.text(&b.start_iter(), &b.end_iter(), false).to_string(),
            Self::Switch(s) => s.is_active().to_string(),
            Self::Select(d, vals) => vals.get(d.selected() as usize).cloned().unwrap_or_default(),
            Self::Slider(s) => {
                let v = s.value();
                if (v - v.round()).abs() < 1e-6 {
                    format!("{}", v.round() as i64)
                } else {
                    format!("{v:.2}")
                }
            }
        }
    }
}

pub(super) enum LiveNode {
    Label(gtk4::Label),
    Badge(gtk4::Label),
    Progress(gtk4::ProgressBar),
    Row(adw::ActionRow),
    Expander(adw::ExpanderRow),
    Switch(gtk4::Switch),
    Input(gtk4::Entry),
    Slider(gtk4::Scale),
    Button(gtk4::Button),
    Generic(gtk4::Widget),
}

impl LiveNode {
    fn widget(&self) -> &gtk4::Widget {
        match self {
            Self::Label(w) | Self::Badge(w) => w.upcast_ref(),
            Self::Progress(w) => w.upcast_ref(),
            Self::Row(w) => w.upcast_ref(),
            Self::Expander(w) => w.upcast_ref(),
            Self::Switch(w) => w.upcast_ref(),
            Self::Input(w) => w.upcast_ref(),
            Self::Slider(w) => w.upcast_ref(),
            Self::Button(w) => w.upcast_ref(),
            Self::Generic(w) => w,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct LiveNodes {
    map: Rc<RefCell<HashMap<String, LiveNode>>>,
}

impl LiveNodes {
    pub fn insert(&self, id: String, node: LiveNode) {
        self.map.borrow_mut().insert(id, node);
    }

    pub fn apply_op(&self, op: &PatchOp) {
        let map = self.map.borrow();
        match op {
            PatchOp::SetText { target, text } => {
                let Some(node) = map.get(target) else { return };
                match node {
                    LiveNode::Label(l) | LiveNode::Badge(l) => l.set_label(text),
                    LiveNode::Progress(p) => {
                        p.set_text(Some(text));
                        p.set_show_text(true);
                    }
                    LiveNode::Row(r) => r.set_title(text),
                    LiveNode::Expander(e) => e.set_title(text),
                    LiveNode::Input(e) => e.set_text(text),
                    LiveNode::Button(b) => {
                        if let Some(content) = b.child().and_downcast::<adw::ButtonContent>() {
                            content.set_label(text);
                        } else {
                            b.set_label(text);
                        }
                    }
                    _ => {}
                }
            }
            PatchOp::SetAttrs {
                target,
                value,
                text,
                title,
                subtitle,
                tone,
                visible,
                checked,
                expanded,
                icon,
                add_class,
                remove_class,
                animate,
            } => {
                let Some(node) = map.get(target) else { return };
                let w = node.widget();
                if let Some(v) = visible {
                    w.set_visible(*v);
                }
                if let Some(cls) = remove_class.as_deref().filter(|s| !s.is_empty()) {
                    w.remove_css_class(cls);
                }
                if let Some(cls) = add_class.as_deref().filter(|s| !s.is_empty()) {
                    w.add_css_class(cls);
                }
                if let Some(anim) = animate.as_deref() {
                    for cls in AnimationPreset::ALL_CLASSES {
                        w.remove_css_class(cls);
                    }
                    if let Some(preset) = AnimationPreset::parse(anim) {
                        w.add_css_class(preset.css_class());
                    }
                }
                match node {
                    LiveNode::Label(l) => {
                        if let Some(t) = text {
                            l.set_label(t);
                        }
                        if let Some(tn) = tone {
                            for cls in ["dim-label", "accent", "success", "warning", "error"] {
                                l.remove_css_class(cls);
                            }
                            if let Some(tc) = tone_class_from_str(tn) {
                                l.add_css_class(tc);
                            }
                        }
                    }
                    LiveNode::Badge(b) => {
                        if let Some(t) = text {
                            b.set_label(t);
                        }
                        if let Some(tn) = tone {
                            for cls in [
                                "genui-badge-success",
                                "genui-badge-warning",
                                "genui-badge-error",
                                "genui-badge-accent",
                                "genui-badge-muted",
                                "genui-badge-default",
                            ] {
                                b.remove_css_class(cls);
                            }
                            b.add_css_class(badge_tone_class_from_str(tn));
                        }
                    }
                    LiveNode::Progress(p) => {
                        if let Some(v) = value {
                            p.set_fraction(v.clamp(0.0, 1.0));
                        }
                        if let Some(t) = text {
                            p.set_text(Some(t));
                            p.set_show_text(true);
                        }
                    }
                    LiveNode::Row(r) => {
                        if let Some(t) = title {
                            r.set_title(t);
                        }
                        if let Some(s) = subtitle {
                            r.set_subtitle(s);
                        }
                    }
                    LiveNode::Expander(e) => {
                        if let Some(t) = title {
                            e.set_title(t);
                        }
                        if let Some(s) = subtitle {
                            e.set_subtitle(s);
                        }
                        if let Some(ex) = expanded {
                            e.set_expanded(*ex);
                        }
                    }
                    LiveNode::Switch(s) => {
                        if let Some(c) = checked {
                            s.set_active(*c);
                        }
                    }
                    LiveNode::Input(e) => {
                        if let Some(t) = text {
                            e.set_text(t);
                        }
                    }
                    LiveNode::Slider(s) => {
                        if let Some(v) = value {
                            s.set_value(*v);
                        }
                    }
                    LiveNode::Button(b) => {
                        if let Some(t) = text.as_deref().or(title.as_deref()) {
                            if let Some(content) = b.child().and_downcast::<adw::ButtonContent>() {
                                content.set_label(t);
                            } else {
                                b.set_label(t);
                            }
                        }
                        if let Some(ic) = icon.as_deref().filter(|s| !s.is_empty()) {
                            if let Some(content) = b.child().and_downcast::<adw::ButtonContent>() {
                                content.set_icon_name(ic);
                            }
                        }
                    }
                    LiveNode::Generic(_) => {}
                }
            }
            PatchOp::Append { .. } | PatchOp::Replace { .. } | PatchOp::Remove { .. } => {}
        }
    }
}

fn tone_class_from_str(s: &str) -> Option<&'static str> {
    match s.trim().to_ascii_lowercase().as_str() {
        "muted" | "dim" => Some("dim-label"),
        "accent" | "info" => Some("accent"),
        "success" | "ok" | "green" => Some("success"),
        "warning" | "warn" | "amber" => Some("warning"),
        "error" | "danger" | "destructive" | "red" => Some("error"),
        _ => None,
    }
}

fn badge_tone_class_from_str(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "muted" | "dim" => "genui-badge-muted",
        "accent" | "info" => "genui-badge-accent",
        "success" | "ok" | "green" => "genui-badge-success",
        "warning" | "warn" | "amber" => "genui-badge-warning",
        "error" | "danger" | "destructive" | "red" => "genui-badge-error",
        _ => "genui-badge-default",
    }
}

#[derive(Default)]
struct BuildCtx {
    fields: Rc<RefCell<HashMap<String, FieldHandle>>>,
    targets: Rc<RefCell<HashMap<String, gtk4::Widget>>>,
    live: LiveNodes,
}

impl BuildCtx {
    fn snapshot(&self) -> HashMap<String, String> {
        self.fields
            .borrow()
            .iter()
            .map(|(k, h)| (k.clone(), h.value_string()))
            .collect()
    }
}

fn gtk_align(a: Align) -> gtk4::Align {
    match a {
        Align::Fill => gtk4::Align::Fill,
        Align::Start => gtk4::Align::Start,
        Align::Center => gtk4::Align::Center,
        Align::End => gtk4::Align::End,
    }
}

fn apply_common(widget: &impl IsA<gtk4::Widget>, attrs: &CommonAttrs, ctx: &BuildCtx) {
    let w = widget.as_ref();
    for cls in &attrs.classes {
        w.add_css_class(cls);
    }
    if !attrs.visible {
        w.set_visible(false);
    }
    if attrs.expand {
        w.set_hexpand(true);
    }
    if attrs.halign != Align::Fill {
        w.set_halign(gtk_align(attrs.halign));
    }
    if attrs.valign != Align::Fill {
        w.set_valign(gtk_align(attrs.valign));
    }
    if let Some(tip) = &attrs.tooltip {
        w.set_tooltip_text(Some(tip));
    }
    if let Some(anim) = attrs.animate {
        w.add_css_class(anim.css_class());
    }
    if let Some(id) = &attrs.id {
        ctx.targets.borrow_mut().insert(id.clone(), w.clone());
        ctx.live.insert(id.clone(), LiveNode::Generic(w.clone()));
    }
}

fn register_live(attrs: &CommonAttrs, ctx: &BuildCtx, node: LiveNode) {
    if let Some(id) = &attrs.id {
        ctx.live.insert(id.clone(), node);
    }
}

fn tone_class(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Default => None,
        Tone::Muted => Some("dim-label"),
        Tone::Accent => Some("accent"),
        Tone::Success => Some("success"),
        Tone::Warning => Some("warning"),
        Tone::Error => Some("error"),
    }
}

/// Render a parsed `UiDocument` into a root `gtk4::Box` with scoped CSS
/// automatically torn down on destroy.
pub(super) fn render_document(
    doc: &UiDocument,
    lang: ResolvedLang,
    host: &GenUiHost,
) -> (gtk4::Box, Rc<RefCell<Option<ScopedCss>>>) {
    let (root, css, _live) = render_document_live(doc, lang, host);
    (root, css)
}

/// Render a parsed `UiDocument` and also return `LiveNodes` for zero-flicker
/// in-place patch updates.
pub(super) fn render_document_live(
    doc: &UiDocument,
    lang: ResolvedLang,
    host: &GenUiHost,
) -> (gtk4::Box, Rc<RefCell<Option<ScopedCss>>>, LiveNodes) {
    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .css_classes(["genui-root"])
        .build();

    let (scoped, _css_warnings) = ScopedCss::attach(&root, &doc.raw_css);
    let css_holder = Rc::new(RefCell::new(Some(scoped)));
    let css_for_destroy = css_holder.clone();
    root.connect_destroy(move |_| {
        let _ = css_for_destroy.borrow_mut().take();
    });

    let ctx = BuildCtx::default();
    for node in &doc.root {
        root.append(&build_node(node, &ctx, lang, host));
    }

    (root, css_holder, ctx.live)
}

fn build_node(node: &UiNode, ctx: &BuildCtx, lang: ResolvedLang, host: &GenUiHost) -> gtk4::Widget {
    match node {
        UiNode::Box {
            attrs,
            direction,
            gap,
            children,
        } => {
            let orient = match direction {
                Direction::Vertical => gtk4::Orientation::Vertical,
                Direction::Horizontal => gtk4::Orientation::Horizontal,
            };
            let b = gtk4::Box::new(orient, *gap);
            for child in children {
                b.append(&build_node(child, ctx, lang, host));
            }
            apply_common(&b, attrs, ctx);
            b.upcast()
        }
        UiNode::Grid {
            attrs,
            columns,
            row_gap,
            col_gap,
            children,
        } => {
            let g = gtk4::Grid::builder()
                .row_spacing(*row_gap)
                .column_spacing(*col_gap)
                .column_homogeneous(true)
                .build();
            let cols = (*columns).max(1) as i32;
            for (i, child) in children.iter().enumerate() {
                let col = i as i32 % cols;
                let row = i as i32 / cols;
                g.attach(&build_node(child, ctx, lang, host), col, row, 1, 1);
            }
            apply_common(&g, attrs, ctx);
            g.upcast()
        }
        UiNode::Flow {
            attrs,
            gap,
            children,
        } => {
            let f = gtk4::FlowBox::builder()
                .selection_mode(gtk4::SelectionMode::None)
                .row_spacing(*gap as u32)
                .column_spacing(*gap as u32)
                .build();
            for child in children {
                f.insert(&build_node(child, ctx, lang, host), -1);
            }
            apply_common(&f, attrs, ctx);
            f.upcast()
        }
        UiNode::Scroll {
            attrs,
            max_height,
            children,
        } => {
            let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
            for child in children {
                inner.append(&build_node(child, ctx, lang, host));
            }
            let sc = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vscrollbar_policy(gtk4::PolicyType::Automatic)
                .propagate_natural_height(true)
                .child(&inner)
                .build();
            if let Some(mh) = max_height {
                sc.set_max_content_height(*mh);
            }
            apply_common(&sc, attrs, ctx);
            sc.upcast()
        }
        UiNode::Card {
            attrs,
            title,
            subtitle,
            children,
        } => {
            let c = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(8)
                .css_classes(["card", "genui-inner-card"])
                .build();
            if title.is_some() || subtitle.is_some() {
                let head = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                if let Some(t) = title {
                    head.append(
                        &gtk4::Label::builder()
                            .label(t)
                            .xalign(0.0)
                            .css_classes(["heading"])
                            .build(),
                    );
                }
                if let Some(sub) = subtitle {
                    head.append(
                        &gtk4::Label::builder()
                            .label(sub)
                            .xalign(0.0)
                            .wrap(true)
                            .css_classes(["caption", "dim-label"])
                            .build(),
                    );
                }
                c.append(&head);
            }
            for child in children {
                c.append(&build_node(child, ctx, lang, host));
            }
            apply_common(&c, attrs, ctx);
            c.upcast()
        }
        UiNode::Divider { attrs, vertical } => {
            let orient = if *vertical {
                gtk4::Orientation::Vertical
            } else {
                gtk4::Orientation::Horizontal
            };
            let sep = gtk4::Separator::new(orient);
            apply_common(&sep, attrs, ctx);
            sep.upcast()
        }
        UiNode::Group {
            attrs,
            title,
            description,
            children,
        } => {
            let grp = adw::PreferencesGroup::new();
            if let Some(t) = title {
                grp.set_title(t);
            }
            if let Some(d) = description {
                grp.set_description(Some(d));
            }
            for child in children {
                grp.add(&build_node(child, ctx, lang, host));
            }
            apply_common(&grp, attrs, ctx);
            grp.upcast()
        }
        UiNode::Row {
            attrs,
            title,
            subtitle,
            icon,
            children,
        } => {
            let row = adw::ActionRow::builder().title(title.as_str()).build();
            if let Some(sub) = subtitle {
                row.set_subtitle(sub);
            }
            if let Some(ic) = icon {
                row.add_prefix(&gtk4::Image::from_icon_name(ic));
            }
            for child in children {
                let w = build_node(child, ctx, lang, host);
                w.set_valign(gtk4::Align::Center);
                row.add_suffix(&w);
            }
            apply_common(&row, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Row(row.clone()));
            row.upcast()
        }
        UiNode::Expander {
            attrs,
            title,
            subtitle,
            expanded,
            children,
        } => {
            let exp = adw::ExpanderRow::builder()
                .title(title.as_str())
                .expanded(*expanded)
                .build();
            if let Some(sub) = subtitle {
                exp.set_subtitle(sub);
            }
            for child in children {
                let w = build_node(child, ctx, lang, host);
                if w.is::<adw::ActionRow>() {
                    exp.add_row(&w);
                } else {
                    let wrap = adw::ActionRow::new();
                    wrap.set_child(Some(&w));
                    exp.add_row(&wrap);
                }
            }
            apply_common(&exp, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Expander(exp.clone()));
            exp.upcast()
        }
        UiNode::Tabs { attrs, tabs } => {
            let wrapper = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
            let stack = adw::ViewStack::new();
            let switcher = adw::ViewSwitcher::builder()
                .stack(&stack)
                .policy(adw::ViewSwitcherPolicy::Wide)
                .build();
            for (i, tab) in tabs.iter().enumerate() {
                let page_box = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .spacing(8)
                    .margin_top(4)
                    .build();
                for child in &tab.children {
                    page_box.append(&build_node(child, ctx, lang, host));
                }
                let page = stack.add_titled(&page_box, Some(&format!("tab-{i}")), &tab.title);
                if let Some(ic) = &tab.icon {
                    page.set_icon_name(Some(ic));
                }
            }
            wrapper.append(&switcher);
            wrapper.append(&stack);
            apply_common(&wrapper, attrs, ctx);
            wrapper.upcast()
        }
        UiNode::Text {
            attrs,
            text,
            style,
            tone,
            selectable,
        } => {
            let lbl = gtk4::Label::builder()
                .label(text)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .xalign(0.0)
                .selectable(*selectable)
                .build();
            match style {
                TextStyle::Title => lbl.add_css_class("title-2"),
                TextStyle::Heading => lbl.add_css_class("heading"),
                TextStyle::Caption => lbl.add_css_class("caption"),
                TextStyle::Mono => lbl.add_css_class("monospace"),
                TextStyle::Body => {}
            }
            if let Some(tc) = tone_class(*tone) {
                lbl.add_css_class(tc);
            }
            apply_common(&lbl, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Label(lbl.clone()));
            lbl.upcast()
        }
        UiNode::Badge { attrs, text, tone } => {
            let lbl = gtk4::Label::builder()
                .label(text)
                .css_classes(["genui-badge"])
                .valign(gtk4::Align::Center)
                .build();
            let tc = match tone {
                Tone::Success => "genui-badge-success",
                Tone::Warning => "genui-badge-warning",
                Tone::Error => "genui-badge-error",
                Tone::Accent => "genui-badge-accent",
                Tone::Muted => "genui-badge-muted",
                Tone::Default => "genui-badge-default",
            };
            lbl.add_css_class(tc);
            apply_common(&lbl, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Badge(lbl.clone()));
            lbl.upcast()
        }
        UiNode::Icon { attrs, name, size } => {
            let img = gtk4::Image::from_icon_name(name);
            img.set_pixel_size(*size);
            apply_common(&img, attrs, ctx);
            img.upcast()
        }
        UiNode::Svg {
            attrs,
            xml,
            width,
            height,
        } => {
            let widget: gtk4::Widget = match render_svg_rgba(xml, *width, *height, 2) {
                Ok(rendered) => {
                    let bytes = glib::Bytes::from_owned(rendered.rgba);
                    let tex = gdk::MemoryTexture::new(
                        rendered.width as i32,
                        rendered.height as i32,
                        gdk::MemoryFormat::R8g8b8a8Premultiplied,
                        &bytes,
                        (rendered.width * 4) as usize,
                    );
                    let pic = gtk4::Picture::for_paintable(&tex);
                    pic.set_can_shrink(true);
                    pic.set_size_request(*width as i32, *height as i32);
                    pic.upcast()
                }
                Err(err) => {
                    let fallback = gtk4::Image::from_icon_name("image-missing-symbolic");
                    fallback.set_pixel_size((*width).min(*height).clamp(16, 48) as i32);
                    fallback.set_tooltip_text(Some(&err));
                    fallback.upcast()
                }
            };
            apply_common(&widget, attrs, ctx);
            widget
        }
        UiNode::Progress { attrs, value, text } => {
            let bar = gtk4::ProgressBar::builder().fraction(*value).build();
            if let Some(t) = text {
                bar.set_text(Some(t));
                bar.set_show_text(true);
            }
            apply_common(&bar, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Progress(bar.clone()));
            bar.upcast()
        }
        UiNode::Input {
            attrs,
            name,
            value,
            placeholder,
        } => {
            let entry = gtk4::Entry::builder().text(value).hexpand(true).build();
            if let Some(ph) = placeholder {
                entry.set_placeholder_text(Some(ph));
            }
            if !name.is_empty() {
                ctx.fields
                    .borrow_mut()
                    .insert(name.clone(), FieldHandle::Entry(entry.clone()));
            }
            apply_common(&entry, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Input(entry.clone()));
            entry.upcast()
        }
        UiNode::Textarea {
            attrs,
            name,
            value,
            placeholder: _,
            rows,
        } => {
            let view = gtk4::TextView::builder()
                .wrap_mode(gtk4::WrapMode::WordChar)
                .top_margin(8)
                .bottom_margin(8)
                .left_margin(10)
                .right_margin(10)
                .build();
            let buf = view.buffer();
            buf.set_text(value);
            if !name.is_empty() {
                ctx.fields
                    .borrow_mut()
                    .insert(name.clone(), FieldHandle::Text(buf));
            }
            let sc = gtk4::ScrolledWindow::builder()
                .height_request((*rows * 20).clamp(48, 320))
                .child(&view)
                .css_classes(["card"])
                .build();
            apply_common(&sc, attrs, ctx);
            sc.upcast()
        }
        UiNode::Switch {
            attrs,
            name,
            checked,
        } => {
            let sw = gtk4::Switch::builder()
                .active(*checked)
                .valign(gtk4::Align::Center)
                .build();
            if !name.is_empty() {
                ctx.fields
                    .borrow_mut()
                    .insert(name.clone(), FieldHandle::Switch(sw.clone()));
            }
            apply_common(&sw, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Switch(sw.clone()));
            sw.upcast()
        }
        UiNode::Select {
            attrs,
            name,
            selected,
            options,
        } => {
            let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
            let values: Vec<String> = options.iter().map(|o| o.value.clone()).collect();
            let dd = gtk4::DropDown::from_strings(&labels);
            if !options.is_empty() {
                dd.set_selected((*selected).min(options.len() - 1) as u32);
            }
            if !name.is_empty() {
                ctx.fields
                    .borrow_mut()
                    .insert(name.clone(), FieldHandle::Select(dd.clone(), values));
            }
            apply_common(&dd, attrs, ctx);
            dd.upcast()
        }
        UiNode::Slider {
            attrs,
            name,
            min,
            max,
            value,
            step,
        } => {
            let adj = gtk4::Adjustment::new(*value, *min, *max, *step, *step * 2.0, 0.0);
            let scale = gtk4::Scale::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .adjustment(&adj)
                .draw_value(true)
                .hexpand(true)
                .width_request(140)
                .build();
            if !name.is_empty() {
                ctx.fields
                    .borrow_mut()
                    .insert(name.clone(), FieldHandle::Slider(scale.clone()));
            }
            apply_common(&scale, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Slider(scale.clone()));
            scale.upcast()
        }
        UiNode::Chart(spec) => {
            let w = build_chart(spec);
            apply_common(&w, &spec.attrs, ctx);
            w.upcast()
        }
        UiNode::Button {
            attrs,
            label,
            icon,
            style,
            action,
        } => {
            let btn = gtk4::Button::new();
            let effective_icon = match action {
                ActionSpec::Send { .. } => Some("mail-send-symbolic"),
                _ => icon.as_deref(),
            };
            if let Some(ic) = effective_icon {
                let content = adw::ButtonContent::builder()
                    .icon_name(ic)
                    .label(label)
                    .build();
                btn.set_child(Some(&content));
            } else {
                btn.set_label(label);
            }

            match style {
                ButtonStyle::Suggested => btn.add_css_class("suggested-action"),
                ButtonStyle::Destructive => btn.add_css_class("destructive-action"),
                ButtonStyle::Flat => btn.add_css_class("flat"),
                ButtonStyle::Pill => btn.add_css_class("pill"),
                ButtonStyle::Default => {}
            }

            match action {
                ActionSpec::Copy { payload } => {
                    let fields = ctx.fields.clone();
                    let payload = payload.clone();
                    btn.connect_clicked(move |b| {
                        let vals: HashMap<String, String> = fields
                            .borrow()
                            .iter()
                            .map(|(k, h)| (k.clone(), h.value_string()))
                            .collect();
                        let text = interpolate_payload(&payload, &vals);
                        b.clipboard().set_text(&text);
                    });
                }
                ActionSpec::Toggle { target_id } => {
                    let targets = ctx.targets.clone();
                    let target_id = target_id.clone();
                    btn.connect_clicked(move |_| {
                        if let Some(w) = targets.borrow().get(&target_id) {
                            w.set_visible(!w.is_visible());
                        }
                    });
                }
                ActionSpec::Draft { payload } => {
                    let fields = ctx.fields.clone();
                    let payload = payload.clone();
                    let on_draft = host.on_draft.clone();
                    btn.connect_clicked(move |_| {
                        let vals: HashMap<String, String> = fields
                            .borrow()
                            .iter()
                            .map(|(k, h)| (k.clone(), h.value_string()))
                            .collect();
                        let text = interpolate_payload(&payload, &vals);
                        on_draft(text);
                    });
                }
                ActionSpec::Send { payload } => {
                    // Always preview exact outgoing text in tooltip on hover and initial render.
                    let prefix = lang.t("Отправить в чат:", "Send to chat:", "An Chat senden:");
                    let init_vals = ctx.snapshot();
                    let init_text = interpolate_payload(payload, &init_vals);
                    btn.set_tooltip_text(Some(&format!("{prefix} {init_text}")));

                    let fields_tip = ctx.fields.clone();
                    let payload_tip = payload.clone();
                    let btn_weak = btn.downgrade();
                    let motion = gtk4::EventControllerMotion::new();
                    motion.connect_enter(move |_, _, _| {
                        if let Some(b) = btn_weak.upgrade() {
                            let vals: HashMap<String, String> = fields_tip
                                .borrow()
                                .iter()
                                .map(|(k, h)| (k.clone(), h.value_string()))
                                .collect();
                            let text = interpolate_payload(&payload_tip, &vals);
                            b.set_tooltip_text(Some(&format!("{prefix} {text}")));
                        }
                    });
                    btn.add_controller(motion);

                    let fields = ctx.fields.clone();
                    let payload = payload.clone();
                    let on_send = host.on_send.clone();
                    btn.connect_clicked(move |_| {
                        let vals: HashMap<String, String> = fields
                            .borrow()
                            .iter()
                            .map(|(k, h)| (k.clone(), h.value_string()))
                            .collect();
                        let text = interpolate_payload(&payload, &vals);
                        on_send(text);
                    });
                }
                ActionSpec::None => {}
            }

            apply_common(&btn, attrs, ctx);
            register_live(attrs, ctx, LiveNode::Button(btn.clone()));
            btn.upcast()
        }
    }
}
