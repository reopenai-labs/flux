use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::atomic::write_atomic;

/// Persisted window dimensions in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowGeometry {
    pub width: f32,
    pub height: f32,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: 1120.0,
            height: 740.0,
        }
    }
}

/// Non-critical UI runtime state persisted in `~/.config/flux/state.json`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub window: WindowGeometry,
    pub last_project_id: Option<i64>,
    pub sidebar_visible: Option<bool>,
    pub sidebar_width: Option<f32>,
    pub table_pane_width: Option<f32>,
    pub col_widths: Option<[f32; 8]>,
    pub col_visible: Option<[bool; 8]>,
    pub col_order: Option<[usize; 8]>,
    pub timeline_scale: Option<String>,
    pub calendar_only: Option<bool>,
    pub inspector_tab: Option<String>,
    pub inspector_tab_order: Option<Vec<String>>,
    pub inspector_width: Option<f32>,
    pub inspector_desc_height: Option<f32>,
    pub show_inspector_rail_labels: Option<bool>,
}

impl AppState {
    /// Loads `state.json` from `path`, returning defaults when the file does not yet exist.
    pub fn load_or_default(path: &Path) -> Result<Self, ConfigError> {
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(ConfigError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };

        serde_json::from_str(&raw).map_err(|source| ConfigError::Json {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Atomically persists UI state as formatted JSON.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let serialized = serde_json::to_vec_pretty(self).map_err(|source| ConfigError::Json {
            path: path.to_path_buf(),
            source,
        })?;
        write_atomic(path, &serialized)
    }
}

#[cfg(test)]
mod tests {
    use super::{AppState, WindowGeometry};

    #[test]
    fn round_trip_state_file() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("state.json");

        assert_eq!(AppState::load_or_default(&path)?, AppState::default());

        let state = AppState {
            window: WindowGeometry {
                width: 1280.0,
                height: 820.0,
            },
            last_project_id: Some(42),
            inspector_tab: Some("task".into()),
            inspector_width: Some(420.0),
            inspector_desc_height: Some(180.0),
            ..Default::default()
        };
        state.save(&path)?;

        let loaded = AppState::load_or_default(&path)?;
        assert_eq!(loaded, state);
        Ok(())
    }
}
