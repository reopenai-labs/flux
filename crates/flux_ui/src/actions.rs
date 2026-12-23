use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, OnceLock};

use gpui::{App, KeyBinding, Keystroke, Menu, MenuItem, OsAction, actions};

actions!(
    flux,
    [
        Quit,
        OpenSettings,
        NewProjectAction,
        NewTaskAction,
        ToggleSidebar,
        ToggleProjectInspector,
        ToggleReleasesInspector,
        ToggleTaskInspector,
        ToggleInspectorRailLabels,
        ToggleCalendarOnly,
        AutoFitColumns,
        UndoAction,
        RedoAction,
        CutAction,
        CopyAction,
        PasteAction,
        SelectAllAction,
        FocusSearch,
        JumpToToday,
        TimelineDayAction,
        TimelineWeekAction,
        TimelineMonthAction,
        MinimizeWindow,
        ZoomWindow,
        ToggleColPriority,
        ToggleColAssignee,
        ToggleColStage,
        ToggleColExpectedLaunch,
        ToggleColStartDate,
        ToggleColEndDate,
    ]
);

/// Metadata for a user-visible keyboard shortcut shown in Settings.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutSpec {
    pub id: &'static str,
    pub category: &'static str,
    pub label: &'static str,
    pub default_key: &'static str,
    pub editable: bool,
}

/// Canonical ordered list of Flux keyboard shortcuts.
pub const SHORTCUT_SPECS: &[ShortcutSpec] = &[
    ShortcutSpec {
        id: "open_settings",
        category: "通用",
        label: "打开设置",
        default_key: "cmd-,",
        editable: true,
    },
    ShortcutSpec {
        id: "quit",
        category: "通用",
        label: "退出 Flux",
        default_key: "cmd-q",
        editable: false,
    },
    ShortcutSpec {
        id: "new_task",
        category: "文件",
        label: "新建任务",
        default_key: "cmd-n",
        editable: true,
    },
    ShortcutSpec {
        id: "new_project",
        category: "文件",
        label: "新建项目",
        default_key: "cmd-shift-n",
        editable: true,
    },
    ShortcutSpec {
        id: "focus_search",
        category: "编辑",
        label: "查找任务",
        default_key: "cmd-f",
        editable: true,
    },
    ShortcutSpec {
        id: "undo",
        category: "编辑",
        label: "撤销",
        default_key: "cmd-z",
        editable: true,
    },
    ShortcutSpec {
        id: "redo",
        category: "编辑",
        label: "重做",
        default_key: "cmd-shift-z",
        editable: true,
    },
    ShortcutSpec {
        id: "cut",
        category: "编辑",
        label: "剪切",
        default_key: "cmd-x",
        editable: false,
    },
    ShortcutSpec {
        id: "copy",
        category: "编辑",
        label: "复制",
        default_key: "cmd-c",
        editable: false,
    },
    ShortcutSpec {
        id: "paste",
        category: "编辑",
        label: "粘贴",
        default_key: "cmd-v",
        editable: false,
    },
    ShortcutSpec {
        id: "select_all",
        category: "编辑",
        label: "全选",
        default_key: "cmd-a",
        editable: false,
    },
    ShortcutSpec {
        id: "toggle_sidebar",
        category: "视图",
        label: "切换侧边栏",
        default_key: "cmd-ctrl-s",
        editable: true,
    },
    ShortcutSpec {
        id: "toggle_project_inspector",
        category: "视图",
        label: "切换项目详情面板",
        default_key: "cmd-shift-p",
        editable: true,
    },
    ShortcutSpec {
        id: "toggle_releases_inspector",
        category: "视图",
        label: "切换里程碑面板",
        default_key: "cmd-shift-r",
        editable: true,
    },
    ShortcutSpec {
        id: "toggle_task_inspector",
        category: "视图",
        label: "切换任务详情面板",
        default_key: "cmd-shift-i",
        editable: true,
    },
    ShortcutSpec {
        id: "toggle_calendar_only",
        category: "视图",
        label: "仅日历视图",
        default_key: "cmd-\\",
        editable: true,
    },
    ShortcutSpec {
        id: "auto_fit_columns",
        category: "视图",
        label: "自动适应列宽",
        default_key: "cmd-shift-l",
        editable: true,
    },
    ShortcutSpec {
        id: "jump_to_today",
        category: "视图",
        label: "跳到今天",
        default_key: "cmd-t",
        editable: true,
    },
    ShortcutSpec {
        id: "timeline_day",
        category: "视图",
        label: "日视图",
        default_key: "cmd-1",
        editable: true,
    },
    ShortcutSpec {
        id: "timeline_week",
        category: "视图",
        label: "周视图",
        default_key: "cmd-2",
        editable: true,
    },
    ShortcutSpec {
        id: "timeline_month",
        category: "视图",
        label: "月视图",
        default_key: "cmd-3",
        editable: true,
    },
    ShortcutSpec {
        id: "minimize_window",
        category: "窗口",
        label: "最小化窗口",
        default_key: "cmd-m",
        editable: false,
    },
];

