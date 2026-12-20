//! Built-ins are immutable. Only overrides and user copies are stored in TOML.
//! This also keeps pre-preset configs' width, height and focus policy in force.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_RISE: i32 = 320;
pub const DEFAULT_IDLE_MINUTES: u32 = 3;
pub const MAX_IDLE_MINUTES: u32 = 24 * 60;
pub const BUILTINS: &[&str] = &[
    "minimal", "compact", "paper", "terminal", "capsule", "glass", "classic",
];
pub const SCHEMES: &[&str] = &["system", "light", "dark"];
pub const MARKS: &[&str] = &["search", "dot", "book", "terminal", "ring", "orb", "none"];
pub const ANIMATIONS: &[&str] = &["fade", "slide", "spring", "none"];
pub const CAMERA: &[&str] = &["auto", "icon", "label", "hidden"];
pub const SEND: &[&str] = &["auto", "show", "hidden"];
pub const QUESTION: &[&str] = &["plain", "bubble", "quote", "hidden"];
pub const SURFACES: &[&str] = &["solid", "tint", "liquid"];
pub const ACTIONS: &[&str] = &["flat", "filled", "round"];
pub const ALIGNMENT: &[&str] = &["top", "bottom"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SpotlightConfig {
    pub width: i32,
    pub max_height: i32,
    /// Logical pixels above the usual position, shared by every design.
    pub launch_rise: i32,
    pub always_on_top: bool,
    pub hide_on_focus_lost: bool,
    pub preset: String,
    pub variants: BTreeMap<String, Look>,
    pub clear_screen_after_send: bool,
    pub clear_on_close: bool,
    /// Zero keeps the current chat until the user resets it.
    pub new_chat_after_minutes: u32,
    pub remember_input: bool,
}
impl Default for SpotlightConfig {
    fn default() -> Self {
        Self {
            width: 760,
            max_height: 620,
            launch_rise: 0,
            always_on_top: false,
            hide_on_focus_lost: true,
            preset: "minimal".into(),
            variants: Default::default(),
            clear_screen_after_send: false,
            clear_on_close: false,
            new_chat_after_minutes: DEFAULT_IDLE_MINUTES,
            remember_input: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Look {
    pub name: String,
    pub base: String,
    pub scheme: String,
    pub surface: String,
    pub background: String,
    pub foreground: String,
    pub accent: String,
    pub font: String,
    pub input_size: i32,
    pub answer_size: i32,
    pub font_weight: i32,
    pub radius: i32,
    pub opacity: i32,
    pub shadow: i32,
    pub border: i32,
    pub padding: i32,
    pub gutter: i32,
    pub gap: i32,
    pub controls_size: i32,
    pub mark: String,
    pub camera: String,
    pub send: String,
    pub buttons: String,
    pub question: String,
    pub placement: String,
    pub placeholder: String,
    pub animation: String,
    pub duration: i32,
    pub activity_line: bool,
    pub show_status: bool,
    pub show_model: bool,
    pub show_timer: bool,
    pub show_spinner: bool,
    pub show_reasoning: bool,
    pub show_tools: bool,
    pub show_thumbnails: bool,
    pub show_copy: bool,
    pub show_open: bool,
    pub show_reset: bool,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            name: String::new(),
            base: "minimal".into(),
            scheme: "system".into(),
            surface: "solid".into(),
            background: String::new(),
            foreground: String::new(),
            accent: String::new(),
            font: String::new(),
            input_size: 17,
            answer_size: 15,
            font_weight: 400,
            radius: 16,
            opacity: 100,
            shadow: 22,
            border: 1,
            padding: 10,
            gutter: 13,
            gap: 6,
            controls_size: 34,
            mark: "search".into(),
            camera: "icon".into(),
            send: "auto".into(),
            buttons: "flat".into(),
            question: "plain".into(),
            placement: "top".into(),
            placeholder: String::new(),
            animation: "fade".into(),
            duration: 165,
            activity_line: false,
            show_status: true,
            show_model: false,
            show_timer: false,
            show_spinner: true,
            show_reasoning: true,
            show_tools: true,
            show_thumbnails: true,
            show_copy: true,
            show_open: true,
            show_reset: true,
        }
    }
}

impl Look {
    pub fn builtin(id: &str) -> Self {
        let mut a = Self::default();
        if BUILTINS.contains(&id) {
            a.base = id.into()
        }
        match id {
            "compact" => {
                a.radius = 10;
                a.shadow = 15;
                a.input_size = 15;
                a.answer_size = 14;
                a.mark = "dot".into();
                a.padding = 6;
                a.gutter = 8;
                a.gap = 3;
                a.controls_size = 28;
                a.send = "hidden".into();
                a.show_status = false;
                a.duration = 115;
                a.show_spinner = false;
                a.question = "hidden".into();
                a.activity_line = true;
            }
            "paper" => {
                a.scheme = "light".into();
                a.background = "#fbf8ef".into();
                a.foreground = "#302b24".into();
                a.accent = "#925034".into();
                a.font = "Serif".into();
                a.input_size = 19;
                a.answer_size = 17;
                a.mark = "book".into();
                a.radius = 9;
                a.shadow = 19;
                a.gutter = 17;
                a.padding = 13;
                a.gap = 9;
                a.question = "quote".into();
                a.send = "show".into();
                a.duration = 220;
            }
            "terminal" => {
                a.scheme = "dark".into();
                a.background = "#161917".into();
                a.foreground = "#e2ece4".into();
                a.accent = "#95dfa6".into();
                a.font = "Monospace".into();
                a.input_size = 16;
                a.answer_size = 14;
                a.radius = 5;
                a.padding = 8;
                a.gap = 4;
                a.mark = "terminal".into();
                a.animation = "slide".into();
                a.duration = 145;
                a.placement = "bottom".into();
                a.show_model = true;
                a.show_timer = true;
                a.show_spinner = false;
                a.activity_line = true;
                a.question = "quote".into();
                a.buttons = "flat".into();
            }
            "capsule" => {
                a.scheme = "dark".into();
                a.background = "#212126".into();
                a.accent = "#e3d5ab".into();
                a.mark = "ring".into();
                a.padding = 10;
                a.gutter = 12;
                a.controls_size = 38;
                a.radius = 32;
                a.border = 0;
                a.shadow = 38;
                a.send = "show".into();
                a.buttons = "round".into();
                a.camera = "auto".into();
                a.animation = "spring".into();
                a.duration = 260;
                a.question = "bubble".into();
            }
            "glass" => {
                a.surface = "liquid".into();
                a.mark = "orb".into();
                a.gap = 8;
                a.controls_size = 36;
                a.padding = 12;
                a.gutter = 14;
                a.input_size = 18;
                a.font_weight = 450;
                a.radius = 26;
                a.opacity = 98;
                a.shadow = 28;
                a.camera = "auto".into();
                a.send = "show".into();
                a.buttons = "round".into();
                a.question = "bubble".into();
                a.animation = "spring".into();
                a.duration = 290;
                a.show_model = true;
                a.show_timer = true;
                a.activity_line = true;
            }
            "classic" => {
                a.radius = 14;
                a.shadow = 40;
                a.padding = 8;
                a.gutter = 12;
                a.controls_size = 32;
                a.input_size = 16;
                a.mark = "dot".into();
                a.buttons = "filled".into();
                a.send = "show".into();
                a.camera = "icon".into();
                a.question = "bubble".into();
                a.show_timer = true;
                a.show_model = true;
                a.animation = "slide".into();
                a.duration = 210;
            }
            _ => {}
        }
        a
    }
    pub fn normalize(&mut self) {
        for (s, choices) in [
            (&mut self.base, BUILTINS),
            (&mut self.scheme, SCHEMES),
            (&mut self.mark, MARKS),
            (&mut self.surface, SURFACES),
            (&mut self.animation, ANIMATIONS),
            (&mut self.camera, CAMERA),
            (&mut self.send, SEND),
            (&mut self.question, QUESTION),
            (&mut self.buttons, ACTIONS),
            (&mut self.placement, ALIGNMENT),
        ] {
            if !choices.contains(&s.as_str()) {
                *s = choices[0].into()
            }
        }
        for color in [&mut self.background, &mut self.foreground, &mut self.accent] {
            if color.len() != 7
                || !color.starts_with('#')
                || !color[1..].bytes().all(|c| c.is_ascii_hexdigit())
            {
                color.clear()
            }
        }
        self.font
            .retain(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'));
        self.font = self.font.trim().chars().take(100).collect();
        self.placeholder = self
            .placeholder
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect();
        self.name = self
            .name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(52)
            .collect();
        for (v, lo, hi) in [
            (&mut self.input_size, 12, 30),
            (&mut self.answer_size, 11, 26),
            (&mut self.font_weight, 300, 800),
            (&mut self.radius, 0, 42),
            (&mut self.opacity, 60, 100),
            (&mut self.shadow, 0, 65),
            (&mut self.border, 0, 4),
            (&mut self.padding, 3, 26),
            (&mut self.gutter, 4, 36),
            (&mut self.controls_size, 26, 48),
            (&mut self.gap, 0, 20),
            (&mut self.duration, 70, 550),
        ] {
            *v = (*v).clamp(lo, hi)
        }
    }
}
impl SpotlightConfig {
    pub fn normalize(&mut self) {
        self.width = self.width.clamp(420, 1600);
        self.max_height = self.max_height.clamp(350, 1400);
        self.launch_rise = self.launch_rise.clamp(0, MAX_RISE);
        self.new_chat_after_minutes = if self.clear_on_close {
            0
        } else {
            self.new_chat_after_minutes.min(MAX_IDLE_MINUTES)
        };
        self.variants.retain(|id, profile| {
            profile.normalize();
            BUILTINS.contains(&id.as_str()) || (id.starts_with("user-") && !profile.name.is_empty())
        });
        if !BUILTINS.contains(&self.preset.as_str()) && !self.variants.contains_key(&self.preset) {
            self.preset = "minimal".into()
        }
    }
    pub fn ids(&self) -> Vec<String> {
        BUILTINS
            .iter()
            .map(|s| s.to_string())
            .chain(
                self.variants
                    .keys()
                    .filter(|k| k.starts_with("user-"))
                    .cloned(),
            )
            .collect()
    }
    pub fn look(&self) -> Look {
        self.variants
            .get(&self.preset)
            .cloned()
            .unwrap_or_else(|| Look::builtin(&self.preset))
    }
    pub fn change(&mut self, f: impl FnOnce(&mut Look)) {
        let mut v = self.look();
        f(&mut v);
        v.normalize();
        if v == Look::builtin(&self.preset) {
            self.variants.remove(&self.preset);
        } else {
            self.variants.insert(self.preset.clone(), v);
        }
    }
    pub fn save_copy(&mut self, name: &str, mut look: Look) -> bool {
        look.name = name.to_owned();
        look.normalize();
        if look.name.is_empty()
            || self
                .variants
                .values()
                .any(|v| v.name.to_lowercase() == look.name.to_lowercase())
        {
            return false;
        }
        self.preset = format!("user-{}", uuid::Uuid::new_v4().simple());
        self.variants.insert(self.preset.clone(), look);
        true
    }
    pub fn reset(&mut self) {
        let Some(old) = self.variants.remove(&self.preset) else {
            return;
        };
        if self.preset.starts_with("user-") {
            let mut look = Look::builtin(&old.base);
            look.name = old.name;
            self.variants.insert(self.preset.clone(), look);
        }
    }
    pub fn delete_copy(&mut self) {
        if self.preset.starts_with("user-") {
            let v = self.variants.remove(&self.preset).unwrap_or_default();
            self.preset = v.base;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_preferences_and_presets_roundtrip() {
        let mut s: SpotlightConfig =
            toml::from_str("width=940\nmax_height=560\nhide_on_focus_lost=false\n").unwrap();
        assert_eq!(s.preset, "minimal");
        assert_eq!(s.width, 940);
        assert!(!s.hide_on_focus_lost);
        assert_eq!(s.launch_rise, 0);
        s.launch_rise = 125;
        for id in BUILTINS {
            s.preset = (*id).into();
            let original = s.look();
            assert_eq!(original.base, *id);
            s.change(|v| v.radius = 41);
            assert_eq!(s.look().radius, 41);
            assert!(s.save_copy("Работа", s.look()));
            let saved = toml::to_string_pretty(&s).unwrap();
            let mut reread = toml::from_str::<SpotlightConfig>(&saved).unwrap();
            reread.normalize();
            assert_eq!(reread, s);
            assert!(!s.save_copy(" работа ", original.clone()));
            s.delete_copy();
            assert_eq!(s.preset, *id);
            assert_eq!(s.look().radius, 41);
            s.reset();
            assert_eq!(s.look(), original)
        }
    }
    #[test]
    fn invalid_theme_values_cannot_reach_css() {
        let mut s = SpotlightConfig::default();
        s.change(|v| {
            v.font = "Acme\";color: red; }".into();
            v.accent = "red; } * { background: black".into();
            v.input_size = 400;
            v.opacity = -10;
            v.animation = "bogus".into();
        });
        let look = s.look();
        assert_eq!(look.font, "Acmecolor red");
        assert!(look.accent.is_empty());
        assert_eq!((look.input_size, look.opacity), (30, 60));
        assert_eq!(look.animation, "fade");
        s.preset = "missing".into();
        s.normalize();
        assert_eq!(s.preset, "minimal")
    }
}
