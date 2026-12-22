use std::ops::Range;

use flux_core::{
    ProjectId, Task, TaskFieldSlice, TaskId, TaskPatch, TaskPriority, fnv1a_64, normalize_assignees,
};
use gpui::Context;
use tracing::error;

use super::StageWriteJob;
use super::WorkspaceView;
use super::undo::UndoOp;

/// One serialized task/stage write executed by the workspace write queue.
pub(crate) enum TaskWriteOp {
    Patch {
        task_id: TaskId,
        before: Box<Task>,
        patch: TaskPatch,
        undo_label: &'static str,
    },
    ToggleChecklist {
        task_id: TaskId,
        before: Box<Task>,
        expected_base_hash: u64,
        expected_base_len: usize,
        byte_range: Range<usize>,
        target_checked: bool,
    },
    Stage(Box<StageWriteJob>),
    BatchFields {
        project_id: ProjectId,
        before: Vec<TaskFieldSlice>,
        after: Vec<TaskFieldSlice>,
        undo_label: &'static str,
    },
}

impl TaskWriteOp {
    pub(crate) fn project_id(&self) -> ProjectId {
        match self {
            Self::Patch { before, .. } | Self::ToggleChecklist { before, .. } => before.project_id,
            Self::Stage(job) => job.project_id,
            Self::BatchFields { project_id, .. } => *project_id,
        }
    }

    pub(super) fn targets_any_task(&self, task_ids: &[TaskId]) -> bool {
        match self {
            Self::Patch { task_id, .. } | Self::ToggleChecklist { task_id, .. } => {
                task_ids.contains(task_id)
            }
            Self::Stage(job) => task_ids.contains(&job.task_id),
            Self::BatchFields { after, .. } => {
                after.iter().any(|slice| task_ids.contains(&slice.task_id))
            }
        }
    }

    fn targets_task(&self, id: TaskId) -> bool {
        self.targets_any_task(&[id])
    }

    fn is_stage_for(&self, task_id: TaskId) -> bool {
        matches!(self, Self::Stage(job) if job.task_id == task_id)
    }
}

enum FinishedWrite {
    Task {
        task_id: TaskId,
        project_id: ProjectId,
        before: Box<Task>,
        undo_label: &'static str,
        assignees_changed: bool,
        result: Result<Task, flux_storage::StorageError>,
    },
    Stage {
        task_id: TaskId,
        project_id: ProjectId,
        undo_label: &'static str,
        error_message: &'static str,
        before: Option<Box<Task>>,
        result: Result<Task, flux_storage::StorageError>,
    },
    BatchFields {
        project_id: ProjectId,
        before: Vec<TaskFieldSlice>,
        after: Vec<TaskFieldSlice>,
        undo_label: &'static str,
        result: Result<(), flux_storage::StorageError>,
    },
}

struct FinishedTaskWrite {
    task_id: TaskId,
    project_id: flux_core::ProjectId,
    before: Task,
    undo_label: &'static str,
    assignees_changed: bool,
    result: Result<Task, flux_storage::StorageError>,
}

struct FinishedStageWrite {
    task_id: TaskId,
    project_id: flux_core::ProjectId,
    undo_label: &'static str,
    error_message: &'static str,
    before: Option<Box<Task>>,
    result: Result<Task, flux_storage::StorageError>,
}

