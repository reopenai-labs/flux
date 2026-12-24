use std::any::Any;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use flux_core::{
    ProjectId, Task, TaskFieldSlice, TaskId, TaskPatch, TaskPriority, fnv1a_64, normalize_assignees,
};
use gpui::Context;
use tracing::error;

use super::StageWriteJob;
use super::WorkspaceView;
use super::undo::{UndoDirection, UndoOp};

/// RAII guard that marks a background DB write as in-flight and guarantees
/// clearing + condvar wakeup on drop (even if the task unwinds or is cancelled).
pub(super) struct InFlightGuard(Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);

impl InFlightGuard {
    pub(super) fn acquire(signal: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>) -> Self {
        let (lock, _) = &*signal;
        if let Ok(mut guard) = lock.lock() {
            *guard = true;
        }
        Self(signal)
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        if let Ok(mut guard) = lock.lock() {
            *guard = false;
            cvar.notify_all();
        }
    }
}

fn seed_default_stages_optimistic(task: &mut Task) {
    if !task.stages.is_empty() {
        return;
    }
    for (idx, key) in flux_core::StageKey::ALL.into_iter().enumerate() {
        task.stages.push(flux_core::TaskStage {
            id: flux_core::StageId(-(i64::try_from(idx + 1).unwrap_or(1))),
            task_id: task.id,
            stage_key: key,
            sort_order: i64::try_from(idx).unwrap_or(0),
            planned_end: None,
            ready_at: None,
            started_at: None,
            completed_at: None,
            skipped: false,
            blocked: false,
            wait_reason: None,
            note: None,
            assignees: Vec::new(),
        });
    }
}

fn apply_jump_to_optimistic(
    task: &mut Task,
    target_stage_id: flux_core::StageId,
    start_immediately: bool,
    now: i64,
) {
    use flux_core::{StageKey, StageState};
    let current_key = task.current_stage().map(flux_core::TaskStage::order_key);
    let target_info = task
        .stages
        .iter()
        .find(|s| s.id == target_stage_id)
        .map(|s| (s.order_key(), s.stage_key));
    let (Some(cur_key), Some((tgt_key, tgt_stage_key))) = (current_key, target_info) else {
        return;
    };
    for s in &mut task.stages {
        let k = s.order_key();
        if k == cur_key && s.state() == StageState::InProgress {
            s.completed_at = Some(s.started_at.map_or(now, |st| st.max(now)));
        } else if k >= cur_key && k < tgt_key && s.state() != StageState::Done {
            s.skipped = true;
            s.ready_at = None;
            s.started_at = None;
            s.completed_at = None;
            s.wait_reason = None;
        }
    }
    if tgt_stage_key != StageKey::Release
        && let Some(tgt) = task.stages.iter_mut().find(|s| s.id == target_stage_id)
    {
        if start_immediately {
            tgt.started_at = Some(now);
        } else {
            tgt.ready_at = Some(tgt.ready_at.unwrap_or(now));
        }
    }
}

fn apply_rollback_to_optimistic(task: &mut Task, target_stage_id: flux_core::StageId) {
    let Some(tgt_key) = task
        .stages
        .iter()
        .find(|s| s.id == target_stage_id)
        .map(flux_core::TaskStage::order_key)
    else {
        return;
    };
    for s in &mut task.stages {
        if s.id == target_stage_id {
            if s.skipped {
                s.skipped = false;
            } else if s.completed_at.is_some() {
                s.completed_at = None;
            }
        } else if s.order_key() > tgt_key {
            s.skipped = false;
            s.ready_at = None;
            s.started_at = None;
            s.completed_at = None;
            s.wait_reason = None;
        }
    }
}

