//! Pure-Rust SVG validation and rasterization via `resvg` + `tiny-skia`.
//!
//! No `librsvg` C exposure, no DTD/ENTITY expansion, no `<script>`, no
//! `<foreignObject>`, and no external network or filesystem loading.

use super::{MAX_SVG_BYTES, MAX_SVG_DIM};
use resvg::{tiny_skia, usvg};

#[derive(Debug, Clone)]
pub struct RenderedSvg {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA8 pixel buffer (directly usable as `gdk::MemoryFormat::R8g8b8a8Premultiplied`).
    pub rgba: Vec<u8>,
}

const FORBIDDEN_SVG_TAGS: &[&str] = &[
    "script",
    "foreignobject",
    "iframe",
    "object",
    "embed",
    "audio",
    "video",
    "a",
];

/// Validate an inline SVG XML fragment against strict security rules.
pub fn validate_svg_xml(xml: &str) -> Result<(), String> {
    if xml.len() > MAX_SVG_BYTES {
        return Err(format!(
            "SVG exceeds maximum size ({} > {MAX_SVG_BYTES} bytes).",
            xml.len()
        ));
    }
    let lower = xml.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err("SVG must not contain DOCTYPE or ENTITY declarations.".to_string());
    }

    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("Invalid SVG XML: {e}"))?;
    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("svg") {
        return Err("SVG root element must be <svg>.".to_string());
    }

    for node in doc.descendants().filter(|n| n.is_element()) {
        let name = node.tag_name().name().to_ascii_lowercase();
        if FORBIDDEN_SVG_TAGS.contains(&name.as_str()) {
            return Err(format!("Forbidden tag <{name}> inside <svg>."));
        }
        for attr in node.attributes() {
            let attr_name = attr.name().to_ascii_lowercase();
            let val = attr.value().trim();
            let val_low = val.to_ascii_lowercase();
            if attr_name.starts_with("on") {
                return Err(format!(
                    "Event handler attribute '{attr_name}' is forbidden inside <svg>."
                ));
            }
            if (attr_name == "href" || attr_name == "xlink:href") && !val.starts_with('#') {
                return Err(format!(
                    "External or non-fragment {attr_name}='{val}' is forbidden inside <svg>."
                ));
            }
            if attr_name == "style" && (val_low.contains("url(") || val_low.contains("@import")) {
                return Err(
                    "External url()/@import in SVG style attribute is forbidden.".to_string(),
                );
            }
            if let Some(pos) = val_low.find("url(") {
                let inner = val_low[pos + 4..]
                    .split(')')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                if !inner.starts_with('#') {
                    return Err(format!("External url({inner}) is forbidden inside <svg>."));
                }
            }
        }
    }

    Ok(())
}

/// Render a validated inline `<svg>` into a premultiplied RGBA8 pixel buffer.
pub fn render_svg_rgba(
    xml: &str,
    req_width: u32,
    req_height: u32,
    scale_factor: i32,
) -> Result<RenderedSvg, String> {
    validate_svg_xml(xml)?;

    // Ensure xmlns is present for strict usvg parsing.
    let owned_xml;
    let svg_src = if xml.contains("xmlns=") {
        xml
    } else if let Some(pos) = xml.find("<svg") {
        let mut s = String::with_capacity(xml.len() + 36);
        s.push_str(&xml[..pos + 4]);
        s.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
        s.push_str(&xml[pos + 4..]);
        owned_xml = s;
        owned_xml.as_str()
    } else {
        return Err("SVG element not found.".to_string());
    };

    let opt = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };

    let tree = usvg::Tree::from_str(svg_src, &opt).map_err(|e| format!("SVG parse failed: {e}"))?;
    let size = tree.size();
    let natural_w = size.width().max(1.0);
    let natural_h = size.height().max(1.0);

    let scale = scale_factor.clamp(1, 4) as f32;
    let logical_w = req_width.clamp(1, MAX_SVG_DIM) as f32;
    let logical_h = req_height.clamp(1, MAX_SVG_DIM) as f32;

    let max_px = (MAX_SVG_DIM * 2) as f32;
    let px_w = (logical_w * scale).round().clamp(1.0, max_px) as u32;
    let px_h = (logical_h * scale).round().clamp(1.0, max_px) as u32;

    let mut pixmap = tiny_skia::Pixmap::new(px_w, px_h)
        .ok_or_else(|| "Failed to allocate SVG pixel buffer.".to_string())?;

    let sx = px_w as f32 / natural_w;
    let sy = px_h as f32 / natural_h;
    let fit = sx.min(sy);
    let tx = (px_w as f32 - natural_w * fit) * 0.5;
    let ty = (px_h as f32 - natural_h * fit) * 0.5;
    let transform = tiny_skia::Transform::from_scale(fit, fit).post_translate(tx, ty);

    resvg::render(&tree, transform, &mut pixmap.as_mut());

    Ok(RenderedSvg {
        width: px_w,
        height: px_h,
        rgba: pixmap.take(),
    })
}
