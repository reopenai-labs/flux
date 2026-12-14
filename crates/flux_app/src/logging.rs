use flux_core::AppPaths;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

/// Initializes structured daily-rolling file logging under `~/.config/flux/logs/`.
///
/// The returned `WorkerGuard` must be kept alive for the duration of `main`.
pub fn init(paths: &AppPaths) -> WorkerGuard {
    let file_appender = tracing_appender::rolling::daily(paths.logs_dir(), "flux.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,flux=debug"));

    tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt::layer().with_ansi(false).with_writer(non_blocking))
        .with(fmt::layer().compact())
        .init();

    guard
}