fn apply_stage_action_optimistic(task: &mut Task, action: &flux_core::StageAction, now: i64) {
    use flux_core::{StageAction, StageKey};
    match *action {
        StageAction::Start { stage_id } => {
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                s.started_at = Some(now);
            }
        }
        StageAction::MarkWaiting { stage_id } => {
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                s.ready_at = Some(now);
            }
        }
        StageAction::ClearWaiting { stage_id } => {
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                s.ready_at = None;
                s.blocked = false;
                s.wait_reason = None;
            }
        }
        StageAction::MarkBlocked {
            stage_id,
            ref reason,
        } => {
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                s.blocked = true;
                if let Some(text) = reason.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                    s.wait_reason = Some(text.to_string());
                }
            }
        }
        StageAction::ClearBlocked { stage_id } => {
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                s.blocked = false;
            }
        }
        StageAction::Complete {
            stage_id,
            ref next_wait_reason,
        } => {
            let mut completed_key = None;
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                let ts = s.started_at.map_or(now, |st| st.max(now));
                s.completed_at = Some(ts);
                completed_key = Some((s.order_key(), ts));
            }
            if let Some((key, ts)) = completed_key
                && let Some(next) = task
                    .stages
                    .iter_mut()
                    .filter(|s| s.order_key() > key && !s.skipped && s.completed_at.is_none())
                    .min_by_key(|s| s.order_key())
                && next.stage_key != StageKey::Release
            {
                next.ready_at = Some(ts);
                next.wait_reason.clone_from(next_wait_reason);
            }
        }
        StageAction::CompleteAndStart {
            stage_id,
            next_stage_id,
        } => {
            let mut ts = now;
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                ts = s.started_at.map_or(now, |st| st.max(now));
                s.completed_at = Some(ts);
            }
            if let Some(next) = task.stages.iter_mut().find(|s| s.id == next_stage_id) {
                next.ready_at = Some(ts);
                next.started_at = Some(ts);
                next.wait_reason = None;
            }
        }
        StageAction::JumpTo {
            target_stage_id,
            start_immediately,
        } => apply_jump_to_optimistic(task, target_stage_id, start_immediately, now),
        StageAction::ResetStage { stage_id } => {
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                s.started_at = None;
            }
        }
        StageAction::RollbackTo { target_stage_id } => {
            apply_rollback_to_optimistic(task, target_stage_id);
        }
        StageAction::Delete { stage_id } => {
            if let Some(s) = task.stages.iter_mut().find(|s| s.id == stage_id) {
                s.skipped = true;
                s.ready_at = None;
                s.started_at = None;
                s.completed_at = None;
                s.wait_reason = None;
            }
        }
    }
}

type CustomWriteJob = Box<dyn FnOnce() -> Box<dyn Any + Send> + Send>;
type CustomWriteDone =
    Box<dyn FnOnce(&mut WorkspaceView, Box<dyn Any + Send>, &mut Context<'_, WorkspaceView>)>;

/// One serialized workspace write executed by the unified FIFO write queue.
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
    /// Generic serialized workspace write (creates, deletes, groups, releases, members, calendar, projects).
    Custom {
        project_id: Option<ProjectId>,
        job: CustomWriteJob,
        on_done: CustomWriteDone,
    },
    /// Undo/Redo barrier queued at the tail of the FIFO queue so it waits for
    /// all prior writes to commit before executing.
    UndoBarrier {
        project_id: ProjectId,
        direction: UndoDirection,
        project_switch_epoch: u64,
    },
}

impl TaskWriteOp {
    pub(crate) fn project_id(&self) -> Option<ProjectId> {
        match self {
            Self::Patch { before, .. } | Self::ToggleChecklist { before, .. } => {
                Some(before.project_id)
            }
            Self::Stage(job) => Some(job.project_id),
            Self::BatchFields { project_id, .. } | Self::UndoBarrier { project_id, .. } => {
                Some(*project_id)
            }
            Self::Custom { project_id, .. } => *project_id,
        }
    }

    fn is_stage_for(&self, task_id: TaskId) -> bool {
        matches!(self, Self::Stage(job) if job.task_id == task_id)
    }
}

