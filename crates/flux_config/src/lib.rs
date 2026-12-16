mod atomic;
pub mod config;
pub mod error;
pub mod state;

pub use config::{
    AppConfig, CalendarSubscription, CalendarSubscriptionRole, DEFAULT_SIDEBAR_TRANSPARENCY,
    FontSizePreset, ThemeMode,
};
pub use error::ConfigError;
pub use state::{AppState, WindowGeometry};
