pub mod agents;
pub mod config;
pub mod desktop_api;
pub mod error_surface;
pub mod genui;
pub mod i18n;
pub mod mcp_overlay;
pub mod prompts;
pub mod protocol;
pub mod screenshot;
pub mod state;
pub mod todos;
mod transcript;
pub mod ui;
pub mod updates;
pub mod version;
pub mod ws;

use crate::config::{AppearanceConfig, Config};
use crate::state::{AppState, BackendEvent, UiCommand};
use clap::Parser;
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

const APP_ID: &str = "poly.caduceus.app";

thread_local! {
    static APPEARANCE_PROVIDER: RefCell<Option<gtk4::CssProvider>> = const { RefCell::new(None) };
}

fn css_hex(value: &str) -> Option<String> {
    let c = gtk4::gdk::RGBA::parse(value.trim()).ok()?;
    let byte = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
    Some(format!(
        "#{:02x}{:02x}{:02x}",
        byte(c.red()),
        byte(c.green()),
        byte(c.blue())
    ))
}

pub fn apply_appearance_css(app_cfg: &AppearanceConfig) {
    let Some(display) = gtk4::gdk::Display::default() else {
        return;
    };
    let radius = app_cfg.card_radius;
    let font_sz = app_cfg.font_size;
    let code_sz = app_cfg.code_font_size;
    let mono_family = crate::config::css_font_family_value(
        &app_cfg.mono_font,
        "\"Adwaita Mono\", \"Fira Code\", \"JetBrains Mono\", monospace",
    )
    .unwrap_or_else(|| {
        "\"Adwaita Mono\", \"Fira Code\", \"JetBrains Mono\", monospace".to_string()
    });
    let chat_font_css = crate::config::css_font_family_value(&app_cfg.chat_font, "sans-serif")
        .map(|family| format!("\n    font-family: {family};"))
        .unwrap_or_default();
    let anim = if app_cfg.animations_enabled {
        "180ms"
    } else {
        "0ms"
    };
    let anim_loop_css = if app_cfg.animations_enabled {
        ".genui-anim-pulse { animation: genui-pulse 1.6s ease-in-out infinite; }\n.genui-anim-spin { animation: genui-spin 1.1s linear infinite; }\n.genui-anim-shimmer { animation: genui-shimmer 1.8s ease-in-out infinite; }"
    } else {
        ".genui-anim-fade-in, .genui-anim-slide-up, .genui-anim-slide-down, .genui-anim-pop, .genui-anim-pulse, .genui-anim-spin, .genui-anim-shimmer { animation: none; }"
    };
    let user_bg_alpha = crate::config::user_bubble_fill_alpha(app_cfg.user_bubble_transparency);

    let (bubble_bg, bubble_border) = match app_cfg.bubble_style.as_str() {
        "outlined" => ("transparent".to_string(), "1px solid @borders".to_string()),
        "minimal" => (
            "transparent".to_string(),
            "1px solid transparent".to_string(),
        ),
        _ => (
            "alpha(@card_bg_color, 0.88)".to_string(),
            "1px solid alpha(@borders, 0.9)".to_string(),
        ),
    };

    let accent_css = match app_cfg.accent_preset.as_str() {
        "amber" => "@define-color accent_bg_color #d97706;\n@define-color accent_color #f59e0b;\n",
        "blue" => "@define-color accent_bg_color #2563eb;\n@define-color accent_color #60a5fa;\n",
        "green" => "@define-color accent_bg_color #16a34a;\n@define-color accent_color #4ade80;\n",
        "purple" => "@define-color accent_bg_color #7c3aed;\n@define-color accent_color #a78bfa;\n",
        "rose" => "@define-color accent_bg_color #e11d48;\n@define-color accent_color #fb7185;\n",
        "teal" => "@define-color accent_bg_color #0d9488;\n@define-color accent_color #2dd4bf;\n",
        _ => "",
    };

    let panel_bg = css_hex(&app_cfg.panel_bg);
    let panel_fg = css_hex(&app_cfg.panel_fg);
    let mut panel_css = String::new();
    if let Some(bg) = &panel_bg {
        panel_css.push_str(&format!(
            ".sidebar-shell, .hermes-desktop .sidebar-shell {{ background-color: {bg}; }}\n"
        ));
        if let Some(fg) = &panel_fg {
            panel_css.push_str(&format!(
                ".sidebar-shell, .hermes-desktop .sidebar-shell {{ border-right-color: alpha({fg}, 0.14); }}\n"
            ));
        }
    }
    if let Some(fg) = &panel_fg {
        panel_css.push_str(&format!(
            ".sidebar-shell, .sidebar-shell label, .sidebar-shell button {{ color: {fg}; }}\n"
        ));
    }

    let css = format!(
        r#"{accent_css}
{panel_css}
.chat-messages-box {{
    font-size: {font_sz}px;{chat_font_css}
}}

.user-bubble {{
    background-color: alpha(@accent_bg_color, {user_bg_alpha:.3});
    border: 1px solid alpha(@accent_bg_color, 0.30);
    border-radius: {radius}px;
    padding: 10px 14px;
    transition: background-color {anim} ease, border-color {anim} ease;
}}

.assistant-bubble {{
    background-color: {bubble_bg};
    border: {bubble_border};
    border-radius: {radius}px;
    padding: 12px 14px;
    transition: background-color {anim} ease, border-color {anim} ease;
}}

.assistant-text-body {{
    margin-left: 10px;
    margin-right: 10px;
}}

.markdown-image {{
    margin: 6px 0;
}}
.markdown-image picture {{
    border-radius: 10px;
}}
.markdown-image button {{
    padding: 0;
}}

.code-block {{
    background-color: alpha(@view_bg_color, 0.72);
    border: 1px solid @borders;
    border-radius: {radius}px;
}}

.code-content {{
    font-family: {mono_family};
    font-size: {code_sz}px;
    padding: 10px 12px;
}}

.monospace,
textview.monospace,
textview.monospace text,
.tool-summary-mono,
.tool-exit-badge {{
    font-family: {mono_family};
}}

.genui-card {{
    border-radius: {radius}px;
}}

.genui-streaming {{
    padding: 12px 14px;
}}

.genui-pill {{
    border-radius: 999px;
    padding: 4px 10px 4px 12px;
}}

.genui-header {{
    padding: 8px 8px 8px 12px;
}}

.genui-body {{
    padding: 12px;
}}

.genui-inner-card {{
    padding: 12px;
    border-radius: {radius}px;
}}

.genui-source {{
    padding: 8px 12px 12px;
    background-color: alpha(@view_bg_color, 0.72);
}}

.genui-badge {{
    font-size: 0.82em;
    font-weight: 600;
    padding: 2px 9px;
    border-radius: 999px;
    background-color: alpha(@window_fg_color, 0.1);
}}

.genui-badge-success {{
    color: @success_color;
    background-color: alpha(@success_color, 0.16);
}}

.genui-badge-warning {{
    color: @warning_color;
    background-color: alpha(@warning_color, 0.16);
}}

.genui-badge-error {{
    color: @error_color;
    background-color: alpha(@error_color, 0.16);
}}

.genui-badge-accent {{
    color: @accent_color;
    background-color: alpha(@accent_color, 0.16);
}}

.genui-badge-muted {{
    opacity: 0.72;
}}

.genui-dock {{
    border-radius: {radius}px;
    margin-bottom: 6px;
}}

.genui-dock-header {{
    padding: 4px 6px 4px 10px;
    border-bottom: 1px solid alpha(@borders, 0.55);
}}

.genui-dock-body {{
    padding: 8px 10px;
}}

.genui-patch-pill {{
    padding: 3px 8px;
    border-radius: 999px;
    background-color: alpha(@window_fg_color, 0.06);
}}

@keyframes genui-fade-in {{
    from {{ opacity: 0; }}
    to {{ opacity: 1; }}
}}

@keyframes genui-slide-up {{
    from {{ opacity: 0; transform: translateY(10px); }}
    to {{ opacity: 1; transform: translateY(0px); }}
}}

@keyframes genui-slide-down {{
    from {{ opacity: 0; transform: translateY(-10px); }}
    to {{ opacity: 1; transform: translateY(0px); }}
}}

@keyframes genui-pop {{
    0% {{ opacity: 0; transform: scale(0.92); }}
    70% {{ opacity: 1; transform: scale(1.03); }}
    100% {{ opacity: 1; transform: scale(1.0); }}
}}

@keyframes genui-pulse {{
    0% {{ opacity: 1.0; }}
    50% {{ opacity: 0.52; }}
    100% {{ opacity: 1.0; }}
}}

@keyframes genui-spin {{
    from {{ transform: rotate(0deg); }}
    to {{ transform: rotate(360deg); }}
}}

@keyframes genui-shimmer {{
    0% {{ opacity: 0.65; }}
    50% {{ opacity: 1.0; }}
    100% {{ opacity: 0.65; }}
}}

.genui-anim-fade-in {{ animation: genui-fade-in {anim} ease-out both; }}
.genui-anim-slide-up {{ animation: genui-slide-up {anim} ease-out both; }}
.genui-anim-slide-down {{ animation: genui-slide-down {anim} ease-out both; }}
.genui-anim-pop {{ animation: genui-pop {anim} ease-out both; }}
{anim_loop_css}

.tool-card {{
    border-radius: {radius}px;
    transition: border-color {anim} ease, background-color {anim} ease;
}}

.composer-box {{
    border-radius: {radius}px;
    transition: border-color {anim} ease, box-shadow {anim} ease;
}}

.turn-timer-pill {{
    font-family: inherit;
    font-variant-numeric: tabular-nums;
    font-size: 0.85em;
    font-weight: 500;
    line-height: 1.0;
    opacity: 0.78;
    padding: 4px 9px;
    border-radius: 999px;
    background-color: alpha(@view_bg_color, 0.55);
}}

.model-picker-btn {{
    border-radius: 8px;
    min-height: 32px;
    padding: 0 8px;
    font-size: 0.88em;
    opacity: 0.88;
    transition: background-color {anim} ease, opacity {anim} ease;
}}

.model-picker-btn:hover {{
    opacity: 1.0;
}}

.composer-send-btn {{
    transition: opacity 160ms ease, background-color 160ms ease, color 160ms ease;
}}

.composer-send-btn:disabled {{
    opacity: 0.32;
}}

.agent-choice-card {{
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: {radius}px;
    padding: 12px 14px;
    transition: border-color {anim} ease, background-color {anim} ease;
}}

.agent-choice-card.selected,
.agent-choice-card:checked {{
    border: 2px solid @accent_bg_color;
    background-color: alpha(@accent_bg_color, 0.12);
}}

.brand-avatar {{
    border-radius: 6px;
}}
"#
    );

    APPEARANCE_PROVIDER.with(|cell| {
        let mut opt = cell.borrow_mut();
        let provider = opt.get_or_insert_with(|| {
            let p = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(
                &display,
                &p,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
            p
        });
        provider.load_from_string(&css);
    });
}

const BASE_CSS: &str = r#"
.sidebar-shell {
    background-color: @window_bg_color;
    border-right: 1px solid @borders;
}

.sidebar-status-bar {
    padding: 6px 10px;
    border-top: 1px solid @borders;
}

.connection-detail {
    font-size: 0.78em;
    opacity: 0.72;
}

.update-banner {
    background-color: alpha(@accent_bg_color, 0.10);
    border-color: alpha(@accent_color, 0.38);
}

.connection-banner {
    margin: 8px 16px 0 16px;
    padding: 8px 12px;
    border-radius: 10px;
    background-color: alpha(@warning_color, 0.12);
    border: 1px solid alpha(@warning_color, 0.40);
    transition: background-color 180ms ease, border-color 180ms ease;
}

.connection-banner-error {
    background-color: alpha(@error_color, 0.12);
    border-color: alpha(@error_color, 0.45);
}

.banner-action {
    border-radius: 8px;
    padding: 2px 10px;
}

.instance-btn {
    border-radius: 8px;
    padding: 4px 8px;
    transition: background-color 160ms ease;
}

.status-dot {
    min-width: 8px;
    min-height: 8px;
    border-radius: 999px;
    transition: background-color 220ms ease, box-shadow 220ms ease;
}

.status-connected {
    background-color: @success_color;
    box-shadow: 0 0 6px alpha(@success_color, 0.55);
}

.status-connecting {
    background-color: @warning_color;
    box-shadow: 0 0 6px alpha(@warning_color, 0.45);
    animation: status-pulse 1.2s ease-in-out infinite;
}

@keyframes status-pulse {
    0% { opacity: 1; }
    50% { opacity: 0.35; }
    100% { opacity: 1; }
}

.status-disconnected {
    background-color: @error_color;
}

.user-bubble {
    background-color: alpha(@accent_bg_color, 0.14);
    border: 1px solid alpha(@accent_bg_color, 0.25);
    border-radius: 12px;
    padding: 10px 14px;
    transition: background-color 180ms ease;
}

.assistant-bubble {
    padding: 4px 2px;
}

.code-block {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 10px;
}

.code-header {
    padding: 4px 10px;
    border-bottom: 1px solid @borders;
    background-color: alpha(@view_bg_color, 0.5);
}

.code-lang {
    font-size: 0.85em;
    opacity: 0.75;
}

.code-content {
    font-family: "Adwaita Mono", "JetBrains Mono", "Fira Code", monospace;
    font-size: 0.92em;
    padding: 8px 12px;
}

.tool-card {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 10px;
    transition: border-color 180ms ease, background-color 180ms ease;
}

.tool-card:hover {
    border-color: alpha(@accent_bg_color, 0.45);
}

.tool-card-header {
    padding: 6px 10px;
    border-radius: 10px;
}

.tool-card-body {
    border-top: 1px solid @borders;
    padding: 6px 10px;
}

.chat-jump-latest {
    background: @card_bg_color;
    border: 1px solid @borders;
    box-shadow: 0 2px 8px alpha(black, 0.13);
    min-height: 32px;
    padding: 2px 12px;
}
.chat-jump-latest:hover { background: shade(@card_bg_color, 0.94); }

.chat-find-bar {
    padding: 5px 12px;
    background: @view_bg_color;
    border-bottom: 1px solid @borders;
}
.markdown-table-scroll {
    border: 1px solid @borders;
    border-radius: 8px;
}
.markdown-table-cell {
    padding: 6px 9px;
    border-right: 1px solid @borders;
    border-bottom: 1px solid @borders;
}
.markdown-table-header {
    background-color: alpha(@view_fg_color, 0.07);
    font-weight: bold;
}

.chat-find-current { background: alpha(@accent_bg_color, 0.18); border-radius: 6px; }
.chat-outline {
    background: @view_bg_color;
    border: 1px solid @borders;
    border-radius: 12px;
    box-shadow: 0 4px 12px alpha(black, 0.18);
    padding: 8px;
}

.saved-history-preview {
    background-color: @view_bg_color;
    border-bottom: 1px solid @borders;
    padding: 6px 12px 8px;
}
.saved-history-row {
    background-color: @card_bg_color;
    border-radius: 10px;
    padding: 8px 10px;
}
.saved-history-explanation { color: alpha(@window_fg_color, 0.79); }
.tool-steps-body {
    border-top: 1px solid @borders;
    padding: 5px 7px 7px;
}
.tool-detail-title { font-weight: 650; color: @window_fg_color; }
.tool-copy { padding: 2px 6px; min-height: 23px; }
.tool-preview { background: alpha(@window_fg_color, 0.045); border-radius: 6px; }
.tool-preview-text { padding: 5px 7px; }
.tool-preview-note { color: alpha(@window_fg_color, 0.79); }
.tool-summary { color: alpha(@window_fg_color, 0.72); }
.tool-summary-mono {
    font-family: "Adwaita Mono", "JetBrains Mono", "Fira Code", monospace;
    font-size: 0.88em;
}
.tool-fields { padding: 6px 8px; }
.tool-field-key { font-weight: 600; color: alpha(@window_fg_color, 0.74); }
.tool-field-val { padding: 0; }
.tool-terminal-cmd { padding: 6px 8px; }
.tool-exit-badge {
    padding: 1px 6px;
    border-radius: 999px;
    font-family: "Adwaita Mono", "JetBrains Mono", "Fira Code", monospace;
    font-size: 0.82em;
    font-weight: 600;
}
.tool-exit-ok { background: alpha(@success_color, 0.16); color: @success_color; }
.tool-exit-err { background: alpha(@error_color, 0.16); color: @error_color; }
.tool-field-badge {
    padding: 1px 6px;
    border-radius: 6px;
    background: alpha(@window_fg_color, 0.08);
}
.tool-badge-yes { background: alpha(@success_color, 0.14); color: @success_color; }

.tool-chevron {
    transition: transform 200ms cubic-bezier(0.2, 0.8, 0.2, 1);
    opacity: 0.7;
}

.tool-chevron.expanded {
    transform: rotate(90deg);
}

.tool-icon {
    opacity: 0.85;
}

.tool-name {
    font-weight: 600;
    font-size: 0.92em;
}

.tool-status-label { color: alpha(@window_fg_color, 0.82); }

.tool-status-ok {
    color: @success_color;
}

.tool-status-err {
    color: @error_color;
}

.approval-card {
    background-color: alpha(@warning_color, 0.10);
    border: 1px solid alpha(@warning_color, 0.45);
    border-radius: 10px;
    padding: 10px 14px;
}

.approval-card.clarification {
    background-color: alpha(@accent_color, 0.06);
    border-color: alpha(@accent_color, 0.28);
}

.composer-box {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 14px;
    padding: 4px 6px;
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.12);
    transition: border-color 180ms ease, box-shadow 180ms ease;
}

