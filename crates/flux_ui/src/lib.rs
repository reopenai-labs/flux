// `Theme` is an intentionally `Copy` semantic-token struct shared across render helpers.
#![allow(clippy::large_types_passed_by_value)]

pub mod actions;
mod gantt;
mod settings;
mod sidebar;
mod text_input;
pub mod theme;
pub mod workspace;

pub use actions::{
    CopyAction, CutAction, FocusSearch, JumpToToday, MinimizeWindow, NewProjectAction,
    NewTaskAction, OpenSettings, PasteAction, Quit, RedoAction, SelectAllAction, TimelineDayAction,
    TimelineMonthAction, TimelineWeekAction, ToggleCalendarOnly, ToggleSidebar, UndoAction,
    ZoomWindow, register_keybindings,
};
pub use theme::{ColorPair, Theme};
pub use workspace::WorkspaceView;
