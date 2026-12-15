use gpui::{App, KeyBinding, actions};

actions!(
    flux,
    [
        Quit,
        NewProjectAction,
        NewTaskAction,
        ToggleSidebar,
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
    ]
);

/// Registers macOS-idiomatic global keybindings for Flux.
pub fn register_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-shift-n", NewProjectAction, None),
        KeyBinding::new("cmd-n", NewTaskAction, None),
        KeyBinding::new("cmd-ctrl-s", ToggleSidebar, None),
        KeyBinding::new("cmd-z", UndoAction, None),
        KeyBinding::new("cmd-shift-z", RedoAction, None),
        KeyBinding::new("cmd-x", CutAction, None),
        KeyBinding::new("cmd-c", CopyAction, None),
        KeyBinding::new("cmd-v", PasteAction, None),
        KeyBinding::new("cmd-a", SelectAllAction, None),
        KeyBinding::new("cmd-f", FocusSearch, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
    ]);
}