.composer-box:focus-within {
    border-color: alpha(@accent_bg_color, 0.65);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.12), 0 0 0 2px alpha(@accent_bg_color, 0.16);
}

.composer-toolbar .composer-icon-btn {
    min-width: 32px;
    min-height: 32px;
    padding: 0;
}

.composer-box textview,
.composer-box textview text {
    background-color: transparent;
    background-image: none;
}

/* Adwaita gives every textview a fat min-height (~58px allocation for a
   single line), which made the composer input area tower over the
   placeholder/text line. Pin our composer textview to a true
   single-line minimum so the input area can shrink to one line and the
   text + placeholder can sit vertically centered in it. */
.composer-box textview {
    min-height: 18px;
    min-width: 0;
}

.composer-box scrolledwindow {
    min-height: 0;
}

/* GtkScrolledWindow's minimum height is dictated by the vertical
   scrollbar's theme min-height (~58px in Adwaita), even when the input
   is a single line and no scrollbar is shown. Let the composer shrink
   to its real content; the scrollbar still keeps its natural size once
   the input actually overflows. */
.composer-box scrolledwindow > scrollbar {
    min-height: 0;
    padding-top: 0;
    padding-bottom: 0;
    border-top-width: 0;
    border-bottom-width: 0;
}

.composer-box scrolledwindow > scrollbar.vertical slider {
    min-height: 0;
    margin-top: 0;
    margin-bottom: 0;
    border-top-width: 0;
    border-bottom-width: 0;
}

