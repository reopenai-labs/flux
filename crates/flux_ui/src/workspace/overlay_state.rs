use super::ActiveCellEdit;
use super::ActiveDatePicker;
use super::ActiveDrag;
use super::ActiveDropdown;
use super::ActiveOverlay;
use super::BarDragState;
use super::ColumnHeaderContextMenu;
use super::ColumnResizeState;
use super::ConfirmDialog;
use super::DateCellMenu;
use super::DuplicateTaskPrompt;
use super::ExpectedMarkerDrag;
use super::GroupContextMenu;
use super::GroupNameEditState;
use super::ProjectFormState;
use super::StageDragState;
use super::StageEditState;
use super::StageWaitEditState;
use super::TaskContextMenu;
use super::WorkspaceView;
use gpui::Context;
use gpui::Pixels;
use gpui::Point;

impl WorkspaceView {
    pub(crate) fn group_name_edit(&self) -> Option<&GroupNameEditState> {
        self.group_name_edit.as_ref()
    }

    pub(crate) fn take_group_name_edit(&mut self) -> Option<GroupNameEditState> {
        self.group_name_edit.take()
    }

    pub(crate) fn set_group_name_edit(&mut self, value: Option<GroupNameEditState>) {
        self.group_name_edit = value;
    }

    pub(crate) fn group_context_menu(&self) -> Option<&GroupContextMenu> {
        match &self.active_overlay {
            Some(ActiveOverlay::GroupContextMenu(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_group_context_menu(&mut self, value: Option<GroupContextMenu>) {
        self.bump_popover_gen();
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::GroupContextMenu(value));
        } else if matches!(
            self.active_overlay,
            Some(ActiveOverlay::GroupContextMenu(_))
        ) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn header_context_menu(&self) -> Option<&ColumnHeaderContextMenu> {
        match &self.active_overlay {
            Some(ActiveOverlay::HeaderContextMenu(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_header_context_menu(&mut self, value: Option<ColumnHeaderContextMenu>) {
        self.bump_popover_gen();
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::HeaderContextMenu(value));
        } else if matches!(
            self.active_overlay,
            Some(ActiveOverlay::HeaderContextMenu(_))
        ) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn project_form(&self) -> Option<&ProjectFormState> {
        self.project_form.as_ref()
    }

    pub(crate) fn project_form_mut(&mut self) -> Option<&mut ProjectFormState> {
        self.project_form.as_mut()
    }

    pub(crate) fn set_project_form(&mut self, value: Option<ProjectFormState>) {
        self.project_form = value;
    }

    pub(crate) fn active_cell_edit(&self) -> Option<&ActiveCellEdit> {
        self.active_cell_edit.as_ref()
    }

    pub(crate) fn take_active_cell_edit(&mut self) -> Option<ActiveCellEdit> {
        self.active_cell_edit.take()
    }

    pub(crate) fn set_active_cell_edit(&mut self, value: Option<ActiveCellEdit>) {
        self.active_cell_edit = value;
    }

    pub(crate) fn active_dropdown(&self) -> Option<&ActiveDropdown> {
        match &self.active_overlay {
            Some(ActiveOverlay::Dropdown(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_active_dropdown(&mut self, value: Option<ActiveDropdown>) {
        self.bump_popover_gen();
        self.stage_popover_state.reset();
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::Dropdown(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::Dropdown(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn stage_editor(&self) -> Option<&StageEditState> {
        match &self.active_overlay {
            Some(ActiveOverlay::StageEditor(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn stage_editor_mut(&mut self) -> Option<&mut StageEditState> {
        match &mut self.active_overlay {
            Some(ActiveOverlay::StageEditor(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_stage_editor(&mut self, value: Option<StageEditState>) {
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::StageEditor(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::StageEditor(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn stage_wait_editor(&self) -> Option<&StageWaitEditState> {
        match &self.active_overlay {
            Some(ActiveOverlay::StageWaitEditor(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_stage_wait_editor(&mut self, value: Option<StageWaitEditState>) {
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::StageWaitEditor(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::StageWaitEditor(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn active_date_picker(&self) -> Option<&ActiveDatePicker> {
        match &self.active_overlay {
            Some(ActiveOverlay::DatePicker(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn active_date_picker_mut(&mut self) -> Option<&mut ActiveDatePicker> {
        match &mut self.active_overlay {
            Some(ActiveOverlay::DatePicker(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_active_date_picker(&mut self, value: Option<ActiveDatePicker>) {
        self.bump_popover_gen();
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::DatePicker(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::DatePicker(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn context_menu(&self) -> Option<&TaskContextMenu> {
        match &self.active_overlay {
            Some(ActiveOverlay::TaskContextMenu(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_context_menu(&mut self, value: Option<TaskContextMenu>) {
        self.bump_popover_gen();
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::TaskContextMenu(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::TaskContextMenu(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn date_cell_menu(&self) -> Option<&DateCellMenu> {
        match &self.active_overlay {
            Some(ActiveOverlay::DateCellMenu(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn take_date_cell_menu(&mut self) -> Option<DateCellMenu> {
        if matches!(self.active_overlay, Some(ActiveOverlay::DateCellMenu(_))) {
            match self.active_overlay.take() {
                Some(ActiveOverlay::DateCellMenu(value)) => Some(value),
                _ => None,
            }
        } else {
            None
        }
    }

    pub(crate) fn set_date_cell_menu(&mut self, value: Option<DateCellMenu>) {
        self.bump_popover_gen();
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::DateCellMenu(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::DateCellMenu(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn duplicate_prompt(&self) -> Option<&DuplicateTaskPrompt> {
        match &self.active_overlay {
            Some(ActiveOverlay::DuplicatePrompt(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn take_duplicate_prompt(&mut self) -> Option<DuplicateTaskPrompt> {
        if matches!(self.active_overlay, Some(ActiveOverlay::DuplicatePrompt(_))) {
            match self.active_overlay.take() {
                Some(ActiveOverlay::DuplicatePrompt(value)) => Some(value),
                _ => None,
            }
        } else {
            None
        }
    }

    pub(crate) fn set_duplicate_prompt(&mut self, value: Option<DuplicateTaskPrompt>) {
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::DuplicatePrompt(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::DuplicatePrompt(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn filter_menu_open(&self) -> Option<&Point<Pixels>> {
        match &self.active_overlay {
            Some(ActiveOverlay::FilterMenu(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn set_filter_menu_open(&mut self, value: Option<Point<Pixels>>) {
        self.bump_popover_gen();
        if let Some(value) = value {
            self.active_overlay = Some(ActiveOverlay::FilterMenu(value));
        } else if matches!(self.active_overlay, Some(ActiveOverlay::FilterMenu(_))) {
            self.active_overlay = None;
        }
    }

    pub(crate) fn confirm_dialog(&self) -> Option<&ConfirmDialog> {
        self.confirm_dialog.as_ref()
    }

    pub(crate) fn take_confirm_dialog(&mut self) -> Option<ConfirmDialog> {
        self.confirm_dialog.take()
    }

    pub(crate) fn set_confirm_dialog(&mut self, value: Option<ConfirmDialog>) {
        self.confirm_dialog = value;
    }

    pub(crate) fn resizing_sidebar(&self) -> Option<(f32, f32)> {
        match self.active_drag {
            Some(ActiveDrag::SidebarResize {
                start_x,
                orig_width,
            }) => Some((start_x, orig_width)),
            _ => None,
        }
    }

    pub(crate) fn take_resizing_sidebar(&mut self) -> Option<(f32, f32)> {
        match self.active_drag.take() {
            Some(ActiveDrag::SidebarResize {
                start_x,
                orig_width,
            }) => Some((start_x, orig_width)),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_resizing_sidebar(&mut self, value: Option<(f32, f32)>) {
        match value {
            Some((start_x, orig_width)) => {
                self.active_drag = Some(ActiveDrag::SidebarResize {
                    start_x,
                    orig_width,
                });
            }
            None => {
                if matches!(self.active_drag, Some(ActiveDrag::SidebarResize { .. })) {
                    self.active_drag = None;
                }
            }
        }
    }

    pub(crate) fn resizing_split(&self) -> Option<(f32, f32)> {
        match self.active_drag {
            Some(ActiveDrag::SplitResize {
                start_x,
                orig_width,
            }) => Some((start_x, orig_width)),
            _ => None,
        }
    }

    pub(crate) fn take_resizing_split(&mut self) -> Option<(f32, f32)> {
        match self.active_drag.take() {
            Some(ActiveDrag::SplitResize {
                start_x,
                orig_width,
            }) => Some((start_x, orig_width)),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_resizing_split(&mut self, value: Option<(f32, f32)>) {
        match value {
            Some((start_x, orig_width)) => {
                self.active_drag = Some(ActiveDrag::SplitResize {
                    start_x,
                    orig_width,
                });
            }
            None => {
                if matches!(self.active_drag, Some(ActiveDrag::SplitResize { .. })) {
                    self.active_drag = None;
                }
            }
        }
    }

    pub(crate) fn resizing_inspector(&self) -> Option<(f32, f32)> {
        match self.active_drag {
            Some(ActiveDrag::InspectorResize {
                start_x,
                orig_width,
            }) => Some((start_x, orig_width)),
            _ => None,
        }
    }

    pub(crate) fn take_resizing_inspector(&mut self) -> Option<(f32, f32)> {
        match self.active_drag.take() {
            Some(ActiveDrag::InspectorResize {
                start_x,
                orig_width,
            }) => Some((start_x, orig_width)),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_resizing_inspector(&mut self, value: Option<(f32, f32)>) {
        match value {
            Some((start_x, orig_width)) => {
                self.active_drag = Some(ActiveDrag::InspectorResize {
                    start_x,
                    orig_width,
                });
            }
            None => {
                if matches!(self.active_drag, Some(ActiveDrag::InspectorResize { .. })) {
                    self.active_drag = None;
                }
            }
        }
    }

    pub(crate) fn resizing_inspector_desc_height(&self) -> Option<(f32, f32)> {
        match self.active_drag {
            Some(ActiveDrag::InspectorDescHeightResize {
                start_y,
                orig_height,
            }) => Some((start_y, orig_height)),
            _ => None,
        }
    }

    pub(crate) fn take_resizing_inspector_desc_height(&mut self) -> Option<(f32, f32)> {
        match self.active_drag.take() {
            Some(ActiveDrag::InspectorDescHeightResize {
                start_y,
                orig_height,
            }) => Some((start_y, orig_height)),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_resizing_inspector_desc_height(&mut self, value: Option<(f32, f32)>) {
        match value {
            Some((start_y, orig_height)) => {
                self.active_drag = Some(ActiveDrag::InspectorDescHeightResize {
                    start_y,
                    orig_height,
                });
            }
            None => {
                if matches!(
                    self.active_drag,
                    Some(ActiveDrag::InspectorDescHeightResize { .. })
                ) {
                    self.active_drag = None;
                }
            }
        }
    }

    pub(crate) fn dragging_table_scrollbar(&self) -> Option<(f32, f32)> {
        match self.active_drag {
            Some(ActiveDrag::TableScrollbar {
                start_x,
                start_scroll,
            }) => Some((start_x, start_scroll)),
            _ => None,
        }
    }

    pub(crate) fn take_dragging_table_scrollbar(&mut self) -> Option<(f32, f32)> {
        match self.active_drag.take() {
            Some(ActiveDrag::TableScrollbar {
                start_x,
                start_scroll,
            }) => Some((start_x, start_scroll)),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_dragging_table_scrollbar(&mut self, value: Option<(f32, f32)>) {
        match value {
            Some((start_x, start_scroll)) => {
                self.active_drag = Some(ActiveDrag::TableScrollbar {
                    start_x,
                    start_scroll,
                });
            }
            None => {
                if matches!(self.active_drag, Some(ActiveDrag::TableScrollbar { .. })) {
                    self.active_drag = None;
                }
            }
        }
    }

    pub(crate) fn panning_timeline(&self) -> Option<(f32, f32)> {
        match self.active_drag {
            Some(ActiveDrag::TimelinePan {
                start_x,
                start_scroll,
            }) => Some((start_x, start_scroll)),
            _ => None,
        }
    }

    pub(crate) fn take_panning_timeline(&mut self) -> Option<(f32, f32)> {
        match self.active_drag.take() {
            Some(ActiveDrag::TimelinePan {
                start_x,
                start_scroll,
            }) => Some((start_x, start_scroll)),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_panning_timeline(&mut self, value: Option<(f32, f32)>) {
        match value {
            Some((start_x, start_scroll)) => {
                self.active_drag = Some(ActiveDrag::TimelinePan {
                    start_x,
                    start_scroll,
                });
            }
            None => {
                if matches!(self.active_drag, Some(ActiveDrag::TimelinePan { .. })) {
                    self.active_drag = None;
                }
            }
        }
    }

    pub(crate) fn dragging_timeline_scrollbar(&self) -> Option<(f32, f32)> {
        match self.active_drag {
            Some(ActiveDrag::TimelineScrollbar {
                start_x,
                start_scroll,
            }) => Some((start_x, start_scroll)),
            _ => None,
        }
    }

    pub(crate) fn take_dragging_timeline_scrollbar(&mut self) -> Option<(f32, f32)> {
        match self.active_drag.take() {
            Some(ActiveDrag::TimelineScrollbar {
                start_x,
                start_scroll,
            }) => Some((start_x, start_scroll)),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_dragging_timeline_scrollbar(&mut self, value: Option<(f32, f32)>) {
        match value {
            Some((start_x, start_scroll)) => {
                self.active_drag = Some(ActiveDrag::TimelineScrollbar {
                    start_x,
                    start_scroll,
                });
            }
            None => {
                if matches!(self.active_drag, Some(ActiveDrag::TimelineScrollbar { .. })) {
                    self.active_drag = None;
                }
            }
        }
    }

    pub(crate) fn resizing_col(&self) -> Option<ColumnResizeState> {
        match self.active_drag {
            Some(ActiveDrag::ColumnResize(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn take_resizing_col(&mut self) -> Option<ColumnResizeState> {
        match self.active_drag.take() {
            Some(ActiveDrag::ColumnResize(value)) => Some(value),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_resizing_col(&mut self, value: Option<ColumnResizeState>) {
        if let Some(value) = value {
            self.active_drag = Some(ActiveDrag::ColumnResize(value));
        } else if matches!(self.active_drag, Some(ActiveDrag::ColumnResize(_))) {
            self.active_drag = None;
        }
    }

    pub(crate) fn expected_marker_drag(&self) -> Option<ExpectedMarkerDrag> {
        match self.active_drag {
            Some(ActiveDrag::ExpectedMarker(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn take_expected_marker_drag(&mut self) -> Option<ExpectedMarkerDrag> {
        match self.active_drag.take() {
            Some(ActiveDrag::ExpectedMarker(value)) => Some(value),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_expected_marker_drag(&mut self, value: Option<ExpectedMarkerDrag>) {
        if let Some(value) = value {
            self.active_drag = Some(ActiveDrag::ExpectedMarker(value));
        } else if matches!(self.active_drag, Some(ActiveDrag::ExpectedMarker(_))) {
            self.active_drag = None;
        }
    }

    pub(crate) fn bar_drag(&self) -> Option<BarDragState> {
        match self.active_drag {
            Some(ActiveDrag::TaskBar(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn take_bar_drag(&mut self) -> Option<BarDragState> {
        match self.active_drag.take() {
            Some(ActiveDrag::TaskBar(value)) => Some(value),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_bar_drag(&mut self, value: Option<BarDragState>) {
        if let Some(value) = value {
            self.active_drag = Some(ActiveDrag::TaskBar(value));
        } else if matches!(self.active_drag, Some(ActiveDrag::TaskBar(_))) {
            self.active_drag = None;
        }
    }

    pub(crate) fn stage_drag(&self) -> Option<StageDragState> {
        match self.active_drag {
            Some(ActiveDrag::StageSegment(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn take_stage_drag(&mut self) -> Option<StageDragState> {
        match self.active_drag.take() {
            Some(ActiveDrag::StageSegment(value)) => Some(value),
            Some(other) => {
                self.active_drag = Some(other);
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_stage_drag(&mut self, value: Option<StageDragState>) {
        if let Some(value) = value {
            self.active_drag = Some(ActiveDrag::StageSegment(value));
        } else if matches!(self.active_drag, Some(ActiveDrag::StageSegment(_))) {
            self.active_drag = None;
        }
    }

    pub(crate) fn dragging_transparency_slider(&self) -> bool {
        matches!(self.active_drag, Some(ActiveDrag::TransparencySlider))
    }

    pub(crate) fn set_dragging_transparency_slider(&mut self, enabled: bool) {
        if enabled {
            self.active_drag = Some(ActiveDrag::TransparencySlider);
        } else if matches!(self.active_drag, Some(ActiveDrag::TransparencySlider)) {
            self.active_drag = None;
        }
    }

    pub(crate) fn task_links_popover(&self) -> Option<&super::TaskLinksPopover> {
        match self.active_overlay.as_ref() {
            Some(ActiveOverlay::TaskLinksPopover(popover)) => Some(popover),
            _ => None,
        }
    }

    pub(crate) fn open_task_links_popover(
        &mut self,
        task_id: flux_core::TaskId,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .task_links_popover()
            .is_some_and(|existing| existing.task_id == task_id)
        {
            self.bump_popover_gen();
            self.active_overlay = None;
            cx.notify();
            return;
        }
        self.clear_all_popovers();
        self.bump_popover_gen();
        self.active_overlay = Some(ActiveOverlay::TaskLinksPopover(super::TaskLinksPopover {
            task_id,
            position,
        }));
        cx.notify();
    }

    /// Closes only a nested `DatePicker` (anchored inside release picker, timeline
    /// release editor, or publish dialog) without discarding the parent overlay's
    /// draft. Returns `true` if a nested `DatePicker` was closed.
    pub(crate) fn close_nested_date_picker_only(&mut self) -> bool {
        if let Some(picker) = self.active_date_picker()
            && matches!(
                picker.target,
                super::DatePickerTarget::ReleasePickerDraft
                    | super::DatePickerTarget::TimelineReleaseEditorDraft
                    | super::DatePickerTarget::PublishDialogDraft
            )
        {
            self.set_active_date_picker(None);
            return true;
        }
        false
    }

    /// Single source of truth for whether the floating task hover card must be
    /// suppressed because an overlay, popover, dialog, or drag is active.
    pub(crate) fn should_hide_hover_card(&self) -> bool {
        self.settings_open
            || self.active_drag.is_some()
            || self.confirm_dialog().is_some()
            || self.project_form().is_some()
            || self.stage_editor().is_some()
            || self.stage_wait_editor().is_some()
            || self.duplicate_prompt().is_some()
            || self.publish_release_dialog.is_some()
            || self.has_dismissible_popover()
    }

    /// Returns whether any floating popover or context menu is currently open
    /// and should capture the next outside click without passing through.
    pub(crate) fn has_dismissible_popover(&self) -> bool {
        self.active_date_picker().is_some()
            || self.assignee_picker.is_some()
            || self.release_picker.is_some()
            || self.timeline_release_editor.is_some()
            || self.timeline_release_menu().is_some()
            || self.task_links_popover().is_some()
            || self.context_menu().is_some()
            || self.group_context_menu().is_some()
            || self.header_context_menu().is_some()
            || self.filter_menu_open().is_some()
            || self.date_cell_menu().is_some()
            || self.active_dropdown().is_some()
            || self.inspector_color_picker_open
            || self.inspector_group_picker_open
    }

    /// Enforces the single-active-transient-state invariant inside the inspector:
    /// closes any open popover, discards any unsubmitted link draft, commits inline
    /// markdown edits, and collapses inline add/rename controls.
    pub(crate) fn dismiss_inspector_transient_state(&mut self, cx: &mut Context<'_, Self>) {
        self.clear_all_popovers();
        self.inspector_color_picker_open = false;
        self.inspector_group_picker_open = false;
        if self.inspector_adding_link || self.inspector_link_edit_index.is_some() {
            self.reset_task_link_draft(cx);
        }
        if self.markdown_edit.is_some() {
            self.commit_markdown_edit(cx);
        }
        self.inspector_adding_release = false;
        self.inspector_adding_member = false;
        self.inspector_member_rename = None;
        self.inspector_release_rename = None;
        self.inspector_release_notes_edit = None;
    }

    pub(crate) fn bump_popover_gen(&mut self) {
        self.popover_gen = self.popover_gen.wrapping_add(1);
    }

    /// Schedules popover dismissal after the current mouse-down event finishes
    /// dispatching. If another popover trigger opened or toggled a popover during
    /// this same click (`popover_gen` changed), the deferred dismissal is skipped,
    /// enabling 1-click switching directly between task cells.
    pub(crate) fn schedule_popover_dismiss_on_outside_click(
        &mut self,
        captured_gen: u64,
        is_date_picker: bool,
        window: &mut gpui::Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !is_date_picker && self.active_date_picker().is_some() {
            return;
        }
        let weak = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.popover_gen != captured_gen {
                    return;
                }
                if is_date_picker {
                    if !this.close_nested_date_picker_only() {
                        this.set_active_date_picker(None);
                        window.focus(&this.focus_handle, cx);
                    }
                    cx.notify();
                    return;
                }
                if !this.close_nested_date_picker_only() {
                    this.clear_all_popovers();
                    this.inspector_color_picker_open = false;
                    this.inspector_group_picker_open = false;
                    window.focus(&this.focus_handle, cx);
                }
                cx.notify();
            });
        });
    }

    pub(crate) fn clear_all_popovers(&mut self) {
        self.bump_popover_gen();
        if matches!(
            self.active_overlay,
            Some(
                ActiveOverlay::Dropdown(_)
                    | ActiveOverlay::DatePicker(_)
                    | ActiveOverlay::TaskContextMenu(_)
                    | ActiveOverlay::GroupContextMenu(_)
                    | ActiveOverlay::HeaderContextMenu(_)
                    | ActiveOverlay::FilterMenu(_)
                    | ActiveOverlay::DateCellMenu(_)
                    | ActiveOverlay::TimelineReleaseMenu(_)
                    | ActiveOverlay::TaskLinksPopover(_)
            )
        ) {
            self.active_overlay = None;
        }
        self.stage_popover_state.reset();
        self.assignee_picker = None;
        self.release_picker = None;
        self.timeline_release_editor = None;
        self.inspector_color_picker_open = false;
        self.inspector_group_picker_open = false;
    }

    /// Commits or safely clears inline inspector edits (member add/rename, release rename/notes)
    /// when the user clicks away from the active input.
    pub(crate) fn commit_or_cancel_inspector_inline_edits(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let mut changed = false;
        if self.inspector_adding_member
            && self
                .inspector_new_member_input
                .read(cx)
                .value()
                .trim()
                .is_empty()
        {
            self.inspector_adding_member = false;
            changed = true;
        }
        if self.inspector_release_rename.is_some() {
            let is_empty = self
                .inspector_release_rename
                .as_ref()
                .is_some_and(|s| s.input.read(cx).value().trim().is_empty());
            if is_empty {
                self.inspector_release_rename = None;
            } else {
                self.commit_release_rename(cx);
            }
            changed = true;
        }
        if self.inspector_release_notes_edit.is_some() {
            self.commit_release_notes_edit(cx);
            changed = true;
        }
        if self.inspector_member_rename.is_some() {
            let is_empty = self
                .inspector_member_rename
                .as_ref()
                .is_some_and(|s| s.input.read(cx).value().trim().is_empty());
            if is_empty {
                self.inspector_member_rename = None;
            } else {
                self.commit_member_rename(cx);
            }
            changed = true;
        }
        changed
    }

    pub(crate) fn dismiss_overlays(&mut self, cx: &mut Context<'_, Self>) {
        // When a DatePicker is nested inside a release picker, timeline editor, or
        // publish dialog, the first outside click closes only the calendar popover
        // so the user does not lose their typed draft.
        if let Some(picker) = self.active_date_picker()
            && matches!(
                picker.target,
                super::DatePickerTarget::ReleasePickerDraft
                    | super::DatePickerTarget::TimelineReleaseEditorDraft
                    | super::DatePickerTarget::PublishDialogDraft
            )
        {
            self.set_active_date_picker(None);
            cx.notify();
            return;
        }
        let mut changed = false;
        if self.markdown_edit.is_some() {
            self.commit_markdown_edit(cx);
            changed = true;
        }
        if self.inspector_adding_release {
            self.commit_or_cancel_release_draft(cx);
            changed = true;
        }
        if self.commit_or_cancel_inspector_inline_edits(cx) {
            changed = true;
        }
        if self.inspector_adding_link || self.inspector_link_edit_index.is_some() {
            self.commit_or_cancel_link_draft(cx);
            changed = true;
        }
        if self.inspector_color_picker_open || self.inspector_group_picker_open {
            self.inspector_color_picker_open = false;
            self.inspector_group_picker_open = false;
            changed = true;
        }
        if self.assignee_picker.take().is_some() {
            changed = true;
        }
        if self.release_picker.take().is_some() {
            changed = true;
        }
        if self.timeline_release_editor.take().is_some() {
            changed = true;
        }
        if self.active_dropdown().is_some()
            || self.active_date_picker().is_some()
            || self.context_menu().is_some()
            || self.group_context_menu().is_some()
            || self.header_context_menu().is_some()
            || self.filter_menu_open().is_some()
            || self.date_cell_menu().is_some()
            || self.timeline_release_menu().is_some()
            || self.task_links_popover().is_some()
        {
            self.clear_all_popovers();
            changed = true;
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
            changed = true;
        }
        if self.selected_task_id.take().is_some() || !self.selected_task_ids.is_empty() {
            self.selected_task_ids.clear();
            changed = true;
        }
        if self.selected_group_id.take().is_some() {
            changed = true;
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
            changed = true;
        }
        if changed {
            self.sync_inspector_inputs(cx);
            cx.notify();
        }
    }
}