/// Removes or trims queued task writes targeting `task_ids`.
///
/// For `BatchFields`, only the specified `task_ids` are pruned from `before`/`after`
/// so healthy sibling tasks in the same batch still commit (`r6-P1-2`); the entry is
/// dropped only when `after` becomes empty.
pub(crate) fn prune_task_write_queue(
    queue: &mut VecDeque<TaskWriteOp>,
    task_ids: &[TaskId],
) -> usize {
    if task_ids.is_empty() {
        return 0;
    }
    let mut dropped = 0_usize;
    let mut next_queue = VecDeque::with_capacity(queue.len());
    while let Some(mut op) = queue.pop_front() {
        match &mut op {
            TaskWriteOp::Patch { task_id, .. } | TaskWriteOp::ToggleChecklist { task_id, .. } => {
                if task_ids.contains(task_id) {
                    dropped += 1;
                    continue;
                }
            }
            TaskWriteOp::Stage(job) => {
                if task_ids.contains(&job.task_id) {
                    dropped += 1;
                    continue;
                }
            }
            TaskWriteOp::BatchFields { before, after, .. } => {
                let original_len = after.len();
                before.retain(|slice| !task_ids.contains(&slice.task_id));
                after.retain(|slice| !task_ids.contains(&slice.task_id));
                if after.len() < original_len && after.is_empty() {
                    dropped += 1;
                    continue;
                }
            }
            TaskWriteOp::Custom { .. } | TaskWriteOp::UndoBarrier { .. } => {}
        }
        next_queue.push_back(op);
    }
    *queue = next_queue;
    dropped
}

