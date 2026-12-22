use std::io::IsTerminal;

use flux_core::AppPaths;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

const DEFAULT_FILTER: &str = "info,Flux=debug,flux_app=debug,flux_assets=debug,flux_ics=debug,flux_config=debug,flux_core=debug,flux_macos=debug,flux_storage=debug,flux_ui=debug";

/// Initializes structured daily-rolling file logging under `~/.config/flux/logs/`.
///
/// Returns `None` when the log directory cannot be opened; logging degrades to
/// the terminal layer instead of panicking. The returned `WorkerGuard` must be
/// kept alive for the duration of `main`.
pub fn init(paths: &AppPaths) -> Option<WorkerGuard> {
    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let stdout_enabled = cfg!(debug_assertions) || std::io::stdout().is_terminal();
    let file_appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("flux.log")
        .max_log_files(14)
        .build(paths.logs_dir())
        .ok();

    if let Some(appender) = file_appender {
        let (non_blocking, guard) = tracing_appender::non_blocking(appender);
        if stdout_enabled {
            let _ = tracing_subscriber::registry()
                .with(env_filter)
                .with(fmt::layer().with_ansi(false).with_writer(non_blocking))
                .with(fmt::layer().compact())
                .try_init();
        } else {
            let _ = tracing_subscriber::registry()
                .with(env_filter)
                .with(fmt::layer().with_ansi(false).with_writer(non_blocking))
                .try_init();
        }
        Some(guard)
    } else {
        if stdout_enabled {
            let _ = tracing_subscriber::registry()
                .with(env_filter)
                .with(fmt::layer().compact())
                .try_init();
        } else {
            let _ = tracing_subscriber::registry().with(env_filter).try_init();
        }
        None
    }
}