.attachment-chip {
    background-color: alpha(@view_bg_color, 0.55);
    border: 1px solid alpha(@borders, 0.9);
    border-radius: 10px;
    padding: 3px 4px;
}

.attachment-thumb {
    border-radius: 6px;
    border: 1px solid alpha(@borders, 0.8);
}

.attachment-name {
    font-size: 0.88em;
}

.attachment-remove {
    min-width: 22px;
    min-height: 22px;
    padding: 0;
}

window.transparent-window,
window.background.transparent-window,
.transparent-window {
    background-color: transparent;
    background-image: none;
    background: none;
    box-shadow: none;
}

/* Slash-command popover: keep corners round (the list inside must not
   paint a square background over the popover's rounded contents). */
popover.slash-popover > contents {
    padding: 4px;
    border-radius: 14px;
    background-color: @window_bg_color;
    transition: opacity 140ms ease;
}

.slash-scroll,
.slash-scroll > viewport {
    background: transparent;
}

.slash-command-list {
    background: transparent;
}

.slash-command-list > row {
    border-radius: 10px;
    margin: 1px 2px;
    transition: background-color 120ms ease;
}

.slash-command-list > row:hover {
    background-color: alpha(@fg_color, 0.06);
}

.slash-command-list > row:selected {
    background-color: alpha(@accent_bg_color, 0.22);
}

