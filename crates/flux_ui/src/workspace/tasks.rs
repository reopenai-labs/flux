use super::ActiveDatePicker;
use super::ActiveDropdown;
use super::DateCellMenu;
use super::DateField;
use super::DropdownKind;
use super::ExpectedMarkerDrag;
use super::TaskContextMenu;
use super::WorkspaceView;
use super::undo::UndoOp;
use super::update_payload_from;
use flux_core::CivilDate;
use flux_core::NewTask;
use flux_core::ProjectId;
use flux_core::StageId;
use flux_core::TaskGroupId;
use flux_core::TaskId;
use flux_core::TaskPriority;
use flux_core::UpdateTask;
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
        self.clear_task_selection();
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
                if !names.iter().any(|n| n.eq_ignore_ascii_case(assignee)) {
                    names.push(assignee.clone());
                }
            }
            for stage in &task.stages {
                if stage.skipped {
                    continue;
                }
                for assignee in &stage.assignees {
                    if !names.iter().any(|n| n.eq_ignore_ascii_case(assignee)) {
                        names.push(assignee.clone());
                    }
                }
            }
        }
        names.sort();
        names
    }

    pub(crate) fn close_inspector(&mut self, cx: &mut Context<'_, Self>) {
        self.selected_task_id = None;
        self.selected_task_ids.clear();
        self.set_date_cell_menu(None);
        cx.notify();
    }

    pub(crate) fn is_task_selected(&self, task_id: TaskId) -> bool {
        self.selected_task_id == Some(task_id) || self.selected_task_ids.contains(&task_id)
    }

    pub(crate) fn select_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        if self.selected_task_id != Some(task_id)
            || self.selected_task_ids.len() != 1
            || self.selected_task_ids.first() != Some(&task_id)
        {
            self.selected_task_id = Some(task_id);
            self.selected_task_ids = vec![task_id];
            self.set_date_cell_menu(None);
            cx.notify();
        }
    }

    /// Selects all visible tasks belonging to `group_id`.
    pub(crate) fn select_group_tasks(&mut self, group_id: TaskGroupId, cx: &mut Context<'_, Self>) {
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        let ids: Vec<TaskId> = self
            .visible_tasks()
            .into_iter()
            .filter(|t| t.group_id == Some(group_id))
            .map(|t| t.id)
            .collect();
        self.selected_task_id = ids.last().copied();
        self.selected_task_ids = ids;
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
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();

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
            cx.notify();
            return;
        }

        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
        cx.notify();
    }

    pub(crate) fn open_date_cell_menu(
        &mut self,
        task_id: TaskId,
        date: CivilDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];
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
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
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
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];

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
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        if self.group_name_edit().is_some() {
            self.commit_group_name_edit(cx);
        }
        let was_same = self
            .active_date_picker()
            .is_some_and(|p| p.task_id == task_id && p.field == field);
        self.clear_all_popovers();
        self.selected_task_id = Some(task_id);
        self.selected_task_ids = vec![task_id];

        if was_same {
            self.set_active_date_picker(None);
            cx.notify();
            return;
        }

        let Some(task) = self.tasks.iter().find(|t| t.id == task_id) else {
            return;
        };
        let initial_date = match field {
            DateField::ExpectedLaunch => task.expected_launch_date.unwrap_or(task.end_date),
            DateField::StartDate => task.start_date,
            DateField::EndDate => task.end_date,
        };

        self.set_active_date_picker(Some(ActiveDatePicker {
            task_id,
            field,
            view_month: initial_date.first_of_month(),
            position,
        }));
        cx.notify();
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
        self.set_active_date_picker(None);
        let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            cx.notify();
            return;
        };

        let mut payload = update_payload_from(&existing);
        let scope = WorkScope::task(existing.project_id, task_id);

        match field {
            DateField::ExpectedLaunch => {
                payload.expected_launch_date = chosen;
            }
            DateField::StartDate => {
                let Some(date) = chosen else {
                    cx.notify();
                    return;
                };
                let snapped = self
                    .calendar
                    .snap_near_reference(date, existing.start_date, scope);
                payload.start_date = snapped;
                if payload.end_date < snapped {
                    payload.end_date = snapped;
                }
            }
            DateField::EndDate => {
                let Some(date) = chosen else {
                    cx.notify();
                    return;
                };
                if date < payload.start_date {
                    self.status_message = Some("结束日期不能早于开始日期".into());
                    cx.notify();
                    return;
                }
                let reference_end = existing.end_date.max(existing.start_date);
                let snapped = self
                    .calendar
                    .snap_near_reference(date, reference_end, scope);
                if snapped < payload.start_date {
                    self.status_message = Some("结束日期不能早于开始日期（已跳过非工作日）".into());
                    cx.notify();
                    return;
                }
                payload.end_date = snapped;
            }
        }

        self.update_task_async(task_id, payload, "修改日期", cx);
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
        let Some(existing) = self.tasks.iter().find(|t| t.id == task_id).cloned() else {
            cx.notify();
            return;
        };
        let mut payload = update_payload_from(&existing);
        payload.priority = priority;
        self.update_task_async(task_id, payload, "修改优先级", cx);
    }

    pub(super) fn create_task_async(
        &mut self,
        project_id: ProjectId,
        payload: NewTask,
        undo_label: &'static str,
        cx: &mut Context<'_, Self>,
    ) {
        let task_repo = self.task_repo.clone();
        let epoch = self.next_tasks_epoch();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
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
                        this.push_undo(
                            undo_label,
                            UndoOp::CreateTask {
                                snapshot: Box::new(task.clone()),
                            },
                        );
                        this.apply_task_update_and_adapt_timeline(task);
                        this.status_message = None;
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
    }

    pub(super) fn update_task_async(
        &mut self,
        task_id: TaskId,
        payload: UpdateTask,
        undo_label: &'static str,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let epoch = self.next_tasks_epoch();
        let before = self.tasks.iter().find(|task| task.id == task_id).cloned();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { task_repo.update(task_id, &payload) })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(task) => {
                        if this.tasks.iter().any(|existing| existing.id == task.id) {
                            if let Some(before) = before
                                && before != task
                            {
                                this.push_undo(
                                    undo_label,
                                    UndoOp::TaskSnapshot {
                                        before: Box::new(before),
                                        after: Box::new(task.clone()),
                                    },
                                );
                            }
                            this.apply_task_update_and_adapt_timeline(task);
                        } else {
                            this.reload_tasks_for(project_id, cx);
                        }
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update task");
                        this.status_message = Some("更新任务失败，请重试".into());
                        this.reload_tasks_for(project_id, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
        let payload = NewTask {
            project_id,
            title: format!("{} 副本", task.title),
            priority: task.priority,
            assignees: task.assignees.clone(),
            remarks: task.remarks.clone(),
            expected_launch_date: task.expected_launch_date,
            start_date: task.start_date,
            end_date: task.end_date,
            status: task.status,
        };
        self.create_task_async(project_id, payload, "复制任务", cx);
    }

    pub(crate) fn delete_task(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        self.delete_tasks(vec![task_id], cx);
    }

    fn clear_deleted_task_ui_state(&mut self, task_ids: &[TaskId], project_id: ProjectId) {
        let is_deleting = |id: TaskId| task_ids.contains(&id);
        self.clear_all_popovers();
        self.set_active_cell_edit(None);
        if self.selected_task_id.is_some_and(&is_deleting) {
            self.selected_task_id = None;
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
        let delete_snapshot = self.capture_delete_undo_snapshot(&task_ids);
        let undo_label: &'static str = if task_ids.len() > 1 {
            "删除多个任务"
        } else {
            "删除任务"
        };
        self.clear_deleted_task_ui_state(&task_ids, project_id);
        let task_repo = self.task_repo.clone();
        let epoch = self.next_tasks_epoch();
        let cleanup_ids = task_ids.clone();

        cx.spawn(async move |this, cx| {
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
