use super::StageAdjustPrompt;
use super::StageEditState;
use super::StageEditorDateField;
use super::StageEditorField;
use super::StageWaitEditState;
use super::WaitReasonPrompt;
use super::WorkspaceView;
use super::calendar::noon_timestamp;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_core::CivilDate;
use flux_core::StageAction;
use flux_core::StageId;
use flux_core::TaskId;
use flux_core::UpdateStage;
use flux_core::UpdateStagePlan;
use flux_core::UpdateStageWait;
use flux_core::format_assignees;
use flux_core::now_unix_seconds;
use flux_core::parse_assignees;
use gpui::Context;
use gpui::Focusable;
use gpui::Pixels;
use gpui::Point;
use gpui::Window;
use gpui::prelude::*;
use tracing::error;

impl WorkspaceView {
    pub(crate) fn set_stage_planned_end(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        planned_end: Option<CivilDate>,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_date_cell_menu(None);
        let planned_end = planned_end.map(|date| {
            let scope = self.scope_for_task_id(task_id);
            self.calendar.next_workday_on_or_after(date, scope)
        });
        if planned_end.is_some() {
            self.selected_task_id = Some(task_id);
        }
        self.update_stage_plan_async(task_id, stage_id, planned_end, cx);
    }

    pub(crate) fn open_stage_context_menu(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        is_wait_block: bool,
        date: CivilDate,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        let (clicked_stage_id, clicked_wait_stage_id) = if is_wait_block {
            (None, Some(stage_id))
        } else {
            (Some(stage_id), None)
        };
        self.open_context_menu_inner(
            task_id,
            date,
            position,
            true,
            clicked_stage_id,
            clicked_wait_stage_id,
            cx,
        );
    }