/// Applies a field-level patch to an in-memory task using the same merging rules as storage.
pub(crate) fn apply_patch_to_task(task: &Task, patch: &TaskPatch) -> Task {
    let mut next = task.clone();
    if let Some(title) = &patch.title {
        let trimmed = title.trim();
        if !trimmed.is_empty() {
            next.title = trimmed.to_string();
        }
    }
    if let Some(priority) = patch.priority {
        next.priority = priority;
    }
    if let Some(assignees) = &patch.assignees {
        next.assignees = normalize_assignees(assignees);
    }
    if let Some(release_id) = patch.release_id {
        next.release_id = release_id;
    }
    if let Some(explicit) = patch.schedule {
        next.schedule = match explicit {
            flux_core::TaskSchedule::Backlog => flux_core::TaskSchedule::Backlog,
            flux_core::TaskSchedule::Scheduled {
                start_date,
                end_date,
            } => flux_core::TaskSchedule::Scheduled {
                start_date,
                end_date: end_date.max(start_date),
            },
        };
    } else if patch.start_date.is_some() || patch.end_date.is_some() {
        next.schedule = match next.schedule {
            flux_core::TaskSchedule::Scheduled {
                start_date: cur_start,
                end_date: cur_end,
            } => {
                let start_date = patch.start_date.unwrap_or(cur_start);
                let end_date = patch.end_date.unwrap_or(cur_end).max(start_date);
                flux_core::TaskSchedule::Scheduled {
                    start_date,
                    end_date,
                }
            }
            flux_core::TaskSchedule::Backlog => {
                if let Some(start_date) = patch.start_date.or(patch.end_date) {
                    let end_date = patch.end_date.unwrap_or(start_date).max(start_date);
                    flux_core::TaskSchedule::Scheduled {
                        start_date,
                        end_date,
                    }
                } else {
                    flux_core::TaskSchedule::Backlog
                }
            }
        };
    }
    if let Some(description) = &patch.description {
        next.description.clone_from(description);
    }
    if let Some(links) = &patch.links {
        next.links.clone_from(links);
        next.links_raw_corrupted = None;
    }
    next
}

fn toggle_description(
    description: &str,
    byte_range: &Range<usize>,
    target_checked: bool,
) -> Option<String> {
    if byte_range.start > byte_range.end || byte_range.end > description.len() {
        return None;
    }
    if !description.is_char_boundary(byte_range.start)
        || !description.is_char_boundary(byte_range.end)
    {
        return None;
    }
    let bytes = description.as_bytes();
    let marker = bytes.get(byte_range.start..byte_range.end)?;
    if !matches!(marker, b"[ ]" | b"[x]" | b"[X]") {
        return None;
    }
    let replacement = if target_checked { "[x]" } else { "[ ]" };
    let mut next = String::with_capacity(description.len());
    next.push_str(&description[..byte_range.start]);
    next.push_str(replacement);
    next.push_str(&description[byte_range.end..]);
    Some(next)
}

