//! Parser, validator, and payload interpolator for `caduceus-ui` markup.

use super::ast::{
    ActionSpec, Align, AnimationPreset, ButtonStyle, ChartKind, ChartSeries, ChartSpec,
    CommonAttrs, Direction, SelectOption, TabItem, TextStyle, Tone, UiDocument, UiMeta, UiNode,
    UiPlacement,
};
use super::css::sanitize_and_scope;
use super::svg::validate_svg_xml;
use super::{
    MAX_CHART_COUNT, MAX_CHART_POINTS, MAX_CSS_BYTES, MAX_DEPTH, MAX_NODES, MAX_SOURCE_BYTES,
    MAX_SVG_COUNT, MAX_SVG_DIM,
};
use roxmltree::Node;
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone)]
pub struct ParseError {
    pub message: String,
    pub line: Option<usize>,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "Line {}: {}", line, self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for ParseError {}

#[derive(Debug, Clone)]
pub struct ValidationReport {
    pub ok: bool,
    pub title: Option<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

pub fn validate(source: &str) -> ValidationReport {
    match parse_document(source) {
        Ok(doc) => ValidationReport {
            ok: true,
            title: (!doc.meta.title.is_empty()).then_some(doc.meta.title),
            warnings: doc.warnings,
            errors: Vec::new(),
        },
        Err(err) => ValidationReport {
            ok: false,
            title: None,
            warnings: Vec::new(),
            errors: vec![err.to_string()],
        },
    }
}

struct ParserCtx<'a> {
    source: &'a str,
    node_count: usize,
    svg_count: usize,
    chart_count: usize,
    warnings: Vec<String>,
}

impl<'a> ParserCtx<'a> {
    fn err(&self, node: Node<'_, '_>, msg: impl Into<String>) -> ParseError {
        let pos = self
            .source
            .get(..node.range().start)
            .map(|prefix| prefix.bytes().filter(|&b| b == b'\n').count() + 1);
        ParseError {
            message: msg.into(),
            line: pos,
        }
    }

    fn count_node(&mut self, node: Node<'_, '_>) -> Result<(), ParseError> {
        self.node_count += 1;
        if self.node_count > MAX_NODES {
            return Err(self.err(
                node,
                format!("Document exceeds maximum node count ({MAX_NODES})."),
            ));
        }
        Ok(())
    }
}

fn is_valid_icon_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn parse_align(val: Option<&str>) -> Align {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("start") | Some("left") | Some("top") => Align::Start,
        Some("center") | Some("middle") => Align::Center,
        Some("end") | Some("right") | Some("bottom") => Align::End,
        _ => Align::Fill,
    }
}

fn parse_direction(val: Option<&str>) -> Direction {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("horizontal") | Some("row") | Some("h") => Direction::Horizontal,
        _ => Direction::Vertical,
    }
}

fn parse_bool(val: Option<&str>, default: bool) -> bool {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("true") | Some("1") | Some("yes") => true,
        Some("false") | Some("0") | Some("no") => false,
        _ => default,
    }
}

fn parse_i32(val: Option<&str>, default: i32, min: i32, max: i32) -> i32 {
    val.and_then(|s| s.trim().parse::<i32>().ok())
        .map(|n| n.clamp(min, max))
        .unwrap_or(default)
}

fn parse_f64(val: Option<&str>, default: f64) -> f64 {
    val.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(default)
}

fn parse_text_style(val: Option<&str>) -> TextStyle {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("title") | Some("h1") => TextStyle::Title,
        Some("heading") | Some("h2") | Some("h3") => TextStyle::Heading,
        Some("caption") | Some("small") => TextStyle::Caption,
        Some("mono") | Some("code") => TextStyle::Mono,
        _ => TextStyle::Body,
    }
}

