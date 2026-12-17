mod logging;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use flux_assets::FluxAssets;
use flux_config::{AppConfig, AppState, ConfigError};
use flux_core::AppPaths;
use flux_storage::Database;
use flux_ui::{OpenSettings, Quit, Theme, WorkspaceView, register_app_menus, register_keybindings};
use gpui::{
    App, AppContext, Bounds, Focusable, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use tracing::{error, info, warn};

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let paths = AppPaths::resolve().context("failed to resolve ~/.config/flux")?;
    paths
        .ensure_dirs()
        .context("failed to initialize ~/.config/flux directory structure")?;

    let _log_guard = logging::init(&paths);
    info!(root = %paths.root().display(), "starting flux");

    let (config, config_notice) = match AppConfig::load_or_default(&paths.config_file()) {
        Ok(config) => (config, None),
        Err(ConfigError::TomlDeserialize { path, .. }) => {
            let backup = corrupt_backup_path(&path);
            match std::fs::rename(&path, &backup) {
                Ok(()) => warn!(
                    path = %path.display(),
                    backup = %backup.display(),
                    "config.toml was corrupt; backed up and reset to defaults"
                ),
                Err(err) => warn!(
                    error = %err,
                    path = %path.display(),
                    "config.toml was corrupt; failed to back up corrupt file"
                ),
            }
            (
                AppConfig::default(),
                Some("配置文件已损坏，已恢复默认配置并备份原文件".to_string()),
            )
        }
        Err(err) => return Err(err).context("failed to load config.toml"),
    };
    if !paths.config_file().exists() {
        config
            .save(&paths.config_file())
            .context("failed to write default config.toml")?;
    }

    let state = match AppState::load_or_default(&paths.state_file()) {
        Ok(state) => state,
        Err(ConfigError::Json { path, .. }) => {
            let backup = corrupt_backup_path(&path);
            match std::fs::rename(&path, &backup) {
                Ok(()) => warn!(
                    path = %path.display(),
                    backup = %backup.display(),
                    "state.json was corrupt; backed up and reset to defaults"
                ),
                Err(err) => warn!(
                    error = %err,
                    path = %path.display(),
                    "state.json was corrupt; failed to back up corrupt file"
                ),
            }
            AppState::default()
        }
        Err(err) => return Err(err).context("failed to load state.json"),
    };
    let db = Database::open_with_backup_dir(&paths.database_file(), Some(&paths.backups_dir()))
        .context("failed to open SQLite database")?;

    let db_for_quit = db.clone();
    gpui_platform::application()
        .with_assets(FluxAssets)
        .run(move |cx: &mut App| {
            register_keybindings(cx, &config.keybindings);

            let db_quit = db_for_quit.clone();
            cx.on_app_quit(move |cx| {
                let db = db_quit.clone();
                let executor = cx.background_executor().clone();
                async move {
                    let result = executor.spawn(async move { db.optimize() }).await;
                    if let Err(err) = result {
                        error!(error = %err, "failed to run PRAGMA optimize on shutdown");
                    }
                }
            })
            .detach();
            cx.on_action(|_: &Quit, cx| {
                cx.quit();
            });

            register_app_menus(cx, state.col_visible);

            let saved_width = state.window.width.clamp(800.0, 4000.0);
            let saved_height = state.window.height.clamp(560.0, 3000.0);
            let bounds = Bounds::centered(None, size(px(saved_width), px(saved_height)), cx);

            let open_task = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: None,
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(14.0), px(18.0))),
                    }),
                    // The sidebar's native NSVisualEffectView material is
                    // installed behind the content view by `flux_macos`.
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                move |window, cx| {
                    let theme = Theme::from_config(&config, window.appearance());
                    cx.set_global(theme);
                    let view = cx.new(|cx| WorkspaceView::new(db, paths, config, state, cx));
                    if let Some(notice) = config_notice.clone() {
                        view.update(cx, |view, _cx| view.set_startup_notice(notice));
                    }
                    let focus_handle = view.read(cx).focus_handle(cx);
                    window.focus(&focus_handle, cx);
                    let view_for_appearance = view.clone();
                    let appearance_subscription =
                        window.observe_window_appearance(move |window, cx| {
                            let next_theme = {
                                let cfg = view_for_appearance.read(cx).config();
                                Theme::from_config(cfg, window.appearance())
                            };
                            cx.set_global(next_theme);
                            view_for_appearance.update(cx, |_view, cx| cx.notify());
                            cx.refresh_windows();
                        });
                    view.update(cx, |view, cx| {
                        view.set_appearance_subscription(appearance_subscription);
                        let bounds_subscription =
                            cx.observe_window_bounds(window, |view, window, cx| {
                                let bounds = window.window_bounds().get_bounds();
                                view.handle_window_bounds(
                                    f32::from(bounds.size.width),
                                    f32::from(bounds.size.height),
                                    cx,
                                );
                            });
                        view.set_window_bounds_subscription(bounds_subscription);
                    });
                    view
                },
            );
            cx.spawn(async move |cx| match open_task.await {
                Ok(window_handle) => {
                    cx.update(|cx| {
                        cx.on_action(move |_: &OpenSettings, cx| {
                            let _ = window_handle.update(cx, |view, window, cx| {
                                view.open_settings(window, cx);
                            });
                        });
                    });
                }
                Err(err) => {
                    error!(error = %err, "failed to open main Flux window");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            cx.activate(true);
        });

    Ok(())
}

fn corrupt_backup_path(path: &Path) -> PathBuf {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let file_name = path.file_name().map_or_else(
        || "state.json".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!("{file_name}.corrupt.{timestamp}"))
}