/* Generic popover entrance + row hover motion */
popover > contents {
    transition: opacity 140ms ease;
}

.navigation-sidebar > row {
    border-radius: 10px;
    margin: 1px 6px;
    transition: background-color 160ms ease, box-shadow 160ms ease;
}

.navigation-sidebar > row:hover:not(:selected) {
    background-color: alpha(@window_fg_color, 0.055);
}

.navigation-sidebar > row:selected {
    background-color: alpha(@accent_bg_color, 0.18);
    box-shadow: inset 0 0 0 1px alpha(@accent_bg_color, 0.24);
}

.navigation-sidebar > row:selected .session-title {
    color: @accent_color;
}

.session-title {
    font-weight: 600;
}

.session-time {
    font-variant-numeric: tabular-nums;
    opacity: 0.65;
}

.session-preview {
    opacity: 0.62;
}

.msg-enter {
    animation: msg-in 260ms cubic-bezier(0.2, 0.8, 0.2, 1);
}

@keyframes msg-in {
    from { opacity: 0; transform: translateY(6px); }
    to { opacity: 1; transform: translateY(0); }
}

.empty-state-badge {
    background-color: alpha(@accent_bg_color, 0.14);
    border: 1px solid alpha(@accent_bg_color, 0.28);
    border-radius: 999px;
    padding: 14px;
    color: @accent_color;
}

