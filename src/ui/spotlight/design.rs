//! A tiny per-card provider keeps the live preview and real window independent.
use super::*;
use crate::{
    config::spotlight::{Look, SpotlightConfig, BUILTINS},
    i18n::ResolvedLang as Lang,
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn name(cfg: &SpotlightConfig, id: &str, l: Lang) -> String {
    match id {
        "minimal" => l.t("Минимализм", "Minimal", "Minimal"),
        "compact" => l.t("Компактный", "Compact", "Kompakt"),
        "paper" => l.t("Бумага", "Paper", "Papier"),
        "terminal" => l.t("Терминал", "Terminal", "Terminal"),
        "capsule" => l.t("Капсула", "Capsule", "Kapsel"),
        "glass" => l.t("Стекло", "Glass", "Glas"),
        "classic" => l.t("Классический", "Classic", "Klassisch"),
        _ => cfg
            .variants
            .get(id)
            .map(|p| p.name.as_str())
            .unwrap_or("Spotlight"),
    }
    .to_string()
}

pub(super) fn preset_label(cfg: &SpotlightConfig, id: &str, l: Lang) -> String {
    let mut text = name(cfg, id, l);
    if BUILTINS.contains(&id) && cfg.variants.contains_key(id) {
        text += "  ·"
    }
    text
}

pub(super) fn placeholder(look: &Look, l: Lang) -> &str {
    if look.placeholder.is_empty() {
        match look.base.as_str() {
            "compact" | "terminal" => l.t("Запрос…", "Prompt…", "Anfrage…"),
            "glass" => l.t("Спросить Caduceus…", "Ask Caduceus…", "Caduceus fragen…"),
            _ => l.t("Спросить…", "Ask…", "Fragen…"),
        }
    } else {
        &look.placeholder
    }
}

pub(super) fn rgb(s: &str) -> (f64, f64, f64) {
    let value = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0);
    (
        ((value >> 16) & 255) as f64 / 255.,
        ((value >> 8) & 255) as f64 / 255.,
        (value & 255) as f64 / 255.,
    )
}
fn dark(s: &str) -> bool {
    let (r, g, b) = rgb(s);
    let lin = |v: f64| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b) < 0.179
}
pub(super) struct Palette {
    pub bg: String,
    pub fg: String,
    pub accent: String,
    dark: bool,
}
impl Palette {
    pub fn new(look: &Look) -> Self {
        let mode = match look.scheme.as_str() {
            "light" => false,
            "dark" => true,
            _ => adw::StyleManager::default().is_dark(),
        };
        let liquid = look.surface == "liquid";
        let bg = if look.background.is_empty() {
            match (mode, liquid) {
                (true, true) => "#1c2234",
                (false, true) => "#f7f9ff",
                (true, false) => "#252528",
                _ => "#fcfcfd",
            }
            .into()
        } else {
            look.background.clone()
        };
        let is_dark = dark(&bg);
        let fg = if look.foreground.is_empty() {
            match (is_dark, liquid) {
                (true, true) => "#eff3ff",
                (false, true) => "#242d45",
                (true, false) => "#f5f5f6",
                _ => "#222226",
            }
            .into()
        } else {
            look.foreground.clone()
        };
        let accent = if look.accent.is_empty() {
            match (is_dark, liquid) {
                (true, true) => "#8aafff",
                (false, true) => "#4164de",
                (true, false) => "#a5c4ff",
                _ => "#325eae",
            }
            .into()
        } else {
            look.accent.clone()
        };
        Self {
            bg,
            fg,
            accent,
            dark: is_dark,
        }
    }
}
pub(super) struct Skin {
    display: gdk::Display,
    provider: gtk4::CssProvider,
    class: String,
    last: RefCell<String>,
}
impl Drop for Skin {
    fn drop(&mut self) {
        gtk4::style_context_remove_provider_for_display(&self.display, &self.provider)
    }
}
impl Skin {
    pub fn new(card: &gtk4::Box) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let class = format!("spot-scope-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        card.add_css_class(&class);
        let display = card.display();
        let provider = gtk4::CssProvider::new();
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 12,
        );
        Self {
            display,
            provider,
            class,
            last: Default::default(),
        }
    }
    pub fn apply(&self, look: &Look, enabled: bool) -> Palette {
        let colors = Palette::new(look);
        let css = stylesheet(&self.class, look, &colors, enabled);
        if *self.last.borrow() != css {
            self.provider.load_from_string(&css);
            self.last.replace(css);
        }
        colors
    }
}
pub(super) fn close_time(look: &Look) -> u64 {
    (look.duration as u64 / 2).clamp(75, 220)
}

