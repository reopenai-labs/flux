use gpui::{App, KeyBinding, actions};

actions!(flux, [Quit, NewProjectAction, NewTaskAction, ToggleSidebar]);

/// Registers macOS-idiomatic global keybindings for Flux.
pub fn register_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-shift-n", NewProjectAction, None),
        KeyBinding::new("cmd-n", NewTaskAction, None),
        KeyBinding::new("cmd-ctrl-s", ToggleSidebar, None),
    ]);
}
