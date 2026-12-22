use super::DropdownKind;
use super::WorkspaceView;
use crate::actions::SHORTCUT_SPECS;
use crate::actions::effective_key_for;
use crate::actions::keystroke_to_spec;
use crate::actions::register_keybindings;
use crate::gantt::{MIN_TIMELINE_WIDTH, compute_effective_pane_width};
use gpui::Context;
use gpui::Focusable as _;
use gpui::KeyDownEvent;
use gpui::Window;

impl WorkspaceView {
    #[allow(clippy::too_many_lines)]
    pub(super) fn on_root_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(spec_id) = self.recording_shortcut_id {
            // Allow system quit/minimize/hide shortcuts to pass through even while recording.
            if event.keystroke.modifiers.platform
                && !event.keystroke.modifiers.control
                && !event.keystroke.modifiers.alt
                && !event.keystroke.modifiers.shift
                && matches!(event.keystroke.key.as_str(), "q" | "m" | "h")
            {
                return;
            }
            if !event.keystroke.modifiers.modified() && event.keystroke.key == "escape" {
                self.cancel_shortcut_recording(cx);
                cx.stop_propagation();
                return;
            }
            if let Some(recorded) = keystroke_to_spec(&event.keystroke) {
                let conflict = SHORTCUT_SPECS.iter().find(|other| {
                    other.id != spec_id
                        && effective_key_for(other, &self.config.keybindings) == recorded
                });
                if let Some(conflict_spec) = conflict {
                    self.settings_error = Some(format!(
                        "该快捷键已被「{}」占用，请换一个组合键。",
                        conflict_spec.label
                    ));
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                let is_default = SHORTCUT_SPECS
                    .iter()
                    .find(|s| s.id == spec_id)
                    .is_some_and(|s| s.default_key == recorded);
                if is_default {
                    self.config.keybindings.remove(spec_id);
                } else {
                    self.config
                        .keybindings
                        .insert(spec_id.to_string(), recorded);
                }
                self.recording_shortcut_id = None;
                self.settings_error = None;
                register_keybindings(cx, &self.config.keybindings);
                self.persist_config(cx);
                cx.notify();
            } else {
                self.settings_error =
                    Some("请使用包含 ⌘ / ⌃ / ⌥ 的组合键（或功能键 F1–F12）。".into());
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.confirm_dialog().is_some() && self.handle_confirm_dialog_key(event, cx) {
            cx.stop_propagation();
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        if self
            .active_dropdown()
            .is_some_and(|dropdown| dropdown.kind == DropdownKind::Stage)
        {
            let key = event.keystroke.key.as_str();
            if matches!(
                key,
                "up" | "down" | "left" | "right" | "tab" | "enter" | "space" | "escape"
            ) && self.handle_stage_popover_key(key, window, cx)
            {
                cx.stop_propagation();
                return;
            }
        }
        if self.publish_release_dialog.is_some()
            && self.active_date_picker().is_none()
            && event.keystroke.key == "enter"
        {
            self.confirm_publish_release_dialog(window, cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key != "escape" {
            return;
        }
        self.handle_escape_key(window, cx);
    }

    #[allow(clippy::too_many_lines)]
    fn handle_escape_key(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.settings_open {
            if self.calendar_adding || self.calendar_editing_id.is_some() {
                self.cancel_calendar_edit(cx);
                window.focus(&self.focus_handle, cx);
                cx.stop_propagation();
                return;
            }
            self.close_settings(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.active_drag.take().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.active_date_picker().is_some() {
            self.set_active_date_picker(None);
            if let Some(picker) = &self.release_picker {
                let focus = if picker.creating {
                    picker.new_version_input.read(cx).focus_handle(cx)
                } else {
                    picker.filter_input.read(cx).focus_handle(cx)
                };
                window.focus(&focus, cx);
            } else if let Some(editor) = &self.timeline_release_editor {
                let focus = editor.version_input.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            } else if let Some(dialog) = &self.publish_release_dialog {
                let focus = dialog.new_version_input.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            } else {
                window.focus(&self.focus_handle, cx);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.publish_release_dialog.is_some() {
            self.close_publish_release_dialog(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.active_dropdown().is_some()
            || self.context_menu().is_some()
            || self.group_context_menu().is_some()
            || self.header_context_menu().is_some()
            || self.filter_menu_open().is_some()
            || self.date_cell_menu().is_some()
            || self.timeline_release_menu().is_some()
            || self.task_links_popover().is_some()
            || self.assignee_picker.is_some()
            || self.release_picker.is_some()
            || self.timeline_release_editor.is_some()
            || self.inspector_color_picker_open
            || self.inspector_group_picker_open
        {
            self.clear_all_popovers();
            self.close_assignee_picker(cx);
            self.close_release_picker(cx);
            self.close_timeline_release_editor(cx);
            self.inspector_color_picker_open = false;
            self.inspector_group_picker_open = false;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.markdown_edit.is_some() {
            self.cancel_markdown_edit(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.inspector_release_rename.is_some()
            || self.inspector_release_notes_edit.is_some()
            || self.inspector_member_rename.is_some()
            || self.inspector_adding_release
            || self.inspector_adding_member
            || self.inspector_adding_link
            || self.inspector_link_edit_index.is_some()
        {
            self.inspector_release_rename = None;
            self.inspector_release_notes_edit = None;
            self.inspector_member_rename = None;
            if self.inspector_adding_release {
                self.cancel_new_release_draft(cx);
            }
            if self.inspector_adding_member {
                self.inspector_adding_member = false;
                self.inspector_new_member_input
                    .update(cx, |input, cx| input.set_value("", cx));
            }
            if self.inspector_adding_link || self.inspector_link_edit_index.is_some() {
                self.reset_task_link_draft(cx);
            }
            self.inspector_error = None;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.group_name_edit().is_some() {
            self.cancel_group_name_edit(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.stage_wait_editor().is_some() {
            self.close_stage_wait_editor(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.stage_editor().is_some() {
            self.close_stage_editor(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.take_duplicate_prompt().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.active_cell_edit().is_some() {
            self.cancel_cell_edit(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.project_form().is_some() {
            self.close_project_form(cx);
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if self.selected_task_id.is_some()
            || !self.selected_task_ids.is_empty()
            || self.selected_group_id.is_some()
        {
            self.clear_task_selection(cx);
            cx.stop_propagation();
            return;
        }
        if self.inspector_tab.is_some() {
            let window_width: f32 = window.viewport_size().width.into();
            let reserved_sidebar = if self.sidebar_visible {
                self.sidebar_width
            } else {
                0.0
            };
            let main_area_width =
                (window_width - reserved_sidebar - self.inspector_rail_width()).max(320.0);
            let docked_available = main_area_width - compute_effective_pane_width(self);
            let overlay_mode = docked_available < MIN_TIMELINE_WIDTH + self.inspector_width;
            if overlay_mode {
                self.close_inspector_drawer(cx);
                window.focus(&self.focus_handle, cx);
                cx.stop_propagation();
            }
        }
    }
}