enum BackgroundTaskWriteOp {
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
    fn into_background_op(self) -> Option<BackgroundTaskWriteOp> {
        match self {
            Self::Patch {
                task_id,
                before,
                patch,
                undo_label,
            } => Some(BackgroundTaskWriteOp::Patch {
                task_id,
                before,
                patch,
                undo_label,
            }),
            Self::ToggleChecklist {
                task_id,
                before,
                expected_base_hash,
                expected_base_len,
                byte_range,
                target_checked,
            } => Some(BackgroundTaskWriteOp::ToggleChecklist {
                task_id,
                before,
                expected_base_hash,
                expected_base_len,
                byte_range,
                target_checked,
            }),
            Self::Stage(job) => Some(BackgroundTaskWriteOp::Stage(job)),
            Self::BatchFields {
                project_id,
                before,
                after,
                undo_label,
            } => Some(BackgroundTaskWriteOp::BatchFields {
                project_id,
                before,
                after,
                undo_label,
            }),
            Self::Custom { .. } | Self::UndoBarrier { .. } => None,
        }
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

    /// Enqueues a generic workspace write onto the unified FIFO write queue.
    ///
    /// Executes `job` on the background executor in strict FIFO order with all
    /// other workspace writes and Undo/Redo barriers, then invokes `on_done` on
    /// the UI thread with the result.
    pub(crate) fn enqueue_workspace_write<R, Job, Done>(
        &mut self,
        project_id: Option<ProjectId>,
        job: Job,
        on_done: Done,
        cx: &mut Context<'_, Self>,
    ) where
        R: Send + 'static,
        Job: FnOnce() -> R + Send + 'static,
        Done: FnOnce(&mut Self, R, &mut Context<'_, Self>) + 'static,
    {
        self.task_write_queue.push_back(TaskWriteOp::Custom {
            project_id,
            job: Box::new(move || Box::new(job()) as Box<dyn Any + Send>),
            on_done: Box::new(move |this, boxed, cx| {
                if let Ok(result) = boxed.downcast::<R>() {
                    on_done(this, *result, cx);
                }
            }),
        });
        self.pump_write_queue(cx);
    }

    /// Enqueues an Undo/Redo barrier at the tail of the unified FIFO write queue.
    pub(crate) fn enqueue_undo_barrier(
        &mut self,
        project_id: ProjectId,
        direction: UndoDirection,
        cx: &mut Context<'_, Self>,
    ) {
        self.task_write_queue.push_back(TaskWriteOp::UndoBarrier {
            project_id,
            direction,
            project_switch_epoch: self.project_switch_epoch,
        });
        self.pump_write_queue(cx);
    }

    /// Synchronously drains any in-flight and queued DB writes before app quit / window close.
    pub(crate) fn drain_write_queue_sync(&mut self) {
        let (lock, cvar) = &*self.write_in_flight_signal;
        if let Ok(guard) = lock.lock()
            && *guard
        {
            match cvar.wait_timeout_while(guard, Duration::from_secs(2), |busy| *busy) {
                Ok((_, timeout_res)) if timeout_res.timed_out() => {
                    tracing::warn!(
                        pending_ops = self.task_write_queue.len(),
                        "timed out waiting for in-flight DB write during shutdown; skipping queued writes to preserve FIFO order"
                    );
                    return;
                }
                Err(_) => {
                    tracing::warn!("write_in_flight_signal mutex poisoned during shutdown");
                    return;
                }
                Ok(_) => {}
            }
        }
        let task_repo = self.task_repo.clone();
        while let Some(op) = self.task_write_queue.pop_front() {
            match op {
                TaskWriteOp::Custom { job, .. } => {
                    let _ = job();
                }
                TaskWriteOp::UndoBarrier { .. } => {}
                other => {
                    if let Some(bg_op) = other.into_background_op() {
                        let _ = execute_task_write_op(&task_repo, bg_op);
                    }
                }
            }
        }
    }

    pub(crate) fn pump_write_queue(&mut self, cx: &mut Context<'_, Self>) {
        if self.task_write_in_flight {
            return;
        }
        while let Some(op) = self.task_write_queue.pop_front() {
            match op {
                TaskWriteOp::UndoBarrier {
                    project_id,
                    direction,
                    project_switch_epoch,
                } => {
                    if self.selected_project_id != Some(project_id)
                        || self.project_switch_epoch != project_switch_epoch
                        || !self.can_handle_undo_redo()
                    {
                        continue;
                    }
                    if self.start_queued_undo_redo(project_id, direction, cx) {
                        return;
                    }
                }
                TaskWriteOp::Custom {
                    project_id,
                    job,
                    on_done,
                } => {
                    self.task_write_in_flight = true;
                    self.task_write_in_flight_project = project_id;
                    let guard = InFlightGuard::acquire(Arc::clone(&self.write_in_flight_signal));
                    cx.spawn(async move |this, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async move {
                                let _guard = guard;
                                job()
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.task_write_in_flight = false;
                            this.task_write_in_flight_project = None;
                            on_done(this, result, cx);
                            this.pump_write_queue(cx);
                            cx.notify();
                        });
                    })
                    .detach();
                    return;
                }
                other => {
                    let project_id = other.project_id();
                    let Some(bg_op) = other.into_background_op() else {
                        continue;
                    };
                    self.task_write_in_flight = true;
                    self.task_write_in_flight_project = project_id;
                    let task_repo = self.task_repo.clone();
                    let guard = InFlightGuard::acquire(Arc::clone(&self.write_in_flight_signal));
                    cx.spawn(async move |this, cx| {
                        let finished = cx
                            .background_executor()
                            .spawn(async move {
                                let _guard = guard;
                                execute_task_write_op(&task_repo, bg_op)
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.task_write_in_flight = false;
                            this.task_write_in_flight_project = None;
                            this.finish_write(finished, cx);
                            this.pump_write_queue(cx);
                            cx.notify();
                        });
                    })
                    .detach();
                    return;
                }
            }
        }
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
                        let surviving_ids: std::collections::HashSet<TaskId> = after
                            .iter()
                            .map(|slice| slice.task_id)
                            .filter(|task_id| {
                                !self.deleting_task_ids.contains(task_id)
                                    && self.tasks.iter().any(|t| t.id == *task_id)
                            })
                            .collect();
                        let surviving_before: Vec<_> = before
                            .into_iter()
                            .filter(|s| surviving_ids.contains(&s.task_id))
                            .collect();
                        let surviving_after: Vec<_> = after
                            .into_iter()
                            .filter(|s| surviving_ids.contains(&s.task_id))
                            .collect();
                        if !surviving_before.is_empty() && surviving_before != surviving_after {
                            self.push_undo(
                                undo_label,
                                UndoOp::BatchTaskFields {
                                    before: surviving_before,
                                    after: surviving_after,
                                },
                            );
                        }
                        self.status_message = None;
                        self.refresh_project_members_for(project_id, cx);
                        self.trigger_inspector_save_feedback(cx);
                    }
                    Err(err) => {
                        error!(error = %err, "failed to apply batch task changes");
                        let failed_ids: Vec<TaskId> = after.iter().map(|s| s.task_id).collect();
                        self.prune_pending_task_ops(&failed_ids);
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
    pub(crate) fn reapply_pending_task_ops(&self, mut task: Task) -> Task {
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
                    super::StageWriteKind::Initialize => {
                        seed_default_stages_optimistic(&mut task);
                    }
                    super::StageWriteKind::Action(action) => {
                        apply_stage_action_optimistic(&mut task, action, job.now);
                    }
                },
                TaskWriteOp::Patch { .. }
                | TaskWriteOp::ToggleChecklist { .. }
                | TaskWriteOp::Stage(_)
                | TaskWriteOp::Custom { .. }
                | TaskWriteOp::UndoBarrier { .. } => {}
            }
        }
        task
    }

    pub(crate) fn prune_pending_task_ops(&mut self, task_ids: &[TaskId]) -> usize {
        let dropped = prune_task_write_queue(&mut self.task_write_queue, task_ids);
        for id in task_ids {
            self.pending_stage_tasks.remove(id);
        }
        dropped
    }

    fn drop_pending_task_ops(&mut self, task_id: TaskId) -> usize {
        self.prune_pending_task_ops(&[task_id])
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
    op: BackgroundTaskWriteOp,
) -> FinishedWrite {
    match op {
        BackgroundTaskWriteOp::Patch {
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
        BackgroundTaskWriteOp::ToggleChecklist {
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
        BackgroundTaskWriteOp::Stage(job) => {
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
        BackgroundTaskWriteOp::BatchFields {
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

#[cfg(test)]
mod tests {
    use super::*;
    use flux_core::{CivilDate, TaskSchedule};

    fn sample_slice(id: i64) -> TaskFieldSlice {
        TaskFieldSlice {
            task_id: TaskId(id),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            schedule: TaskSchedule::Scheduled {
                start_date: CivilDate::new(2026, 5, 1).unwrap_or_else(CivilDate::today),
                end_date: CivilDate::new(2026, 5, 5).unwrap_or_else(CivilDate::today),
            },
            stage_planned_ends: Vec::new(),
        }
    }

    #[test]
    fn prune_queue_isolates_failed_task_from_batch_fields_siblings() {
        let mut queue = VecDeque::new();
        queue.push_back(TaskWriteOp::BatchFields {
            project_id: ProjectId(1),
            before: vec![sample_slice(10), sample_slice(20), sample_slice(30)],
            after: vec![sample_slice(10), sample_slice(20), sample_slice(30)],
            undo_label: "批量修改",
        });
        queue.push_back(TaskWriteOp::UndoBarrier {
            project_id: ProjectId(1),
            direction: UndoDirection::Undo,
            project_switch_epoch: 0,
        });

        // Removing task 20 trims it from BatchFields without dropping tasks 10 & 30 or UndoBarrier.
        let dropped = prune_task_write_queue(&mut queue, &[TaskId(20)]);
        assert_eq!(dropped, 0);
        assert_eq!(queue.len(), 2);
        match &queue[0] {
            TaskWriteOp::BatchFields { before, after, .. } => {
                let ids: Vec<TaskId> = after.iter().map(|s| s.task_id).collect();
                assert_eq!(ids, vec![TaskId(10), TaskId(30)]);
                assert_eq!(before.len(), 2);
            }
            _ => panic!("expected BatchFields at queue front"),
        }

        // Removing the remaining tasks 10 and 30 drops the now-empty BatchFields entry,
        // leaving UndoBarrier intact in FIFO order.
        let dropped_all = prune_task_write_queue(&mut queue, &[TaskId(10), TaskId(30)]);
        assert_eq!(dropped_all, 1);
        assert_eq!(queue.len(), 1);
        assert!(matches!(queue[0], TaskWriteOp::UndoBarrier { .. }));
    }
}
