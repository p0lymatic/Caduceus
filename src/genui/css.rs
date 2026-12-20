//! Safe CSS sanitizer and scoper for `caduceus-ui` `<style>` blocks.
//!
//! Only an explicit allowlist of GTK4 CSS properties is kept. Every rule
//! selector is prefixed with `.{scope_class}`, `@keyframes` names are
//! rewritten to `{scope_class}-{name}`, external resources (`url()`, `@import`,
//! `-gtk-icon-source`, `image()`, `cross-fade()`) are blocked, and numeric
//! `px` dimensions are clamped to safe bounds.

use super::{MAX_CSS_BYTES, MAX_CSS_RULES};
use std::collections::HashSet;
use std::fmt;

#[derive(Debug, Clone)]
pub struct SanitizedCss {
    pub css: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CssError {
    pub message: String,
}

impl fmt::Display for CssError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CssError {}

const ALLOWED_PROPERTIES: &[&str] = &[
    "color",
    "background",
    "background-color",
    "background-image",
    "border",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-color",
    "border-width",
    "border-style",
    "border-radius",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "box-shadow",
    "font-size",
    "font-weight",
    "font-style",
    "letter-spacing",
    "opacity",
    "min-width",
    "min-height",
    "transition",
    "transition-duration",
    "transition-timing-function",
    "animation",
    "animation-name",
    "animation-duration",
    "animation-delay",
    "animation-direction",
    "animation-fill-mode",
    "animation-timing-function",
    "animation-iteration-count",
    "transform",
    "transform-origin",
];

const ALLOWED_PSEUDOS: &[&str] = &[
    "hover",
    "active",
    "focus",
    "focus-visible",
    "focus-within",
    "checked",
    "disabled",
    "backdrop",
    "first-child",
    "last-child",
];

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
        } else {
            let ch = input[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn find_matching_brace(s: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in s[open_idx..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open_idx + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_valid_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn value_has_forbidden_func(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    for needle in [
        "url(",
        "image(",
        "cross-fade(",
        "-gtk-icon-source",
        "expression(",
        "javascript:",
        "@import",
    ] {
        if lower.contains(needle) {
            return true;
        }
    }
    // Check with whitespace before `(` like `url (`
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("url(") || compact.contains("image(") || compact.contains("cross-fade(")
}

fn clamp_px_in_value(prop: &str, value: &str) -> String {
    let (min_px, max_px): (f64, f64) = match prop {
        "font-size" => (8.0, 72.0),
        "min-width" | "min-height" => (0.0, 1200.0),
        "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left"
        | "margin" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left"
        | "border-radius" => (0.0, 128.0),
        "border-width" => (0.0, 24.0),
        _ => return value.to_string(),
    };

    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let is_num_start = chars[i].is_ascii_digit()
            || (chars[i] == '-'
                && i + 1 < chars.len()
                && (chars[i + 1].is_ascii_digit() || chars[i + 1] == '.'));
        if is_num_start {
            let start = i;
            if chars[i] == '-' {
                i += 1;
            }
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num_str: String = chars[start..i].iter().collect();
            let unit_start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let unit: String = chars[unit_start..i].iter().collect();
            if unit.eq_ignore_ascii_case("px") {
                if let Ok(n) = num_str.parse::<f64>() {
                    let clamped = n.clamp(min_px, max_px);
                    if (clamped - clamped.round()).abs() < 1e-6 {
                        out.push_str(&format!("{}px", clamped.round() as i64));
                    } else {
                        out.push_str(&format!("{clamped:.1}px"));
                    }
                    continue;
                }
            }
            out.push_str(&num_str);
            out.push_str(&unit);
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn rewrite_animation_refs(value: &str, keyframes: &HashSet<String>, scope_class: &str) -> String {
    if keyframes.is_empty() {
        return value.to_string();
    }
    value
        .split_whitespace()
        .map(|tok| {
            if keyframes.contains(tok) {
                format!("{scope_class}-{tok}")
            } else {
                tok.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_declarations(
    block: &str,
    scope_class: &str,
    keyframes: &HashSet<String>,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    let mut decls = Vec::new();
    for raw_decl in block.split(';') {
        let trimmed = raw_decl.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((prop_raw, val_raw)) = trimmed.split_once(':') else {
            continue;
        };
        let prop = prop_raw.trim().to_ascii_lowercase();
        let val = val_raw.trim();
        if prop.is_empty() || val.is_empty() {
            continue;
        }
        if !ALLOWED_PROPERTIES.contains(&prop.as_str()) {
            warnings.push(format!(
                "CSS property '{prop}' is not allowed and was dropped."
            ));
            continue;
        }
        if value_has_forbidden_func(val) {
            warnings.push(format!(
                "CSS value for '{prop}' contained a forbidden function (url/import/image) and was dropped."
            ));
            continue;
        }
        if prop == "background-image" {
            let low = val.to_ascii_lowercase();
            let ok = low.starts_with("linear-gradient(")
                || low.starts_with("radial-gradient(")
                || low.starts_with("repeating-linear-gradient(")
                || low == "none";
            if !ok {
                warnings.push(
                    "CSS 'background-image' only allows gradients or 'none' and was dropped."
                        .to_string(),
                );
                continue;
            }
        }
        let mut safe_val = clamp_px_in_value(&prop, val);
        if prop == "animation" || prop == "animation-name" {
            safe_val = rewrite_animation_refs(&safe_val, keyframes, scope_class);
        }
        decls.push(format!("{prop}: {safe_val}"));
    }
    decls
}

fn sanitize_single_selector(raw: &str) -> Option<String> {
    let sel = raw.trim();
    if sel.is_empty() || sel.len() > 160 {
        return None;
    }
    // Forbid root universal selector or dangerous characters.
    if sel == "*" || sel.contains('@') || sel.contains('{') || sel.contains('}') {
        return None;
    }
    if !sel.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'.' | b'#' | b'-' | b'_' | b':' | b'>' | b' ' | b'+' | b'~'
            )
    }) {
        return None;
    }
    // Check pseudo-classes against allowlist.
    let mut rest = sel;
    while let Some(idx) = rest.find(':') {
        let after = &rest[idx + 1..];
        let name_end = after
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .unwrap_or(after.len());
        let pseudo = &after[..name_end];
        if pseudo.is_empty() || !ALLOWED_PSEUDOS.contains(&pseudo.to_ascii_lowercase().as_str()) {
            return None;
        }
        rest = &after[name_end..];
    }
    Some(sel.to_string())
}

fn scope_selector_list(raw: &str, scope_class: &str, warnings: &mut Vec<String>) -> Option<String> {
    let mut scoped = Vec::new();
    for part in raw.split(',') {
        match sanitize_single_selector(part) {
            Some(sel) => scoped.push(format!(".{scope_class} {sel}")),
            None => {
                let p = part.trim();
                if !p.is_empty() {
                    warnings.push(format!(
                        "CSS selector '{p}' is not allowed and was dropped."
                    ));
                }
            }
        }
    }
    (!scoped.is_empty()).then(|| scoped.join(", "))
}

pub fn sanitize_and_scope(raw_css: &str, scope_class: &str) -> Result<SanitizedCss, CssError> {
    if raw_css.len() > MAX_CSS_BYTES {
        return Err(CssError {
            message: format!(
                "CSS block exceeds maximum size ({} > {MAX_CSS_BYTES} bytes).",
                raw_css.len()
            ),
        });
    }
    if !is_valid_ident(scope_class) {
        return Err(CssError {
            message: "Invalid CSS scope class identifier.".to_string(),
        });
    }

    let cleaned = strip_comments(raw_css);
    let mut warnings = Vec::new();
    let mut keyframes = HashSet::new();

    // First pass: collect @keyframes identifiers so forward animation references work.
    {
        let mut cursor = 0;
        while cursor < cleaned.len() {
            let rest = &cleaned[cursor..];
            let trimmed = rest.trim_start();
            let offset = rest.len() - trimmed.len();
            let abs = cursor + offset;
            if trimmed.is_empty() {
                break;
            }
            if let Some(after_at) = trimmed.strip_prefix("@keyframes") {
                if let Some(brace_rel) = after_at.find('{') {
                    let name = after_at[..brace_rel].trim();
                    if is_valid_ident(name) {
                        keyframes.insert(name.to_string());
                    }
                    let open_abs = abs + "@keyframes".len() + brace_rel;
                    if let Some(close_abs) = find_matching_brace(&cleaned, open_abs) {
                        cursor = close_abs + 1;
                        continue;
                    }
                }
            }
            if let Some(semi_rel) = trimmed.find(';') {
                let brace_rel = trimmed.find('{');
                if brace_rel.is_none_or(|b| semi_rel < b) {
                    cursor = abs + semi_rel + 1;
                    continue;
                }
            }
            if let Some(brace_rel) = trimmed.find('{') {
                let open_abs = abs + brace_rel;
                if let Some(close_abs) = find_matching_brace(&cleaned, open_abs) {
                    cursor = close_abs + 1;
                    continue;
                }
            }
            break;
        }
    }

    // Second pass: emit sanitized rules.
    let mut out = String::new();
    let mut rule_count = 0usize;
    let mut cursor = 0;
    while cursor < cleaned.len() {
        let rest = &cleaned[cursor..];
        let trimmed = rest.trim_start();
        let offset = rest.len() - trimmed.len();
        let abs = cursor + offset;
        if trimmed.is_empty() {
            break;
        }

        // Handle top-level at-statements ending with `;` (e.g. `@import`, `@charset`, `@font-face`).
        if trimmed.starts_with('@') && !trimmed.starts_with("@keyframes") {
            let next_semi = trimmed.find(';');
            let next_brace = trimmed.find('{');
            match (next_semi, next_brace) {
                (Some(s), Some(b)) if s < b => {
                    warnings.push(
                        "CSS at-rule (e.g. @import) is not allowed and was dropped.".to_string(),
                    );
                    cursor = abs + s + 1;
                }
                (_, Some(b)) => {
                    warnings.push("CSS at-rule block is not allowed and was dropped.".to_string());
                    let open_abs = abs + b;
                    if let Some(close_abs) = find_matching_brace(&cleaned, open_abs) {
                        cursor = close_abs + 1;
                    } else {
                        break;
                    }
                }
                (Some(s), None) => {
                    warnings.push("CSS at-rule is not allowed and was dropped.".to_string());
                    cursor = abs + s + 1;
                }
                (None, None) => break,
            }
            continue;
        }

        let Some(brace_rel) = trimmed.find('{') else {
            break;
        };
        let header = trimmed[..brace_rel].trim();
        let open_abs = abs + brace_rel;
        let Some(close_abs) = find_matching_brace(&cleaned, open_abs) else {
            return Err(CssError {
                message: "Unclosed '{' in CSS block.".to_string(),
            });
        };
        let body = &cleaned[open_abs + 1..close_abs];
        cursor = close_abs + 1;

        rule_count += 1;
        if rule_count > MAX_CSS_RULES {
            warnings.push(format!(
                "CSS exceeded maximum rule count ({MAX_CSS_RULES}); remaining rules were dropped."
            ));
            break;
        }

        if let Some(after_kf) = header.strip_prefix("@keyframes") {
            let name = after_kf.trim();
            if !is_valid_ident(name) {
                warnings.push(format!("Invalid @keyframes name '{name}' was dropped."));
                continue;
            }
            let mut kf_body = String::new();
            let mut kcur = 0;
            while kcur < body.len() {
                let krest = &body[kcur..];
                let ktrim = krest.trim_start();
                let koff = krest.len() - ktrim.len();
                let kabs = kcur + koff;
                if ktrim.is_empty() {
                    break;
                }
                let Some(kbrace) = ktrim.find('{') else {
                    break;
                };
                let stop = ktrim[..kbrace].trim();
                let kopen = kabs + kbrace;
                let Some(kclose) = find_matching_brace(body, kopen) else {
                    break;
                };
                let stop_body = &body[kopen + 1..kclose];
                kcur = kclose + 1;

                let stop_ok = stop.split(',').all(|s| {
                    let s = s.trim();
                    matches!(s, "from" | "to")
                        || s.strip_suffix('%')
                            .and_then(|n| n.parse::<f64>().ok())
                            .is_some_and(|n| (0.0..=100.0).contains(&n))
                });
                if !stop_ok {
                    continue;
                }
                let decls =
                    sanitize_declarations(stop_body, scope_class, &keyframes, &mut warnings);
                if !decls.is_empty() {
                    kf_body.push_str(&format!("  {stop} {{ {}; }}\n", decls.join("; ")));
                }
            }
            if !kf_body.is_empty() {
                out.push_str(&format!(
                    "@keyframes {scope_class}-{name} {{\n{kf_body}}}\n"
                ));
            }
            continue;
        }

        if let Some(scoped_sel) = scope_selector_list(header, scope_class, &mut warnings) {
            let decls = sanitize_declarations(body, scope_class, &keyframes, &mut warnings);
            if !decls.is_empty() {
                out.push_str(&format!("{scoped_sel} {{ {}; }}\n", decls.join("; ")));
            }
        }
    }

    Ok(SanitizedCss { css: out, warnings })
}
