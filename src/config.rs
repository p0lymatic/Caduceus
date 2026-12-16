use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    #[default]
    Hermes,
    OpenClaw,
    Acp,
}

impl AgentKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Hermes => "Hermes",
            Self::OpenClaw => "OpenClaw",
            Self::Acp => "ACP",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HermesInstance {
    pub id: String,
    pub name: String,
    pub kind: AgentKind,
    pub ws_url: String,
    pub auth_token: String,
    pub acp_command: String,
    pub acp_args: Vec<String>,
    pub is_local: bool,
}

impl Default for HermesInstance {
    fn default() -> Self {
        Self {
            id: "local".to_string(),
            name: "Локальный".to_string(),
            kind: AgentKind::Hermes,
            ws_url: "ws://127.0.0.1:9119/api/ws".to_string(),
            auth_token: String::new(),
            acp_command: String::new(),
            acp_args: Vec::new(),
            is_local: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppearanceConfig {
    pub font_size: u32,
    pub mono_font: String,
    pub code_font_size: u32,
    pub card_radius: u32,
    pub message_spacing: String,
    pub chat_max_width: i32,
    pub bubble_style: String,
    pub accent_preset: String,
    pub animations_enabled: bool,
    pub composer_two_row: bool,
    pub composer_show_model: bool,
    pub composer_show_timer: bool,
    pub composer_show_context: bool,
    pub composer_max_height: i32,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            font_size: 14,
            mono_font: "JetBrains Mono".to_string(),
            code_font_size: 13,
            card_radius: 12,
            message_spacing: "normal".to_string(),
            chat_max_width: 880,
            bubble_style: "filled".to_string(),
            accent_preset: "system".to_string(),
            animations_enabled: true,
            composer_two_row: true,
            composer_show_model: true,
            composer_show_timer: true,
            composer_show_context: true,
            composer_max_height: 180,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub onboarding_completed: bool,
    pub language: String,
    pub hermes: HermesConfig,
    pub appearance: AppearanceConfig,
    pub screenshot: ScreenshotConfig,
    pub spotlight: SpotlightConfig,
    pub overlay: OverlayConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HermesConfig {
    pub ws_url: String,
    pub auth_token: String,
    pub active_instance_id: String,
    pub instances: Vec<HermesInstance>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScreenshotConfig {
    pub max_width: u32,
    pub jpeg_quality: u8,
    pub hide_window_during_capture: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SpotlightConfig {
    pub width: i32,
    pub max_height: i32,
    pub hide_on_focus_lost: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OverlayConfig {
    pub mcp_bind: String,
    pub top_bar_offset_px: i32,
    pub default_duration_sec: u64,
}

impl Default for HermesConfig {
    fn default() -> Self {
        Self {
            ws_url: "ws://127.0.0.1:9119/api/ws".to_string(),
            auth_token: String::new(),
            active_instance_id: "local".to_string(),
            instances: vec![HermesInstance::default()],
        }
    }
}

impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            max_width: 1280,
            jpeg_quality: 80,
            hide_window_during_capture: true,
        }
    }
}

impl Default for SpotlightConfig {
    fn default() -> Self {
        Self {
            width: 760,
            max_height: 620,
            hide_on_focus_lost: true,
        }
    }
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            mcp_bind: "127.0.0.1:9741".to_string(),
            top_bar_offset_px: 32,
            default_duration_sec: 8,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            onboarding_completed: false,
            language: "auto".to_string(),
            hermes: HermesConfig::default(),
            appearance: AppearanceConfig::default(),
            screenshot: ScreenshotConfig::default(),
            spotlight: SpotlightConfig::default(),
            overlay: OverlayConfig::default(),
        }
    }
}

pub fn normalize_ws_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "ws://127.0.0.1:9119/api/ws".to_string();
    }
    let converted = if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        format!("ws://{trimmed}")
    };

    let (base, query) = match converted.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (converted.as_str(), None),
    };

    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let path_start = base[scheme_end..].find('/').map(|i| scheme_end + i);
    let normalized_base = match path_start {
        None => format!("{}/api/ws", base.trim_end_matches('/')),
        Some(idx) => {
            let path = &base[idx..];
            if path.is_empty() || path == "/" {
                format!("{}/api/ws", &base[..idx])
            } else {
                base.to_string()
            }
        }
    };

    match query {
        Some(q) if !q.is_empty() => format!("{normalized_base}?{q}"),
        _ => normalized_base,
    }
}

