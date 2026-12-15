mod atomic;
pub mod config;
pub mod error;
pub mod state;

pub use config::{AppConfig, FontSizePreset, ThemeMode};
pub use error::ConfigError;
pub use state::{AppState, WindowGeometry};
