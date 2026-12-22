use super::WorkspaceView;
use crate::Theme;
use crate::actions::register_keybindings;
use crate::settings::SettingsTab;
use flux_config::AppConfig;
use flux_config::FontSizePreset;
use flux_config::ThemeMode;
use gpui::Context;
use gpui::Window;
use gpui::prelude::*;
use std::time::Duration;
use tracing::error;

impl WorkspaceView {
    pub(crate) fn toggle_calendar_only(&mut self, cx: &mut Context<'_, Self>) {
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.calendar_only = !self.calendar_only;
        self.persist_ui_state(cx);
        cx.notify();
    }

    /// Returns a reference to the live user configuration.
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Opens the macOS Settings modal (`⌘,`).
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.confirm_dialog().is_some() {
            return;
        }
        self.clear_all_popovers();
        self.settings_open = true;
        self.settings_error = None;
        self.recording_shortcut_id = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<'_, Self>) {
        self.recording_shortcut_id = None;
        self.cancel_calendar_edit(cx);
        self.settings_open = false;
        self.settings_error = None;
        cx.notify();
    }

    pub(crate) fn set_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<'_, Self>) {
        self.recording_shortcut_id = None;
        if self.settings_tab != tab {
            self.cancel_calendar_edit(cx);
        }
        self.settings_tab = tab;
        self.settings_error = None;
        if tab == SettingsTab::Calendar {
            self.reload_calendar(cx);
        }
        cx.notify();
    }

    pub(super) fn sync_sidebar_material(&mut self, window: &Window) {
        if self.last_synced_theme_mode == Some(self.config.theme) {
            return;
        }
        let forced_dark = match self.config.theme {
            ThemeMode::System => None,
            ThemeMode::Light => Some(false),
            ThemeMode::Dark => Some(true),
        };
        flux_macos::sync_sidebar_material(window, forced_dark);
        self.last_synced_theme_mode = Some(self.config.theme);
    }

    pub(crate) fn set_theme_mode(
        &mut self,
        mode: ThemeMode,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.config.theme == mode {
            return;
        }
        self.config.theme = mode;
        self.sync_sidebar_material(window);
        let next_theme = Theme::from_config(&self.config, window.appearance());
        cx.set_global(next_theme);
        self.persist_config(cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(crate) fn set_font_size_preset(
        &mut self,
        preset: FontSizePreset,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.config.font_size == preset {
            return;
        }
        self.config.font_size = preset;
        let next_theme = Theme::from_config(&self.config, window.appearance());
        cx.set_global(next_theme);
        self.persist_config(cx);
        cx.refresh_windows();
        cx.notify();
    }

    pub(crate) fn set_sidebar_transparency(
        &mut self,
        transparency: u8,
        persist: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let clamped = transparency.min(100);
        if self.config.sidebar_transparency != clamped {
            self.config.sidebar_transparency = clamped;
            let next_theme = Theme::from_config(&self.config, window.appearance());
            cx.set_global(next_theme);
            cx.refresh_windows();
            cx.notify();
        }
        if persist {
            self.persist_config(cx);
        }
    }

    pub(crate) fn start_transparency_slider_drag(
        &mut self,
        pointer_x: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_dragging_transparency_slider(true);
        self.update_transparency_from_x(pointer_x, window, cx);
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub(crate) fn update_transparency_from_x(
        &mut self,
        pointer_x: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((left, width)) = self.transparency_slider_bounds.get() else {
            return;
        };
        if width <= 1.0 {
            return;
        }
        let ratio = ((pointer_x - left) / width).clamp(0.0, 1.0);
        let next_value = (ratio * 100.0).round() as u8;
        self.set_sidebar_transparency(next_value, false, window, cx);
    }

    pub(crate) fn begin_shortcut_recording(
        &mut self,
        spec_id: &'static str,
        cx: &mut Context<'_, Self>,
    ) {
        if self.recording_shortcut_id == Some(spec_id) {
            self.cancel_shortcut_recording(cx);
            return;
        }
        self.recording_shortcut_id = Some(spec_id);
        self.settings_error = None;
        cx.notify();
    }

    pub(crate) fn cancel_shortcut_recording(&mut self, cx: &mut Context<'_, Self>) {
        if self.recording_shortcut_id.take().is_some() {
            self.settings_error = None;
            cx.notify();
        }
    }

    pub(crate) fn reset_shortcut(&mut self, spec_id: &'static str, cx: &mut Context<'_, Self>) {
        self.recording_shortcut_id = None;
        self.settings_error = None;
        self.config.keybindings.remove(spec_id);
        register_keybindings(cx, &self.config.keybindings);
        self.persist_config(cx);
        cx.notify();
    }

    pub(crate) fn reset_all_shortcuts(&mut self, cx: &mut Context<'_, Self>) {
        self.recording_shortcut_id = None;
        self.settings_error = None;
        self.config.keybindings.clear();
        register_keybindings(cx, &self.config.keybindings);
        self.persist_config(cx);
        cx.notify();
    }

    pub(super) fn persist_config(&mut self, cx: &mut Context<'_, Self>) {
        self.config_dirty = true;
        self.config_save_gen = self.config_save_gen.wrapping_add(1);
        let save_gen = self.config_save_gen;
        self.config_latest_gen
            .store(save_gen, std::sync::atomic::Ordering::SeqCst);
        let config_path = self.paths.config_file();
        let snapshot = self.config.clone();
        let persist_lock = std::sync::Arc::clone(&self.config_persist_lock);
        let latest_gen = std::sync::Arc::clone(&self.config_latest_gen);
        let executor = cx.background_executor().clone();
        self.persist_config_task = Some(cx.spawn(async move |this, cx| {
            executor.timer(Duration::from_millis(250)).await;
            let result = executor
                .spawn(async move {
                    let _guard = persist_lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if latest_gen.load(std::sync::atomic::Ordering::SeqCst) != save_gen {
                        return Ok(());
                    }
                    snapshot.save(&config_path)
                })
                .await;
            if let Err(err) = result {
                error!(error = %err, "failed to persist config.toml");
            } else {
                let _ = this.update(cx, |this, _| {
                    if this.config_save_gen == save_gen {
                        this.config_dirty = false;
                    }
                });
            }
        }));
    }

    pub(super) fn can_handle_workspace_action(&self) -> bool {
        !self.settings_open
            && self.confirm_dialog().is_none()
            && self.project_form().is_none()
            && self.stage_editor().is_none()
            && self.stage_wait_editor().is_none()
            && self.duplicate_prompt().is_none()
            && self.assignee_picker.is_none()
            && self.release_picker.is_none()
            && self.timeline_release_editor.is_none()
            && self.publish_release_dialog.is_none()
            && self.active_cell_edit().is_none()
            && self.group_name_edit().is_none()
            && self.markdown_edit.is_none()
            && self.inspector_member_rename.is_none()
            && self.inspector_release_rename.is_none()
            && self.inspector_release_notes_edit.is_none()
            && !self.inspector_adding_member
            && !self.inspector_adding_release
            && !self.inspector_adding_link
            && self.inspector_link_edit_index.is_none()
            && !self.inspector_color_picker_open
            && !self.inspector_group_picker_open
            && self.stage_popover_state.inline_reason.is_none()
    }
}
