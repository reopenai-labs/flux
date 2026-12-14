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

/// User-editable application configuration persisted in `~/.config/flux/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Color theme preference.
    pub theme: ThemeMode,
    /// Enable periodic automatic SQLite backups.
    pub auto_backup: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            auto_backup: true,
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

        toml::from_str(&raw).map_err(|source| ConfigError::TomlDeserialize {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Atomically persists the configuration as pretty-printed TOML.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let serialized = toml::to_string_pretty(self)?;
        write_atomic(path, serialized.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::{AppConfig, ThemeMode};

    #[test]
    fn round_trip_config_file() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("config.toml");

        assert_eq!(AppConfig::load_or_default(&path)?, AppConfig::default());

        let updated = AppConfig {
            theme: ThemeMode::Dark,
            auto_backup: false,
        };
        updated.save(&path)?;

        let loaded = AppConfig::load_or_default(&path)?;
        assert_eq!(loaded, updated);
        Ok(())
    }
}
