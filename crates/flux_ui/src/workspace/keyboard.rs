use super::DropdownKind;
use super::WorkspaceView;
use crate::actions::SHORTCUT_SPECS;
use crate::actions::effective_key_for;
use crate::actions::keystroke_to_spec;
use crate::actions::register_keybindings;
use gpui::Context;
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
        if event.keystroke.key != "escape" {
            return;
        }
        if self.settings_open {
            self.close_settings(cx);
            cx.stop_propagation();
            return;
        }
        if self.take_bar_drag().is_some() || self.take_stage_drag().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.active_dropdown().is_some()
            || self.active_date_picker().is_some()
            || self.context_menu().is_some()
            || self.group_context_menu().is_some()
            || self.header_context_menu().is_some()
            || self.filter_menu_open().is_some()
            || self.date_cell_menu().is_some()
        {
            self.clear_all_popovers();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.group_name_edit().is_some() {
            self.cancel_group_name_edit(cx);
            cx.stop_propagation();
            return;
        }
        if self.stage_wait_editor().is_some() {
            self.close_stage_wait_editor(cx);
            cx.stop_propagation();
            return;
        }
        if self.stage_editor().is_some() {
            self.close_stage_editor(cx);
            cx.stop_propagation();
            return;
        }
        if self.take_duplicate_prompt().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.active_cell_edit().is_some() {
            self.cancel_cell_edit(cx);
            cx.stop_propagation();
            return;
        }
        if self.project_form().is_some() {
            self.close_project_form(cx);
            cx.stop_propagation();
            return;
        }
        if self.selected_task_id.is_some() || !self.selected_task_ids.is_empty() {
            self.close_inspector(cx);
            cx.stop_propagation();
        }
    }
}
