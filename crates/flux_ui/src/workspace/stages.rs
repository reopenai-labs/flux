use super::DropdownKind;
use super::StageEditState;
use super::StageEditorDateField;
use super::StageEditorField;
use super::StagePopoverAction;
use super::StageReasonInput;
use super::StageWaitEditState;
use super::StageWriteJob;
use super::StageWriteKind;
use super::WorkspaceView;
use super::calendar::noon_timestamp;
use super::task_queue::TaskWriteOp;
use crate::text_input::TextInput;
use crate::text_input::TextInputEvent;
use flux_core::CivilDate;
use flux_core::StageAction;
use flux_core::StageId;
use flux_core::StageState;
use flux_core::Task;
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
            if !self.flush_inspector_drafts(cx) {
                return;
            }
            self.set_single_selected_task(Some(task_id));
            self.sync_inspector_inputs(cx);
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
        self.status_message = None;
        let job = StageWriteJob {
            project_id,
            task_id,
            kind: StageWriteKind::Initialize,
            now: now_unix_seconds(),
            before: None,
        };
        self.enqueue_stage_write(job, cx);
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
        let ready_date = (stage.stage_key != flux_core::StageKey::Release)
            .then(|| stage.ready_date())
            .flatten();
        let wait_text = stage.wait_reason.clone().unwrap_or_default();
        let picker_month = start_date
            .or(end_date)
            .unwrap_or_else(CivilDate::today)
            .first_of_month();
        let note_value = stage.note.clone().unwrap_or_default();
        let assignees_value = format_assignees(&stage.assignees);
        let return_focus = self.focus_handle.clone();
        let assignees_input = cx.new(|cx| {
            let mut input = TextInput::new("留空则沿用任务负责人，多人用逗号分隔", cx)
                .with_return_focus(return_focus.clone());
            input.set_value(&assignees_value, cx);
            input
        });
        let note_input = cx.new(|cx| {
            let mut input =
                TextInput::new("备注（可选）", cx).with_return_focus(return_focus.clone());
            input.set_value(&note_value, cx);
            input
        });
        let wait_input = cx.new(|cx| {
            let mut input = TextInput::new("等待原因（可选）", cx).with_return_focus(return_focus);
            input.set_value(&wait_text, cx);
            input
        });

        let subs = vec![
            cx.subscribe_in(
                &assignees_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => {
                        this.submit_stage_editor(cx);
                        if this.stage_editor().is_none() {
                            window.focus(&this.focus_handle, cx);
                        }
                    }
                    TextInputEvent::Cancel => {
                        this.close_stage_editor(cx);
                        window.focus(&this.focus_handle, cx);
                    }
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
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &note_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => {
                        this.submit_stage_editor(cx);
                        if this.stage_editor().is_none() {
                            window.focus(&this.focus_handle, cx);
                        }
                    }
                    TextInputEvent::Cancel => {
                        this.close_stage_editor(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    TextInputEvent::NextField => {
                        this.focus_stage_editor_input(StageEditorField::Note, true, window, cx);
                    }
                    TextInputEvent::PrevField => {
                        this.focus_stage_editor_input(StageEditorField::Note, false, window, cx);
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &wait_input,
                window,
                |this, _, event, window, cx| match event {
                    TextInputEvent::Submit => {
                        this.submit_stage_editor(cx);
                        if this.stage_editor().is_none() {
                            window.focus(&this.focus_handle, cx);
                        }
                    }
                    TextInputEvent::Cancel => {
                        this.close_stage_editor(cx);
                        window.focus(&this.focus_handle, cx);
                    }
                    TextInputEvent::NextField => {
                        this.focus_stage_editor_input(StageEditorField::Wait, true, window, cx);
                    }
                    TextInputEvent::PrevField => {
                        this.focus_stage_editor_input(StageEditorField::Wait, false, window, cx);
                    }
                    _ => {}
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
                        editor.error = Some("结束日期不能早于开始日期".into());
                        cx.notify();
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
        if let Some(message) =
            self.stage_editor_order_error(task_id, stage_id, start_date, end_date)
        {
            self.set_stage_editor_error(message, cx);
            return;
        }
        let Some(existing_stage) = self
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .and_then(|t| t.stages.iter().find(|s| s.id == stage_id))
        else {
            self.set_stage_editor(None);
            cx.notify();
            return;
        };
        let started_at = if existing_stage.started_date() == Some(start_date) {
            existing_stage
                .started_at
                .unwrap_or_else(|| noon_timestamp(start_date))
        } else {
            noon_timestamp(start_date)
        };
        let completed_at = end_date.map(|end| {
            if existing_stage.completed_date() == Some(end) {
                existing_stage
                    .completed_at
                    .unwrap_or_else(|| noon_timestamp(end))
            } else {
                noon_timestamp(end)
            }
        });
        let payload = UpdateStage {
            started_at: Some(started_at),
            completed_at,
            note: if note_raw.is_empty() {
                None
            } else {
                Some(note_raw)
            },
            assignees,
        };
        if self.update_stage_async(task_id, stage_id, payload, wait_update, cx) {
            self.set_stage_editor(None);
        }
    }

    fn stage_editor_order_error(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        start_date: CivilDate,
        end_date: Option<CivilDate>,
    ) -> Option<String> {
        let task = self.tasks.iter().find(|task| task.id == task_id)?;
        let stage = task.stages.iter().find(|stage| stage.id == stage_id)?;
        if stage.skipped {
            return Some("该阶段已跳过，请先在阶段面板恢复后再编辑".into());
        }
        let stage_key = stage.order_key();
        if let Some(predecessor) = task.stages.iter().find(|candidate| {
            candidate.order_key() < stage_key
                && !candidate.skipped
                && candidate.completed_at.is_none()
        }) {
            return Some(format!(
                "前置阶段「{}」尚未完成，请先完成前置阶段",
                predecessor.stage_key.label()
            ));
        }
        if let Some(prev) = task
            .stages
            .iter()
            .rev()
            .find(|candidate| candidate.order_key() < stage_key && !candidate.skipped)
            && let Some(prev_end) = prev.completed_date()
            && start_date < prev_end
        {
            return Some(format!(
                "开始日期不能早于前置阶段「{}」的完成日期（{}）",
                prev.stage_key.label(),
                prev_end.format_iso()
            ));
        }
        if let Some(end) = end_date
            && let Some(next) = task
                .stages
                .iter()
                .find(|candidate| candidate.order_key() > stage_key && !candidate.skipped)
            && let Some(next_start) = next.started_date()
            && end > next_start
        {
            return Some(format!(
                "结束日期不能晚于后续阶段「{}」的开始日期（{}）",
                next.stage_key.label(),
                next_start.format_iso()
            ));
        }
        if stage.completed_at.is_some() && end_date.is_none() {
            let has_later_progress = task.stages.iter().any(|candidate| {
                candidate.order_key() > stage_key
                    && !candidate.skipped
                    && (candidate.started_at.is_some() || candidate.completed_at.is_some())
            });
            if has_later_progress {
                return Some("后续阶段已开始，请使用阶段面板的「回退」功能重新打开此阶段".into());
            }
        }
        None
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
        if stage.skipped || stage.stage_key == flux_core::StageKey::Release {
            return;
        }
        let Some(ready_date) = stage.ready_date() else {
            return;
        };
        let today = CivilDate::today();
        let wait_text = stage.wait_reason.clone().unwrap_or_default();
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("等待原因（可选）", cx).with_return_focus(return_focus);
            input.set_value(&wait_text, cx);
            input
        });
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                TextInputEvent::Submit | TextInputEvent::NextField | TextInputEvent::PrevField => {
                    this.submit_stage_wait_editor(cx);
                    window.focus(&this.focus_handle, cx);
                }
                TextInputEvent::Cancel => {
                    this.close_stage_wait_editor(cx);
                    window.focus(&this.focus_handle, cx);
                }
                _ => {}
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
        let Some((task_id, stage_id, text)) = self.stage_wait_editor().map(|editor| {
            (
                editor.task_id,
                editor.stage_id,
                editor.input.read(cx).value().trim().to_string(),
            )
        }) else {
            return;
        };
        if self.update_stage_wait_async(
            task_id,
            stage_id,
            UpdateStageWait {
                reason: (!text.is_empty()).then_some(text),
            },
            cx,
        ) {
            self.set_stage_wait_editor(None);
        }
    }

    pub(super) fn set_stage_editor_error(&mut self, message: String, cx: &mut Context<'_, Self>) {
        if let Some(editor) = self.stage_editor_mut() {
            editor.error = Some(message);
            cx.notify();
        }
    }

    pub(crate) fn delete_stage_from_editor(&mut self, cx: &mut Context<'_, Self>) {
        let Some((task_id, stage_id)) = self
            .stage_editor()
            .map(|editor| (editor.task_id, editor.stage_id))
        else {
            return;
        };
        if self.apply_stage_action_async(task_id, StageAction::Delete { stage_id }, cx) {
            self.set_stage_editor(None);
        }
    }

    pub(super) fn update_stage_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        payload: UpdateStage,
        wait_update: Option<UpdateStageWait>,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(project_id) = self.selected_project_id else {
            return false;
        };
        let job = StageWriteJob {
            project_id,
            task_id,
            kind: StageWriteKind::Update {
                stage_id,
                payload,
                wait_update,
            },
            now: now_unix_seconds(),
            before: None,
        };
        self.enqueue_stage_write(job, cx)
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
        let job = StageWriteJob {
            project_id,
            task_id,
            kind: StageWriteKind::UpdatePlan {
                stage_id,
                payload: UpdateStagePlan { planned_end },
            },
            now: now_unix_seconds(),
            before: None,
        };
        self.enqueue_stage_write(job, cx);
    }

    pub(super) fn update_stage_wait_async(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        payload: UpdateStageWait,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(project_id) = self.selected_project_id else {
            return false;
        };
        let job = StageWriteJob {
            project_id,
            task_id,
            kind: StageWriteKind::UpdateWait { stage_id, payload },
            now: now_unix_seconds(),
            before: None,
        };
        self.enqueue_stage_write(job, cx)
    }

    fn enqueue_stage_write(&mut self, mut job: StageWriteJob, cx: &mut Context<'_, Self>) -> bool {
        if self.deleting_task_ids.contains(&job.task_id) {
            return false;
        }
        if self.pending_stage_tasks.contains(&job.task_id) {
            self.status_message = Some("该任务阶段正在保存，请稍后重试".into());
            cx.notify();
            return false;
        }
        job.before = self
            .tasks
            .iter()
            .find(|task| task.id == job.task_id)
            .cloned();
        self.pending_stage_tasks.insert(job.task_id);
        self.status_message = None;
        self.task_write_queue
            .push_back(TaskWriteOp::Stage(Box::new(job)));
        cx.notify();
        self.pump_write_queue(cx);
        true
    }

    fn begin_stage_popover_rollback_confirm(
        &mut self,
        task_id: TaskId,
        target_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(target) = task.stages.iter().find(|stage| stage.id == target_stage_id) else {
            return;
        };
        let target_key = (target.sort_order, target.id.as_i64());
        let is_restore = target.state() == StageState::Skipped;
        let target_label = target.stage_key.label();
        let mut details: Vec<String> = Vec::new();
        let cleared_labels: Vec<&str> = task
            .stages
            .iter()
            .filter(|stage| {
                let key = (stage.sort_order, stage.id.as_i64());
                key > target_key && stage.state() != StageState::NotStarted
            })
            .map(|stage| stage.stage_key.label())
            .collect();
        if !cleared_labels.is_empty() {
            details.push(format!(
                "将清空后续阶段「{}」的进度",
                cleared_labels.join("、")
            ));
        }
        let cleared_milestones: Vec<&str> = flux_core::MilestoneKey::ALL
            .iter()
            .copied()
            .filter(|milestone| {
                let stage_key = match milestone {
                    flux_core::MilestoneKey::TestSubmit => flux_core::StageKey::Dev,
                    flux_core::MilestoneKey::UatDelivery => flux_core::StageKey::Test,
                    flux_core::MilestoneKey::Release => flux_core::StageKey::Release,
                };
                task.stages.iter().any(|stage| {
                    let key = (stage.sort_order, stage.id.as_i64());
                    stage.stage_key == stage_key
                        && stage.state() == StageState::Done
                        && (stage.id == target.id || key > target_key)
                })
            })
            .map(flux_core::MilestoneKey::label)
            .collect();
        if !cleared_milestones.is_empty() {
            details.push(format!(
                "并重置关键节点「{}」",
                cleared_milestones.join("、")
            ));
        }
        let title = if is_restore {
            format!("恢复「{target_label}」？")
        } else {
            format!("回退到「{target_label}」？")
        };
        let confirm_label = if is_restore {
            "恢复阶段"
        } else {
            "回退阶段"
        };
        self.stage_popover_state.confirm = Some(super::StagePopoverConfirm {
            task_id,
            title,
            message: details.join("，"),
            confirm_label: confirm_label.into(),
            action: super::StagePopoverConfirmAction::RollbackTo { target_stage_id },
            confirm_focused: false,
        });
        cx.notify();
    }

    fn begin_stage_popover_reset_confirm(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(stage) = task.stages.iter().find(|stage| stage.id == stage_id) else {
            return;
        };
        let has_previous_done = task.has_previous_done(stage);
        let label = stage.stage_key.label();
        let (title, message, confirm_label) = if has_previous_done {
            (
                format!("撤回「{label}」开始？"),
                "将清空开始日期并恢复为等待中。",
                "撤回开始",
            )
        } else {
            (
                format!("重置「{label}」为未开始？"),
                "当前进度将被清空。",
                "重置为未开始",
            )
        };
        self.stage_popover_state.confirm = Some(super::StagePopoverConfirm {
            task_id,
            title,
            message: message.into(),
            confirm_label: confirm_label.into(),
            action: super::StagePopoverConfirmAction::ResetStage { stage_id },
            confirm_focused: false,
        });
        cx.notify();
    }

    pub(crate) fn accept_stage_popover_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(confirm) = self.stage_popover_state.confirm.take() else {
            return;
        };
        self.close_stage_popover(window, cx);
        match confirm.action {
            super::StagePopoverConfirmAction::RollbackTo { target_stage_id } => {
                self.rollback_to_task_stage(confirm.task_id, target_stage_id, cx);
            }
            super::StagePopoverConfirmAction::ResetStage { stage_id } => {
                self.reset_current_task_stage(confirm.task_id, stage_id, cx);
            }
        }
    }

    pub(crate) fn cancel_stage_popover_confirm(&mut self, cx: &mut Context<'_, Self>) {
        if self.stage_popover_state.confirm.take().is_some() {
            cx.notify();
        }
    }

    fn push_current_stage_popover_actions(
        task: &Task,
        current: &flux_core::TaskStage,
        actions: &mut Vec<StagePopoverAction>,
    ) {
        if current.stage_key == flux_core::StageKey::Release {
            if task.release_id.is_none() {
                actions.push(StagePopoverAction::BindRelease);
            }
            return;
        }
        match current.state() {
            StageState::NotStarted => {
                actions.push(StagePopoverAction::Start {
                    stage_id: current.id,
                });
                actions.push(StagePopoverAction::MarkWaiting {
                    stage_id: current.id,
                });
            }
            StageState::Waiting => {
                actions.push(StagePopoverAction::Start {
                    stage_id: current.id,
                });
                actions.push(StagePopoverAction::EditWaitInfo {
                    stage_id: current.id,
                });
                actions.push(StagePopoverAction::MarkBlocked {
                    stage_id: current.id,
                });
            }
            StageState::Blocked => {
                actions.push(StagePopoverAction::ClearBlocked {
                    stage_id: current.id,
                });
                actions.push(StagePopoverAction::EditWaitInfo {
                    stage_id: current.id,
                });
            }
            StageState::InProgress => {
                actions.push(StagePopoverAction::Complete {
                    stage_id: current.id,
                });
                if let Some(next) = task.next_unskipped_stage(current)
                    && next.stage_key != flux_core::StageKey::Release
                    && matches!(next.state(), StageState::NotStarted | StageState::Waiting)
                {
                    actions.push(StagePopoverAction::CompleteAndStart {
                        stage_id: current.id,
                        next_stage_id: next.id,
                    });
                    actions.push(StagePopoverAction::CompleteWithReason {
                        stage_id: current.id,
                    });
                }
                actions.push(StagePopoverAction::MarkBlocked {
                    stage_id: current.id,
                });
            }
            StageState::Done | StageState::Skipped => {}
        }
    }

    pub(crate) fn stage_popover_actions(task: &Task) -> Vec<StagePopoverAction> {
        let mut actions = Vec::new();
        if task.stages.is_empty() {
            actions.push(StagePopoverAction::Initialize);
            return actions;
        }
        let mut stages: Vec<&flux_core::TaskStage> = task.stages.iter().collect();
        stages.sort_by_key(|stage| (stage.sort_order, stage.id.as_i64()));
        let current = task.current_stage();
        if let Some(current) = current {
            Self::push_current_stage_popover_actions(task, current, &mut actions);
        }
        let current_key = current.map(|stage| (stage.sort_order, stage.id.as_i64()));
        let current_in_progress =
            current.is_some_and(|stage| stage.state() == StageState::InProgress);
        let adjacent_next = current
            .filter(|stage| stage.state() == StageState::InProgress)
            .and_then(|stage| task.next_unskipped_stage(stage));
        for stage in &stages {
            let state = stage.state();
            let key = stage.order_key();
            match state {
                StageState::Done | StageState::Skipped => {
                    let allowed = current_key.is_none_or(|current_key| key < current_key);
                    if allowed {
                        actions.push(StagePopoverAction::RollbackTo {
                            target_stage_id: stage.id,
                        });
                    }
                }
                StageState::NotStarted
                | StageState::Waiting
                | StageState::Blocked
                | StageState::InProgress => {
                    if let Some(current_key) = current_key
                        && key > current_key
                        && matches!(state, StageState::NotStarted | StageState::Waiting)
                    {
                        let is_adjacent_while_progress = current_in_progress
                            && adjacent_next.is_some_and(|next| next.id == stage.id);
                        if !is_adjacent_while_progress {
                            actions.push(StagePopoverAction::JumpTo {
                                target_stage_id: stage.id,
                                start_immediately: true,
                            });
                        }
                    }
                }
            }
        }
        if let Some(current) = current {
            match current.state() {
                StageState::Waiting => {
                    if !task.has_previous_done(current) {
                        actions.push(StagePopoverAction::ClearWaiting {
                            stage_id: current.id,
                        });
                    }
                }
                StageState::InProgress => {
                    actions.push(StagePopoverAction::ResetStage {
                        stage_id: current.id,
                    });
                }
                StageState::Blocked
                | StageState::NotStarted
                | StageState::Done
                | StageState::Skipped => {}
            }
        }
        actions
    }

    pub(crate) fn trigger_stage_popover_action(
        &mut self,
        task_id: TaskId,
        action: StagePopoverAction,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.pending_stage_tasks.contains(&task_id)
            || !self.tasks.iter().any(|task| task.id == task_id)
        {
            return;
        }
        match action {
            StagePopoverAction::Initialize => {
                window.focus(&self.focus_handle, cx);
                self.initialize_task_pipeline(task_id, cx);
            }
            StagePopoverAction::BindRelease => {
                let anchor = self
                    .active_dropdown()
                    .map_or_else(gpui::Point::default, |d| d.position);
                self.close_stage_popover(window, cx);
                self.open_release_picker(task_id, anchor, window, cx);
            }
            StagePopoverAction::Start { stage_id } => {
                self.close_stage_popover(window, cx);
                self.apply_stage_action_async(task_id, StageAction::Start { stage_id }, cx);
            }
            StagePopoverAction::MarkWaiting { stage_id } => {
                self.close_stage_popover(window, cx);
                self.apply_stage_action_async(task_id, StageAction::MarkWaiting { stage_id }, cx);
            }
            StagePopoverAction::MarkBlocked { stage_id } => {
                self.close_stage_popover(window, cx);
                self.apply_stage_action_async(
                    task_id,
                    StageAction::MarkBlocked {
                        stage_id,
                        reason: None,
                    },
                    cx,
                );
            }
            StagePopoverAction::ClearBlocked { stage_id } => {
                self.close_stage_popover(window, cx);
                self.apply_stage_action_async(task_id, StageAction::ClearBlocked { stage_id }, cx);
            }
            StagePopoverAction::ClearWaiting { stage_id } => {
                self.close_stage_popover(window, cx);
                self.apply_stage_action_async(task_id, StageAction::ClearWaiting { stage_id }, cx);
            }
            StagePopoverAction::Complete { stage_id } => {
                self.close_stage_popover(window, cx);
                self.apply_stage_action_async(
                    task_id,
                    StageAction::Complete {
                        stage_id,
                        next_wait_reason: None,
                    },
                    cx,
                );
            }
            StagePopoverAction::CompleteAndStart {
                stage_id,
                next_stage_id,
            } => {
                self.close_stage_popover(window, cx);
                self.apply_stage_action_async(
                    task_id,
                    StageAction::CompleteAndStart {
                        stage_id,
                        next_stage_id,
                    },
                    cx,
                );
            }
            StagePopoverAction::CompleteWithReason { stage_id } => {
                self.begin_stage_reason_input(task_id, stage_id, window, cx);
            }
            StagePopoverAction::JumpTo {
                target_stage_id,
                start_immediately,
            } => {
                self.close_stage_popover(window, cx);
                self.jump_to_task_stage(task_id, target_stage_id, start_immediately, cx);
            }
            StagePopoverAction::RollbackTo { target_stage_id } => {
                self.begin_stage_popover_rollback_confirm(task_id, target_stage_id, cx);
            }
            StagePopoverAction::ResetStage { stage_id } => {
                self.begin_stage_popover_reset_confirm(task_id, stage_id, cx);
            }
            StagePopoverAction::EditWaitInfo { stage_id } => {
                self.close_stage_popover(window, cx);
                self.open_stage_wait_editor(task_id, stage_id, window, cx);
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn handle_stage_popover_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(dropdown) = self
            .active_dropdown()
            .copied()
            .filter(|dropdown| dropdown.kind == DropdownKind::Stage)
        else {
            return false;
        };
        if self.stage_popover_state.confirm.is_some() {
            return match key {
                "escape" => {
                    self.cancel_stage_popover_confirm(cx);
                    true
                }
                "left" | "right" | "tab" => {
                    if let Some(confirm) = self.stage_popover_state.confirm.as_mut() {
                        confirm.confirm_focused = !confirm.confirm_focused;
                        cx.notify();
                    }
                    true
                }
                "enter" | "space" => {
                    let confirm_focused = self
                        .stage_popover_state
                        .confirm
                        .as_ref()
                        .is_some_and(|confirm| confirm.confirm_focused);
                    if confirm_focused {
                        self.accept_stage_popover_confirm(window, cx);
                    } else {
                        self.cancel_stage_popover_confirm(cx);
                    }
                    true
                }
                "up" | "down" => true,
                _ => false,
            };
        }
        if self.stage_popover_state.inline_reason.is_some() {
            if key == "escape" {
                self.cancel_stage_reason_inline(window, cx);
                return true;
            }
            return false;
        }
        let Some(task) = self
            .tasks
            .iter()
            .find(|task| task.id == dropdown.task_id)
            .cloned()
        else {
            if key == "escape" {
                self.close_stage_popover(window, cx);
                cx.notify();
                return true;
            }
            return false;
        };
        let actions = Self::stage_popover_actions(&task);
        let len = actions.len();
        let current_index = if len == 0 {
            0
        } else {
            self.stage_popover_state.focus_index.min(len - 1)
        };
        match key {
            "escape" => {
                self.close_stage_popover(window, cx);
                cx.notify();
                true
            }
            "up" | "down" | "tab" => {
                if len == 0 {
                    return true;
                }
                self.stage_popover_state.keyboard_nav_active = true;
                let next = if key == "down" || key == "tab" {
                    (current_index + 1) % len
                } else {
                    (current_index + len - 1) % len
                };
                self.stage_popover_state.focus_index = next;
                self.stage_popover_state.keyboard_jump_start = true;
                cx.notify();
                true
            }
            "left" | "right" => {
                self.stage_popover_state.keyboard_nav_active = true;
                if matches!(
                    actions.get(current_index),
                    Some(StagePopoverAction::JumpTo { .. })
                ) {
                    self.stage_popover_state.keyboard_jump_start =
                        !self.stage_popover_state.keyboard_jump_start;
                    cx.notify();
                    return true;
                }
                let top_indices: Vec<usize> = actions
                    .iter()
                    .enumerate()
                    .filter_map(|(index, action)| action.is_top_action().then_some(index))
                    .collect();
                if let Some(position) = top_indices.iter().position(|index| *index == current_index)
                {
                    let next_position = if key == "right" {
                        (position + 1) % top_indices.len()
                    } else {
                        (position + top_indices.len() - 1) % top_indices.len()
                    };
                    self.stage_popover_state.focus_index = top_indices[next_position];
                    cx.notify();
                }
                true
            }
            "enter" | "space" => {
                if let Some(action) = actions.get(current_index).copied() {
                    let action = match action {
                        StagePopoverAction::JumpTo {
                            target_stage_id, ..
                        } => StagePopoverAction::JumpTo {
                            target_stage_id,
                            start_immediately: self.stage_popover_state.keyboard_jump_start,
                        },
                        other => other,
                    };
                    self.trigger_stage_popover_action(task.id, action, window, cx);
                }
                true
            }
            _ => false,
        }
    }

    pub(crate) fn close_stage_popover(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let was_stage = self
            .active_dropdown()
            .is_some_and(|dropdown| dropdown.kind == DropdownKind::Stage);
        if was_stage {
            self.set_active_dropdown(None);
            window.focus(&self.focus_handle, cx);
        }
        self.stage_popover_state.reset();
    }

    fn begin_stage_reason_input(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let Some(stage) = task.stages.iter().find(|stage| stage.id == stage_id) else {
            return;
        };
        let Some(next) = task.next_unskipped_stage(stage) else {
            return;
        };
        let placeholder = format!("等待「{}」的原因（可选）", next.stage_key.label());
        let return_focus = self.focus_handle.clone();
        let input = cx.new(|cx| TextInput::new(placeholder, cx).with_return_focus(return_focus));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                TextInputEvent::Submit => this.submit_stage_reason_inline(window, cx),
                TextInputEvent::Cancel => this.cancel_stage_reason_inline(window, cx),
                _ => {}
            });
        let focus_handle = input.read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.stage_popover_state.inline_reason = Some(StageReasonInput {
            task_id,
            stage_id,
            input,
            _subscriptions: vec![subscription],
        });
        self.stage_popover_state.focus_index = 0;
        cx.notify();
    }

    fn submit_stage_reason_inline(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some((task_id, stage_id, text)) =
            self.stage_popover_state
                .inline_reason
                .as_ref()
                .map(|inline| {
                    (
                        inline.task_id,
                        inline.stage_id,
                        inline.input.read(cx).value().trim().to_string(),
                    )
                })
        else {
            return;
        };
        if self.apply_stage_action_async(
            task_id,
            StageAction::Complete {
                stage_id,
                next_wait_reason: (!text.is_empty()).then_some(text),
            },
            cx,
        ) {
            self.stage_popover_state.inline_reason = None;
            self.close_stage_popover(window, cx);
        }
    }

    fn cancel_stage_reason_inline(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.stage_popover_state.inline_reason.take().is_some() {
            self.stage_popover_state.focus_index = 0;
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn rollback_to_task_stage(
        &mut self,
        task_id: TaskId,
        target_stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.apply_stage_action_async(task_id, StageAction::RollbackTo { target_stage_id }, cx);
    }

    pub(crate) fn reset_current_task_stage(
        &mut self,
        task_id: TaskId,
        stage_id: StageId,
        cx: &mut Context<'_, Self>,
    ) {
        self.set_active_dropdown(None);
        self.apply_stage_action_async(task_id, StageAction::ResetStage { stage_id }, cx);
    }

    pub(crate) fn jump_to_task_stage(
        &mut self,
        task_id: TaskId,
        target_stage_id: StageId,
        start_immediately: bool,
        cx: &mut Context<'_, Self>,
    ) {
        if self.pending_stage_tasks.contains(&task_id) {
            return;
        }
        self.set_active_dropdown(None);
        self.apply_stage_action_async(
            task_id,
            StageAction::JumpTo {
                target_stage_id,
                start_immediately,
            },
            cx,
        );
    }

    pub(super) fn apply_stage_action_async(
        &mut self,
        task_id: TaskId,
        action: StageAction,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(project_id) = self.selected_project_id else {
            return false;
        };
        let job = StageWriteJob {
            project_id,
            task_id,
            kind: StageWriteKind::Action(action),
            now: now_unix_seconds(),
            before: None,
        };
        self.enqueue_stage_write(job, cx)
    }
}

pub(super) fn execute_stage_write_job(
    repo: &flux_storage::TaskRepository,
    job: StageWriteJob,
) -> Result<Task, flux_storage::StorageError> {
    let StageWriteJob {
        project_id: _,
        task_id,
        kind,
        now,
        before: _,
    } = job;
    match kind {
        StageWriteKind::Initialize => repo.ensure_stages(task_id),
        StageWriteKind::Action(action) => repo.apply_stage_action(task_id, &action, now),
        StageWriteKind::Update {
            stage_id,
            payload,
            wait_update,
        } => repo.update_stage_with_wait(task_id, stage_id, &payload, wait_update.as_ref(), now),
        StageWriteKind::UpdateWait { stage_id, payload } => {
            repo.update_stage_wait(task_id, stage_id, &payload, now)
        }
        StageWriteKind::UpdatePlan { stage_id, payload } => {
            repo.update_stage_plan(task_id, stage_id, &payload, now)
        }
    }
}
