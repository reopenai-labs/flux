use super::ActiveDatePicker;
use super::ActiveDropdown;
use super::DateCellMenu;
use super::DateField;
use super::DatePickerTarget;
use super::DropdownKind;
use super::ExpectedMarkerDrag;
use super::TaskContextMenu;
use super::WorkspaceView;
use super::task_queue::priority_patch;
use super::undo::UndoOp;
use flux_core::CivilDate;
use flux_core::NewTask;
use flux_core::ProjectId;
use flux_core::ProjectReleaseId;
use flux_core::StageId;
use flux_core::TaskGroupId;
use flux_core::TaskId;
use flux_core::TaskPatch;
use flux_core::TaskPriority;
use flux_core::WorkScope;
use gpui::Context;
use gpui::Pixels;
use gpui::Point;
use gpui::Window;
use tracing::error;

impl WorkspaceView {
    pub(crate) fn toggle_filter_menu(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_task_selection(cx);
        if self.filter_menu_open().is_some() {
            self.set_filter_menu_open(None);
        } else {
            self.clear_all_popovers();
            self.set_filter_menu_open(Some(position));
        }
        cx.notify();
    }

    pub(crate) fn clear_task_filters(&mut self, cx: &mut Context<'_, Self>) {
        self.filter_priority = None;
        self.filter_stage = None;
        self.filter_assignee = None;
        self.filter_release = None;
        self.filter_risky_only = false;
        self.filter_progress = None;
        self.search_query.clear();
        self.bump_filter_version();
        self.search_input
            .update(cx, |input, cx| input.set_value("", cx));
        cx.notify();
    }

    pub(crate) fn all_assignees(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for task in &self.tasks {
            for assignee in &task.assignees {
                if !names.iter().any(|n| flux_core::member_name_eq(n, assignee)) {
                    names.push(assignee.clone());
                }
            }
            for stage in &task.stages {
                if stage.skipped {
                    continue;
                }
                for assignee in &stage.assignees {
                    if !names.iter().any(|n| flux_core::member_name_eq(n, assignee)) {
                        names.push(assignee.clone());
                    }
                }
            }
        }
        names.sort();
        names
    }

    pub(crate) fn set_single_selected_task(&mut self, task_id: Option<TaskId>) {
        self.selected_group_id = None;
        self.selected_task_id = task_id;
        self.selected_task_ids = task_id.into_iter().collect();
    }

    pub(crate) fn clear_task_selection(&mut self, cx: &mut Context<'_, Self>) {
        self.set_single_selected_task(None);
        self.set_date_cell_menu(None);
        self.sync_inspector_inputs(cx);
        cx.notify();
    }

    pub(crate) fn close_inspector_drawer(&mut self, cx: &mut Context<'_, Self>) {
        if self.inspector_tab.is_some() {
            if !self.flush_inspector_drafts(cx) {
                return;
            }
            self.inspector_tab = None;
            self.dismiss_inspector_transient_state(cx);
            self.reset_project_inspector_transient_state(cx);
            self.persist_ui_state(cx);
            cx.notify();
        }
    }

    pub(crate) fn is_task_selected(&self, task_id: TaskId) -> bool {
        self.selected_task_id == Some(task_id) || self.selected_task_ids.contains(&task_id)
    }

