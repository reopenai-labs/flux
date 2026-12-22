mod logging;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result};
use flux_assets::FluxAssets;
use flux_config::{AppConfig, AppState, ConfigError};
use flux_core::AppPaths;
use flux_storage::Database;
use flux_ui::{OpenSettings, Quit, Theme, WorkspaceView, register_app_menus, register_keybindings};
use gpui::{
    App, AppContext, Bounds, Focusable, TitlebarOptions, WeakEntity, WindowBackgroundAppearance,
    WindowBounds, WindowHandle, WindowOptions, point, px, size,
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
    let db_slot: Rc<RefCell<Option<Database>>> = Rc::new(RefCell::new(None));
    let is_opening: Rc<std::cell::Cell<bool>> = Rc::new(std::cell::Cell::new(false));
    let workspace_weak_slot: Rc<RefCell<Option<WeakEntity<WorkspaceView>>>> =
        Rc::new(RefCell::new(None));
    let main_window_slot: Rc<RefCell<Option<WindowHandle<WorkspaceView>>>> =
        Rc::new(RefCell::new(None));
    let app = gpui_platform::application().with_assets(FluxAssets);

    let db_reopen = Rc::clone(&db_slot);
    let opening_reopen = Rc::clone(&is_opening);
    let paths_reopen = paths.clone();
    let weak_reopen = Rc::clone(&workspace_weak_slot);
    let window_reopen = Rc::clone(&main_window_slot);
    app.on_reopen(move |cx: &mut App| {
        if let Some(window_handle) = *window_reopen.borrow()
            && window_handle
                .update(cx, |_view, window, _cx| {
                    window.activate_window();
                })
                .is_ok()
        {
            cx.activate(true);
            return;
        }
        if opening_reopen.get() {
            cx.activate(true);
            return;
        }
        let Some(db) = db_reopen.borrow().clone() else {
            return;
        };
        let (next_config, next_notice) =
            match AppConfig::load_or_default(&paths_reopen.config_file()) {
                Ok(config) => (config, None),
                Err(ConfigError::TomlDeserialize { path, .. }) => {
                    let backup = corrupt_backup_path(&path);
                    let _ = std::fs::rename(&path, &backup);
                    warn!(
                        path = %path.display(),
                        backup = %backup.display(),
                        "config.toml was corrupt on reopen; backed up and reset to defaults"
                    );
                    (
                        AppConfig::default(),
                        Some("配置文件已损坏，已恢复默认配置并备份原文件".to_string()),
                    )
                }
                Err(err) => {
                    warn!(error = %err, "failed to reload config.toml on reopen; using defaults");
                    (AppConfig::default(), None)
                }
            };
        let next_state = match AppState::load_or_default(&paths_reopen.state_file()) {
            Ok(state) => state,
            Err(ConfigError::Json { path, .. }) => {
                let backup = corrupt_backup_path(&path);
                let _ = std::fs::rename(&path, &backup);
                warn!(
                    path = %path.display(),
                    backup = %backup.display(),
                    "state.json was corrupt on reopen; backed up and reset to defaults"
                );
                AppState::default()
            }
            Err(err) => {
                warn!(error = %err, "failed to reload state.json on reopen; using defaults");
                AppState::default()
            }
        };
        register_keybindings(cx, &next_config.keybindings);
        register_app_menus(
            cx,
            next_state.col_visible,
            next_state.show_inspector_rail_labels.unwrap_or(false),
        );
        open_main_window(
            db,
            paths_reopen.clone(),
            next_config,
            next_state,
            next_notice,
            &weak_reopen,
            Rc::clone(&window_reopen),
            Rc::clone(&opening_reopen),
            false,
            cx,
        );
        cx.activate(true);
    });

    let db_for_run = Rc::clone(&db_slot);
    let opening_for_run = Rc::clone(&is_opening);
    app.run(move |cx: &mut App| {
        register_keybindings(cx, &config.keybindings);

        let db_quit_slot = Rc::clone(&db_for_run);
        let weak_for_quit = Rc::clone(&workspace_weak_slot);
        cx.on_app_quit(move |cx| {
            if let Some(weak) = weak_for_quit.borrow().as_ref() {
                let _ = weak.update(cx, |view, _cx| {
                    view.flush_pending_persistence();
                });
            }
            let db = db_quit_slot.borrow().clone();
            let executor = cx.background_executor().clone();
            async move {
                if let Some(db) = db {
                    let result = executor.spawn(async move { db.optimize() }).await;
                    if let Err(err) = result {
                        error!(error = %err, "failed to run PRAGMA optimize on shutdown");
                    }
                }
            }
        })
        .detach();
        cx.on_action(|_: &Quit, cx| {
            cx.quit();
        });
        let window_for_settings = Rc::clone(&main_window_slot);
        cx.on_action(move |_: &OpenSettings, cx| {
            if let Some(window_handle) = *window_for_settings.borrow() {
                let _ = window_handle.update(cx, |view, window, cx| {
                    view.open_settings(window, cx);
                });
            }
        });

        register_app_menus(
            cx,
            state.col_visible,
            state.show_inspector_rail_labels.unwrap_or(false),
        );

        // Open SQLite and run migrations on a background thread so the macOS
        // application event loop and menu bar become responsive immediately.
        opening_for_run.set(true);
        let db_file = paths.database_file();
        let backups_dir = paths.backups_dir();
        let db_slot_async = Rc::clone(&db_for_run);
        let opening_async = Rc::clone(&opening_for_run);
        cx.spawn(async move |cx| {
            let db_result = cx
                .background_executor()
                .spawn(async move { Database::open_with_backup_dir(&db_file, Some(&backups_dir)) })
                .await;
            cx.update(|cx| match db_result {
                Ok(db) => {
                    *db_slot_async.borrow_mut() = Some(db.clone());
                    opening_async.set(false);
                    open_main_window(
                        db,
                        paths,
                        config,
                        state,
                        config_notice,
                        &workspace_weak_slot,
                        main_window_slot,
                        opening_async,
                        true,
                        cx,
                    );
                    cx.activate(true);
                }
                Err(err) => {
                    opening_async.set(false);
                    error!(error = %err, "failed to open SQLite database");
                    cx.quit();
                }
            });
        })
        .detach();
    });

    Ok(())
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn open_main_window(
    db: Database,
    paths: AppPaths,
    config: AppConfig,
    state: AppState,
    config_notice: Option<String>,
    workspace_weak_slot: &Rc<RefCell<Option<WeakEntity<WorkspaceView>>>>,
    main_window_slot: Rc<RefCell<Option<WindowHandle<WorkspaceView>>>>,
    is_opening: Rc<std::cell::Cell<bool>>,
    quit_on_error: bool,
    cx: &mut App,
) {
    is_opening.set(true);
    let saved_width = state.window.width.clamp(800.0, 4000.0);
    let saved_height = state.window.height.clamp(560.0, 3000.0);
    let bounds = Bounds::centered(None, size(px(saved_width), px(saved_height)), cx);

    let weak_for_open = Rc::clone(workspace_weak_slot);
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
            *weak_for_open.borrow_mut() = Some(view.downgrade());
            if let Some(notice) = config_notice.clone() {
                view.update(cx, |view, _cx| view.set_startup_notice(notice));
            }
            let focus_handle = view.read(cx).focus_handle(cx);
            window.focus(&focus_handle, cx);
            let weak_for_close = view.downgrade();
            window.on_window_should_close(cx, move |_window, cx| {
                let _ = weak_for_close.update(cx, |view, _cx| {
                    view.flush_pending_persistence();
                });
                true
            });
            let weak_for_appearance = view.downgrade();
            let appearance_subscription = window.observe_window_appearance(move |window, cx| {
                let Some(entity) = weak_for_appearance.upgrade() else {
                    return;
                };
                let next_theme = {
                    let cfg = entity.read(cx).config();
                    Theme::from_config(cfg, window.appearance())
                };
                cx.set_global(next_theme);
                entity.update(cx, |_view, cx| cx.notify());
                cx.refresh_windows();
            });
            view.update(cx, |view, cx| {
                view.set_appearance_subscription(appearance_subscription);
                let bounds_subscription = cx.observe_window_bounds(window, |view, window, cx| {
                    let window_bounds = window.window_bounds();
                    let is_windowed = matches!(window_bounds, WindowBounds::Windowed(_));
                    let bounds = window_bounds.get_bounds();
                    let width = f32::from(bounds.size.width);
                    let height = f32::from(bounds.size.height);
                    if width.is_finite() && height.is_finite() && width >= 400.0 && height >= 300.0
                    {
                        view.handle_window_bounds(width, height, is_windowed, cx);
                    }
                });
                view.set_window_bounds_subscription(bounds_subscription);
            });
            view
        },
    );
    cx.spawn(async move |cx| {
        let res = open_task.await;
        is_opening.set(false);
        match res {
            Ok(window_handle) => {
                *main_window_slot.borrow_mut() = Some(window_handle);
            }
            Err(err) => {
                error!(error = %err, "failed to open main Flux window");
                if quit_on_error {
                    cx.update(|cx| cx.quit());
                }
            }
        }
    })
    .detach();
}

fn corrupt_backup_path(path: &Path) -> PathBuf {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let file_name = path.file_name().map_or_else(
        || "state.json".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!("{file_name}.corrupt.{timestamp}"))
}
