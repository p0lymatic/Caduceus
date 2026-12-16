use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub hermes: HermesConfig,
    pub screenshot: ScreenshotConfig,
    pub spotlight: SpotlightConfig,
    pub overlay: OverlayConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HermesConfig {
    pub ws_url: String,
    pub auth_token: String,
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
            ws_url: "ws://127.0.0.1:8765/api/ws".to_string(),
            auth_token: String::new(),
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
            hermes: HermesConfig::default(),
            screenshot: ScreenshotConfig::default(),
            spotlight: SpotlightConfig::default(),
            overlay: OverlayConfig::default(),
        }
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

    pub fn load_or_create() -> Self {
        let path = Self::config_path();
        if path.exists() {
            match fs::read_to_string(&path) {
                Ok(content) => match toml::from_str::<Config>(&content) {
                    Ok(cfg) => return cfg,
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
        assert_eq!(parsed.hermes.ws_url, "ws://127.0.0.1:8765/api/ws");
        assert_eq!(parsed.screenshot.max_width, 1280);
        assert_eq!(parsed.screenshot.jpeg_quality, 80);
        assert!(parsed.screenshot.hide_window_during_capture);
        assert_eq!(parsed.spotlight.width, 760);
        assert_eq!(parsed.spotlight.max_height, 620);
        assert!(parsed.spotlight.hide_on_focus_lost);
        assert_eq!(parsed.overlay.mcp_bind, "127.0.0.1:9741");
        assert_eq!(parsed.overlay.top_bar_offset_px, 32);
        assert_eq!(parsed.overlay.default_duration_sec, 8);
    }
}
