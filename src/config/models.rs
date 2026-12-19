//! Local labels and session defaults. Kept apart from config.toml so an older
//! client saving its own settings cannot remove them.
use super::{write_atomic_private, Config};
use crate::protocol::model_picker::{safe_id, Choice};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const EFFORTS: &[&str] = &[
    "", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
pub const SPEEDS: &[&str] = &["", "normal", "fast", "ultrafast"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub alias: String,
    pub effort: String,
    pub speed: String,
    pub pinned: bool,
}

impl Preset {
    pub fn valid(&self) -> bool {
        (self.alias.is_empty() || (safe_id(&self.alias) && self.alias.chars().count() <= 64))
            && EFFORTS.contains(&self.effort.as_str())
            && SPEEDS.contains(&self.speed.as_str())
    }

    pub fn settings(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("reasoning", self.effort.as_str()),
            ("fast", self.speed.as_str()),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    instance: String,
    profile: String,
}

impl Scope {
    pub fn new(cfg: &Config) -> Self {
        let instance = &cfg.hermes.active_instance_id;
        let profile = cfg
            .hermes
            .instances
            .iter()
            .find(|i| i.id == *instance)
            .map(|i| i.profile.as_str())
            .filter(|p| !p.is_empty())
            .unwrap_or("default");
        Self {
            instance: instance.clone(),
            profile: profile.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    scope: Scope,
    provider: String,
    model: String,
    #[serde(flatten)]
    preset: Preset,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    models: Vec<Record>,
}

impl Library {
    pub fn path() -> PathBuf {
        Config::config_dir().join("model-presets.toml")
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let library: Self = toml::from_str(&text).map_err(|e| e.message().to_string())?;
        if library
            .models
            .iter()
            .any(|r| !r.preset.valid() || !safe_id(&r.model) || !safe_id(&r.provider))
        {
            return Err("Invalid model preset".into());
        }
        Ok(library)
    }

    pub fn get(&self, scope: &Scope, provider: &str, model: &str) -> Option<&Preset> {
        self.models
            .iter()
            .find(|r| &r.scope == scope && r.provider == provider && r.model == model)
            .map(|r| &r.preset)
    }

    pub fn save(
        path: &Path,
        scope: &Scope,
        choice: &Choice,
        preset: Preset,
    ) -> Result<Self, String> {
        if !preset.valid() || !safe_id(&choice.provider) || !safe_id(&choice.model) {
            return Err("Invalid model preset".into());
        }
        // Merge with the latest file so edits from another window survive.
        // Leave malformed files intact instead of overwriting them on save.
        let mut library = Self::load(path)?;
        library.models.retain(|r| {
            &r.scope != scope || r.provider != choice.provider || r.model != choice.model
        });
        if preset != Preset::default() {
            library.models.push(Record {
                scope: scope.clone(),
                provider: choice.provider.clone(),
                model: choice.model.clone(),
                preset,
            });
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(&library).map_err(|e| e.to_string())?;
        write_atomic_private(path, text.as_bytes())?;
        Ok(library)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_presets_round_trip_without_crossing_providers_profiles_or_instances() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = dir.join("models.toml");
        let mut cfg = Config::default();
        cfg.hermes.instances[0].auth_token = "test-secret".into();
        let scope = Scope::new(&cfg);
        let choice = Choice {
            provider: "one".into(),
            model: "shared".into(),
        };
        let mut preset = Preset {
            alias: "Код".into(),
            pinned: true,
            ..Default::default()
        };
        assert_eq!(preset.settings().count(), 0);
        preset.effort = "high".into();
        preset.speed = "normal".into();
        Library::save(&path, &scope, &choice, preset.clone()).unwrap();
        let lib = Library::load(&path).unwrap();
        assert_eq!(lib.get(&scope, "one", "shared"), Some(&preset));
        assert_eq!(lib.get(&scope, "two", "shared"), None);
        cfg.hermes.instances[0].profile = "work".into();
        let work = Scope::new(&cfg);
        assert_eq!(lib.get(&work, "one", "shared"), None);
        Library::save(&path, &work, &choice, preset.clone()).unwrap();
        cfg.hermes.active_instance_id = "other".into();
        assert_eq!(lib.get(&Scope::new(&cfg), "one", "shared"), None);
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("test-secret"));
        let lib = Library::save(&path, &scope, &choice, Preset::default()).unwrap();
        assert!(lib.get(&scope, "one", "shared").is_none());
        assert_eq!(lib.get(&work, "one", "shared"), Some(&preset));
        std::fs::write(&path, "[broken").unwrap();
        assert!(Library::save(&path, &work, &choice, preset).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[broken");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bogus_controls_and_unsafe_aliases_are_never_applied() {
        for alias in [" hi", "a\nb", "a\u{202e}b", &"a".repeat(65)] {
            assert!(!Preset {
                alias: alias.into(),
                ..Default::default()
            }
            .valid());
        }
        assert!(!Preset {
            effort: "show".into(),
            ..Default::default()
        }
        .valid());
        assert!(!Preset {
            speed: "toggle".into(),
            ..Default::default()
        }
        .valid());
    }
}