.empty-state-title {
    font-size: 1.45em;
    font-weight: 700;
}

.empty-state-subtitle {
    font-size: 0.95em;
}

.model-picker-btn,
.instance-btn {
    transition: background-color 140ms ease;
}

button.model-picker-provider { min-height: 24px; padding: 2px 6px; margin-top: 4px; opacity: 0.78; font-weight: 600; }
button.model-picker-provider:hover { opacity: 1.0; }

.desktop-metric { background: alpha(@window_fg_color, 0.045); padding: 14px; border-radius: 10px; }
.usage-input { background-color: @accent_color; }
.usage-output { background-color: @success_color; }
.usage-in-label { color: @accent_color; }
.usage-out-label { color: @success_color; }
.desktop-page-body { padding: 14px 24px 24px; }
.workspace-pane-body { padding: 10px 12px 16px; }
.workspace-shortcuts { padding: 0 4px; }
.workspace-shortcut { min-height: 23px; padding: 1px 7px; color: alpha(@window_fg_color, 0.78); }
.workspace-shortcut:hover, .workspace-shortcut:focus-visible { color: @window_fg_color; }
.workspace-change-count { background: alpha(@accent_color, 0.13); color: @window_fg_color; border-radius: 6px; padding: 0 4px; }

.desktop-item { padding: 10px 6px; border-bottom: 1px solid alpha(@window_fg_color, 0.075); }
.desktop-editor { border: 1px solid @borders; border-radius: 9px; }
.desktop-status { border-top: 1px solid alpha(@window_fg_color, 0.10); padding: 1px 9px; }
.desktop-status button { min-height: 22px; min-width: 20px; padding: 1px 6px; font-size: 0.85em; font-weight: 400; color: alpha(@window_fg_color,0.72); }
.desktop-status button:hover { color: @window_fg_color; }
.desktop-status image { -gtk-icon-size: 14px; }