impl WorkspaceView {
    /// Enqueues a field-level task patch with optimistic local update and undo support.
    ///
    /// Returns `true` when the patch was accepted and enqueued, or `false` when
    /// rejected (busy, deleting, invalid, or no-op).
    pub(crate) fn queue_task_patch(
        &mut self,
        task_id: TaskId,
        patch: TaskPatch,
        undo_label: &'static str,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if self.undo_stack.is_in_flight() {
            self.status_message = Some("正在执行撤销/重做，请稍后重试".into());
            cx.notify();
            return false;
        }
        if self.deleting_task_ids.contains(&task_id) {
            return false;
        }
        let Some(before) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return false;
        };
        if let Some(title) = &patch.title
            && title.trim().is_empty()
        {
            self.status_message = Some("任务名称不能为空".into());
            cx.notify();
            return false;
        }
        let optimistic = apply_patch_to_task(&before, &patch);
        if optimistic == before {
            return false;
        }
        self.apply_task_update_and_adapt_timeline(optimistic);
        self.task_write_queue.push_back(TaskWriteOp::Patch {
            task_id,
            before: Box::new(before),
            patch,
            undo_label,
        });
        self.status_message = None;
        self.pump_write_queue(cx);
        self.sync_inspector_inputs(cx);
        cx.notify();
        true
    }

    /// Enqueues a checklist toggle using base-hash CAS with optimistic description update.
    pub(crate) fn queue_toggle_checklist(
        &mut self,
        task_id: TaskId,
        byte_range: Range<usize>,
        target_checked: bool,
        cx: &mut Context<'_, Self>,
    ) {
        if self.undo_stack.is_in_flight() {
            self.status_message = Some("正在执行撤销/重做，请稍后重试".into());
            cx.notify();
            return;
        }
        if self.deleting_task_ids.contains(&task_id) {
            return;
        }
        let Some(before) = self.tasks.iter().find(|task| task.id == task_id).cloned() else {
            return;
        };
        let expected_base_hash = fnv1a_64(before.description.as_bytes());
        let expected_base_len = before.description.len();
        let Some(updated_description) =
            toggle_description(&before.description, &byte_range, target_checked)
        else {
            return;
        };
        let mut optimistic = before.clone();
        optimistic.description = updated_description;
        self.apply_task_update_and_adapt_timeline(optimistic);
        self.task_write_queue
            .push_back(TaskWriteOp::ToggleChecklist {
                task_id,
                before: Box::new(before),
                expected_base_hash,
                expected_base_len,
                byte_range,
                target_checked,
            });
        self.status_message = None;
        self.pump_write_queue(cx);
        cx.notify();
    }

    pub(crate) fn pump_write_queue(&mut self, cx: &mut Context<'_, Self>) {
        if self.task_write_in_flight_project.is_some() {
            return;
        }
        let Some(op) = self.task_write_queue.pop_front() else {
            return;
        };
        self.task_write_in_flight_project = Some(op.project_id());
        let task_repo = self.task_repo.clone();
        cx.spawn(async move |this, cx| {
            let finished = cx
                .background_executor()
                .spawn(async move { execute_task_write_op(&task_repo, op) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.task_write_in_flight_project = None;
                this.finish_write(finished, cx);
                this.pump_write_queue(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_write(&mut self, finished: FinishedWrite, cx: &mut Context<'_, Self>) {
        match finished {
            FinishedWrite::Task {
                task_id,
                project_id,
                before,
                undo_label,
                assignees_changed,
                result,
            } => {
                self.finish_task_write(
                    FinishedTaskWrite {
                        task_id,
                        project_id,
                        before: *before,
                        undo_label,
                        assignees_changed,
                        result,
                    },
                    cx,
                );
            }
            FinishedWrite::Stage {
                task_id,
                project_id,
                undo_label,
                error_message,
                before,
                result,
            } => {
                self.finish_stage_write(
                    FinishedStageWrite {
                        task_id,
                        project_id,
                        undo_label,
                        error_message,
                        before,
                        result,
                    },
                    cx,
                );
            }
            FinishedWrite::BatchFields {
                project_id,
                before,
                after,
                undo_label,
                result,
            } => {
                if self.selected_project_id != Some(project_id) {
                    return;
                }
                match result {
                    Ok(()) => {
                        let any_deleted = after.iter().any(|slice| {
                            self.deleting_task_ids.contains(&slice.task_id)
                                || !self.tasks.iter().any(|t| t.id == slice.task_id)
                        });
                        if !any_deleted {
                            self.push_undo(undo_label, UndoOp::BatchTaskFields { before, after });
                        }
                        self.status_message = None;
                        self.refresh_project_members_for(project_id, cx);
                        self.trigger_inspector_save_feedback(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to apply batch task changes");
                        self.status_message = Some("批量更新失败，请重试".into());
                        self.resync_tasks_preserving_view(project_id, cx);
                    }
                }
            }
        }
    }

    fn finish_task_write(&mut self, write: FinishedTaskWrite, cx: &mut Context<'_, Self>) {
        let FinishedTaskWrite {
            task_id,
            project_id,
            before,
            undo_label,
            assignees_changed,
            result,
        } = write;
        let same_project = self.selected_project_id == Some(project_id);
        let task_tombstoned = self.deleting_task_ids.contains(&task_id)
            || !self.tasks.iter().any(|existing| existing.id == task_id);
        match result {
            Ok(task) => {
                if !same_project || task_tombstoned {
                    return;
                }
                if before != task {
                    self.push_undo(
                        undo_label,
                        UndoOp::TaskSnapshot {
                            before: Box::new(before),
                            after: Box::new(task.clone()),
                        },
                    );
                    self.trigger_inspector_save_feedback(cx);
                }
                let merged = self.reapply_pending_task_ops(task);
                self.apply_task_update_and_adapt_timeline(merged);
                self.status_message = None;
                self.sync_inspector_inputs(cx);
                if assignees_changed {
                    self.refresh_project_members_for(project_id, cx);
                }
            }
            Err(err) => {
                error!(error = %err, "failed to apply task patch");
                let dropped = self.drop_pending_task_ops(task_id);
                if same_project && !task_tombstoned {
                    if matches!(err, flux_storage::StorageError::Conflict(_)) {
                        self.status_message = Some("内容已被修改，已重新加载任务".into());
                    } else if dropped > 0 {
                        self.status_message = Some(format!(
                            "更新任务失败，已取消 {dropped} 条待保存修改，请重试"
                        ));
                    } else {
                        self.status_message = Some("更新任务失败，请重试".into());
                    }
                    self.resync_tasks_preserving_view(project_id, cx);
                }
            }
        }
    }

    fn finish_stage_write(&mut self, write: FinishedStageWrite, cx: &mut Context<'_, Self>) {
        let FinishedStageWrite {
            task_id,
            project_id,
            undo_label,
            error_message,
            before,
            result,
        } = write;
        let has_queued_same_task = self
            .task_write_queue
            .iter()
            .any(|op| op.is_stage_for(task_id));
        if !has_queued_same_task {
            self.pending_stage_tasks.remove(&task_id);
        }
        let same_project = self.selected_project_id == Some(project_id);
        let task_tombstoned = self.deleting_task_ids.contains(&task_id)
            || !self.tasks.iter().any(|existing| existing.id == task_id);
        match result {
            Ok(task) => {
                if !same_project || task_tombstoned {
                    return;
                }
                let assignees_changed = before.as_ref().is_none_or(|prev| {
                    prev.stages.len() != task.stages.len()
                        || prev
                            .stages
                            .iter()
                            .zip(task.stages.iter())
                            .any(|(a, b)| a.assignees != b.assignees)
                });
                if let Some(before) = before
                    && before.as_ref() != &task
                {
                    self.push_undo(
                        undo_label,
                        UndoOp::TaskSnapshot {
                            before,
                            after: Box::new(task.clone()),
                        },
                    );
                }
                let merged = self.reapply_pending_task_ops(task);
                self.apply_task_update_and_adapt_timeline(merged);
                self.status_message = None;
                self.sync_inspector_inputs(cx);
                if assignees_changed {
                    self.refresh_project_members_for(project_id, cx);
                }
            }
            Err(err) => {
                error!(error = %err, "failed to update task stage");
                let dropped = self.drop_pending_task_ops(task_id);
                if same_project && !task_tombstoned {
                    if dropped > 0 {
                        self.status_message =
                            Some(format!("{error_message}（已取消 {dropped} 条待保存修改）"));
                    } else {
                        self.status_message = Some(error_message.into());
                    }
                    self.resync_tasks_preserving_view(project_id, cx);
                }
            }
        }
    }

    /// Re-applies queued optimistic operations for the same task on top of a server Task.
    fn reapply_pending_task_ops(&self, mut task: Task) -> Task {
        for op in &self.task_write_queue {
            match op {
                TaskWriteOp::Patch {
                    task_id,
                    patch,
                    before,
                    ..
                } if *task_id == task.id => {
                    let _ = before;
                    task = apply_patch_to_task(&task, patch);
                }
                TaskWriteOp::ToggleChecklist {
                    task_id,
                    byte_range,
                    target_checked,
                    ..
                } if *task_id == task.id => {
                    if let Some(next) =
                        toggle_description(&task.description, byte_range, *target_checked)
                    {
                        task.description = next;
                    }
                }
                TaskWriteOp::BatchFields { after, .. } => {
                    if let Some(slice) = after.iter().find(|s| s.task_id == task.id) {
                        task.priority = slice.priority;
                        task.assignees.clone_from(&slice.assignees);
                        task.release_id = slice.release_id;
                        task.schedule = slice.schedule;
                        for (stage_id, planned_end) in &slice.stage_planned_ends {
                            if let Some(stage) =
                                task.stages.iter_mut().find(|stage| stage.id == *stage_id)
                            {
                                stage.planned_end = *planned_end;
                            }
                        }
                    }
                }
                TaskWriteOp::Stage(job) if job.task_id == task.id => match &job.kind {
                    super::StageWriteKind::UpdatePlan { stage_id, payload } => {
                        if let Some(stage) =
                            task.stages.iter_mut().find(|stage| stage.id == *stage_id)
                        {
                            stage.planned_end = payload.planned_end;
                        }
                    }
                    super::StageWriteKind::UpdateWait { stage_id, payload } => {
                        if let Some(stage) =
                            task.stages.iter_mut().find(|stage| stage.id == *stage_id)
                        {
                            stage.wait_reason.clone_from(&payload.reason);
                        }
                    }
                    super::StageWriteKind::Update {
                        stage_id,
                        payload,
                        wait_update,
                    } => {
                        if let Some(stage) =
                            task.stages.iter_mut().find(|stage| stage.id == *stage_id)
                        {
                            if payload.started_at.is_some() {
                                stage.started_at = payload.started_at;
                            }
                            stage.completed_at = payload.completed_at;
                            stage.note.clone_from(&payload.note);
                            stage.assignees.clone_from(&payload.assignees);
                            if let Some(wait) = wait_update {
                                stage.wait_reason.clone_from(&wait.reason);
                            }
                        }
                    }
                    super::StageWriteKind::Initialize | super::StageWriteKind::Action(_) => {}
                },
                TaskWriteOp::Patch { .. }
                | TaskWriteOp::ToggleChecklist { .. }
                | TaskWriteOp::Stage(_) => {}
            }
        }
        task
    }

    fn drop_pending_task_ops(&mut self, task_id: TaskId) -> usize {
        let before = self.task_write_queue.len();
        self.task_write_queue.retain(|op| !op.targets_task(task_id));
        self.pending_stage_tasks.remove(&task_id);
        before.saturating_sub(self.task_write_queue.len())
    }
}

/// Convenience helper for building a priority-only patch.
pub(crate) fn priority_patch(priority: TaskPriority) -> TaskPatch {
    TaskPatch {
        priority: Some(priority),
        ..TaskPatch::default()
    }
}

fn execute_task_write_op(
    task_repo: &flux_storage::TaskRepository,
    op: TaskWriteOp,
) -> FinishedWrite {
    match op {
        TaskWriteOp::Patch {
            task_id,
            before,
            patch,
            undo_label,
        } => {
            let project_id = before.project_id;
            let assignees_changed = patch.assignees.is_some();
            let result = task_repo.patch_task(task_id, &patch);
            FinishedWrite::Task {
                task_id,
                project_id,
                before,
                undo_label,
                assignees_changed,
                result,
            }
        }
        TaskWriteOp::ToggleChecklist {
            task_id,
            before,
            expected_base_hash,
            expected_base_len,
            byte_range,
            target_checked,
        } => {
            let project_id = before.project_id;
            let result = task_repo.toggle_checklist_range(
                task_id,
                expected_base_hash,
                expected_base_len,
                byte_range,
                target_checked,
            );
            FinishedWrite::Task {
                task_id,
                project_id,
                before,
                undo_label: "勾选清单",
                assignees_changed: false,
                result,
            }
        }
        TaskWriteOp::Stage(job) => {
            let mut job = *job;
            let task_id = job.task_id;
            let project_id = job.project_id;
            let undo_label = job.undo_label();
            let error_message = job.error_message();
            let before = job.before.take().map(Box::new);
            let result = super::stages::execute_stage_write_job(task_repo, job);
            FinishedWrite::Stage {
                task_id,
                project_id,
                undo_label,
                error_message,
                before,
                result,
            }
        }
        TaskWriteOp::BatchFields {
            project_id,
            before,
            after,
            undo_label,
        } => {
            let result = task_repo
                .apply_batch_task_fields(project_id, &after)
                .map(|_| ());
            FinishedWrite::BatchFields {
                project_id,
                before,
                after,
                undo_label,
                result,
            }
        }
    }
}