fn stylesheet(scope: &str, v: &Look, c: &Palette, enabled: bool) -> String {
    let prefix = format!(".spotlight-card.{scope}");
    let Palette {
        bg,
        fg,
        accent,
        dark: is_dark,
    } = c;
    let opacity = v.opacity as f64 / 100.;
    let shadow = if v.shadow == 0 {
        String::from("none")
    } else {
        format!(
            "0 7px 17px -3px rgba(0,0,0,{:.3})",
            (v.shadow as f64 / 100.) * if *is_dark { 1.35 } else { 0.87 }
        )
    };
    let focus = if dark(accent) { "#ffffff" } else { "#151518" };
    let bg_layer = if v.surface == "solid" {
        format!("alpha({bg},{opacity})")
    } else {
        format!("linear-gradient(125deg,alpha({bg},{opacity}),alpha(mix({bg},{accent},0.055),{opacity}))")
    };
    let font = if v.font.is_empty() {
        "inherit".to_owned()
    } else {
        format!("\"{}\"", v.font)
    };
    let radius = v.radius;
    let border = v.border;
    let edge = if *is_dark { 0.19 } else { 0.16 };
    let size = v.controls_size;
    let round = if v.buttons == "round" {
        100
    } else {
        (radius / 2).clamp(3, 14)
    };
    let (fill, ink) = if v.buttons == "flat" {
        ("transparent", fg.as_str())
    } else {
        (accent.as_str(), focus)
    };
    let (g, p) = (v.gutter, v.padding);
    let pad = (g + 6).clamp(12, 36);
    let icon_pad = (size - 16) / 2;
    let (entry, body, weight) = (v.input_size, v.answer_size, v.font_weight);
    let seam = if v.placement == "bottom" {
        "bottom"
    } else {
        "top"
    };
    let (last_t, last_b) = if v.placement == "bottom" {
        (7, 4)
    } else {
        (4, 7)
    };
    let bubble=match v.question.as_str(){
        "bubble"=>format!("background: alpha({accent},0.085); padding: 9px 13px; border-radius: {}px;",(radius/2).min(15)),
        "quote"=>format!("border-left: 2px solid alpha({accent},0.65); padding: 4px 11px; color: alpha({fg},0.78);"),
        _=>format!("color:alpha({fg},0.7); padding:2px 0 5px;")
    };
    let warning = if *is_dark { "#ff9b96" } else { "#bb3531" };
    let mut css = format!(
        r#"
{prefix} {{
    color: {fg}; background: {bg_layer}; font-size: {body}px;
    border: {border}px solid alpha({fg},{edge}); border-radius: {radius}px; box-shadow: {shadow};
}}
{prefix} .spotlight-input-row {{ padding: {p}px {g}px; }}
{prefix} .spotlight-entry, {prefix} .spotlight-assistant, {prefix} .spotlight-user-bubble {{ font-family: {font}; }}
{prefix} entry.spotlight-entry {{ font-size: {entry}px; font-weight: {weight}; caret-color: {accent}; }}
{prefix} entry.spotlight-entry > text {{ caret-color: {accent}; }}
{prefix} entry.spotlight-entry placeholder {{ color: alpha({fg},0.56); }}
{prefix} .spotlight-input-row button {{
    min-width: {size}px; min-height: {size}px; border-radius: {round}px; color:{fg};
}}
{prefix} .spotlight-screen image {{ margin: 0 {icon_pad}px; }}
{prefix} .spotlight-input-row button.spotlight-screen:checked {{ background:alpha({accent},0.13); color:{accent}; }}
{prefix} button.spotlight-send-btn.suggested-action {{ color:{ink}; background:{fill}; box-shadow:none; }}
{prefix} button.spotlight-send-btn.destructive-action {{ color:{warning}; background:alpha({warning},0.13); }}
{prefix} button.flat:hover {{ background-color: alpha({fg},0.072); }}
{prefix} .spotlight-status-row {{ padding:{last_t}px {g}px {last_b}px {pad}px; border-{seam}:1px solid alpha({fg},0.08); }}
{prefix} .spotlight-status-row spinner {{color:{accent};}}
{prefix} .spotlight-response-area {{ padding: 10px {pad}px 12px; border-{seam}:1px solid alpha({fg},0.095); }}
{prefix} .spotlight-user-bubble {{ {bubble} }}
{prefix} .code-block, {prefix} .tool-card, {prefix} .thinking-card {{
    color:{fg}; background:alpha({fg},0.045); border-color:alpha({fg},0.12);
}}
{prefix} .code-content, {prefix} .spotlight-assistant label {{color:inherit;}}
{prefix} .spotlight-assistant link {{color:{accent};}}
"#
    );
    if v.surface == "liquid" {
        css += &format!(
            r#"
{prefix}.spotlight-generating {{ border-color:alpha({accent},0.65);
    box-shadow:{shadow},0 0 9px alpha({accent},0.18); }}
"#
        );
    }
    if enabled && v.animation != "none" {
        css += &format!(
            r#"
{prefix}.spotlight-open {{ animation:spotlight-{} {}ms cubic-bezier(0.18,0.72,0.22,1); }}
{prefix}.spotlight-closing {{ animation:spotlight-out {}ms ease-in forwards; }}
"#,
            v.animation,
            v.duration,
            close_time(v)
        );
    }
    css
}
