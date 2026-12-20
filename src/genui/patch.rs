//! Safe incremental AST patch engine for `caduceus-ui` (`patch_ui` &
//! ```` ```caduceus-ui-patch ```` blocks).
//!
//! Allows agents to update task statuses, progress bars, badges, rows, or
//! lists without re-sending the entire `<ui>` document. Every fragment is
//! validated through `parser::parse_fragment`, and post-patch node/depth
//! budgets are strictly re-verified.

use super::ast::{AnimationPreset, CommonAttrs, UiDocument, UiNode};
use super::parser::{
    count_nodes, is_valid_class_name, is_valid_icon, max_depth, parse_fragment, parse_tone_opt,
};
use super::{MAX_DEPTH, MAX_NODES};
use serde::Deserialize;

pub const MAX_PATCH_OPS: usize = 64;

#[derive(Debug, Clone, Deserialize)]
pub struct UiPatch {
    #[serde(default)]
    pub id: Option<String>,
    pub ops: Vec<PatchOp>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PatchOp {
    SetText {
        target: String,
        text: String,
    },
    SetAttrs {
        target: String,
        #[serde(default)]
        value: Option<f64>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        subtitle: Option<String>,
        #[serde(default)]
        tone: Option<String>,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        checked: Option<bool>,
        #[serde(default)]
        expanded: Option<bool>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        add_class: Option<String>,
        #[serde(default)]
        remove_class: Option<String>,
        #[serde(default)]
        animate: Option<String>,
    },
    Append {
        target: String,
        markup: String,
    },
    Replace {
        target: String,
        markup: String,
    },
    Remove {
        target: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct PatchOutcome {
    pub structural_change: bool,
    pub applied_ops: usize,
}

/// Parse and strictly validate a JSON patch payload.
pub fn parse_patch_json(raw: &str) -> Result<UiPatch, String> {
    let patch: UiPatch =
        serde_json::from_str(raw.trim()).map_err(|e| format!("Invalid patch JSON: {e}"))?;
    validate_patch(&patch)?;
    Ok(patch)
}

/// Validate every operation inside a `UiPatch` before emitting or applying it.
pub fn validate_patch(patch: &UiPatch) -> Result<(), String> {
    if patch.ops.is_empty() {
        return Err("Patch must contain at least one op.".to_string());
    }
    if patch.ops.len() > MAX_PATCH_OPS {
        return Err(format!(
            "Patch exceeds maximum op count ({} > {MAX_PATCH_OPS}).",
            patch.ops.len()
        ));
    }
    for (i, op) in patch.ops.iter().enumerate() {
        match op {
            PatchOp::SetText { target, .. } | PatchOp::Remove { target } => {
                if target.trim().is_empty() {
                    return Err(format!("Op #{i}: missing non-empty 'target'."));
                }
            }
            PatchOp::SetAttrs {
                target,
                value,
                icon,
                add_class,
                remove_class,
                animate,
                ..
            } => {
                if target.trim().is_empty() {
                    return Err(format!("Op #{i}: missing non-empty 'target'."));
                }
                if let Some(v) = value {
                    if !v.is_finite() {
                        return Err(format!("Op #{i}: 'value' must be finite."));
                    }
                }
                if let Some(ic) = icon.as_deref().filter(|s| !s.is_empty()) {
                    if !is_valid_icon(ic) {
                        return Err(format!("Op #{i}: invalid icon name '{ic}'."));
                    }
                }
                for cls in [add_class.as_deref(), remove_class.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if !cls.is_empty() && !is_valid_class_name(cls) {
                        return Err(format!("Op #{i}: invalid CSS class name '{cls}'."));
                    }
                }
                if let Some(anim) = animate.as_deref().filter(|s| !s.is_empty()) {
                    if anim != "none" && AnimationPreset::parse(anim).is_none() {
                        return Err(format!("Op #{i}: unknown animation preset '{anim}'."));
                    }
                }
            }
            PatchOp::Append { target, markup } | PatchOp::Replace { target, markup } => {
                if target.trim().is_empty() {
                    return Err(format!("Op #{i}: missing non-empty 'target'."));
                }
                parse_fragment(markup).map_err(|e| format!("Op #{i}: {e}"))?;
            }
        }
    }
    Ok(())
}

/// Apply a validated `UiPatch` to a `UiDocument`, enforcing node and depth budgets.
pub fn apply_patch(doc: &mut UiDocument, patch: &UiPatch) -> Result<PatchOutcome, String> {
    validate_patch(patch)?;
    let mut outcome = PatchOutcome::default();

    for op in &patch.ops {
        let changed = match op {
            PatchOp::SetText { target, text } => set_text_in(&mut doc.root, target, text),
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
            } => set_attrs_in(
                &mut doc.root,
                target,
                &AttrPatch {
                    value: *value,
                    text: text.as_deref(),
                    title: title.as_deref(),
                    subtitle: subtitle.as_deref(),
                    tone: tone.as_deref(),
                    visible: *visible,
                    checked: *checked,
                    expanded: *expanded,
                    icon: icon.as_deref(),
                    add_class: add_class.as_deref(),
                    remove_class: remove_class.as_deref(),
                    animate: animate.as_deref(),
                },
            ),
            PatchOp::Append { target, markup } => {
                let nodes = parse_fragment(markup).map_err(|e| e.to_string())?;
                if append_in(&mut doc.root, target, nodes) {
                    outcome.structural_change = true;
                    true
                } else {
                    false
                }
            }
            PatchOp::Replace { target, markup } => {
                let nodes = parse_fragment(markup).map_err(|e| e.to_string())?;
                if replace_in(&mut doc.root, target, nodes) {
                    outcome.structural_change = true;
                    true
                } else {
                    false
                }
            }
            PatchOp::Remove { target } => {
                if remove_in(&mut doc.root, target) {
                    outcome.structural_change = true;
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            outcome.applied_ops += 1;
        }
    }

    if count_nodes(&doc.root) > MAX_NODES {
        return Err(format!(
            "Patch would exceed maximum node count ({MAX_NODES})."
        ));
    }
    if max_depth(&doc.root) > MAX_DEPTH {
        return Err(format!(
            "Patch would exceed maximum nesting depth ({MAX_DEPTH})."
        ));
    }

    Ok(outcome)
}

struct AttrPatch<'a> {
    value: Option<f64>,
    text: Option<&'a str>,
    title: Option<&'a str>,
    subtitle: Option<&'a str>,
    tone: Option<&'a str>,
    visible: Option<bool>,
    checked: Option<bool>,
    expanded: Option<bool>,
    icon: Option<&'a str>,
    add_class: Option<&'a str>,
    remove_class: Option<&'a str>,
    animate: Option<&'a str>,
}

fn common_mut(node: &mut UiNode) -> &mut CommonAttrs {
    match node {
        UiNode::Box { attrs, .. }
        | UiNode::Grid { attrs, .. }
        | UiNode::Flow { attrs, .. }
        | UiNode::Scroll { attrs, .. }
        | UiNode::Card { attrs, .. }
        | UiNode::Divider { attrs, .. }
        | UiNode::Group { attrs, .. }
        | UiNode::Row { attrs, .. }
        | UiNode::Expander { attrs, .. }
        | UiNode::Tabs { attrs, .. }
        | UiNode::Text { attrs, .. }
        | UiNode::Badge { attrs, .. }
        | UiNode::Icon { attrs, .. }
        | UiNode::Svg { attrs, .. }
        | UiNode::Progress { attrs, .. }
        | UiNode::Input { attrs, .. }
        | UiNode::Textarea { attrs, .. }
        | UiNode::Switch { attrs, .. }
        | UiNode::Select { attrs, .. }
        | UiNode::Slider { attrs, .. }
        | UiNode::Button { attrs, .. } => attrs,
        UiNode::Chart(spec) => &mut spec.attrs,
    }
}

fn children_mut(node: &mut UiNode) -> Option<&mut Vec<UiNode>> {
    match node {
        UiNode::Box { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Flow { children, .. }
        | UiNode::Scroll { children, .. }
        | UiNode::Card { children, .. }
        | UiNode::Group { children, .. }
        | UiNode::Row { children, .. }
        | UiNode::Expander { children, .. } => Some(children),
        _ => None,
    }
}

fn visit_children_mut(node: &mut UiNode, mut f: impl FnMut(&mut Vec<UiNode>) -> bool) -> bool {
    if let UiNode::Tabs { tabs, .. } = node {
        for tab in tabs {
            if f(&mut tab.children) {
                return true;
            }
        }
        return false;
    }
    if let Some(ch) = children_mut(node) {
        return f(ch);
    }
    false
}

fn set_text_in(nodes: &mut [UiNode], target: &str, new_text: &str) -> bool {
    for node in nodes.iter_mut() {
        if common_mut(node).id.as_deref() == Some(target) {
            match node {
                UiNode::Text { text, .. } | UiNode::Badge { text, .. } => {
                    *text = new_text.to_string();
                }
                UiNode::Button { label, .. } => *label = new_text.to_string(),
                UiNode::Row { title, .. } | UiNode::Expander { title, .. } => {
                    *title = new_text.to_string()
                }
                UiNode::Card { title, .. } | UiNode::Group { title, .. } => {
                    *title = Some(new_text.to_string())
                }
                UiNode::Progress { text, .. } => *text = Some(new_text.to_string()),
                UiNode::Input { value, .. } | UiNode::Textarea { value, .. } => {
                    *value = new_text.to_string();
                }
                _ => {}
            }
            return true;
        }
        if visit_children_mut(node, |ch| set_text_in(ch, target, new_text)) {
            return true;
        }
    }
    false
}

fn apply_common_patch(attrs: &mut CommonAttrs, patch: &AttrPatch<'_>) {
    if let Some(v) = patch.visible {
        attrs.visible = v;
    }
    if let Some(cls) = patch.remove_class.filter(|s| !s.is_empty()) {
        attrs.classes.retain(|c| c != cls);
    }
    if let Some(cls) = patch.add_class.filter(|s| !s.is_empty()) {
        if !attrs.classes.iter().any(|c| c == cls) {
            attrs.classes.push(cls.to_string());
        }
    }
    if let Some(anim) = patch.animate {
        if anim.is_empty() || anim == "none" {
            attrs.animate = None;
        } else {
            attrs.animate = AnimationPreset::parse(anim);
        }
    }
}

fn set_attrs_in(nodes: &mut [UiNode], target: &str, patch: &AttrPatch<'_>) -> bool {
    for node in nodes.iter_mut() {
        if common_mut(node).id.as_deref() == Some(target) {
            apply_common_patch(common_mut(node), patch);
            match node {
                UiNode::Text { text, tone, .. } | UiNode::Badge { text, tone, .. } => {
                    if let Some(t) = patch.text {
                        *text = t.to_string();
                    }
                    if let Some(tn) = patch.tone {
                        *tone = parse_tone_opt(tn);
                    }
                }
                UiNode::Progress { value, text, .. } => {
                    if let Some(v) = patch.value {
                        *value = v.clamp(0.0, 1.0);
                    }
                    if let Some(t) = patch.text {
                        *text = Some(t.to_string());
                    }
                }
                UiNode::Row {
                    title,
                    subtitle,
                    icon,
                    ..
                } => {
                    if let Some(t) = patch.title {
                        *title = t.to_string();
                    }
                    if let Some(s) = patch.subtitle {
                        *subtitle = Some(s.to_string());
                    }
                    if let Some(ic) = patch.icon {
                        *icon = (!ic.is_empty()).then(|| ic.to_string());
                    }
                }
                UiNode::Expander {
                    title,
                    subtitle,
                    expanded,
                    ..
                } => {
                    if let Some(t) = patch.title {
                        *title = t.to_string();
                    }
                    if let Some(s) = patch.subtitle {
                        *subtitle = Some(s.to_string());
                    }
                    if let Some(e) = patch.expanded {
                        *expanded = e;
                    }
                }
                UiNode::Switch { checked, .. } => {
                    if let Some(c) = patch.checked {
                        *checked = c;
                    }
                }
                UiNode::Input { value, .. } | UiNode::Textarea { value, .. } => {
                    if let Some(t) = patch.text {
                        *value = t.to_string();
                    }
                }
                UiNode::Slider {
                    value, min, max, ..
                } => {
                    if let Some(v) = patch.value {
                        *value = v.clamp(*min, *max);
                    }
                }
                UiNode::Icon { name, .. } => {
                    if let Some(ic) = patch.icon.filter(|s| !s.is_empty()) {
                        *name = ic.to_string();
                    }
                }
                UiNode::Button { label, icon, .. } => {
                    if let Some(t) = patch.text.or(patch.title) {
                        *label = t.to_string();
                    }
                    if let Some(ic) = patch.icon {
                        *icon = (!ic.is_empty()).then(|| ic.to_string());
                    }
                }
                _ => {}
            }
            return true;
        }
        if visit_children_mut(node, |ch| set_attrs_in(ch, target, patch)) {
            return true;
        }
    }
    false
}

fn append_in(nodes: &mut [UiNode], target: &str, mut additions: Vec<UiNode>) -> bool {
    for node in nodes.iter_mut() {
        if common_mut(node).id.as_deref() == Some(target) {
            if let Some(ch) = children_mut(node) {
                ch.append(&mut additions);
                return true;
            }
            return false;
        }
        if visit_children_mut(node, |ch| append_in(ch, target, additions.clone())) {
            return true;
        }
    }
    false
}

fn replace_in(nodes: &mut Vec<UiNode>, target: &str, replacement: Vec<UiNode>) -> bool {
    if let Some(idx) = nodes
        .iter()
        .position(|n| common_mut_ref(n).id.as_deref() == Some(target))
    {
        nodes.splice(idx..=idx, replacement);
        return true;
    }
    for node in nodes.iter_mut() {
        if visit_children_mut(node, |ch| replace_in(ch, target, replacement.clone())) {
            return true;
        }
    }
    false
}

fn remove_in(nodes: &mut Vec<UiNode>, target: &str) -> bool {
    if let Some(idx) = nodes
        .iter()
        .position(|n| common_mut_ref(n).id.as_deref() == Some(target))
    {
        nodes.remove(idx);
        return true;
    }
    for node in nodes.iter_mut() {
        if visit_children_mut(node, |ch| remove_in(ch, target)) {
            return true;
        }
    }
    false
}

fn common_mut_ref(node: &UiNode) -> &CommonAttrs {
    match node {
        UiNode::Box { attrs, .. }
        | UiNode::Grid { attrs, .. }
        | UiNode::Flow { attrs, .. }
        | UiNode::Scroll { attrs, .. }
        | UiNode::Card { attrs, .. }
        | UiNode::Divider { attrs, .. }
        | UiNode::Group { attrs, .. }
        | UiNode::Row { attrs, .. }
        | UiNode::Expander { attrs, .. }
        | UiNode::Tabs { attrs, .. }
        | UiNode::Text { attrs, .. }
        | UiNode::Badge { attrs, .. }
        | UiNode::Icon { attrs, .. }
        | UiNode::Svg { attrs, .. }
        | UiNode::Progress { attrs, .. }
        | UiNode::Input { attrs, .. }
        | UiNode::Textarea { attrs, .. }
        | UiNode::Switch { attrs, .. }
        | UiNode::Select { attrs, .. }
        | UiNode::Slider { attrs, .. }
        | UiNode::Button { attrs, .. } => attrs,
        UiNode::Chart(spec) => &spec.attrs,
    }
}