    pub(crate) fn initialize_task_pipeline(&mut self, task_id: TaskId, cx: &mut Context<'_, Self>) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        self.set_active_dropdown(None);
        let task_repo = self.task_repo.clone();
        self.status_message = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.ensure_stages(task_id)?;
                    task_repo.list_by_project(project_id)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to initialize task stages");
                        this.status_message = Some("初始化交付阶段失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn open_stage_editor(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.set_stage_wait_editor(None);
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(stage) = task
            .stages
            .iter()
            .find(|stage| stage.id == stage_id)
            .cloned()
        else {
            return;
        };

        let start_date = stage.started_date();
        let end_date = stage.completed_date();
        let ready_date = stage.ready_date();
        let wait_text = stage.wait_reason.clone().unwrap_or_default();
        let picker_month = start_date
            .or(end_date)
            .unwrap_or_else(CivilDate::today)
            .first_of_month();
        let note_value = stage.note.clone().unwrap_or_default();
        let assignees_value = format_assignees(&stage.assignees);
        let assignees_input = cx.new(|cx| {
            let mut input = TextInput::new("留空则沿用任务负责人，多人用逗号分隔", cx);
            input.set_value(&assignees_value, cx);
            input
        });
        let note_input = cx.new(|cx| {
            let mut input = TextInput::new("备注（可选）", cx);
            input.set_value(&note_value, cx);
            input
        });
        let wait_input = cx.new(|cx| {
            let mut input = TextInput::new("等待原因（可选）", cx);
            input.set_value(&wait_text, cx);
            input
        });

        let subs = vec![
            cx.subscribe_in(
                &assignees_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.submit_stage_editor(cx),
                    TextInputEvent::Cancel => this.close_stage_editor(cx),
                    TextInputEvent::NextField => {
                        this.focus_stage_editor_input(
                            StageEditorField::Assignees,
                            true,
                            window,
                            cx,
                        );
                    }
                    TextInputEvent::PrevField => {
                        this.focus_stage_editor_input(
                            StageEditorField::Assignees,
                            false,
                            window,
                            cx,
                        );
                    }
                },
            ),
            cx.subscribe_in(
                &note_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.submit_stage_editor(cx),
                    TextInputEvent::Cancel => this.close_stage_editor(cx),
                    TextInputEvent::NextField => {
                        this.focus_stage_editor_input(StageEditorField::Note, true, window, cx);
                    }
                    TextInputEvent::PrevField => {
                        this.focus_stage_editor_input(StageEditorField::Note, false, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &wait_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => this.submit_stage_editor(cx),
                    TextInputEvent::Cancel => this.close_stage_editor(cx),
                    TextInputEvent::NextField => {
                        this.focus_stage_editor_input(StageEditorField::Wait, true, window, cx);
                    }
                    TextInputEvent::PrevField => {
                        this.focus_stage_editor_input(StageEditorField::Wait, false, window, cx);
                    }
                },
            ),
        ];

        let focus_handle = assignees_input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.set_stage_editor(Some(StageEditState {
            task_id,
            stage_id,
            stage_label: stage.stage_key.label(),
            start_date,
            end_date,
            ready_date,
            wait_input,
            initial_wait_text: wait_text,
            active_date_field: None,
            picker_month,
            assignees_input,
            task_assignees: task.assignees,
            note_input,
            error: None,
            _subscriptions: subs,
        }));
        cx.notify();
    }

    pub(crate) fn toggle_stage_editor_assignee(
        &mut self,
        name: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(editor) = self.stage_editor() else {
            return;
        };
        let input = editor.assignees_input.clone();
        let current = parse_assignees(input.read(cx).value());
        let mut updated = current;
        if let Some(pos) = updated
            .iter()
            .position(|existing| existing.eq_ignore_ascii_case(&name))
        {
            updated.remove(pos);
        } else {
            updated.push(name);
        }
        let formatted = format_assignees(&updated);
        input.update(cx, |ti, cx| ti.set_value(&formatted, cx));
        cx.notify();
    }

    pub(crate) fn toggle_stage_editor_picker(
        &mut self,
        field: StageEditorDateField,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(editor) = self.stage_editor_mut() {
            if editor.active_date_field == Some(field) {
                editor.active_date_field = None;
            } else {
                editor.active_date_field = Some(field);
                let base = match field {
                    StageEditorDateField::Start => editor.start_date,
                    StageEditorDateField::End => editor.end_date.or(editor.start_date),
                }
                .unwrap_or_else(CivilDate::today);
                editor.picker_month = base.first_of_month();
            }
            cx.notify();
        }
    }

    pub(crate) fn shift_stage_editor_picker_month(
        &mut self,
        delta: i32,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(editor) = self.stage_editor_mut() {
            editor.picker_month = editor.picker_month.add_months(delta).first_of_month();
            cx.notify();
        }
    }

    pub(crate) fn pick_stage_editor_date(
        &mut self,
        field: StageEditorDateField,
        chosen: Option<CivilDate>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(editor) = self.stage_editor_mut() else {
            return;
        };
        match field {
            StageEditorDateField::Start => {
                if let Some(date) = chosen {
                    editor.start_date = Some(date);
                    // Keep the range inclusive and valid: a stage may start and end on the same day.
                    if editor.end_date.is_some_and(|end| end < date) {
                        editor.end_date = Some(date);
                    }
                }
            }
            StageEditorDateField::End => match chosen {
                Some(date) => {
                    if editor.start_date.is_some_and(|start| date < start) {
                        return;
                    }
                    editor.end_date = Some(date);
                }
                None => {
                    editor.end_date = None;
                }
            },
        }
        editor.active_date_field = None;
        editor.error = None;
        cx.notify();
    }

    pub(crate) fn close_stage_editor(&mut self, cx: &mut Context<'_, Self>) {
        self.set_stage_editor(None);
        cx.notify();
    }

    pub(super) fn focus_stage_editor_input(
        &self,
        current: StageEditorField,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(editor) = self.stage_editor() else {
            return;
        };
        let order = [
            StageEditorField::Assignees,
            StageEditorField::Note,
            StageEditorField::Wait,
        ];
        let start = order
            .iter()
            .position(|field| *field == current)
            .unwrap_or(0);
        for step in 1..=order.len() {
            let index = if forward {
                (start + step) % order.len()
            } else {
                (start + order.len() - step) % order.len()
            };
            let next = order[index];
            if next == StageEditorField::Wait && editor.ready_date.is_none() {
                continue;
            }
            let handle = match next {
                StageEditorField::Assignees => editor.assignees_input.read(cx).focus_handle(cx),
                StageEditorField::Note => editor.note_input.read(cx).focus_handle(cx),
                StageEditorField::Wait => editor.wait_input.read(cx).focus_handle(cx),
            };
            window.focus(&handle, cx);
            return;
        }
    }

    pub(crate) fn submit_stage_editor(&mut self, cx: &mut Context<'_, Self>) {
        let Some(editor) = self.stage_editor() else {
            return;
        };
        let task_id = editor.task_id;
        let stage_id = editor.stage_id;
        let start_date = editor.start_date;
        let end_date = editor.end_date;
        let note_raw = editor.note_input.read(cx).value().trim().to_string();
        let assignees = parse_assignees(editor.assignees_input.read(cx).value());
        let wait_raw = editor.wait_input.read(cx).value().trim().to_string();
        let wait_update = if editor.ready_date.is_some() && wait_raw != editor.initial_wait_text {
            Some(UpdateStageWait {
                reason: (!wait_raw.is_empty()).then_some(wait_raw),
            })
        } else {
            None
        };

        let Some(start_date) = start_date else {
            self.set_stage_editor_error("请选择开始日期".into(), cx);
            return;
        };
        if let Some(end) = end_date
            && end < start_date
        {
            self.set_stage_editor_error("结束日期不能早于开始日期".into(), cx);
            return;
        }
        let payload = UpdateStage {
            started_at: Some(noon_timestamp(start_date)),
            completed_at: end_date.map(noon_timestamp),
            note: if note_raw.is_empty() {
                None
            } else {
                Some(note_raw)
            },
            assignees,
        };
        self.set_stage_editor(None);
        self.update_stage_async(task_id, stage_id, payload, wait_update, cx);
    }

    pub(crate) fn open_stage_wait_editor(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_cell_edit().is_some() {
            self.commit_cell_edit(cx);
        }
        self.clear_all_popovers();
        self.set_stage_editor(None);
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(stage) = task
            .stages
            .iter()
            .find(|stage| stage.id == stage_id)
            .cloned()
        else {
            return;
        };
        if stage.skipped {
            return;
        }
        let Some(ready_date) = stage.ready_date() else {
            return;
        };
        let today = CivilDate::today();
        let wait_text = stage.wait_reason.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("等待原因（可选）", cx);
            input.set_value(&wait_text, cx);
            input
        });
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, _window, cx| match event {
                TextInputEvent::Submit => this.submit_stage_wait_editor(cx),
                TextInputEvent::Cancel => this.close_stage_wait_editor(cx),
                TextInputEvent::NextField | TextInputEvent::PrevField => {
                    this.submit_stage_wait_editor(cx);
                }
            });
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.set_stage_wait_editor(Some(StageWaitEditState {
            task_id,
            stage_id,
            stage_label: stage.stage_key.label().to_string(),
            ready_date,
            started_date: stage.started_date(),
            wait_days: stage
                .wait_workdays(today, &self.calendar, task.project_id)
                .max(0),
            input,
            _subscription: subscription,
        }));
        cx.notify();
    }

    pub(crate) fn close_stage_wait_editor(&mut self, cx: &mut Context<'_, Self>) {
        self.set_stage_wait_editor(None);
        cx.notify();
    }

    pub(crate) fn submit_stage_wait_editor(&mut self, cx: &mut Context<'_, Self>) {
        let Some(editor) = self.take_stage_wait_editor() else {
            return;
        };
        let text = editor.input.read(cx).value().trim().to_string();
        self.update_stage_wait_async(
            editor.task_id,
            editor.stage_id,
            UpdateStageWait {
                reason: (!text.is_empty()).then_some(text),
            },
            cx,
        );
    }

    pub(super) fn set_stage_editor_error(&mut self, message: String, cx: &mut Context<'_, Self>) {
        if let Some(editor) = self.stage_editor_mut() {
            editor.error = Some(message);
            cx.notify();
        }
    }

    pub(crate) fn delete_stage_from_editor(&mut self, cx: &mut Context<'_, Self>) {
        let Some(editor) = self.take_stage_editor() else {
            return;
        };
        self.apply_stage_action_async(
            editor.task_id,
            StageAction::Delete {
                stage_id: editor.stage_id,
            },
            cx,
        );
    }

    pub(super) fn update_stage_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        payload: UpdateStage,
        wait_update: Option<UpdateStageWait>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        let epoch = self.next_tasks_epoch();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.update_stage(task_id, stage_id, &payload, now)?;
                    if let Some(wait_update) = &wait_update {
                        task_repo.update_stage_wait(task_id, stage_id, wait_update, now)?;
                    }
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update task stage");
                        this.status_message = Some("更新阶段失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn update_stage_plan_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        planned_end: Option<CivilDate>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        let epoch = self.next_tasks_epoch();
        let payload = UpdateStagePlan { planned_end };
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.update_stage_plan(task_id, stage_id, &payload, now)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update stage expected delivery");
                        this.status_message = Some("更新期望交付失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn update_stage_wait_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        payload: UpdateStageWait,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        let epoch = self.next_tasks_epoch();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.update_stage_wait(task_id, stage_id, &payload, now)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update stage wait info");
                        this.status_message = Some("更新等待信息失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_stage_adjust_prompt(
        &mut self,
        task_id: TaskId,
        position: Point<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.set_wait_reason_prompt(None);
        self.set_stage_adjust_prompt(Some(StageAdjustPrompt { task_id, position }));
        cx.notify();
    }

    pub(crate) fn rollback_to_task_stage(
        &mut self,
        task_id: TaskId,
        target_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_stage_adjust_prompt(None);
        self.set_wait_reason_prompt(None);
        self.set_active_dropdown(None);
        self.apply_stage_action_async(task_id, StageAction::RollbackTo { target_stage_id }, cx);
    }

    pub(crate) fn reset_current_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_stage_adjust_prompt(None);
        self.set_wait_reason_prompt(None);
        self.set_active_dropdown(None);
        self.apply_stage_action_async(task_id, StageAction::ResetStage { stage_id }, cx);
    }

    pub(crate) fn start_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.set_wait_reason_prompt(None);
        self.set_stage_adjust_prompt(None);
        self.apply_stage_action_async(task_id, StageAction::Start { stage_id }, cx);
    }

    pub(crate) fn complete_task_stage_and_start_next(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        next_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.set_wait_reason_prompt(None);
        self.set_stage_adjust_prompt(None);
        self.apply_stage_action_async(
            task_id,
            StageAction::CompleteAndStart {
                stage_id,
                next_stage_id,
            },
            cx,
        );
    }

    pub(crate) fn complete_final_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.set_wait_reason_prompt(None);
        self.set_stage_adjust_prompt(None);
        self.apply_stage_action_async(task_id, StageAction::CompleteFinal { stage_id }, cx);
    }

    pub(crate) fn skip_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.set_wait_reason_prompt(None);
        self.set_stage_adjust_prompt(None);
        self.apply_stage_action_async(task_id, StageAction::Skip { stage_id }, cx);
    }

    pub(crate) fn jump_to_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        target_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.set_wait_reason_prompt(None);
        self.set_stage_adjust_prompt(None);
        self.apply_stage_action_async(
            task_id,
            StageAction::JumpTo {
                stage_id,
                target_stage_id,
            },
            cx,
        );
    }

    pub(crate) fn open_wait_reason_prompt(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        next_stage_id: StageId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.set_stage_adjust_prompt(None);
        self.set_wait_reason_prompt(None);
        let input = cx.new(|cx| TextInput::new("等待原因（可选）", cx));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, _window, cx| match event {
                TextInputEvent::Submit => this.confirm_wait_reason(cx),
                TextInputEvent::Cancel => this.cancel_wait_reason_prompt(cx),
                TextInputEvent::NextField | TextInputEvent::PrevField => {
                    this.confirm_wait_reason(cx);
                }
            });
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.set_wait_reason_prompt(Some(WaitReasonPrompt {
            task_id,
            stage_id,
            next_stage_id,
            position,
            input,
            _subscription: subscription,
        }));
        cx.notify();
    }

    pub(crate) fn cancel_wait_reason_prompt(&mut self, cx: &mut Context<'_, Self>) {
        self.set_wait_reason_prompt(None);
        cx.notify();
    }

    pub(crate) fn confirm_wait_reason(&mut self, cx: &mut Context<'_, Self>) {
        let Some(prompt) = self.take_wait_reason_prompt() else {
            return;
        };
        let text = prompt.input.read(cx).value().trim().to_string();
        self.apply_stage_action_async(
            prompt.task_id,
            StageAction::CompleteAndWait {
                stage_id: prompt.stage_id,
                next_stage_id: prompt.next_stage_id,
                reason: (!text.is_empty()).then_some(text),
            },
            cx,
        );
    }

    pub(super) fn apply_stage_action_async(
        &mut self,
        task_id: TaskId,
        action: StageAction,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let task_repo = self.task_repo.clone();
        let now = now_unix_seconds();
        let epoch = self.next_tasks_epoch();
        self.status_message = None;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    task_repo.apply_stage_action(task_id, &action, now)?;
                    task_repo.list_by_project(project_id)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.selected_project_id != Some(project_id) || this.tasks_epoch != epoch {
                    return;
                }
                match result {
                    Ok(tasks) => {
                        this.apply_tasks_and_adapt_timeline(tasks);
                        this.status_message = None;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to update task stage");
                        this.status_message = Some("更新阶段失败，请重试".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
