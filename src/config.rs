pub mod models;
pub mod spotlight;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
pub use spotlight::SpotlightConfig;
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
    /// A named local Hermes home. Empty keeps automatic discovery.
    pub profile: String,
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
            profile: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarDensity {
    #[default]
    Compact,
    Comfortable,
    Detailed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarSort {
    #[default]
    Recent,
    Created,
    Status,
    Title,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TextDirection {
    #[default]
    Auto,
    Ltr,
    Rtl,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppearanceConfig {
    pub font_size: u32,
    pub chat_font: String,
    pub mono_font: String,
    pub code_font_size: u32,
    pub text_direction: TextDirection,
    pub card_radius: u32,
    pub message_spacing: String,
    pub sidebar_density: SidebarDensity,
    pub sidebar_sort: SidebarSort,
    pub show_timestamps: bool,
    pub expand_thinking: bool,
    pub raw_tool_calls: bool,
    pub show_statusbar: bool,
    pub statusbar_hidden_items: Vec<String>,
    pub collapsed_providers: Vec<String>,
    pub chat_max_width: i32,
    pub bubble_style: String,
    pub user_bubble_transparency: u8,
    pub accent_preset: String,
    pub animations_enabled: bool,
    /// "hermes" (default) renders the Hermes Desktop-style shell; "classic"
    /// keeps the original Caduceus layout. Stored as a plain string so older
    /// config files stay forward/backward compatible.
    pub ui_style: String,
    /// Hex colors for the navigation panel. Empty keeps the GTK theme color.
    pub panel_bg: String,
    pub panel_fg: String,
    pub composer_show_model: bool,
    pub composer_show_timer: bool,
    pub composer_show_context: bool,
    pub composer_max_height: i32,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            font_size: 14,
            chat_font: String::new(),
            mono_font: "JetBrains Mono".to_string(),
            code_font_size: 13,
            text_direction: TextDirection::default(),
            card_radius: 12,
            message_spacing: "normal".to_string(),
            sidebar_density: SidebarDensity::default(),
            sidebar_sort: SidebarSort::default(),
            show_timestamps: false,
            expand_thinking: false,
            raw_tool_calls: false,
            show_statusbar: true,
            statusbar_hidden_items: Vec::new(),
            collapsed_providers: Vec::new(),
            chat_max_width: 880,
            bubble_style: "filled".to_string(),
            user_bubble_transparency: 0,
            accent_preset: "system".to_string(),
            animations_enabled: true,
            ui_style: "hermes".to_string(),
            panel_bg: String::new(),
            panel_fg: String::new(),
            composer_show_model: true,
            composer_show_timer: true,
            composer_show_context: true,
            composer_max_height: 180,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum KeepAwakeMode {
    Off,
    #[default]
    WhileWorking,
    Always,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationsConfig {
    pub enabled: bool,
    pub prompts: bool,
    pub turn_done: bool,
    pub turn_error: bool,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            prompts: true,
            turn_done: true,
            turn_error: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    #[serde(skip)]
    pub peer_window: bool,
    pub onboarding_completed: bool,
    pub language: String,
    pub keep_awake: KeepAwakeMode,
    pub notifications: NotificationsConfig,
    pub hermes: HermesConfig,
    pub appearance: AppearanceConfig,
    pub screenshot: ScreenshotConfig,
    pub spotlight: SpotlightConfig,
    pub overlay: OverlayConfig,
}

pub const SESSION_COLORS: [&str; 6] = ["amber", "blue", "green", "purple", "rose", "teal"];

pub fn valid_session_color(color: &str) -> bool {
    SESSION_COLORS.contains(&color)
}

pub fn toggle_collapsed_provider(list: &mut Vec<String>, slug: &str) {
    if list.iter().any(|s| s == slug) {
        list.retain(|s| s != slug);
    } else if !slug.is_empty() {
        list.push(slug.to_string());
    }
}

pub const STATUSBAR_ITEMS: [&str; 6] = ["agents", "cron", "inbox", "center", "usage", "model"];

pub fn statusbar_item_hidden(hidden: &[String], id: &str) -> bool {
    hidden.iter().any(|s| s == id)
}

pub fn set_statusbar_item_visible(hidden: &mut Vec<String>, id: &str, visible: bool) {
    if visible {
        hidden.retain(|s| s != id);
    } else if !hidden.iter().any(|s| s == id) && STATUSBAR_ITEMS.contains(&id) {
        hidden.push(id.to_string());
    }
}

/// Convert user-bubble transparency (0 = solid default fill, 100 = outline only)
/// into the GTK CSS `alpha(@accent_bg_color, ...)` factor.
pub fn user_bubble_fill_alpha(transparency: u8) -> f64 {
    0.16 * (1.0 - (f64::from(transparency.min(100)) / 100.0))
}

/// Build a safe CSS `font-family` value from a user-entered font family or
/// stack, stripping CSS delimiters/control characters and appending `fallback`.
pub fn css_font_family_value(raw: &str, fallback: &str) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, ';' | '{' | '}'))
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains(',') || trimmed.contains('\'') || trimmed.contains('"') {
        Some(format!("{trimmed}, {fallback}"))
    } else {
        let escaped = trimmed.replace('\\', "\\\\").replace('"', "\\\"");
        Some(format!("\"{escaped}\", {fallback}"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HermesConfig {
    pub collapsed_groups: std::collections::BTreeMap<String, Vec<String>>,
    pub group_projects: bool,
    pub pins: std::collections::BTreeMap<String, Vec<String>>,
    pub session_colors:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    pub ws_url: String,
    pub auth_token: String,
    pub active_instance_id: String,
    pub startup_instance_id: Option<String>,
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
pub struct OverlayConfig {
    pub always_on_top: bool,
    pub mcp_bind: String,
    pub mcp_auth_token: String,
    pub top_bar_offset_px: i32,
    pub default_duration_sec: u64,
}

impl Default for HermesConfig {
    fn default() -> Self {
        Self {
            ws_url: "ws://127.0.0.1:9119/api/ws".to_string(),
            auth_token: String::new(),
            collapsed_groups: Default::default(),
            group_projects: false,
            pins: Default::default(),
            session_colors: Default::default(),
            active_instance_id: "local".to_string(),
            startup_instance_id: None,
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

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            always_on_top: false,
            mcp_bind: "127.0.0.1:9741".to_string(),
            mcp_auth_token: String::new(),
            top_bar_offset_px: 32,
            default_duration_sec: 8,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            peer_window: false,
            onboarding_completed: false,
            language: "auto".to_string(),
            keep_awake: KeepAwakeMode::default(),
            notifications: NotificationsConfig::default(),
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

/// Replace secret-bearing query parameter values before a URL is logged.
pub fn redact_url(raw: &str) -> String {
    let Some((base, query)) = raw.split_once('?') else {
        return raw.to_string();
    };
    let redacted = query
        .split('&')
        .map(|pair| {
            let Some((key, value)) = pair.split_once('=') else {
                return pair.to_string();
            };
            let lower = key.to_ascii_lowercase();
            let is_secret = lower.contains("token")
                || lower.contains("ticket")
                || lower.contains("secret")
                || lower.contains("key");
            if is_secret && !value.is_empty() {
                format!("{key}=***")
            } else {
                pair.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("&");
    format!("{base}?{redacted}")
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
                profile: String::new(),
            })
    }

    pub fn register_profile(&mut self, profile: &str) -> Result<String, String> {
        if profile.is_empty()
            || profile.len() > 64
            || !profile.as_bytes()[0].is_ascii_alphanumeric()
            || !profile
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
        {
            return Err("Invalid Hermes profile name".into());
        }
        let id = format!("hermes-profile-{profile}");
        if !self.hermes.instances.iter().any(|i| i.id == id) {
            self.hermes.instances.push(HermesInstance {
                id: id.clone(),
                name: format!("Hermes · {profile}"),
                profile: profile.to_string(),
                ..Default::default()
            });
        }
        Ok(id)
    }

    pub fn select_instance(&mut self, id: &str) -> Result<(), String> {
        let Some(instance) = self.hermes.instances.iter().find(|i| i.id == id) else {
            return Err("Unknown connection".into());
        };
        self.hermes.active_instance_id = id.to_string();
        self.hermes.ws_url.clone_from(&instance.ws_url);
        self.hermes.auth_token.clone_from(&instance.auth_token);
        Ok(())
    }

    fn migrate(&mut self) -> bool {
        self.spotlight.normalize();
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
        Self::load_or_create_at(&Self::config_path())
    }

    pub fn load_or_create_at(path: &std::path::Path) -> Self {
        if path.exists() {
            match fs::read_to_string(path) {
                Ok(content) => match toml::from_str::<Config>(&content) {
                    Ok(mut cfg) => {
                        tighten_permissions(path);
                        if cfg.migrate() {
                            let _ = cfg.save_to(path);
                        }
                        return cfg;
                    }
                    Err(err) => {
                        // Preserve the broken file so the user can recover or fix it.
                        tracing::warn!(
                            "Failed to parse config at {} (leaving file untouched): {}",
                            path.display(),
                            err
                        );
                        return Config::default();
                    }
                },
                Err(err) => {
                    tracing::warn!(
                        "Failed to read config at {} (leaving file untouched): {}",
                        path.display(),
                        err
                    );
                    return Config::default();
                }
            }
        }
        let cfg = Config::default();
        if let Err(err) = cfg.save_to(path) {
            tracing::warn!("Failed to write default config: {}", err);
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if self.peer_window && path.exists() {
            // A secondary window owns its current selection, not the next launch.
            let contents = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let saved: Self = toml::from_str(&contents).map_err(|e| e.to_string())?;
            let mut cfg = self.clone();
            for instance in saved.hermes.instances {
                if !cfg.hermes.instances.iter().any(|i| i.id == instance.id) {
                    cfg.hermes.instances.push(instance);
                }
            }
            cfg.select_instance(&saved.hermes.active_instance_id)?;
            return cfg.save_to(&path);
        }
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
        }
        let content = toml::to_string_pretty(self).map_err(|e| format!("toml serialize: {e}"))?;
        write_atomic_private(path, content.as_bytes())
    }
}

fn write_atomic_private(path: &std::path::Path, content: &[u8]) -> Result<(), String> {
    use std::io::Write;

    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let result = (|| -> Result<(), String> {
        let mut file = options
            .open(&tmp_path)
            .map_err(|e| format!("create {}: {e}", tmp_path.display()))?;
        file.write_all(content)
            .map_err(|e| format!("write {}: {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("sync {}: {e}", tmp_path.display()))?;
        drop(file);
        fs::rename(&tmp_path, path).map_err(|e| format!("rename {}: {e}", path.display()))?;
        tighten_permissions(path);
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

pub fn tighten_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_profiles_have_independent_instance_keys() {
        let mut cfg = Config::default();
        for bad in ["../bad", "", "-p", "bad name", "ABC"] {
            assert!(cfg.register_profile(bad).is_err());
        }
        let id = cfg.register_profile("coder-2").unwrap();
        assert_eq!(cfg.register_profile("coder-2").unwrap(), id);
        assert_eq!(cfg.hermes.instances.len(), 2);
        assert_eq!(cfg.hermes.active_instance_id, "local");
        cfg.select_instance(&id).unwrap();
        assert_eq!(cfg.active_instance().profile, "coder-2");
    }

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
        assert_eq!(parsed.appearance.ui_style, "hermes");
        assert_eq!(parsed.appearance.mono_font, "JetBrains Mono");
        assert!(!parsed.onboarding_completed);
        assert!(parsed.overlay.mcp_auth_token.is_empty());
    }

    #[test]
    fn test_redact_url() {
        assert_eq!(
            redact_url("ws://127.0.0.1:9119/api/ws?token=secret&foo=bar"),
            "ws://127.0.0.1:9119/api/ws?token=***&foo=bar"
        );
        assert_eq!(
            redact_url("wss://example.com/ws?ticket=abc&api_key=xyz"),
            "wss://example.com/ws?ticket=***&api_key=***"
        );
        assert_eq!(
            redact_url("ws://127.0.0.1:9119/api/ws"),
            "ws://127.0.0.1:9119/api/ws"
        );
    }

    #[test]
    fn test_save_atomic_private() {
        let dir = std::env::temp_dir().join(format!("caduceus-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.hermes.auth_token = "super-secret".to_string();
        cfg.overlay.mcp_auth_token = "overlay-secret".to_string();

        cfg.save_to(&path).expect("save config");
        let loaded = toml::from_str::<Config>(&fs::read_to_string(&path).expect("read config"))
            .expect("parse config");
        assert_eq!(loaded, cfg);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let leftovers: Vec<_> = fs::read_dir(&dir)
            .expect("read temp dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_corrupt_config_is_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("caduceus-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let broken = "this is = [not valid toml";
        fs::write(&path, broken).expect("write broken config");

        let loaded = Config::load_or_create_at(&path);
        assert_eq!(loaded, Config::default());
        assert_eq!(fs::read_to_string(&path).expect("read config"), broken);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_existing_config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("caduceus-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("config.toml");
        let cfg = Config {
            language: "en".to_string(),
            ..Config::default()
        };
        cfg.save_to(&path).expect("save config");

        let loaded = Config::load_or_create_at(&path);
        assert_eq!(loaded.language, "en");
        let _ = fs::remove_dir_all(&dir);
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

    #[test]
    fn test_keep_awake_mode_defaults_and_roundtrips() {
        let missing: Config = toml::from_str("language = \"en\"\n").expect("parse config");
        assert_eq!(missing.keep_awake, KeepAwakeMode::WhileWorking);

        for (raw, expected) in [
            ("off", KeepAwakeMode::Off),
            ("while-working", KeepAwakeMode::WhileWorking),
            ("always", KeepAwakeMode::Always),
        ] {
            let parsed: Config =
                toml::from_str(&format!("keep_awake = \"{raw}\"\n")).expect("parse mode");
            assert_eq!(parsed.keep_awake, expected);
            let encoded = toml::to_string_pretty(&parsed).expect("serialize config");
            assert!(encoded.contains(&format!("keep_awake = \"{raw}\"")));
        }
    }

    #[test]
    fn test_sidebar_density_and_sort_defaults_and_roundtrip() {
        let missing: Config = toml::from_str("language = \"en\"\n").expect("parse config");
        assert_eq!(missing.appearance.sidebar_density, SidebarDensity::Compact);
        assert_eq!(missing.appearance.sidebar_sort, SidebarSort::Recent);

        for (raw, expected) in [
            ("compact", SidebarDensity::Compact),
            ("comfortable", SidebarDensity::Comfortable),
            ("detailed", SidebarDensity::Detailed),
        ] {
            let parsed: AppearanceConfig =
                toml::from_str(&format!("sidebar_density = \"{raw}\"\n")).expect("parse density");
            assert_eq!(parsed.sidebar_density, expected);
            let encoded = toml::to_string_pretty(&parsed).expect("serialize appearance");
            assert!(encoded.contains(&format!("sidebar_density = \"{raw}\"")));
        }

        for (raw, expected) in [
            ("recent", SidebarSort::Recent),
            ("created", SidebarSort::Created),
            ("status", SidebarSort::Status),
            ("title", SidebarSort::Title),
        ] {
            let parsed: AppearanceConfig =
                toml::from_str(&format!("sidebar_sort = \"{raw}\"\n")).expect("parse sort");
            assert_eq!(parsed.sidebar_sort, expected);
            let encoded = toml::to_string_pretty(&parsed).expect("serialize appearance");
            assert!(encoded.contains(&format!("sidebar_sort = \"{raw}\"")));
        }
    }

    #[test]
    fn test_session_colors_validation_and_defaults() {
        for c in SESSION_COLORS {
            assert!(valid_session_color(c));
        }
        assert!(!valid_session_color(""));
        assert!(!valid_session_color("chartreuse"));

        let missing: Config = toml::from_str("language = \"en\"\n").expect("parse config");
        assert!(missing.hermes.session_colors.is_empty());

        let mut cfg = Config::default();
        cfg.hermes
            .session_colors
            .entry("local".into())
            .or_default()
            .insert("sess-1".into(), "teal".into());
        let encoded = toml::to_string_pretty(&cfg).expect("serialize config");
        let loaded: Config = toml::from_str(&encoded).expect("deserialize config");
        assert_eq!(
            loaded
                .hermes
                .session_colors
                .get("local")
                .and_then(|m| m.get("sess-1"))
                .map(String::as_str),
            Some("teal")
        );
    }

    #[test]
    fn test_notifications_config_defaults_and_roundtrip() {
        let missing: Config = toml::from_str("language = \"en\"\n").expect("parse config");
        assert_eq!(missing.notifications, NotificationsConfig::default());
        assert!(missing.notifications.enabled);

        let cfg = Config {
            notifications: NotificationsConfig {
                enabled: false,
                prompts: true,
                turn_done: false,
                turn_error: true,
            },
            ..Config::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize config");
        let loaded: Config = toml::from_str(&encoded).expect("deserialize config");
        assert_eq!(loaded.notifications, cfg.notifications);
    }

    #[test]
    fn test_chat_display_prefs_default_and_roundtrip() {
        let missing: AppearanceConfig = toml::from_str("font_size = 15\n").expect("parse");
        assert!(!missing.show_timestamps);
        assert!(!missing.expand_thinking);
        assert!(!missing.raw_tool_calls);

        let cfg = AppearanceConfig {
            show_timestamps: true,
            expand_thinking: true,
            raw_tool_calls: true,
            ..AppearanceConfig::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let loaded: AppearanceConfig = toml::from_str(&encoded).expect("deserialize");
        assert!(loaded.show_timestamps);
        assert!(loaded.expand_thinking);
        assert!(loaded.raw_tool_calls);
    }

    #[test]
    fn test_show_statusbar_defaults_true_and_roundtrips() {
        let missing: AppearanceConfig = toml::from_str("font_size = 15\n").expect("parse");
        assert!(missing.show_statusbar);

        let cfg = AppearanceConfig {
            show_statusbar: false,
            ..AppearanceConfig::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let loaded: AppearanceConfig = toml::from_str(&encoded).expect("deserialize");
        assert!(!loaded.show_statusbar);
    }

    #[test]
    fn test_chat_font_defaults_empty_and_roundtrips() {
        let missing: AppearanceConfig = toml::from_str("font_size = 15\n").expect("parse");
        assert_eq!(missing.chat_font, "");

        let cfg = AppearanceConfig {
            chat_font: "Atkinson Hyperlegible".to_string(),
            ..AppearanceConfig::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let loaded: AppearanceConfig = toml::from_str(&encoded).expect("deserialize");
        assert_eq!(loaded.chat_font, "Atkinson Hyperlegible");
    }

    #[test]
    fn test_css_font_family_value_sanitizes_and_quotes() {
        assert_eq!(css_font_family_value("", "sans-serif"), None);
        assert_eq!(css_font_family_value("   \n\t;{} ", "sans-serif"), None);
        assert_eq!(
            css_font_family_value("Inter", "sans-serif"),
            Some("\"Inter\", sans-serif".to_string())
        );
        assert_eq!(
            css_font_family_value("IBM Plex Sans, 'Noto Sans'", "sans-serif"),
            Some("IBM Plex Sans, 'Noto Sans', sans-serif".to_string())
        );
        assert_eq!(
            css_font_family_value("Lexend;\n{color:red}", "sans-serif"),
            Some("\"Lexendcolor:red\", sans-serif".to_string())
        );
    }

    #[test]
    fn test_collapsed_providers_toggle_and_roundtrip() {
        let missing: AppearanceConfig = toml::from_str("font_size = 15\n").expect("parse");
        assert!(missing.collapsed_providers.is_empty());

        let mut list = Vec::new();
        toggle_collapsed_provider(&mut list, "");
        assert!(list.is_empty());
        toggle_collapsed_provider(&mut list, "openai");
        toggle_collapsed_provider(&mut list, "anthropic");
        assert_eq!(list, vec!["openai", "anthropic"]);
        toggle_collapsed_provider(&mut list, "openai");
        assert_eq!(list, vec!["anthropic"]);

        list.push("anthropic".to_string());
        toggle_collapsed_provider(&mut list, "anthropic");
        assert!(list.is_empty());

        let cfg = AppearanceConfig {
            collapsed_providers: vec!["openai".to_string(), "openrouter".to_string()],
            ..AppearanceConfig::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let loaded: AppearanceConfig = toml::from_str(&encoded).expect("deserialize");
        assert_eq!(loaded.collapsed_providers, cfg.collapsed_providers);
    }

    #[test]
    fn test_statusbar_hidden_items_and_roundtrip() {
        let missing: AppearanceConfig = toml::from_str("font_size = 15\n").expect("parse");
        assert!(missing.statusbar_hidden_items.is_empty());

        let mut hidden = Vec::new();
        set_statusbar_item_visible(&mut hidden, "unknown", false);
        assert!(hidden.is_empty());
        set_statusbar_item_visible(&mut hidden, "cron", false);
        set_statusbar_item_visible(&mut hidden, "cron", false);
        set_statusbar_item_visible(&mut hidden, "model", false);
        assert_eq!(hidden, vec!["cron", "model"]);
        assert!(statusbar_item_hidden(&hidden, "cron"));
        assert!(!statusbar_item_hidden(&hidden, "agents"));

        set_statusbar_item_visible(&mut hidden, "cron", true);
        assert_eq!(hidden, vec!["model"]);

        let cfg = AppearanceConfig {
            statusbar_hidden_items: hidden,
            ..AppearanceConfig::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let loaded: AppearanceConfig = toml::from_str(&encoded).expect("deserialize");
        assert_eq!(loaded.statusbar_hidden_items, vec!["model"]);
    }

    #[test]
    fn test_user_bubble_transparency_defaults_roundtrips_and_clamps() {
        let missing: AppearanceConfig = toml::from_str("font_size = 15\n").expect("parse");
        assert_eq!(missing.user_bubble_transparency, 0);

        assert!((user_bubble_fill_alpha(0) - 0.16).abs() < 1e-9);
        assert!((user_bubble_fill_alpha(50) - 0.08).abs() < 1e-9);
        assert_eq!(user_bubble_fill_alpha(100), 0.0);
        assert_eq!(user_bubble_fill_alpha(255), 0.0);

        let cfg = AppearanceConfig {
            user_bubble_transparency: 65,
            ..AppearanceConfig::default()
        };
        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let loaded: AppearanceConfig = toml::from_str(&encoded).expect("deserialize");
        assert_eq!(loaded.user_bubble_transparency, 65);
    }

    #[test]
    fn test_text_direction_defaults_auto_and_roundtrips() {
        let missing: AppearanceConfig = toml::from_str("font_size = 15\n").expect("parse");
        assert_eq!(missing.text_direction, TextDirection::Auto);

        for dir in [TextDirection::Auto, TextDirection::Ltr, TextDirection::Rtl] {
            let cfg = AppearanceConfig {
                text_direction: dir,
                ..AppearanceConfig::default()
            };
            let encoded = toml::to_string_pretty(&cfg).expect("serialize");
            let loaded: AppearanceConfig = toml::from_str(&encoded).expect("deserialize");
            assert_eq!(loaded.text_direction, dir);
        }
    }
}