/// Resolves the effective keystroke string for a shortcut ID.
pub fn effective_key_for<'a>(
    spec: &'a ShortcutSpec,
    overrides: &'a BTreeMap<String, String>,
) -> &'a str {
    if spec.editable
        && let Some(custom) = overrides.get(spec.id)
        && !custom.trim().is_empty()
    {
        return custom.as_str();
    }
    spec.default_key
}

/// Interns a user-configured keystroke string once per unique value so it can be
/// passed to `gpui::KeyBinding::new` without leaking on repeated rebinds.
fn intern_keystroke(spec: &str) -> Option<&'static str> {
    const MAX_INTERNED_KEYSTROKES: usize = 256;
    static INTERNER: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let set = INTERNER.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = set.lock() {
        if let Some(&existing) = guard.get(spec) {
            return Some(existing);
        }
        if guard.len() >= MAX_INTERNED_KEYSTROKES {
            return None;
        }
        let leaked: &'static str = Box::leak(spec.to_string().into_boxed_str());
        guard.insert(leaked);
        return Some(leaked);
    }
    None
}

/// Registers macOS-idiomatic global keybindings for Flux, applying user overrides.
pub fn register_keybindings(cx: &mut App, overrides: &BTreeMap<String, String>) {
    cx.clear_key_bindings();
    let key = |id: &str, default: &'static str| -> &'static str {
        let Some(raw) = overrides
            .get(id)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            return default;
        };
        if let Some(interned) = intern_keystroke(raw) {
            interned
        } else {
            tracing::warn!(
                shortcut_id = id,
                key = raw,
                "ignoring invalid custom keybinding"
            );
            default
        }
    };

    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new(key("open_settings", "cmd-,"), OpenSettings, None),
        KeyBinding::new(key("new_project", "cmd-shift-n"), NewProjectAction, None),
        KeyBinding::new(key("new_task", "cmd-n"), NewTaskAction, None),
        KeyBinding::new(key("toggle_sidebar", "cmd-ctrl-s"), ToggleSidebar, None),
        KeyBinding::new(
            key("toggle_project_inspector", "cmd-shift-p"),
            ToggleProjectInspector,
            None,
        ),
        KeyBinding::new(
            key("toggle_releases_inspector", "cmd-shift-r"),
            ToggleReleasesInspector,
            None,
        ),
        KeyBinding::new(
            key("toggle_task_inspector", "cmd-shift-i"),
            ToggleTaskInspector,
            None,
        ),
        KeyBinding::new(
            key("toggle_calendar_only", "cmd-\\"),
            ToggleCalendarOnly,
            None,
        ),
        KeyBinding::new(key("auto_fit_columns", "cmd-shift-l"), AutoFitColumns, None),
        KeyBinding::new(key("undo", "cmd-z"), UndoAction, None),
        KeyBinding::new(key("redo", "cmd-shift-z"), RedoAction, None),
        KeyBinding::new("cmd-x", CutAction, None),
        KeyBinding::new("cmd-c", CopyAction, None),
        KeyBinding::new("cmd-v", PasteAction, None),
        KeyBinding::new("cmd-a", SelectAllAction, None),
        KeyBinding::new(key("focus_search", "cmd-f"), FocusSearch, None),
        KeyBinding::new(key("jump_to_today", "cmd-t"), JumpToToday, None),
        KeyBinding::new(key("timeline_day", "cmd-1"), TimelineDayAction, None),
        KeyBinding::new(key("timeline_week", "cmd-2"), TimelineWeekAction, None),
        KeyBinding::new(key("timeline_month", "cmd-3"), TimelineMonthAction, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
    ]);
}

