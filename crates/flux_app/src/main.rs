mod logging;

use anyhow::{Context, Result};
use flux_assets::FluxAssets;
use flux_config::{AppConfig, AppState};
use flux_core::AppPaths;
use flux_storage::Database;
use flux_ui::{
    NewProjectAction, NewTaskAction, Quit, Theme, ToggleSidebar, WorkspaceView,
    register_keybindings,
};
use gpui::{
    App, AppContext, Bounds, Menu, MenuItem, TaskExt, TitlebarOptions, WindowBounds, WindowOptions,
};
use tracing::{error, info};

fn main() -> Result<()> {
    let paths = AppPaths::resolve().context("failed to resolve ~/.config/flux")?;
    paths
        .ensure_dirs()
        .context("failed to initialize ~/.config/flux directory structure")?;

    let _log_guard = logging::init(&paths);
    info!(root = %paths.root().display(), "starting flux");

    let config =
        AppConfig::load_or_default(&paths.config_file()).context("failed to load config.toml")?;
    if !paths.config_file().exists() {
        config
            .save(&paths.config_file())
            .context("failed to write default config.toml")?;
    }

    let state =
        AppState::load_or_default(&paths.state_file()).context("failed to load state.json")?;
    let db = Database::open(&paths.database_file()).context("failed to open SQLite database")?;

    let db_for_quit = db.clone();
    gpui_platform::application()
        .with_assets(FluxAssets)
        .run(move |cx: &mut App| {
            register_keybindings(cx);

            let db_quit = db_for_quit.clone();
            cx.on_action(move |_: &Quit, cx| {
                if let Err(err) = db_quit.optimize() {
                    error!(error = %err, "failed to run PRAGMA optimize on shutdown");
                }
                cx.quit();
            });

            cx.set_menus(vec![
                Menu {
                    name: "Flux".into(),
                    items: vec![MenuItem::action("退出 Flux", Quit)],
                    disabled: false,
                },
                Menu {
                    name: "文件".into(),
                    items: vec![
                        MenuItem::action("新建项目…", NewProjectAction),
                        MenuItem::action("新建任务…", NewTaskAction),
                    ],
                    disabled: false,
                },
                Menu {
                    name: "视图".into(),
                    items: vec![MenuItem::action("切换侧边栏", ToggleSidebar)],
                    disabled: false,
                },
            ]);

            let bounds = Bounds::maximized(None, cx);

            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Maximized(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Flux".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    let theme = Theme::resolve(config.theme, window.appearance());
                    cx.set_global(theme);
                    cx.new(|cx| WorkspaceView::new(db, paths, state, cx))
                },
            )
            .detach_and_log_err(cx);

            cx.activate(true);
        });

    Ok(())
}
