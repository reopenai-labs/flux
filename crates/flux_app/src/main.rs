mod logging;

use anyhow::{Context, Result};
use flux_assets::FluxAssets;
use flux_config::{AppConfig, AppState};
use flux_core::AppPaths;
use flux_storage::Database;
use flux_ui::{
    CopyAction, CutAction, FocusSearch, JumpToToday, MinimizeWindow, NewProjectAction,
    NewTaskAction, OpenSettings, PasteAction, Quit, RedoAction, SelectAllAction, Theme,
    TimelineDayAction, TimelineMonthAction, TimelineWeekAction, ToggleCalendarOnly, ToggleSidebar,
    UndoAction, WorkspaceView, ZoomWindow, register_keybindings,
};
use gpui::{
    App, AppContext, Bounds, Focusable, Menu, MenuItem, OsAction, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, point, px, size,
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
            register_keybindings(cx, &config.keybindings);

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
                    items: vec![
                        MenuItem::action("设置…", OpenSettings),
                        MenuItem::separator(),
                        MenuItem::action("退出 Flux", Quit),
                    ],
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
                    name: "编辑".into(),
                    items: vec![
                        MenuItem::os_action("撤销", UndoAction, OsAction::Undo),
                        MenuItem::os_action("重做", RedoAction, OsAction::Redo),
                        MenuItem::separator(),
                        MenuItem::os_action("剪切", CutAction, OsAction::Cut),
                        MenuItem::os_action("复制", CopyAction, OsAction::Copy),
                        MenuItem::os_action("粘贴", PasteAction, OsAction::Paste),
                        MenuItem::os_action("全选", SelectAllAction, OsAction::SelectAll),
                        MenuItem::separator(),
                        MenuItem::action("查找任务…", FocusSearch),
                    ],
                    disabled: false,
                },
                Menu {
                    name: "视图".into(),
                    items: vec![
                        MenuItem::action("切换侧边栏", ToggleSidebar),
                        MenuItem::action("仅日历视图", ToggleCalendarOnly),
                        MenuItem::action("跳到今天", JumpToToday),
                        MenuItem::separator(),
                        MenuItem::action("日视图", TimelineDayAction),
                        MenuItem::action("周视图", TimelineWeekAction),
                        MenuItem::action("月视图", TimelineMonthAction),
                    ],
                    disabled: false,
                },
                Menu {
                    name: "窗口".into(),
                    items: vec![
                        MenuItem::action("最小化", MinimizeWindow),
                        MenuItem::action("缩放", ZoomWindow),
                    ],
                    disabled: false,
                },
            ]);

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
                    window_background: WindowBackgroundAppearance::Blurred,
                    ..Default::default()
                },
                move |window, cx| {
                    let theme = Theme::resolve_with_font(
                        config.theme,
                        config.font_size,
                        window.appearance(),
                    );
                    cx.set_global(theme);
                    let view = cx.new(|cx| WorkspaceView::new(db, paths, config, state, cx));
                    let focus_handle = view.read(cx).focus_handle(cx);
                    window.focus(&focus_handle, cx);
                    let view_for_appearance = view.clone();
                    let appearance_subscription =
                        window.observe_window_appearance(move |window, cx| {
                            let (mode, font_size) = {
                                let cfg = view_for_appearance.read(cx).config();
                                (cfg.theme, cfg.font_size)
                            };
                            let next_theme =
                                Theme::resolve_with_font(mode, font_size, window.appearance());
                            cx.set_global(next_theme);
                            cx.refresh_windows();
                        });
                    view.update(cx, |view, _| {
                        view.set_appearance_subscription(appearance_subscription);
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
                }
            })
            .detach();

            cx.activate(true);
        });

    Ok(())
}