impl Config {
    pub fn config_dir() -> PathBuf {
        if let Some(proj) = ProjectDirs::from("poly", "caduceus", "caduceus") {
            proj.config_dir().to_path_buf()
        } else {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            PathBuf::from(home).join(".config").join("caduceus")
        }
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn user_css_path() -> PathBuf {
        Self::config_dir().join("style.css")
    }

    pub fn active_instance(&self) -> HermesInstance {
        self.hermes
            .instances
            .iter()
            .find(|i| i.id == self.hermes.active_instance_id)
            .cloned()
            .unwrap_or_else(|| HermesInstance {
                id: "local".to_string(),
                name: "Локальный".to_string(),
                kind: AgentKind::Hermes,
                ws_url: normalize_ws_url(&self.hermes.ws_url),
                auth_token: self.hermes.auth_token.clone(),
                acp_command: String::new(),
                acp_args: Vec::new(),
                is_local: true,
            })
    }

    fn migrate(&mut self) -> bool {
        let mut changed = false;
        let old_url = self.hermes.ws_url.trim().to_string();
        if old_url.contains("127.0.0.1:8765") || old_url == "ws://127.0.0.1:9119" {
            self.hermes.ws_url = "ws://127.0.0.1:9119/api/ws".to_string();
            changed = true;
        } else {
            let norm = normalize_ws_url(&old_url);
            if norm != old_url {
                self.hermes.ws_url = norm;
                changed = true;
            }
        }

        if !self.hermes.instances.iter().any(|i| i.id == "local") {
            self.hermes.instances.insert(0, HermesInstance::default());
            changed = true;
        }

        for inst in &mut self.hermes.instances {
            if inst.kind == AgentKind::Hermes {
                let norm = normalize_ws_url(&inst.ws_url);
                if norm != inst.ws_url {
                    inst.ws_url = norm;
                    changed = true;
                }
            }
        }

        if self.hermes.active_instance_id.trim().is_empty()
            || !self
                .hermes
                .instances
                .iter()
                .any(|i| i.id == self.hermes.active_instance_id)
        {
            self.hermes.active_instance_id = "local".to_string();
            changed = true;
        }

        changed
    }

    pub fn load_or_create() -> Self {
        let path = Self::config_path();
        if path.exists() {
            match fs::read_to_string(&path) {
                Ok(content) => match toml::from_str::<Config>(&content) {
                    Ok(mut cfg) => {
                        if cfg.migrate() {
                            let _ = cfg.save();
                        }
                        return cfg;
                    }
                    Err(err) => {
                        tracing::warn!("Failed to parse config at {}: {}", path.display(), err);
                    }
                },
                Err(err) => {
                    tracing::warn!("Failed to read config at {}: {}", path.display(), err);
                }
            }
        }
        let cfg = Config::default();
        if let Err(err) = cfg.save() {
            tracing::warn!("Failed to write default config: {}", err);
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
        }
        let content = toml::to_string_pretty(self).map_err(|e| format!("toml serialize: {e}"))?;
        fs::write(&path, content).map_err(|e| format!("write {}: {e}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_roundtrip() {
        let cfg = Config::default();
        let toml_str = toml::to_string_pretty(&cfg).expect("serialize default config");
        let parsed: Config = toml::from_str(&toml_str).expect("deserialize default config");
        assert_eq!(cfg, parsed);
        assert_eq!(parsed.hermes.ws_url, "ws://127.0.0.1:9119/api/ws");
        assert_eq!(parsed.hermes.active_instance_id, "local");
        assert_eq!(parsed.hermes.instances.len(), 1);
        assert_eq!(parsed.appearance.font_size, 14);
        assert_eq!(parsed.appearance.mono_font, "JetBrains Mono");
        assert!(!parsed.onboarding_completed);
    }

    #[test]
    fn test_normalize_ws_url() {
        assert_eq!(
            normalize_ws_url("ws://127.0.0.1:9119"),
            "ws://127.0.0.1:9119/api/ws"
        );
        assert_eq!(
            normalize_ws_url("http://127.0.0.1:9119/"),
            "ws://127.0.0.1:9119/api/ws"
        );
        assert_eq!(
            normalize_ws_url("https://hermes.example.com"),
            "wss://hermes.example.com/api/ws"
        );
        assert_eq!(
            normalize_ws_url("ws://100.64.0.2:9119/api/ws?token=abc"),
            "ws://100.64.0.2:9119/api/ws?token=abc"
        );
    }
}
