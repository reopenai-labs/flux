use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::atomic::write_atomic;

/// Preferred appearance mode for Flux.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    /// Follow the macOS system appearance.
    #[default]
    System,
    /// Force light appearance.
    Light,
    /// Force dark appearance.
    Dark,
}

/// User-selectable interface font size preset.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSizePreset {
    /// Slightly compact (-1 pt).
    Small,
    /// Default macOS 13 pt scale.
    #[default]
    Medium,
    /// Comfortable (+1.5 pt).
    Large,
    /// Accessibility-friendly (+3 pt).
    ExtraLarge,
}

impl FontSizePreset {
    /// All presets in ascending order.
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::ExtraLarge];

    /// Display label in Chinese.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Small => "较小",
            Self::Medium => "标准",
            Self::Large => "较大",
            Self::ExtraLarge => "特大",
        }
    }

    /// Point-size offset relative to the default macOS scale.
    pub const fn delta_px(self) -> f32 {
        match self {
            Self::Small => -1.0,
            Self::Medium => 0.0,
            Self::Large => 1.5,
            Self::ExtraLarge => 3.0,
        }
    }
}

/// Default sidebar glass transparency percentage (0 = solid, 100 = full native glass).
pub const DEFAULT_SIDEBAR_TRANSPARENCY: u8 = 45;

/// User-editable application configuration persisted in `~/.config/flux/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Color theme preference.
    pub theme: ThemeMode,
    /// Interface font size preset.
    pub font_size: FontSizePreset,
    /// Sidebar glass transparency percentage (`0..=100`, where `0` is fully opaque).
    pub sidebar_transparency: u8,
    /// Enable periodic automatic SQLite backups.
    pub auto_backup: bool,
    /// Custom global keybinding overrides (`action_id -> gpui keystroke string`).
    pub keybindings: BTreeMap<String, String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            font_size: FontSizePreset::Medium,
            sidebar_transparency: DEFAULT_SIDEBAR_TRANSPARENCY,
            auto_backup: true,
            keybindings: BTreeMap::new(),
        }
    }
}

impl AppConfig {
    /// Loads `config.toml` from `path`, returning defaults when the file does not yet exist.
    pub fn load_or_default(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }

        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;

        let mut config: Self =
            toml::from_str(&raw).map_err(|source| ConfigError::TomlDeserialize {
                path: path.to_path_buf(),
                source,
            })?;
        config.sidebar_transparency = config.sidebar_transparency.min(100);
        Ok(config)
    }

    /// Atomically persists the configuration as pretty-printed TOML.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let mut sanitized = self.clone();
        sanitized.sidebar_transparency = sanitized.sidebar_transparency.min(100);
        let serialized = toml::to_string_pretty(&sanitized)?;
        write_atomic(path, serialized.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{AppConfig, FontSizePreset, ThemeMode};

    #[test]
    fn round_trip_config_file() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("config.toml");

        assert_eq!(AppConfig::load_or_default(&path)?, AppConfig::default());

        let mut keybindings = BTreeMap::new();
        keybindings.insert("new_task".to_string(), "cmd-shift-t".to_string());
        let updated = AppConfig {
            theme: ThemeMode::Dark,
            font_size: FontSizePreset::Large,
            sidebar_transparency: 65,
            auto_backup: false,
            keybindings,
        };
        updated.save(&path)?;

        let loaded = AppConfig::load_or_default(&path)?;
        assert_eq!(loaded, updated);
        Ok(())
    }

    #[test]
    fn load_clamps_out_of_range_transparency_and_fills_defaults()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("config.toml");

        std::fs::write(&path, "theme = \"dark\"\n")?;
        let missing = AppConfig::load_or_default(&path)?;
        assert_eq!(
            missing.sidebar_transparency,
            super::DEFAULT_SIDEBAR_TRANSPARENCY
        );

        std::fs::write(&path, "sidebar_transparency = 200\n")?;
        let clamped = AppConfig::load_or_default(&path)?;
        assert_eq!(clamped.sidebar_transparency, 100);
        Ok(())
    }
}
