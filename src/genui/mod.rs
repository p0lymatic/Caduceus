//! Pure-Rust, zero-execution Generative UI core (`caduceus-ui`).
//!
//! Parses a closed allowlist of HTML/XML-like UI tags, sanitizes and scopes
//! embedded GTK4 CSS, validates and rasterizes inline SVG via `resvg` +
//! `tiny-skia`, and interpolates form values into declarative action payloads.

pub mod ast;
pub mod css;
pub mod parser;
pub mod patch;
pub mod svg;

pub use ast::{
    ActionSpec, Align, AnimationPreset, ButtonStyle, ChartKind, ChartSeries, ChartSpec,
    CommonAttrs, Direction, SelectOption, TabItem, TextStyle, Tone, UiDocument, UiMeta, UiNode,
    UiPlacement,
};
pub use css::{sanitize_and_scope, CssError, SanitizedCss};
pub use parser::{
    count_nodes, interpolate_payload, max_depth, parse_document, parse_fragment, validate,
    ParseError, ValidationReport,
};
pub use patch::{apply_patch, parse_patch_json, validate_patch, PatchOp, PatchOutcome, UiPatch};
pub use svg::{render_svg_rgba, validate_svg_xml, RenderedSvg};

pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
pub const MAX_NODES: usize = 256;
pub const MAX_DEPTH: usize = 16;
pub const MAX_CSS_BYTES: usize = 16 * 1024;
pub const MAX_CSS_RULES: usize = 128;
pub const MAX_SVG_COUNT: usize = 16;
pub const MAX_SVG_BYTES: usize = 64 * 1024;
pub const MAX_SVG_DIM: u32 = 1024;
pub const MAX_CHART_COUNT: usize = 8;
pub const MAX_CHART_POINTS: usize = 200;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parses_complete_valid_document() {
        let src = r##"
<ui title="Cluster Status" subtitle="Last 24h" width="560">
  <style>
    .hero {
      background: linear-gradient(135deg, alpha(@accent_bg_color, 0.16), alpha(@accent_bg_color, 0.03));
      border: 1px solid alpha(@accent_bg_color, 0.28);
      border-radius: 14px;
      padding: 14px;
    }
    .kpi { font-size: 26px; font-weight: 800; }
  </style>
  <box direction="vertical" gap="12">
    <box direction="horizontal" gap="12" class="hero">
      <svg width="40" height="40" viewBox="0 0 24 24">
        <circle cx="12" cy="12" r="10" fill="#3584e4" opacity="0.2"/>
        <path d="M8 12l3 3 5-6" stroke="#3584e4" stroke-width="2" fill="none"/>
      </svg>
      <box direction="vertical" gap="2" expand="true">
        <text style="caption" tone="muted">Uptime</text>
        <text class="kpi">99.98%</text>
      </box>
      <badge tone="success">Online</badge>
    </box>
    <tabs>
      <tab title="Chart">
        <chart type="line" title="CPU (%)" height="180">
          <series name="eu-west" color="#3584e4" values="24,31,28,45,39,34" labels="00:00,04:00,08:00,12:00,16:00,20:00"/>
        </chart>
      </tab>
      <tab title="Settings">
        <group title="Thresholds">
          <row title="Auto restart">
            <switch name="auto_restart" checked="true"/>
          </row>
          <row title="CPU limit">
            <slider name="cpu_limit" min="50" max="100" value="85" step="5"/>
          </row>
          <row title="Mode">
            <select name="mode">
              <option value="safe" selected="true">Safe</option>
              <option value="fast">Fast</option>
            </select>
          </row>
        </group>
        <box direction="horizontal" gap="8" align="end">
          <button label="Draft" action="draft" payload="CPU={{cpu_limit}}%, restart={{auto_restart}}, mode={{mode}}"/>
          <button label="Apply" style="suggested" action="send" payload="Apply CPU={{cpu_limit}}"/>
        </box>
      </tab>
    </tabs>
  </box>
</ui>
"##;
        let doc = parse_document(src).expect("should parse valid document");
        assert_eq!(doc.meta.title, "Cluster Status");
        assert_eq!(doc.meta.subtitle.as_deref(), Some("Last 24h"));
        assert_eq!(doc.meta.width, Some(560));
        assert!(!doc.raw_css.is_empty());
        assert_eq!(doc.root.len(), 1);
    }

    #[test]
    fn rejects_script_iframe_and_unknown_tags() {
        for tag in [
            "<script>alert(1)</script>",
            "<iframe src='x'/>",
            "<object/>",
            "<embed/>",
            "<video/>",
        ] {
            let src = format!("<ui title='bad'>{tag}</ui>");
            let err = parse_document(&src).expect_err("must reject forbidden tag");
            assert!(!err.message.is_empty());
        }
    }

    #[test]
    fn rejects_doctype_and_entity_xxe() {
        let src = r#"<!DOCTYPE ui [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><ui>&xxe;</ui>"#;
        let err = parse_document(src).expect_err("must reject DOCTYPE/ENTITY");
        assert!(
            err.message.to_lowercase().contains("doctype")
                || err.message.to_lowercase().contains("entity")
        );
    }

    #[test]
    fn enforces_size_depth_and_node_limits() {
        let huge = format!(
            "<ui title='x'><text>{}</text></ui>",
            "a".repeat(MAX_SOURCE_BYTES + 10)
        );
        assert!(parse_document(&huge).is_err());

        let mut deep = String::from("<ui>");
        for _ in 0..(MAX_DEPTH + 2) {
            deep.push_str("<box>");
        }
        for _ in 0..(MAX_DEPTH + 2) {
            deep.push_str("</box>");
        }
        deep.push_str("</ui>");
        assert!(parse_document(&deep).is_err());

        let mut many = String::from("<ui>");
        for i in 0..(MAX_NODES + 5) {
            many.push_str(&format!("<text>n{i}</text>"));
        }
        many.push_str("</ui>");
        assert!(parse_document(&many).is_err());
    }

    #[test]
    fn css_sanitizer_blocks_urls_imports_and_clamps_sizes() {
        let raw = r#"
            @import url("https://evil.example/a.css");
            .evil {
                background-image: url("file:///etc/passwd");
                -gtk-icon-source: url("file:///tmp/x.png");
                color: #3584e4;
                font-size: 999px;
                min-width: 99999px;
                display: flex;
            }
            @keyframes pulse {
                from { opacity: 0.2; }
                to { opacity: 1.0; }
            }
            .anim { animation: pulse 2s infinite; }
            .a, .b:hover { padding: 200px; }
        "#;
        let res = sanitize_and_scope(raw, "genui-scope-42").expect("sanitize should succeed");
        let lower = res.css.to_lowercase();
        assert!(!lower.contains("url("));
        assert!(!lower.contains("@import"));
        assert!(!lower.contains("-gtk-icon-source"));
        assert!(!lower.contains("display:"));
        assert!(res.css.contains(".genui-scope-42 .evil"));
        assert!(res
            .css
            .contains(".genui-scope-42 .a, .genui-scope-42 .b:hover"));
        assert!(res.css.contains("font-size: 72px"));
        assert!(res.css.contains("min-width: 1200px"));
        assert!(res.css.contains("padding: 128px"));
        assert!(res.css.contains("@keyframes genui-scope-42-pulse"));
        assert!(res
            .css
            .contains("animation: genui-scope-42-pulse 2s infinite"));
        assert!(!res.warnings.is_empty());
    }

    #[test]
    fn svg_rejects_script_foreign_object_and_external_href() {
        let bad_cases = [
            r#"<svg width="24" height="24"><script>alert(1)</script></svg>"#,
            r#"<svg width="24" height="24"><foreignObject/></svg>"#,
            r#"<svg width="24" height="24"><rect onclick="alert(1)" width="10" height="10"/></svg>"#,
            r#"<svg width="24" height="24"><image href="https://evil.test/x.png"/></svg>"#,
            r#"<svg width="24" height="24"><image xlink:href="file:///etc/passwd"/></svg>"#,
            r#"<svg width="24" height="24"><rect fill="url(https://evil.test/p.svg#g)"/></svg>"#,
        ];
        for xml in bad_cases {
            assert!(validate_svg_xml(xml).is_err(), "should reject: {xml}");
        }
    }

    #[test]
    fn svg_renders_valid_vector_to_rgba() {
        let xml = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">
            <circle cx="16" cy="16" r="14" fill="#3584e4"/>
        </svg>"##;
        let rendered = render_svg_rgba(xml, 32, 32, 1).expect("should render svg");
        assert_eq!(rendered.width, 32);
        assert_eq!(rendered.height, 32);
        assert_eq!(rendered.rgba.len(), 32 * 32 * 4);
        // Center pixel should be opaque blue-ish.
        let idx = (16 * 32 + 16) * 4;
        assert!(rendered.rgba[idx + 3] > 200);
        assert!(rendered.rgba[idx + 2] > rendered.rgba[idx]);
    }

    #[test]
    fn interpolates_payload_without_recursion() {
        let mut values = HashMap::new();
        values.insert("cpu".to_string(), "85".to_string());
        values.insert("a".to_string(), "{{b}}".to_string());
        values.insert("b".to_string(), "INJECTED".to_string());
        let out = interpolate_payload("Set CPU={{cpu}}%, a={{a}}, missing={{nope}}", &values);
        assert_eq!(out, "Set CPU=85%, a={{b}}, missing=");
    }

    #[test]
    fn parses_dock_placement_and_animations() {
        let src = r#"<ui id="tasks" title="Tasks" placement="dock"><badge id="b1" animate="pulse" tone="accent">Live</badge></ui>"#;
        let doc = parse_document(src).expect("should parse dock ui");
        assert_eq!(doc.meta.placement, UiPlacement::Dock);
        assert_eq!(doc.meta.id.as_deref(), Some("tasks"));
        match &doc.root[0] {
            UiNode::Badge { attrs, .. } => assert_eq!(attrs.animate, Some(AnimationPreset::Pulse)),
            other => panic!("expected Badge, got {other:?}"),
        }

        let alias = r#"<ui title="T" dock="true"><text animate="pop">Hi</text></ui>"#;
        assert_eq!(
            parse_document(alias).unwrap().meta.placement,
            UiPlacement::Dock
        );
    }

    #[test]
    fn patch_engine_applies_all_ops_and_enforces_security() {
        let src = r#"
<ui id="tasks" title="Todo" placement="dock">
  <progress id="prog" value="0.0" text="0 / 2"/>
  <group id="list" title="Steps">
    <row id="r1" title="Build" icon="emblem-system-symbolic"><badge id="b1" tone="muted">Todo</badge></row>
    <row id="r2" title="Test"><badge id="b2" tone="muted">Todo</badge></row>
  </group>
</ui>
"#;
        let mut doc = parse_document(src).unwrap();
        let patch_json = r#"{
            "id": "tasks",
            "ops": [
                { "op": "set_text", "target": "b1", "text": "Done" },
                { "op": "set_attrs", "target": "b1", "tone": "success", "animate": "pop" },
                { "op": "set_attrs", "target": "prog", "value": 0.5, "text": "1 / 2" },
                { "op": "set_attrs", "target": "r1", "icon": "emblem-ok-symbolic" },
                { "op": "append", "target": "list", "markup": "<row id=\"r3\" title=\"Ship\"><badge id=\"b3\">Queued</badge></row>" }
            ]
        }"#;
        let patch = parse_patch_json(patch_json).expect("valid patch");
        let out = apply_patch(&mut doc, &patch).expect("apply patch");
        assert!(out.structural_change);
        assert_eq!(out.applied_ops, 5);

        // Reject forbidden tags in patch fragments.
        let evil = r#"{ "ops": [{ "op": "append", "target": "list", "markup": "<script>alert(1)</script>" }] }"#;
        assert!(parse_patch_json(evil).is_err());

        // Replace and remove work cleanly.
        let rem = parse_patch_json(r#"{ "ops": [{ "op": "replace", "target": "r2", "markup": "<row id=\"r2b\" title=\"Verify\"/>" }, { "op": "remove", "target": "r3" }] }"#).unwrap();
        let out2 = apply_patch(&mut doc, &rem).unwrap();
        assert!(out2.structural_change);
        assert_eq!(out2.applied_ops, 2);

        // Enforce MAX_NODES after append.
        let mut filler = String::new();
        for i in 0..MAX_NODES {
            filler.push_str(&format!("<text>x{i}</text>"));
        }
        let overflow = parse_patch_json(
            &serde_json::json!({
                "ops": [{ "op": "append", "target": "list", "markup": filler }]
            })
            .to_string(),
        )
        .expect("fragment itself is <= MAX_NODES");
        assert!(apply_patch(&mut doc, &overflow).is_err());
    }

    #[test]
    fn validate_reports_ok_and_errors() {
        let ok = validate(r#"<ui title="Hello"><text>World</text></ui>"#);
        assert!(ok.ok);
        assert_eq!(ok.title.as_deref(), Some("Hello"));
        assert!(ok.errors.is_empty());

        let bad = validate(r#"<ui><script>x</script></ui>"#);
        assert!(!bad.ok);
        assert!(!bad.errors.is_empty());
    }
}