/* Desktop shell styling is scoped: switching to classic restores its exact
   original rules, and the composer keeps its own layout in both modes. */
.hermes-desktop:not(.dark-shell) { background-color: #f9faff; color: #333846; }
.hermes-desktop .sidebar-shell {
    background-color: #f2f5fc;
    border-right: 1px solid alpha(#234574, 0.10);
}
.hermes-desktop.dark-shell .sidebar-shell {
    background-color: mix(@window_bg_color, #131926, 0.36);
    border-right-color: alpha(white, 0.06);
}
.hermes-desktop .chat-header {
    border-bottom: 1px solid alpha(@accent_color, 0.18);
}
.hermes-desktop .chat-header button,
.hermes-desktop .sidebar-shell headerbar button {
    color: alpha(@window_fg_color, 0.7);
    min-height: 26px;
    min-width: 26px;
    font-weight: 500;
}
.hermes-desktop .chat-header .desktop-title { color: @window_fg_color; }
.desktop-navigation { padding: 6px 10px 12px; }
.desktop-navigation button, .session-menu button {
    min-height: 26px;
    padding: 3px 10px;
    border-radius: 6px;
    font-weight: 500;
}
.desktop-navigation image, .session-menu image { opacity: 0.68; margin-right: 4px; }
.hermes-desktop .navigation-sidebar { padding: 0; background-color: transparent; }
.hermes-desktop .navigation-sidebar > row {
    border-radius: 6px;
    margin: 1px 9px;
    min-height: 25px;
    padding: 3px 10px;
}
.hermes-desktop .navigation-sidebar > row.section-row,
.hermes-desktop .navigation-sidebar > row.section-row:hover {
    background: transparent;
    padding: 0;
    margin: 4px 11px 1px;
}
.section-row .section-label, .section-row .section-count {
    color: alpha(@accent_color, 0.9);
    font-size: 0.79em;
    font-weight: 700;
    letter-spacing: 0.5px;
    padding: 0 5px;
    min-height: 24px;
}
.section-row .section-label image { -gtk-icon-size: 13px; }
.section-row .group-button { min-width: 24px; min-height: 24px; padding: 0; opacity: 0.66; }
.section-row .group-button image { -gtk-icon-size: 14px; }
.section-row .pin-hint { opacity: 0.79; margin: 0 0 7px 24px; }
.hermes-desktop .session-title { font-weight: 400; font-size: 0.96em; }
.hermes-desktop .session-title.unread { font-weight: 650; }
.session-meta { font-size: 0.78em; opacity: 0.72; }
.session-marker { min-width: 6px; min-height: 6px; border-radius: 99px; background-color: alpha(@window_fg_color, 0.23); }
.session-marker.unread, row:selected .session-marker { background-color: @accent_color; }
.session-marker.session-color-amber, row:selected .session-marker.session-color-amber { background-color: #f59e0b; }
.session-marker.session-color-blue, row:selected .session-marker.session-color-blue { background-color: #3b82f6; }
.session-marker.session-color-green, row:selected .session-marker.session-color-green { background-color: #22c55e; }
.session-marker.session-color-purple, row:selected .session-marker.session-color-purple { background-color: #a855f7; }
.session-marker.session-color-rose, row:selected .session-marker.session-color-rose { background-color: #f43f5e; }
.session-marker.session-color-teal, row:selected .session-marker.session-color-teal { background-color: #14b8a6; }
.session-marker.running { background-color: @success_color; }
.session-marker.needs-input, row:selected .session-marker.needs-input { background-color: @warning_color; }
.session-color-swatch { min-width: 14px; min-height: 14px; border-radius: 999px; border: 1px solid alpha(@window_fg_color, 0.25); }
.session-color-swatch.session-color-amber { background-color: #f59e0b; }
.session-color-swatch.session-color-blue { background-color: #3b82f6; }
.session-color-swatch.session-color-green { background-color: #22c55e; }
.session-color-swatch.session-color-purple { background-color: #a855f7; }
.session-color-swatch.session-color-rose { background-color: #f43f5e; }
.session-color-swatch.session-color-teal { background-color: #14b8a6; }
.session-color-btn { min-width: 26px; min-height: 26px; padding: 3px; border-radius: 999px; }
.session-color-btn.active { outline: 2px solid @accent_color; outline-offset: 1px; }
.hermes-desktop .navigation-sidebar > row:selected {
    background-color: alpha(@accent_bg_color, 0.10);
    box-shadow: none;
}
.composer-placeholder { color: alpha(@window_fg_color, 0.78); }
.rail-action { padding: 6px 8px; }
.rail-action:disabled { opacity: 0.62; }
.attachment-disclosure { min-height: 20px; padding: 1px 6px; }
.composer-note { color: @window_fg_color; margin: 3px 8px; }
.gateway-notice { padding: 8px 12px; border-left: 2px solid alpha(@accent_color, 0.55); background: alpha(@window_fg_color, 0.035); }
.desktop-navigation button.current-destination { background-color: alpha(@accent_color, 0.14); color: @accent_color; }
.session-row button.row-actions { padding: 0; min-width: 24px; min-height: 24px; color: alpha(currentColor, 0.7); }
.hermes-wordmark { color: #154ee7; }
.dark-shell .hermes-wordmark { color: #80a9ff; }
.hermes-desktop .assistant-bubble { background-color: transparent; border: 0; box-shadow: none; padding: 6px 2px; }
.hermes-desktop .user-bubble {
    background-color: alpha(@accent_color, 0.025);
    border: 1px solid alpha(@accent_color, 0.16);
    border-radius: 6px;
    box-shadow: none;
}
.todo-panel {
    background-color: @card_bg_color;
    border: 1px solid @borders;
    border-radius: 8px;
    padding: 4px 8px;
}
.todo-panel-header { min-height: 26px; padding: 2px 4px; }
.todo-progress trough, .todo-progress progress { min-height: 3px; border-radius: 99px; }
.todo-row-active { color: @accent_color; font-weight: 600; }
.todo-row-done { opacity: 0.72; }
.todo-row-cancelled { opacity: 0.52; text-decoration: line-through; }
.todo-pill {
    font-size: 0.75em;
    font-variant-numeric: tabular-nums;
    padding: 1px 6px;
    border-radius: 999px;
    background-color: alpha(@accent_color, 0.14);
    color: @accent_color;
}
.message-timestamp { font-variant-numeric: tabular-nums; opacity: 0.72; }
"#;

#[derive(Debug, Parser, Clone, Default)]
#[command(
    name = "caduceus",
    version,
    about = "Native GTK4 client for Hermes Agent"
)]
pub struct Cli {
    #[arg(long)]
    pub daemon: bool,

    /// Open an independent peer window without taking over Spotlight or MCP.
    #[arg(long)]
    pub new_window: bool,

    #[arg(long, conflicts_with = "instance")]
    pub profile: Option<String>,

    #[arg(long)]
    pub instance: Option<String>,

    #[arg(long)]
    pub session: Option<String>,

    #[arg(long, alias = "toggle-spotlight")]
    pub spotlight: bool,

    #[arg(long)]
    pub debug_ws: bool,
}

fn load_css(app_cfg: &AppearanceConfig) {
    let Some(display) = gtk4::gdk::Display::default() else {
        return;
    };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(&[BASE_CSS, include_str!("ui/spotlight/style.css")].join("\n"));
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    apply_appearance_css(app_cfg);

    let user_css = Config::user_css_path();
    if user_css.exists() {
        let user_provider = gtk4::CssProvider::new();
        user_provider.load_from_path(&user_css);
        gtk4::style_context_add_provider_for_display(
            &display,
            &user_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER,
        );
    }
}

fn main() -> gtk4::glib::ExitCode {
    let initial_cli = Cli::parse();

    let env_filter = if initial_cli.debug_ws {
        "caduceus=debug,info"
    } else {
        "caduceus=info,warn"
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(env_filter)),
        )
        .with_writer(std::io::stderr)
        .init();

    let peer = initial_cli.new_window
        || initial_cli.profile.is_some()
        || initial_cli.instance.is_some()
        || initial_cli.session.is_some();
    let mut flags = gio::ApplicationFlags::HANDLES_COMMAND_LINE;
    if peer {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();

    let ui_tx_cell: Rc<RefCell<Option<async_channel::Sender<UiCommand>>>> =
        Rc::new(RefCell::new(None));
    let state_cell: Rc<RefCell<Option<Rc<RefCell<AppState>>>>> = Rc::new(RefCell::new(None));
    let main_win_cell: Rc<RefCell<Option<ui::main_window::MainWindow>>> =
        Rc::new(RefCell::new(None));
    let spotlight_cell: Rc<RefCell<Option<ui::spotlight::SpotlightWindow>>> =
        Rc::new(RefCell::new(None));
    let overlay_cell: Rc<RefCell<Option<ui::overlay::PointerOverlay>>> =
        Rc::new(RefCell::new(None));
    let hold_guard: Rc<RefCell<Option<gio::ApplicationHoldGuard>>> = Rc::new(RefCell::new(None));

    let startup_debug_ws = initial_cli.debug_ws;
    let ui_tx_startup = ui_tx_cell.clone();
    let state_startup = state_cell.clone();
    let main_win_startup = main_win_cell.clone();
    let spotlight_startup = spotlight_cell.clone();
    let overlay_startup = overlay_cell.clone();

    app.connect_startup(move |app| {
        let mut config = Config::load_or_create();
        config.peer_window = peer;
        let target = if let Some(name) = &initial_cli.profile {
            match config.register_profile(name) {
                Ok(id) => Some(id),
                Err(err) => {
                    tracing::error!("{err}");
                    app.quit();
                    return;
                }
            }
        } else {
            initial_cli
                .instance
                .clone()
                .or_else(|| config.hermes.startup_instance_id.clone())
        };
        if let Some(id) = target {
            if let Err(err) = config.select_instance(&id) {
                tracing::warn!("{err}");
                if peer {
                    app.quit();
                    return;
                }
            }
        }
        load_css(&config.appearance);

        let (ui_tx, ui_rx) = async_channel::unbounded::<UiCommand>();
        let (ev_tx, ev_rx) = async_channel::unbounded::<BackendEvent>();

        let mut state = AppState::new(config.clone());
        state.startup_session = initial_cli.session.clone();
        let app_state = Rc::new(RefCell::new(state));

        let ws_cfg = config.clone();
        let ws_ev_tx = ev_tx.clone();
        let mcp_ev_tx = ev_tx.clone();
        let icon_ev_tx = ev_tx.clone();
        std::thread::Builder::new()
            .name("caduceus-tokio".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("failed to build tokio runtime");
                rt.block_on(async move {
                    let mcp_bind = ws_cfg.overlay.mcp_bind.clone();
                    let mcp_auth_token = ws_cfg.overlay.mcp_auth_token.clone();
                    if !peer {
                        tokio::spawn(async move {
                            mcp_overlay::run_server(mcp_bind, mcp_auth_token, mcp_ev_tx).await;
                        });
                    }
                    tokio::spawn(async move {
                        ui::icons::ensure_brand_icons_cached(icon_ev_tx).await;
                    });
                    ws::client::run_backend(ws_cfg, startup_debug_ws, ui_rx, ws_ev_tx).await;
                });
            })
            .expect("failed to spawn tokio background thread");

        let main_win = ui::main_window::MainWindow::new(app, app_state.clone(), ui_tx.clone());
        let spotlight = ui::spotlight::SpotlightWindow::new(app, app_state.clone(), ui_tx.clone());
        spotlight.set_open_in_main_handler(main_win.clone());
        let overlay = ui::overlay::PointerOverlay::new(app, app_state.clone());

        *ui_tx_startup.borrow_mut() = Some(ui_tx.clone());
        *state_startup.borrow_mut() = Some(app_state.clone());
        *main_win_startup.borrow_mut() = Some(main_win.clone());
        *spotlight_startup.borrow_mut() = Some(spotlight.clone());
        *overlay_startup.borrow_mut() = Some(overlay.clone());

        let mw_ev = main_win.clone();
        let sp_ev = spotlight.clone();
        let ov_ev = overlay.clone();
        let st_ev = app_state.clone();
        let tx_ev = ui_tx.clone();

        gtk4::glib::spawn_future_local(async move {
            while let Ok(event) = ev_rx.recv().await {
                ui::handle_backend_event(event, &st_ev, &mw_ev, &sp_ev, &ov_ev, &tx_ev);
            }
        });
    });

    let main_win_cmd = main_win_cell.clone();
    let spotlight_cmd = spotlight_cell.clone();
    let hold_cmd = hold_guard.clone();

    app.connect_command_line(move |app, cmd_line| {
        let args: Vec<std::ffi::OsString> = cmd_line.arguments();
        let parsed = Cli::try_parse_from(&args).unwrap_or(Cli {
            daemon: false,
            spotlight: false,
            debug_ws: false,
            ..Default::default()
        });

        if parsed.daemon {
            if hold_cmd.borrow().is_none() {
                *hold_cmd.borrow_mut() = Some(app.hold());
            }
            if let Some(mw) = main_win_cmd.borrow().as_ref() {
                mw.set_daemon_mode(true);
            }
            tracing::info!("Caduceus daemon mode active");
        } else if parsed.spotlight {
            if hold_cmd.borrow().is_none() {
                *hold_cmd.borrow_mut() = Some(app.hold());
            }
            if let Some(mw) = main_win_cmd.borrow().as_ref() {
                mw.set_daemon_mode(true);
            }
            if let Some(sp) = spotlight_cmd.borrow().as_ref() {
                sp.toggle();
            }
        } else if let Some(mw) = main_win_cmd.borrow().as_ref() {
            mw.present();
        }

        0
    });

    app.run()
}