    pub(crate) fn select_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        if self.selected_task_id != Some(task_id)
            || self.selected_task_ids.len() != 1
            || self.selected_task_ids.first() != Some(&task_id)
            || self.selected_group_id.is_some()
        {
            if !self.flush_inspector_drafts(cx) {
                return;
            }
            self.commit_markdown_edit(cx);
            self.set_single_selected_task(Some(task_id));
            self.set_date_cell_menu(None);
            self.sync_inspector_inputs(cx);
            cx.notify();
        }
    }

    /// Selects one group for the group inspector state.
    pub(crate) fn select_group(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.commit_markdown_edit(cx);
        self.clear_all_popovers();
        self.selected_group_id = Some(group_id);
        self.selected_task_id = None;
        self.selected_task_ids.clear();
        self.set_date_cell_menu(None);
        self.sync_inspector_inputs(cx);
        cx.notify();
    }

    /// Selects all visible tasks belonging to `group_id`.
    pub(crate) fn select_group_tasks(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        self.commit_markdown_edit(cx);
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.selected_group_id = None;
        let ids: Vec<TaskId> = self
            .visible_tasks()
            .into_iter()
            .filter(|t| t.group_id == Some(group_id))
            .map(|t| t.id)
            .collect();
        self.selected_task_id = ids.last().copied();
        self.selected_task_ids = ids;
        self.sync_inspector_inputs(cx);
        cx.notify();
    }

    /// Handles a left-click on a task row with macOS selection semantics:
    /// - `Cmd + Click`: toggle membership in the multi-selection.
    /// - `Shift + Click`: select contiguous visible range from anchor to `task_id`.
    /// - Plain click: select only `task_id`.
    pub(crate) fn click_task_row(
        &mut self,
        task_id: TaskId,
        cmd_held: bool,
        shift_held: bool,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.commit_markdown_edit(cx);
        self.selected_group_id = None;

        if shift_held {
            let visible_ids: Vec<TaskId> = self.visible_tasks().iter().map(|t| t.id).collect();
            if let Some(anchor) = self.selected_task_id
                && let Some(a_idx) = visible_ids.iter().position(|id| *id == anchor)
                && let Some(b_idx) = visible_ids.iter().position(|id| *id == task_id)
            {
                let (lo, hi) = if a_idx <= b_idx {
                    (a_idx, b_idx)
                } else {
                    (b_idx, a_idx)
                };
                self.selected_task_ids = visible_ids[lo..=hi].to_vec();
                self.selected_task_id = Some(task_id);
                self.sync_inspector_inputs(cx);
                cx.notify();
                return;
            }
        }

        if cmd_held {
            if let Some(pos) = self.selected_task_ids.iter().position(|id| *id == task_id) {
                self.selected_task_ids.remove(pos);
                if self.selected_task_id == Some(task_id) {
                    self.selected_task_id = self.selected_task_ids.last().copied();
                }
            } else {
                self.selected_task_ids.push(task_id);
                self.selected_task_id = Some(task_id);
            }
            self.sync_inspector_inputs(cx);
            cx.notify();
            return;
        }

        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        self.sync_inspector_inputs(cx);
        cx.notify();
    }

    pub(crate) fn open_date_cell_menu(
        &mut self,
        task_id: TaskId,
        date: CivilDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.set_single_selected_task(Some(task_id));
        self.set_date_cell_menu(Some(DateCellMenu {
            task_id,
            date,
            position,
        }));
        cx.notify();
    }

    pub(crate) fn close_date_cell_menu(&mut self, cx: &mut Context<'_, Self>) {
        if self.take_date_cell_menu().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn start_expected_marker_drag(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        date: CivilDate,
        start_x: f32,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        self.clear_all_popovers();
        self.set_single_selected_task(Some(task_id));
        let (timeline_start, total_days) = self.compute_timeline_window();
        let last_offset = i64::try_from(total_days.saturating_sub(1)).unwrap_or(0);
        let max_date = timeline_start.add_days(last_offset);
        self.set_expected_marker_drag(Some(ExpectedMarkerDrag {
            task_id,
            stage_id,
            original_date: date,
            current_date: date,
            start_x,
            timeline_start,
            max_date,
        }));
        cx.notify();
    }

    pub(crate) fn toggle_dropdown(
        &mut self,
        task_id: TaskId,
        kind: DropdownKind,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        let was_same = self
            .active_dropdown()
            .is_some_and(|d| d.task_id == task_id && d.kind == kind);
        self.clear_all_popovers();
        self.set_single_selected_task(Some(task_id));

        if was_same {
            self.set_active_dropdown(None);
            if kind == DropdownKind::Stage {
                window.focus(&self.focus_handle, cx);
            }
        } else {
            self.set_active_dropdown(Some(ActiveDropdown {
                task_id,
                kind,
                position,
            }));
            if kind == DropdownKind::Stage {
                self.stage_popover_state.reset();
                window.focus(&self.focus_handle, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn open_date_picker(
        &mut self,
        task_id: TaskId,
        field: DateField,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.flush_inspector_drafts(cx) {
            return;
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        let target = DatePickerTarget::TaskField { task_id, field };
        let was_same = self
            .active_date_picker()
            .is_some_and(|picker| picker.target == target);
        self.clear_all_popovers();
        self.set_single_selected_task(Some(task_id));

        if was_same {
            self.set_active_date_picker(None);
            cx.notify();
            return;
        }
        self.dismiss_inspector_transient_state(cx);

        let Some(task) = self.tasks.iter().find(|t| t.id == task_id) else {
            return;
        };
        let initial_date = match field {
            DateField::StartDate => task.start_date().unwrap_or_else(CivilDate::today),
            DateField::EndDate => task
                .end_date()
                .or_else(|| task.start_date())
                .unwrap_or_else(CivilDate::today),
        };

        self.set_active_date_picker(Some(ActiveDatePicker {
            target,
            view_month: initial_date.first_of_month(),
            position,
        }));
        cx.notify();
    }

    pub(crate) fn open_project_release_date_picker(
        &mut self,
        release_id: ProjectReleaseId,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let target = DatePickerTarget::ProjectRelease {
            project_id,
            release_id,
        };
        let release_date = self
            .project_releases
            .iter()
            .find(|release| release.id == release_id)
            .and_then(|release| release.release_date);
        self.dismiss_inspector_transient_state(cx);
        self.set_active_date_picker(Some(ActiveDatePicker {
            target,
            view_month: release_date
                .unwrap_or_else(CivilDate::today)
                .first_of_month(),
            position,
        }));
        cx.notify();
    }

    pub(crate) fn open_project_release_draft_date_picker(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let target = DatePickerTarget::ProjectReleaseDraft { project_id };
        let release_date = self.inspector_new_release_date;
        self.clear_all_popovers();
        self.inspector_color_picker_open = false;
        self.inspector_group_picker_open = false;
        self.inspector_adding_member = false;
        self.inspector_member_rename = None;
        if self.markdown_edit.is_some() {
            self.commit_markdown_edit(cx);
        }
        self.inspector_adding_release = true;
        self.set_active_date_picker(Some(ActiveDatePicker {
            target,
            view_month: release_date
                .unwrap_or_else(CivilDate::today)
                .first_of_month(),
            position,
        }));
        cx.notify();
    }

    pub(crate) fn open_release_picker_draft_date_picker(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .active_date_picker()
            .is_some_and(|p| p.target == DatePickerTarget::ReleasePickerDraft)
        {
            self.set_active_date_picker(None);
            cx.notify();
            return;
        }
        let initial = self
            .release_picker
            .as_ref()
            .and_then(|p| p.new_release_date)
            .unwrap_or_else(CivilDate::today);
        self.set_active_date_picker(Some(ActiveDatePicker {
            target: DatePickerTarget::ReleasePickerDraft,
            view_month: initial.first_of_month(),
            position,
        }));
        cx.notify();
    }

    pub(crate) fn open_timeline_release_editor_date_picker(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .active_date_picker()
            .is_some_and(|p| p.target == DatePickerTarget::TimelineReleaseEditorDraft)
        {
            self.set_active_date_picker(None);
            cx.notify();
            return;
        }
        let initial = self
            .timeline_release_editor
            .as_ref()
            .and_then(|e| e.release_date)
            .unwrap_or_else(CivilDate::today);
        self.set_active_date_picker(Some(ActiveDatePicker {
            target: DatePickerTarget::TimelineReleaseEditorDraft,
            view_month: initial.first_of_month(),
            position,
        }));
        cx.notify();
    }

    pub(crate) fn open_publish_dialog_date_picker(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .active_date_picker()
            .is_some_and(|p| p.target == DatePickerTarget::PublishDialogDraft)
        {
            self.set_active_date_picker(None);
            cx.notify();
            return;
        }
        let initial = self
            .publish_release_dialog
            .as_ref()
            .and_then(|d| d.new_release_date)
            .unwrap_or_else(CivilDate::today);
        self.set_active_date_picker(Some(ActiveDatePicker {
            target: DatePickerTarget::PublishDialogDraft,
            view_month: initial.first_of_month(),
            position,
        }));
        cx.notify();
    }

    pub(crate) fn pick_date_picker_date(
        &mut self,
        date: Option<CivilDate>,
        window: Option<&mut Window>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(picker) = self.active_date_picker().copied() else {
            return;
        };
        self.set_active_date_picker(None);
        match picker.target {
            DatePickerTarget::TaskField { task_id, field } => {
                self.pick_task_date(task_id, field, date, cx);
            }
            DatePickerTarget::ProjectRelease {
                project_id,
                release_id,
            } => {
                self.update_project_release_date(project_id, release_id, date, cx);
            }
            DatePickerTarget::ProjectReleaseDraft { project_id: _ } => {
                self.inspector_new_release_date = date;
                if let Some(window) = window {
                    let handle = gpui::Focusable::focus_handle(
                        self.inspector_new_release_version_input.read(cx),
                        cx,
                    );
                    window.focus(&handle, cx);
                }
                cx.notify();
            }
            DatePickerTarget::ReleasePickerDraft => {
                if let Some(picker) = self.release_picker.as_mut() {
                    picker.new_release_date = date;
                    if let Some(window) = window {
                        let handle =
                            gpui::Focusable::focus_handle(picker.new_version_input.read(cx), cx);
                        window.focus(&handle, cx);
                    }
                }
                cx.notify();
            }
            DatePickerTarget::TimelineReleaseEditorDraft => {
                if let Some(editor) = self.timeline_release_editor.as_mut() {
                    editor.release_date = date;
                    if let Some(window) = window {
                        let handle =
                            gpui::Focusable::focus_handle(editor.version_input.read(cx), cx);
                        window.focus(&handle, cx);
                    }
                }
                cx.notify();
            }
            DatePickerTarget::PublishDialogDraft => {
                if let Some(dialog) = self.publish_release_dialog.as_mut() {
                    dialog.new_release_date = date;
                    if let Some(window) = window {
                        let handle =
                            gpui::Focusable::focus_handle(dialog.new_version_input.read(cx), cx);
                        window.focus(&handle, cx);
                    }
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn shift_date_picker_month(&mut self, delta: i32, cx: &mut Context<'_, Self>) {
        if let Some(picker) = self.active_date_picker_mut() {
            picker.view_month = picker.view_month.add_months(delta).first_of_month();
            cx.notify();
        }
    }

    pub(crate) fn pick_task_date(
        &mut self,
        task_id: TaskId,
        field: DateField,
        chosen: Option<CivilDate>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            cx.notify();
            return;
        };

        let mut patch = TaskPatch::default();
        let scope = WorkScope::task(existing.project_id, task_id);

        match field {
            DateField::StartDate => {
                let Some(date) = chosen else {
                    cx.notify();
                    return;
                };
                let reference = existing.start_date().unwrap_or(date);
                let snapped = self.calendar.snap_near_reference(date, reference, scope);
                if let Some((_, cur_end)) = existing.scheduled_dates() {
                    patch.start_date = Some(snapped);
                    if cur_end < snapped {
                        patch.end_date = Some(snapped);
                    }
                } else {
                    let default_end = self.calendar.shift_workdays(snapped, 4, scope).max(snapped);
                    patch.schedule = Some(flux_core::TaskSchedule::Scheduled {
                        start_date: snapped,
                        end_date: default_end,
                    });
                }
            }
            DateField::EndDate => {
                let Some(date) = chosen else {
                    cx.notify();
                    return;
                };
                let cur_start = existing.start_date().unwrap_or(date);
                if date < cur_start {
                    self.status_message = Some("结束日期不能早于开始日期".into());
                    cx.notify();
                    return;
                }
                let reference_end = existing.end_date().unwrap_or(cur_start).max(cur_start);
                let snapped = self
                    .calendar
                    .snap_near_reference(date, reference_end, scope);
                if snapped < cur_start {
                    self.status_message = Some("结束日期不能早于开始日期（已跳过非工作日）".into());
                    cx.notify();
                    return;
                }
                if existing.is_backlog() {
                    patch.schedule = Some(flux_core::TaskSchedule::Scheduled {
                        start_date: cur_start,
                        end_date: snapped,
                    });
                } else {
                    patch.end_date = Some(snapped);
                }
            }
        }

        self.queue_task_patch(task_id, patch, "修改日期", cx);
    }

    pub(crate) fn open_table_task_context_menu(
        &mut self,
        task_id: TaskId,
        date: CivilDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_context_menu_inner(task_id, date, position, false, None, None, cx);
    }

    pub(crate) fn open_task_context_menu(
        &mut self,
        task_id: TaskId,
        date: CivilDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_context_menu_inner(task_id, date, position, true, None, None, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_context_menu_inner(
        &mut self,
        task_id: TaskId,
        date: CivilDate,
        position: Point<Pixels>,
        from_timeline: bool,
        clicked_stage_id: Option<StageId>,
        clicked_wait_stage_id: Option<StageId>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.selected_group_id = None;
        if from_timeline || !self.selected_task_ids.contains(&task_id) {
            self.selected_task_ids = vec![task_id];
        }
        self.selected_task_id = Some(task_id);
        self.set_context_menu(Some(TaskContextMenu {
            task_id,
            date,
            position,
            from_timeline,
            clicked_stage_id,
            clicked_wait_stage_id,
        }));
        cx.notify();
    }

    pub(crate) fn select_task_priority(
        &mut self,
        task_id: TaskId,
        priority: TaskPriority,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        if !self.tasks.iter().any(|task| task.id == task_id) {
            cx.notify();
            return;
        }
        self.queue_task_patch(task_id, priority_patch(priority), "修改优先级", cx);
    }

    pub(super) fn create_task_async(
        &mut self,
        project_id: ProjectId,
        payload: NewTask,
        undo_label: &'static str,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(write_guard) = self.acquire_data_write_token() else {
            return false;
        };
        let task_repo = self.task_repo.clone();
        let epoch = self.next_tasks_epoch();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.create(&payload) })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(task) => {
                        let created_id = task.id;
                        this.push_undo(
                            undo_label,
                            UndoOp::CreateTask {
                                snapshot: Box::new(task.clone()),
                            },
                        );
                        this.apply_task_update_and_adapt_timeline(task);
                        if this.filters_active()
                            && !this.visible_tasks().iter().any(|t| t.id == created_id)
                        {
                            this.status_message =
                                Some("任务已创建，当前筛选条件下未显示（可清除筛选查看）".into());
                        } else {
                            this.status_message = None;
                        }
                    }
                    Err(err) => {
                        error!(error = %err, "failed to create task");
                        this.status_message = Some("创建任务失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(crate) fn begin_new_task(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.selected_project_id.is_none() {
            return;
        }
        if self.filters_active() {
            self.clear_task_filters(cx);
        }
        self.begin_blank_row_edit(0, window, cx);
    }

    pub(crate) fn duplicate_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some((start_date, end_date)) = task.scheduled_dates() else {
            self.create_backlog_task_async(
                project_id,
                flux_core::NewBacklogTask {
                    project_id,
                    title: format!("{} 副本", task.title),
                    priority: task.priority,
                    assignees: task.assignees.clone(),
                    release_id: task.release_id,
                },
                "复制需求",
                cx,
            );
            return;
        };
        let payload = NewTask {
            project_id,
            title: format!("{} 副本", task.title),
            priority: task.priority,
            assignees: task.assignees.clone(),
            release_id: task.release_id,
            start_date,
            end_date,
            status: task.status,
        };
        self.create_task_async(project_id, payload, "复制任务", cx);
    }

    pub(crate) fn create_backlog_task_async(
        &mut self,
        project_id: ProjectId,
        payload: flux_core::NewBacklogTask,
        undo_label: &'static str,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(write_token) = self.acquire_data_write_token() else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let executor = cx.background_executor().clone();
        let tasks_epoch = self.next_tasks_epoch();
        self.status_message = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = executor
                .spawn(async move {
                    let _token = write_token;
                    task_repo.create_backlog(&payload)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != tasks_epoch {
                    return;
                }
                match result {
                    Ok(created) => {
                        let created_id = created.id;
                        this.push_undo(
                            undo_label,
                            UndoOp::CreateTask {
                                snapshot: Box::new(created.clone()),
                            },
                        );
                        this.apply_task_update_and_adapt_timeline(created);
                        this.set_single_selected_task(Some(created_id));
                        this.sync_inspector_inputs(cx);
                        cx.notify();
                    }
                    Err(err) => {
                        error!(error = %err, "failed to create backlog task");
                        this.status_message = Some(format!("创建需求失败：{err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Moves an unfinished scheduled task back into the Backlog (需求池) by
    /// unbinding its milestone and clearing its scheduled dates.
    pub(crate) fn move_task_to_backlog(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        let Some(task) = self.tasks.iter().find(|t| t.id == task_id) else {
            return;
        };
        if task.is_in_backlog() || task.status == flux_core::TaskStatus::Done {
            return;
        }
        self.clear_all_popovers();
        let patch = TaskPatch {
            release_id: Some(None),
            schedule: Some(flux_core::TaskSchedule::Backlog),
            ..TaskPatch::default()
        };
        self.queue_task_patch(task_id, patch, "退回需求池", cx);
    }

    pub(crate) fn delete_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        self.delete_tasks(vec![task_id], cx);
    }

    fn clear_deleted_task_ui_state(
        &mut self,
        task_ids: &[TaskId],
        project_id: ProjectId,
        cx: &mut Context<'_, Self>,
    ) {
        let is_deleting = |id: TaskId| task_ids.contains(&id);
        self.clear_all_popovers();
        self.set_active_cell_edit(None);
        if self.selected_task_id.is_some_and(&is_deleting) {
            self.selected_task_id = None;
            self.reset_task_link_draft(cx);
        }
        if self.markdown_edit.as_ref().is_some_and(|edit| {
            matches!(edit.target, crate::workspace::MarkdownTarget::Task(id) if is_deleting(id))
        }) {
            self.markdown_edit = None;
        }
        if self
            .stage_editor()
            .is_some_and(|editor| is_deleting(editor.task_id))
        {
            self.set_stage_editor(None);
        }
        if self
            .stage_wait_editor()
            .is_some_and(|editor| is_deleting(editor.task_id))
        {
            self.set_stage_wait_editor(None);
        }
        if self
            .expected_marker_drag()
            .is_some_and(|drag| is_deleting(drag.task_id))
        {
            self.set_expected_marker_drag(None);
        }
        if self.duplicate_prompt().is_some_and(|prompt| {
            is_deleting(prompt.existing_task_id) && prompt.project_id == project_id
        }) {
            self.set_duplicate_prompt(None);
        }
        self.selected_task_ids.retain(|id| !is_deleting(*id));
        if self.selected_task_id.is_none() {
            self.selected_task_id = self.selected_task_ids.last().copied();
        }
        self.hovered_timeline_task = self.hovered_timeline_task.filter(|id| !is_deleting(*id));
        self.bar_hovered_task = self.bar_hovered_task.filter(|id| !is_deleting(*id));
        self.hovered_stage = self.hovered_stage.filter(|(id, _)| !is_deleting(*id));
        self.hovered_wait_stage = self.hovered_wait_stage.filter(|(id, _)| !is_deleting(*id));
        self.hovered_expected_stage = self
            .hovered_expected_stage
            .filter(|(id, _)| !is_deleting(*id));
    }

    pub(crate) fn delete_tasks(&mut self, task_ids: Vec<TaskId>, cx: &mut Context<'_, Self>) {
        if task_ids.is_empty() {
            return;
        }
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let Some(write_guard) = self.acquire_data_write_token() else {
            return;
        };
        let delete_snapshot = self.capture_delete_undo_snapshot(&task_ids);
        let undo_label: &'static str = if task_ids.len() > 1 {
            "删除多个任务"
        } else {
            "删除任务"
        };
        // Mark tasks as tombstoned immediately so in-flight single-task writes
        // cannot resurrect them or push stale Undo snapshots on top of DeleteTasks.
        self.deleting_task_ids.extend(task_ids.iter().copied());
        // Drop any queued writes targeting tasks being deleted so stale patches
        // never execute against removed rows.
        self.task_write_queue
            .retain(|op| !op.targets_any_task(&task_ids));
        for id in &task_ids {
            self.pending_stage_tasks.remove(id);
        }
        self.clear_deleted_task_ui_state(&task_ids, project_id, cx);
        let task_repo = self.task_repo.clone();
        let epoch = self.next_tasks_epoch();
        let cleanup_ids = task_ids.clone();

        cx.spawn(async move |this, cx| {
            let _guard = write_guard;
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.delete_many(&task_ids)?;
                    let tasks = task_repo.list_by_project(project_id)?;
                    let groups = task_repo.list_groups_by_project(project_id)?;
                    Ok::<_, flux_storage::StorageError>((tasks, groups))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                for id in &cleanup_ids {
                    this.deleting_task_ids.remove(id);
                }
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok((tasks, groups)) => {
                        this.task_groups = groups;
                        if this.group_name_edit().is_some_and(|edit| {
                            !this
                                .task_groups
                                .iter()
                                .any(|group| group.id == edit.group_id)
                        }) {
                            this.set_group_name_edit(None);
                        }
                        this.selected_task_ids
                            .retain(|id| !cleanup_ids.contains(id));
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.sync_inspector_inputs(cx);
                        this.push_undo(
                            undo_label,
                            UndoOp::DeleteTasks {
                                tasks: delete_snapshot.tasks,
                                groups: delete_snapshot.groups,
                                slots: delete_snapshot.slots,
                                overrides: delete_snapshot.overrides,
                            },
                        );
                        this.status_message = None;
                        this.reload_calendar(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to delete task");
                        this.status_message = Some("删除任务失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