fn parse_tone(val: Option<&str>) -> Tone {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("muted") | Some("dim") => Tone::Muted,
        Some("accent") | Some("info") => Tone::Accent,
        Some("success") | Some("ok") | Some("green") => Tone::Success,
        Some("warning") | Some("warn") | Some("amber") => Tone::Warning,
        Some("error") | Some("danger") | Some("destructive") | Some("red") => Tone::Error,
        _ => Tone::Default,
    }
}

fn parse_button_style(val: Option<&str>) -> ButtonStyle {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("suggested") | Some("primary") => ButtonStyle::Suggested,
        Some("destructive") | Some("danger") => ButtonStyle::Destructive,
        Some("flat") | Some("ghost") => ButtonStyle::Flat,
        Some("pill") => ButtonStyle::Pill,
        _ => ButtonStyle::Default,
    }
}

fn parse_common_attrs(node: Node<'_, '_>) -> CommonAttrs {
    let classes = node
        .attribute("class")
        .map(|raw| {
            raw.split_whitespace()
                .filter(|c| {
                    !c.is_empty()
                        && c.len() <= 64
                        && c.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                })
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let halign = parse_align(node.attribute("halign").or_else(|| node.attribute("align")));
    let valign = parse_align(node.attribute("valign"));

    CommonAttrs {
        id: node
            .attribute("id")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        classes,
        visible: parse_bool(node.attribute("visible"), true),
        expand: parse_bool(node.attribute("expand"), false),
        halign,
        valign,
        tooltip: node
            .attribute("tooltip")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        animate: node.attribute("animate").and_then(AnimationPreset::parse),
    }
}

pub(super) fn is_valid_icon(name: &str) -> bool {
    is_valid_icon_name(name)
}

pub(super) fn is_valid_class_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn parse_tone_opt(val: &str) -> Tone {
    parse_tone(Some(val))
}

/// Parse an XML snippet of one or more `caduceus-ui` nodes through the same
/// allowlist, XXE guard, and depth/node budgets as full documents.
pub fn parse_fragment(markup: &str) -> Result<Vec<UiNode>, ParseError> {
    let wrapped = format!("<ui>{markup}</ui>");
    let doc = parse_document(&wrapped)?;
    Ok(doc.root)
}

/// Count all nodes in a `UiNode` forest (for post-patch budget checks).
pub fn count_nodes(nodes: &[UiNode]) -> usize {
    nodes.iter().map(count_node).sum()
}

fn count_node(node: &UiNode) -> usize {
    let inner = match node {
        UiNode::Box { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Flow { children, .. }
        | UiNode::Scroll { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Group { children, .. }
        | UiNode::Row { children, .. }
        | UiNode::Expander { children, .. } => count_nodes(children),
        UiNode::Tabs { tabs, .. } => tabs.iter().map(|t| 1 + count_nodes(&t.children)).sum(),
        UiNode::Select { options, .. } => options.len(),
        UiNode::Chart(spec) => spec.series.len(),
        _ => 0,
    };
    1 + inner
}

/// Compute maximum nesting depth of a `UiNode` forest (root children start at 1).
pub fn max_depth(nodes: &[UiNode]) -> usize {
    nodes.iter().map(|n| node_depth(n, 1)).max().unwrap_or(0)
}

fn node_depth(node: &UiNode, d: usize) -> usize {
    match node {
        UiNode::Box { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Flow { children, .. }
        | UiNode::Scroll { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Group { children, .. }
        | UiNode::Row { children, .. }
        | UiNode::Expander { children, .. } => children
            .iter()
            .map(|c| node_depth(c, d + 1))
            .max()
            .unwrap_or(d),
        UiNode::Tabs { tabs, .. } => tabs
            .iter()
            .flat_map(|t| t.children.iter())
            .map(|c| node_depth(c, d + 2))
            .max()
            .unwrap_or(d + 1),
        _ => d,
    }
}

fn collect_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for child in node.descendants() {
        if child.is_text() {
            if let Some(t) = child.text() {
                out.push_str(t);
            }
        }
    }
    out.trim().to_string()
}

pub fn parse_document(source: &str) -> Result<UiDocument, ParseError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(ParseError {
            message: format!(
                "Document exceeds maximum size ({} > {MAX_SOURCE_BYTES} bytes).",
                source.len()
            ),
            line: None,
        });
    }
    let lower = source.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err(ParseError {
            message: "DOCTYPE and ENTITY declarations are forbidden in caduceus-ui.".to_string(),
            line: None,
        });
    }

    let doc = roxmltree::Document::parse(source).map_err(|e| ParseError {
        message: format!("XML parse error: {e}"),
        line: Some(e.pos().row as usize),
    })?;

    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("ui") {
        return Err(ParseError {
            message: format!(
                "Root element must be <ui>, got <{}>.",
                root.tag_name().name()
            ),
            line: None,
        });
    }

    let placement = match root
        .attribute("placement")
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("dock") | Some("composer") | Some("pinned") => UiPlacement::Dock,
        _ if parse_bool(root.attribute("dock"), false) => UiPlacement::Dock,
        _ => UiPlacement::Inline,
    };

    let meta = UiMeta {
        id: root
            .attribute("id")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(64).collect()),
        title: root
            .attribute("title")
            .map(str::trim)
            .unwrap_or("")
            .chars()
            .take(120)
            .collect(),
        subtitle: root
            .attribute("subtitle")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(200).collect()),
        width: root
            .attribute("width")
            .and_then(|s| s.trim().parse::<i32>().ok())
            .map(|w| w.clamp(220, 1200)),
        height: root
            .attribute("height")
            .and_then(|s| s.trim().parse::<i32>().ok())
            .map(|h| h.clamp(120, 1000)),
        placement,
    };

    let mut ctx = ParserCtx {
        source,
        node_count: 0,
        svg_count: 0,
        chart_count: 0,
        warnings: Vec::new(),
    };
    let mut raw_css = String::new();
    let mut children = Vec::new();

    for child in root.children().filter(|n| n.is_element()) {
        if child.tag_name().name().eq_ignore_ascii_case("style") {
            let css_text = collect_text(child);
            if raw_css.len() + css_text.len() > MAX_CSS_BYTES {
                return Err(ctx.err(
                    child,
                    format!("Combined <style> blocks exceed {MAX_CSS_BYTES} bytes."),
                ));
            }
            if !raw_css.is_empty() {
                raw_css.push('\n');
            }
            raw_css.push_str(&css_text);
        } else {
            children.push(parse_node(&mut ctx, child, 1)?);
        }
    }

    if !raw_css.is_empty() {
        let report = sanitize_and_scope(&raw_css, "genui-validate").map_err(|e| ParseError {
            message: e.message,
            line: None,
        })?;
        ctx.warnings.extend(report.warnings);
    }

    Ok(UiDocument {
        meta,
        raw_css,
        warnings: ctx.warnings,
        root: children,
    })
}