/// Registers (or refreshes) the native macOS application menu bar, including
/// live checkmarks for visible Gantt table columns under `视图 → 显示字段`
/// and the right-hand tool rail label toggle.
pub fn register_app_menus(cx: &mut App, col_visible: Option<[bool; 8]>, show_rail_labels: bool) {
    let visible = col_visible.unwrap_or(crate::workspace::DEFAULT_COL_VISIBLE);
    let col_label = |idx: usize, name: &str| -> String {
        if visible[idx] {
            format!("✓ {name}")
        } else {
            format!("    {name}")
        }
    };
    let rail_labels_item = if show_rail_labels {
        "✓ 显示右侧栏名称"
    } else {
        "    显示右侧栏名称"
    };

    cx.set_menus(vec![
        Menu {
            name: "Flux".into(),
            items: vec![
                MenuItem::action("关于 Flux", OpenSettings),
                MenuItem::separator(),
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
                MenuItem::action("切换项目详情面板", ToggleProjectInspector),
                MenuItem::action("切换里程碑面板", ToggleReleasesInspector),
                MenuItem::action("切换任务详情面板", ToggleTaskInspector),
                MenuItem::action(rail_labels_item, ToggleInspectorRailLabels),
                MenuItem::action("仅日历视图", ToggleCalendarOnly),
                MenuItem::action("自动适应列宽", AutoFitColumns),
                MenuItem::action("跳到今天", JumpToToday),
                MenuItem::separator(),
                MenuItem::action("日视图", TimelineDayAction),
                MenuItem::action("周视图", TimelineWeekAction),
                MenuItem::action("月视图", TimelineMonthAction),
                MenuItem::separator(),
                MenuItem::submenu(Menu {
                    name: "显示字段".into(),
                    items: vec![
                        MenuItem::action(col_label(1, "优先级"), ToggleColPriority),
                        MenuItem::action(col_label(2, "负责人"), ToggleColAssignee),
                        MenuItem::action(col_label(3, "当前阶段"), ToggleColStage),
                        MenuItem::action(col_label(4, "里程碑"), ToggleColExpectedLaunch),
                        MenuItem::action(col_label(5, "开始日期"), ToggleColStartDate),
                        MenuItem::action(col_label(6, "结束日期"), ToggleColEndDate),
                    ],
                    disabled: false,
                }),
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
        Menu {
            name: "帮助".into(),
            items: vec![MenuItem::action("快捷键与设置…", OpenSettings)],
            disabled: false,
        },
    ]);
}

/// Converts a GPUI `Keystroke` captured during shortcut recording into a canonical spec string.
///
/// Requires at least one command/control/option modifier (or a function key) so
/// plain typing keys cannot accidentally hijack text entry.
pub fn keystroke_to_spec(ks: &Keystroke) -> Option<String> {
    let raw_key = ks.key.to_ascii_lowercase();
    if raw_key.is_empty()
        || matches!(
            raw_key.as_str(),
            "shift" | "control" | "alt" | "platform" | "cmd" | "super" | "meta" | "capslock"
        )
    {
        return None;
    }
    let is_fn_key = raw_key
        .strip_prefix('f')
        .and_then(|rest| rest.parse::<u8>().ok())
        .is_some_and(|num| (1..=12).contains(&num));
    let has_primary_mod = ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt;
    if !has_primary_mod && !is_fn_key {
        return None;
    }

    let mut parts: Vec<&str> = Vec::new();
    if ks.modifiers.control {
        parts.push("ctrl");
    }
    if ks.modifiers.alt {
        parts.push("alt");
    }
    if ks.modifiers.shift {
        parts.push("shift");
    }
    if ks.modifiers.platform {
        parts.push("cmd");
    }
    parts.push(&raw_key);
    Some(parts.join("-"))
}

/// Formats a GPUI keystroke spec (e.g. `"cmd-shift-n"`) into native macOS symbols (`"⇧⌘N"`).
pub fn format_keystroke_macos(spec: &str) -> String {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut cmd = false;
    let mut remaining = spec;
    let main_key = loop {
        let Some((head, tail)) = remaining.split_once('-') else {
            break format_main_key(remaining);
        };
        match head.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                ctrl = true;
                remaining = tail;
            }
            "alt" | "option" => {
                alt = true;
                remaining = tail;
            }
            "shift" => {
                shift = true;
                remaining = tail;
            }
            "cmd" | "platform" | "super" => {
                cmd = true;
                remaining = tail;
            }
            _ => break format_main_key(remaining),
        }
    };

    let mut out = String::new();
    if ctrl {
        out.push('⌃');
    }
    if alt {
        out.push('⌥');
    }
    if shift {
        out.push('⇧');
    }
    if cmd {
        out.push('⌘');
    }
    out.push_str(&main_key);
    out
}

fn format_main_key(key: &str) -> String {
    match key.to_ascii_lowercase().as_str() {
        "space" => "Space".to_string(),
        "enter" | "return" => "↩".to_string(),
        "escape" => "⎋".to_string(),
        "backspace" => "⌫".to_string(),
        "delete" => "⌦".to_string(),
        "tab" => "⇥".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::format_keystroke_macos;

    #[test]
    fn formats_macos_keystroke_symbols() {
        assert_eq!(format_keystroke_macos("cmd-,"), "⌘,");
        assert_eq!(format_keystroke_macos("cmd-shift-n"), "⇧⌘N");
        assert_eq!(format_keystroke_macos("cmd-ctrl-s"), "⌃⌘S");
        assert_eq!(format_keystroke_macos("cmd--"), "⌘-");
    }
}
