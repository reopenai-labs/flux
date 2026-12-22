// `Theme` is an intentionally `Copy` semantic-token struct shared across render helpers.
#![allow(clippy::large_types_passed_by_value)]

pub mod actions;
mod assignee_picker;
mod gantt;
mod inspector;
mod markdown;
mod multiline_input;
mod release_picker;
mod settings;
mod sidebar;
mod text_input;
pub mod theme;
pub mod workspace;

pub use actions::{
    AutoFitColumns, CopyAction, CutAction, FocusSearch, JumpToToday, MinimizeWindow,
    NewProjectAction, NewTaskAction, OpenSettings, PasteAction, Quit, RedoAction, SelectAllAction,
    TimelineDayAction, TimelineMonthAction, TimelineWeekAction, ToggleCalendarOnly,
    ToggleColAssignee, ToggleColEndDate, ToggleColExpectedLaunch, ToggleColPriority,
    ToggleColStage, ToggleColStartDate, ToggleInspectorRailLabels, ToggleSidebar, UndoAction,
    ZoomWindow, register_app_menus, register_keybindings,
};
pub use theme::{ColorPair, Theme};
pub use workspace::WorkspaceView;