fn parse_children(
    ctx: &mut ParserCtx<'_>,
    parent: Node<'_, '_>,
    depth: usize,
) -> Result<Vec<UiNode>, ParseError> {
    let mut out = Vec::new();
    for child in parent.children().filter(|n| n.is_element()) {
        out.push(parse_node(ctx, child, depth + 1)?);
    }
    Ok(out)
}

fn parse_node(
    ctx: &mut ParserCtx<'_>,
    node: Node<'_, '_>,
    depth: usize,
) -> Result<UiNode, ParseError> {
    if depth > MAX_DEPTH {
        return Err(ctx.err(
            node,
            format!("Maximum nesting depth ({MAX_DEPTH}) exceeded."),
        ));
    }
    ctx.count_node(node)?;

    let tag = node.tag_name().name().to_ascii_lowercase();
    let attrs = parse_common_attrs(node);

    match tag.as_str() {
        "box" => {
            let direction = parse_direction(node.attribute("direction"));
            let gap = parse_i32(node.attribute("gap"), 8, 0, 64);
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Box {
                attrs,
                direction,
                gap,
                children,
            })
        }
        "grid" => {
            let columns = parse_i32(node.attribute("columns"), 2, 1, 12) as u32;
            let row_gap = parse_i32(
                node.attribute("row-gap").or_else(|| node.attribute("gap")),
                8,
                0,
                64,
            );
            let col_gap = parse_i32(
                node.attribute("col-gap").or_else(|| node.attribute("gap")),
                8,
                0,
                64,
            );
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Grid {
                attrs,
                columns,
                row_gap,
                col_gap,
                children,
            })
        }
        "flow" => {
            let gap = parse_i32(node.attribute("gap"), 8, 0, 48);
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Flow {
                attrs,
                gap,
                children,
            })
        }
        "scroll" => {
            let max_height = node
                .attribute("max-height")
                .or_else(|| node.attribute("height"))
                .and_then(|s| s.trim().parse::<i32>().ok())
                .map(|h| h.clamp(60, 800));
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Scroll {
                attrs,
                max_height,
                children,
            })
        }
        "card" => {
            let title = node
                .attribute("title")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let subtitle = node
                .attribute("subtitle")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Card {
                attrs,
                title,
                subtitle,
                children,
            })
        }
        "divider" => {
            let vertical = node
                .attribute("direction")
                .is_some_and(|d| d.trim().eq_ignore_ascii_case("vertical"));
            Ok(UiNode::Divider { attrs, vertical })
        }
        "group" => {
            let title = node
                .attribute("title")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let description = node
                .attribute("description")
                .or_else(|| node.attribute("subtitle"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Group {
                attrs,
                title,
                description,
                children,
            })
        }
        "row" => {
            let title = node.attribute("title").unwrap_or("").trim().to_string();
            let subtitle = node
                .attribute("subtitle")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let icon = node
                .attribute("icon")
                .map(str::trim)
                .filter(|s| is_valid_icon_name(s))
                .map(str::to_string);
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Row {
                attrs,
                title,
                subtitle,
                icon,
                children,
            })
        }
        "expander" => {
            let title = node.attribute("title").unwrap_or("").trim().to_string();
            let subtitle = node
                .attribute("subtitle")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let expanded = parse_bool(node.attribute("expanded"), false);
            let children = parse_children(ctx, node, depth)?;
            Ok(UiNode::Expander {
                attrs,
                title,
                subtitle,
                expanded,
                children,
            })
        }
        "tabs" => {
            let mut tabs = Vec::new();
            for child in node.children().filter(|n| n.is_element()) {
                if !child.tag_name().name().eq_ignore_ascii_case("tab") {
                    return Err(ctx.err(
                        child,
                        format!(
                            "<tabs> may only contain <tab> elements, got <{}>.",
                            child.tag_name().name()
                        ),
                    ));
                }
                ctx.count_node(child)?;
                let title = child
                    .attribute("title")
                    .or_else(|| child.attribute("label"))
                    .unwrap_or("Tab")
                    .trim()
                    .to_string();
                let icon = child
                    .attribute("icon")
                    .map(str::trim)
                    .filter(|s| is_valid_icon_name(s))
                    .map(str::to_string);
                let tab_children = parse_children(ctx, child, depth + 1)?;
                tabs.push(TabItem {
                    title,
                    icon,
                    children: tab_children,
                });
            }
            Ok(UiNode::Tabs { attrs, tabs })
        }
        "text" | "label" => {
            let text = {
                let inner = collect_text(node);
                if inner.is_empty() {
                    node.attribute("text").unwrap_or("").trim().to_string()
                } else {
                    inner
                }
            };
            let style = parse_text_style(node.attribute("style"));
            let tone = parse_tone(node.attribute("tone"));
            let selectable = parse_bool(node.attribute("selectable"), true);
            Ok(UiNode::Text {
                attrs,
                text,
                style,
                tone,
                selectable,
            })
        }
        "badge" => {
            let text = collect_text(node);
            let tone = parse_tone(node.attribute("tone"));
            Ok(UiNode::Badge { attrs, text, tone })
        }
        "icon" => {
            let name = node.attribute("name").unwrap_or("").trim().to_string();
            if !is_valid_icon_name(&name) {
                return Err(ctx.err(node, format!("Invalid icon name '{name}'.")));
            }
            let size = parse_i32(node.attribute("size"), 16, 8, 128);
            Ok(UiNode::Icon { attrs, name, size })
        }
        "svg" => {
            ctx.svg_count += 1;
            if ctx.svg_count > MAX_SVG_COUNT {
                return Err(ctx.err(
                    node,
                    format!("Document exceeds maximum <svg> count ({MAX_SVG_COUNT})."),
                ));
            }
            let xml = ctx
                .source
                .get(node.range())
                .ok_or_else(|| ctx.err(node, "Failed to slice inline <svg> source."))?
                .to_string();
            validate_svg_xml(&xml).map_err(|msg| ctx.err(node, msg))?;
            let width = parse_i32(node.attribute("width"), 32, 8, MAX_SVG_DIM as i32) as u32;
            let height = parse_i32(
                node.attribute("height"),
                width as i32,
                8,
                MAX_SVG_DIM as i32,
            ) as u32;
            Ok(UiNode::Svg {
                attrs,
                xml,
                width,
                height,
            })
        }
        "progress" => {
            let value = parse_f64(node.attribute("value"), 0.0).clamp(0.0, 1.0);
            let text = node
                .attribute("text")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Ok(UiNode::Progress { attrs, value, text })
        }
        "input" => {
            let name = node.attribute("name").unwrap_or("").trim().to_string();
            let value = node.attribute("value").unwrap_or("").to_string();
            let placeholder = node
                .attribute("placeholder")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Ok(UiNode::Input {
                attrs,
                name,
                value,
                placeholder,
            })
        }
        "textarea" => {
            let name = node.attribute("name").unwrap_or("").trim().to_string();
            let value = collect_text(node);
            let placeholder = node
                .attribute("placeholder")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let rows = parse_i32(node.attribute("rows"), 4, 2, 20);
            Ok(UiNode::Textarea {
                attrs,
                name,
                value,
                placeholder,
                rows,
            })
        }
        "switch" => {
            let name = node.attribute("name").unwrap_or("").trim().to_string();
            let checked = parse_bool(node.attribute("checked"), false);
            Ok(UiNode::Switch {
                attrs,
                name,
                checked,
            })
        }
        "select" => {
            let name = node.attribute("name").unwrap_or("").trim().to_string();
            let mut options = Vec::new();
            let mut selected = 0usize;
            for child in node.children().filter(|n| n.is_element()) {
                if !child.tag_name().name().eq_ignore_ascii_case("option") {
                    return Err(ctx.err(
                        child,
                        format!(
                            "<select> may only contain <option> elements, got <{}>.",
                            child.tag_name().name()
                        ),
                    ));
                }
                ctx.count_node(child)?;
                let label = collect_text(child);
                let value = child
                    .attribute("value")
                    .map(str::to_string)
                    .unwrap_or_else(|| label.clone());
                if parse_bool(child.attribute("selected"), false) {
                    selected = options.len();
                }
                options.push(SelectOption { value, label });
            }
            Ok(UiNode::Select {
                attrs,
                name,
                selected,
                options,
            })
        }
        "slider" => {
            let name = node.attribute("name").unwrap_or("").trim().to_string();
            let min = parse_f64(node.attribute("min"), 0.0);
            let max = parse_f64(node.attribute("max"), 100.0).max(min + 0.001);
            let step = parse_f64(node.attribute("step"), 1.0).max(0.001);
            let value = parse_f64(node.attribute("value"), min).clamp(min, max);
            Ok(UiNode::Slider {
                attrs,
                name,
                min,
                max,
                value,
                step,
            })
        }
        "chart" => {
            ctx.chart_count += 1;
            if ctx.chart_count > MAX_CHART_COUNT {
                return Err(ctx.err(
                    node,
                    format!("Document exceeds maximum <chart> count ({MAX_CHART_COUNT})."),
                ));
            }
            let kind = match node
                .attribute("type")
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("line") => ChartKind::Line,
                Some("donut") | Some("pie") => ChartKind::Donut,
                Some("sparkline") | Some("spark") => ChartKind::Sparkline,
                _ => ChartKind::Bar,
            };
            let title = node
                .attribute("title")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let height = parse_i32(node.attribute("height"), 180, 48, 480);
            let mut series = Vec::new();
            for child in node.children().filter(|n| n.is_element()) {
                if !child.tag_name().name().eq_ignore_ascii_case("series") {
                    return Err(ctx.err(
                        child,
                        format!(
                            "<chart> may only contain <series> elements, got <{}>.",
                            child.tag_name().name()
                        ),
                    ));
                }
                ctx.count_node(child)?;
                let name = child.attribute("name").unwrap_or("").trim().to_string();
                let color = child
                    .attribute("color")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let values: Vec<f64> = child
                    .attribute("values")
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|v| v.trim().parse::<f64>().ok())
                    .filter(|n| n.is_finite())
                    .collect();
                if values.len() > MAX_CHART_POINTS {
                    return Err(ctx.err(
                        child,
                        format!(
                            "Chart series exceeds maximum points ({} > {MAX_CHART_POINTS}).",
                            values.len()
                        ),
                    ));
                }
                let labels: Vec<String> = child
                    .attribute("labels")
                    .map(|l| l.split(',').map(|s| s.trim().to_string()).collect())
                    .unwrap_or_default();
                series.push(ChartSeries {
                    name,
                    color,
                    values,
                    labels,
                });
            }
            Ok(UiNode::Chart(ChartSpec {
                attrs,
                kind,
                title,
                height,
                series,
            }))
        }
        "button" => {
            let label = node
                .attribute("label")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| collect_text(node));
            let icon = node
                .attribute("icon")
                .map(str::trim)
                .filter(|s| is_valid_icon_name(s))
                .map(str::to_string);
            let style = parse_button_style(node.attribute("style"));
            let action_kind = node
                .attribute("action")
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let payload = node.attribute("payload").unwrap_or("").to_string();
            let action = match action_kind.as_str() {
                "copy" => ActionSpec::Copy { payload },
                "toggle" => ActionSpec::Toggle {
                    target_id: node
                        .attribute("target")
                        .unwrap_or(&payload)
                        .trim()
                        .to_string(),
                },
                "draft" => ActionSpec::Draft { payload },
                "send" => ActionSpec::Send { payload },
                "" => ActionSpec::None,
                other => {
                    return Err(ctx.err(
                        node,
                        format!(
                            "Unknown button action '{other}'. Allowed: copy, toggle, draft, send."
                        ),
                    ));
                }
            };
            Ok(UiNode::Button {
                attrs,
                label,
                icon,
                style,
                action,
            })
        }
        other => Err(ctx.err(
            node,
            format!("Disallowed or unknown tag <{other}> in caduceus-ui."),
        )),
    }
}

/// Replace `{{field_name}}` placeholders in a single non-recursive pass.
pub fn interpolate_payload(template: &str, values: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        let Some(close) = after_open.find("}}") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let key = after_open[..close].trim();
        if let Some(val) = values.get(key) {
            out.push_str(val);
        }
        rest = &after_open[close + 2..];
    }
    out.push_str(rest);
    out
}
