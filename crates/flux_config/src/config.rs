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

/// Default event role assigned to calendar events in a subscription.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarSubscriptionRole {
    /// Events mark rest days (public holidays).
    #[default]
    Rest,
    /// Events mark working days (make-up workdays).
    Work,
    /// Events are shown in the calendar footer but never affect scheduling.
    Display,
}

impl CalendarSubscriptionRole {
    /// Human-readable Chinese label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rest => "休息日",
            Self::Work => "工作日",
            Self::Display => "仅展示",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_work_keywords() -> Vec<String> {
    vec!["班".to_string(), "上班".to_string(), "补班".to_string()]
}

/// A subscribed iCalendar (`.ics`) source whose events feed the work calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarSubscription {
    /// Stable identifier referenced by cached events.
    pub id: String,
    /// Display name shown in Settings and tooltips.
    pub name: String,
    /// `https://`, `webcal://`, or a local `.ics` file path.
    pub url: String,
    /// Whether this subscription contributes events to the work calendar.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Role applied to events that do not match `work_keywords`.
    #[serde(default)]
    pub role: CalendarSubscriptionRole,
    /// Summary keywords that classify an event as a make-up working day.
    #[serde(default = "default_work_keywords")]
    pub work_keywords: Vec<String>,
}

impl CalendarSubscription {
    /// Stable identifier for the built-in Chinese statutory holidays calendar.
    pub const BUILTIN_CHINA_HOLIDAYS_ID: &'static str = "cn-holidays";
    /// iCalendar address used by the built-in Chinese statutory holidays calendar.
    pub const BUILTIN_CHINA_HOLIDAYS_URL: &'static str =
        "https://calendars.icloud.com/holidays/cn_zh.ics";

    /// Creates a subscription with default role/keyword settings.
    pub fn new(id: impl Into<String>, name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            url: url.into(),
            enabled: true,
            role: CalendarSubscriptionRole::Rest,
            work_keywords: default_work_keywords(),
        }
    }

    /// Creates the built-in, enabled Chinese statutory holidays calendar.
    pub fn builtin_china_holidays() -> Self {
        Self::new(
            Self::BUILTIN_CHINA_HOLIDAYS_ID,
            "中国法定节假日",
            Self::BUILTIN_CHINA_HOLIDAYS_URL,
        )
    }

    /// Returns whether this is the built-in Chinese statutory holidays calendar.
    pub fn is_builtin(&self) -> bool {
        self.id == Self::BUILTIN_CHINA_HOLIDAYS_ID
    }
}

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
    /// Custom global keybinding overrides (`action_id -> gpui keystroke string`).
    pub keybindings: BTreeMap<String, String>,
    /// Subscribed iCalendar sources used for holidays and calendar annotations.
    pub calendar_subscriptions: Vec<CalendarSubscription>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            font_size: FontSizePreset::Medium,
            sidebar_transparency: DEFAULT_SIDEBAR_TRANSPARENCY,
            keybindings: BTreeMap::new(),
            calendar_subscriptions: vec![CalendarSubscription::builtin_china_holidays()],
        }
    }
}

impl AppConfig {
    /// Loads `config.toml` from `path`, returning defaults when the file does not yet exist.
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

        let mut config: Self =
            toml::from_str(&raw).map_err(|source| ConfigError::TomlDeserialize {
                path: path.to_path_buf(),
                source,
            })?;
        config.sidebar_transparency = config.sidebar_transparency.min(100);
        config.normalize_builtin_calendar();
        Ok(config)
    }

    /// Ensures the built-in Chinese statutory holidays calendar exists.
    ///
    /// An older config that already subscribes to the same feed is adopted as the
    /// built-in entry (keeping its user-edited name, role, and enabled state).
    fn normalize_builtin_calendar(&mut self) {
        if self
            .calendar_subscriptions
            .iter()
            .any(CalendarSubscription::is_builtin)
        {
            return;
        }
        if let Some(existing) = self.calendar_subscriptions.iter_mut().find(|subscription| {
            subscription.url.trim() == CalendarSubscription::BUILTIN_CHINA_HOLIDAYS_URL
        }) {
            existing.id = CalendarSubscription::BUILTIN_CHINA_HOLIDAYS_ID.to_string();
            return;
        }
        self.calendar_subscriptions
            .insert(0, CalendarSubscription::builtin_china_holidays());
    }

    /// Atomically persists the configuration as pretty-printed TOML.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let serialized = if self.sidebar_transparency > 100 {
            let mut sanitized = self.clone();
            sanitized.sidebar_transparency = 100;
            toml::to_string_pretty(&sanitized)?
        } else {
            toml::to_string_pretty(self)?
        };
        write_atomic(path, serialized.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        AppConfig, CalendarSubscription, CalendarSubscriptionRole, FontSizePreset, ThemeMode,
    };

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
            keybindings,
            calendar_subscriptions: vec![CalendarSubscription {
                id: "cn-holidays".into(),
                name: "中国法定节假日".into(),
                url: "https://example.com/cn.ics".into(),
                enabled: true,
                role: CalendarSubscriptionRole::Rest,
                work_keywords: vec!["班".into(), "补班".into()],
            }],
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

    #[test]
    fn default_config_includes_enabled_builtin_china_holidays()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = AppConfig::default();
        let builtin = config
            .calendar_subscriptions
            .iter()
            .find(|subscription| subscription.is_builtin())
            .ok_or("built-in holiday calendar")?;
        assert_eq!(builtin.name, "中国法定节假日");
        assert_eq!(
            builtin.url,
            CalendarSubscription::BUILTIN_CHINA_HOLIDAYS_URL
        );
        assert!(builtin.enabled);
        assert_eq!(builtin.role, CalendarSubscriptionRole::Rest);
        assert!(builtin.work_keywords.iter().any(|keyword| keyword == "班"));
        Ok(())
    }

    #[test]
    fn load_adopts_existing_china_holidays_subscription_as_builtin()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("config.toml");
        std::fs::write(
            &path,
            format!(
                "theme = \"dark\"\n[[calendar_subscriptions]]\nid = \"sub-1\"\n\
name = \"我的节假日\"\nurl = \"{}\"\nenabled = false\nwork_keywords = [\"班\"]\n",
                CalendarSubscription::BUILTIN_CHINA_HOLIDAYS_URL
            ),
        )?;
        let loaded = AppConfig::load_or_default(&path)?;
        assert_eq!(loaded.calendar_subscriptions.len(), 1);
        let subscription = &loaded.calendar_subscriptions[0];
        assert!(subscription.is_builtin());
        assert_eq!(
            subscription.id,
            CalendarSubscription::BUILTIN_CHINA_HOLIDAYS_ID
        );
        assert_eq!(subscription.name, "我的节假日");
        assert!(!subscription.enabled);
        Ok(())
    }

    #[test]
    fn load_seeds_enabled_builtin_when_only_custom_subscriptions_exist()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("config.toml");
        let config = AppConfig {
            calendar_subscriptions: vec![CalendarSubscription::new(
                "custom",
                "自定义日历",
                "https://example.com/custom.ics",
            )],
            ..AppConfig::default()
        };
        config.save(&path)?;
        let loaded = AppConfig::load_or_default(&path)?;
        assert_eq!(loaded.calendar_subscriptions.len(), 2);
        assert!(loaded.calendar_subscriptions[0].is_builtin());
        assert!(loaded.calendar_subscriptions[0].enabled);
        assert_eq!(loaded.calendar_subscriptions[1].id, "custom");
        Ok(())
    }
}
