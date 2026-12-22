use super::WorkspaceView;
use flux_core::{ProjectId, Task, TaskFieldSlice, TaskGroup, TaskGroupId, TaskId, WorkdayOverride};
use flux_storage::{CalendarRepository, StorageError, TaskOrderSlot, TaskRepository};
use gpui::{Context, SharedString};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tracing::error;

/// RAII guard for in-flight background data writes that block undo/redo.
pub(crate) struct DataWriteGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for DataWriteGuard {
    fn drop(&mut self) {
        let _ = self
            .counter
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                Some(v.saturating_sub(1))
            });
    }
}

const UNDO_STACK_LIMIT: usize = 10;

/// Full group list plus task membership/order slots used to restore organization state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectOrganizationSnapshot {
    pub(crate) groups: Vec<TaskGroup>,
    pub(crate) slots: Vec<TaskOrderSlot>,
}

#[derive(Clone)]
pub(crate) enum UndoOp {
    TaskSnapshot {
        before: Box<Task>,
        after: Box<Task>,
    },
    CreateTask {
        snapshot: Box<Task>,
    },
    DeleteTasks {
        tasks: Vec<Task>,
        groups: Vec<TaskGroup>,
        slots: Vec<TaskOrderSlot>,
        overrides: Vec<WorkdayOverride>,
    },
    Organization {
        before: Box<ProjectOrganizationSnapshot>,
        after: Box<ProjectOrganizationSnapshot>,
    },
    GroupMeta {
        group_id: TaskGroupId,
        before_name: String,
        after_name: String,
        before_color: u32,
        after_color: u32,
    },
    AddWorkdayOverride {
        item: WorkdayOverride,
    },
    DeleteWorkdayOverride {
        item: WorkdayOverride,
    },
    BatchTaskFields {
        before: Vec<TaskFieldSlice>,
        after: Vec<TaskFieldSlice>,
    },
}

pub(super) struct UndoEntry {
    pub(super) label: &'static str,
    pub(super) op: UndoOp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UndoDirection {
    Undo,
    Redo,
}

impl UndoDirection {
    const fn past_tense(self) -> &'static str {
        match self {
            Self::Undo => "撤销",
            Self::Redo => "重做",
        }
    }
}

pub(super) struct UndoStack {
    project_id: Option<ProjectId>,
    undo: VecDeque<UndoEntry>,
    redo: VecDeque<UndoEntry>,
    in_flight_token: Option<u64>,
    next_op_token: u64,
    generation: u64,
}

impl UndoStack {
    pub(super) fn new() -> Self {
        Self {
            project_id: None,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            in_flight_token: None,
            next_op_token: 0,
            generation: 0,
        }
    }

    pub(super) fn reset_for_project(&mut self, project_id: Option<ProjectId>) {
        if self.project_id == project_id {
            return;
        }
        self.project_id = project_id;
        self.generation = self.generation.wrapping_add(1);
        self.undo.clear();
        self.redo.clear();
        // Do NOT clear `in_flight_token` here: the physical SQLite undo transaction
        // may still be running on a background thread and will release it idempotently
        // via `release_in_flight(token)` once it finishes.
    }

    pub(crate) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.undo.clear();
        self.redo.clear();
    }

    pub(super) fn push(&mut self, entry: UndoEntry) {
        if self.undo.len() >= UNDO_STACK_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(entry);
        self.redo.clear();
    }

    fn begin(&mut self, direction: UndoDirection) -> Option<(u64, UndoEntry)> {
        if self.in_flight_token.is_some() {
            return None;
        }
        let entry = match direction {
            UndoDirection::Undo => self.undo.pop_back()?,
            UndoDirection::Redo => self.redo.pop_back()?,
        };
        self.next_op_token = self.next_op_token.wrapping_add(1);
        let token = self.next_op_token;
        self.in_flight_token = Some(token);
        Some((token, entry))
    }

    pub(super) fn release_in_flight(&mut self, token: u64) {
        if self.in_flight_token == Some(token) {
            self.in_flight_token = None;
        }
    }

    fn finish_success(&mut self, token: u64, direction: UndoDirection, entry: UndoEntry) {
        let target = match direction {
            UndoDirection::Undo => &mut self.redo,
            UndoDirection::Redo => &mut self.undo,
        };
        if target.len() >= UNDO_STACK_LIMIT {
            target.pop_front();
        }
        target.push_back(entry);
        self.release_in_flight(token);
    }

    fn finish_failure(&mut self, token: u64, direction: UndoDirection, entry: UndoEntry) {
        let target = match direction {
            UndoDirection::Undo => &mut self.undo,
            UndoDirection::Redo => &mut self.redo,
        };
        target.push_back(entry);
        self.release_in_flight(token);
    }

    const fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) const fn is_in_flight(&self) -> bool {
        self.in_flight_token.is_some()
    }
}

pub(super) enum UndoDataUpdate {
    Full {
        tasks: Vec<Task>,
        groups: Vec<TaskGroup>,
    },
    SingleTask(Box<Task>),
    GroupMeta {
        group_id: TaskGroupId,
        name: String,
        color_hex: u32,
    },
}

pub(super) struct UndoExecutionResult {
    pub(super) update: Option<UndoDataUpdate>,
    pub(super) reload_calendar: bool,
    pub(super) focus_task: Option<TaskId>,
    pub(super) release_fallback_used: bool,
}

pub(super) struct DeleteUndoSnapshot {
    pub(super) tasks: Vec<Task>,
    pub(super) groups: Vec<TaskGroup>,
    pub(super) slots: Vec<TaskOrderSlot>,
    pub(super) overrides: Vec<WorkdayOverride>,
}

impl WorkspaceView {
    /// Acquires permission for a normal (non-undo) async data write.
    /// Acquires an RAII guard for a background data write.
    ///
    /// Refused while an undo/redo transaction is in flight so the two cannot
    /// race on SQLite. Automatically releases when dropped (including on task
    /// cancellation or early return).
    pub(crate) fn acquire_data_write_token(&self) -> Option<DataWriteGuard> {
        if self.undo_stack.is_in_flight() {
            return None;
        }
        self.pending_data_writes.fetch_add(1, Ordering::SeqCst);
        Some(DataWriteGuard {
            counter: Arc::clone(&self.pending_data_writes),
        })
    }

    pub(crate) fn is_undo_in_flight(&self) -> bool {
        self.undo_stack.is_in_flight()
    }

    pub(crate) fn clear_undo_stack(&mut self) {
        self.undo_stack.clear();
    }

    pub(super) fn capture_delete_undo_snapshot(&self, task_ids: &[TaskId]) -> DeleteUndoSnapshot {
        DeleteUndoSnapshot {
            tasks: self
                .tasks
                .iter()
                .filter(|task| task_ids.contains(&task.id))
                .cloned()
                .collect(),
            groups: self.task_groups.clone(),
            slots: self
                .tasks
                .iter()
                .map(|task| TaskOrderSlot {
                    task_id: task.id,
                    group_id: task.group_id,
                    sort_order: task.sort_order,
                })
                .collect(),
            overrides: self
                .calendar_overrides
                .iter()
                .filter(|item| {
                    item.task_id
                        .is_some_and(|task_id| task_ids.contains(&task_id))
                })
                .cloned()
                .collect(),
        }
    }

    pub(super) fn capture_organization_snapshot(&self) -> ProjectOrganizationSnapshot {
        ProjectOrganizationSnapshot {
            groups: self.task_groups.clone(),
            slots: self
                .tasks
                .iter()
                .map(|task| TaskOrderSlot {
                    task_id: task.id,
                    group_id: task.group_id,
                    sort_order: task.sort_order,
                })
                .collect(),
        }
    }

    pub(crate) fn push_undo(&mut self, label: &'static str, op: UndoOp) {
        self.undo_stack.push(UndoEntry { label, op });
    }

    pub(super) fn push_organization_undo(
        &mut self,
        label: &'static str,
        mut before: ProjectOrganizationSnapshot,
    ) {
        let mut after = self.capture_organization_snapshot();
        if before == after {
            return;
        }
        retain_changed_organization_slots(&mut before, &mut after);
        self.push_undo(
            label,
            UndoOp::Organization {
                before: Box::new(before),
                after: Box::new(after),
            },
        );
    }

    pub(crate) fn handle_undo(&mut self, cx: &mut Context<'_, Self>) {
        self.run_undo_redo(UndoDirection::Undo, cx);
    }

    pub(crate) fn handle_redo(&mut self, cx: &mut Context<'_, Self>) {
        self.run_undo_redo(UndoDirection::Redo, cx);
    }

    fn can_handle_undo_redo(&self) -> bool {
        let Some(project_id) = self.selected_project_id else {
            return false;
        };
        let has_pending_stage_for_project = self
            .tasks
            .iter()
            .any(|task| self.pending_stage_tasks.contains(&task.id));
        let has_queued_write_for_project = self
            .task_write_queue
            .iter()
            .any(|op| op.project_id() == project_id);
        let has_in_flight_write_for_project = self.task_write_in_flight_project == Some(project_id);
        !self.settings_open
            && self.confirm_dialog().is_none()
            && self.project_form().is_none()
            && self.active_cell_edit().is_none()
            && self.group_name_edit().is_none()
            && self.duplicate_prompt().is_none()
            && self.stage_editor().is_none()
            && self.stage_wait_editor().is_none()
            && self.stage_popover_state.confirm.is_none()
            && self.stage_popover_state.inline_reason.is_none()
            && self.assignee_picker.is_none()
            && self.release_picker.is_none()
            && self.timeline_release_editor.is_none()
            && self.publish_release_dialog.is_none()
            && self.active_date_picker().is_none()
            && self.markdown_edit.is_none()
            && !self.inspector_adding_member
            && !self.inspector_adding_release
            && !self.inspector_adding_link
            && self.inspector_link_edit_index.is_none()
            && self.inspector_release_rename.is_none()
            && self.inspector_release_notes_edit.is_none()
            && self.inspector_member_rename.is_none()
            && self.active_drag.is_none()
            && !has_pending_stage_for_project
            && !has_queued_write_for_project
            && !has_in_flight_write_for_project
            && self.pending_data_writes.load(Ordering::SeqCst) == 0
            && !self.undo_stack.is_in_flight()
    }

    fn run_undo_redo(&mut self, direction: UndoDirection, cx: &mut Context<'_, Self>) {
        if !self.can_handle_undo_redo() {
            return;
        }
        let Some(project_id) = self.selected_project_id else {
            return;
        };
        let generation = self.undo_stack.generation();
        let Some((op_token, entry)) = self.undo_stack.begin(direction) else {
            return;
        };
        let epoch = self.next_tasks_epoch();
        self.clear_all_popovers();
        self.status_message = None;
        let task_repo = self.task_repo.clone();
        let calendar_repo = self.calendar_repo.clone();
        cx.spawn(async move |this, cx| {
            let (entry, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = execute_undo_op(
                        &task_repo,
                        &calendar_repo,
                        project_id,
                        &entry.op,
                        direction,
                    );
                    (entry, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.finish_undo_redo(
                    direction, op_token, generation, epoch, project_id, entry, result, cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_undo_redo(
        &mut self,
        direction: UndoDirection,
        op_token: u64,
        generation: u64,
        epoch: u64,
        project_id: ProjectId,
        entry: UndoEntry,
        result: Result<UndoExecutionResult, StorageError>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.undo_stack.generation() != generation
            || self.selected_project_id != Some(project_id)
        {
            self.undo_stack.release_in_flight(op_token);
            return;
        }
        if self.tasks_epoch != epoch {
            if result.is_ok() {
                self.undo_stack.finish_success(op_token, direction, entry);
                self.resync_tasks_preserving_view(project_id, cx);
            } else {
                self.undo_stack.finish_failure(op_token, direction, entry);
            }
            return;
        }
        let label = entry.label;
        match result {
            Ok(outcome) => {
                self.undo_stack.finish_success(op_token, direction, entry);
                match outcome.update {
                    Some(UndoDataUpdate::Full { tasks, groups }) => {
                        self.task_groups = groups;
                        self.apply_tasks_and_adapt_timeline(tasks);
                        self.retain_valid_selection();
                    }
                    Some(UndoDataUpdate::SingleTask(task)) => {
                        let task = *task;
                        if self.tasks.iter().any(|existing| existing.id == task.id) {
                            self.apply_task_update_and_adapt_timeline(task);
                        } else {
                            self.reload_tasks_for(project_id, cx);
                        }
                        self.retain_valid_selection();
                    }
                    Some(UndoDataUpdate::GroupMeta {
                        group_id,
                        name,
                        color_hex,
                    }) => {
                        if let Some(group) = self
                            .task_groups
                            .iter_mut()
                            .find(|group| group.id == group_id)
                        {
                            group.name = name;
                            group.color_hex = color_hex;
                        }
                        self.bump_filter_version();
                        self.bump_tasks_version();
                    }
                    None => {}
                }
                if let Some(task_id) = outcome.focus_task
                    && self.tasks.iter().any(|task| task.id == task_id)
                {
                    self.selected_group_id = None;
                    self.selected_task_id = Some(task_id);
                    self.selected_task_ids = vec![task_id];
                }
                self.sync_inspector_inputs(cx);
                if outcome.reload_calendar {
                    self.reload_calendar(cx);
                }
                self.status_message = if outcome.release_fallback_used {
                    Some("原里程碑已删除，已恢复为未关联".into())
                } else {
                    None
                };
                self.show_undo_notice(format!("已{}：{label}", direction.past_tense()), cx);
            }
            Err(err) => {
                error!(error = %err, "failed to apply undo/redo");
                self.undo_stack.finish_failure(op_token, direction, entry);
                self.status_message = Some(format!("{}失败，请重试", direction.past_tense()));
            }
        }
        cx.notify();
    }

    fn retain_valid_selection(&mut self) {
        self.selected_task_ids
            .retain(|id| self.tasks.iter().any(|task| task.id == *id));
        if self
            .selected_task_id
            .is_some_and(|id| !self.tasks.iter().any(|task| task.id == id))
        {
            self.selected_task_id = self.selected_task_ids.last().copied();
        }
        if self.selected_task_id.is_none() && !self.selected_task_ids.is_empty() {
            self.selected_task_id = self.selected_task_ids.last().copied();
        }
        if self
            .selected_group_id
            .is_some_and(|id| !self.task_groups.iter().any(|group| group.id == id))
        {
            self.selected_group_id = None;
        }
    }

    fn show_undo_notice(&mut self, message: impl Into<SharedString>, cx: &mut Context<'_, Self>) {
        self.undo_notice_token = self.undo_notice_token.wrapping_add(1);
        let token = self.undo_notice_token;
        self.undo_notice = Some(message.into());
        self.undo_notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.undo_notice_token == token {
                    this.undo_notice = None;
                    cx.notify();
                }
            });
        }));
    }
}

fn load_project_tasks(
    task_repo: &TaskRepository,
    project_id: ProjectId,
) -> Result<(Vec<Task>, Vec<TaskGroup>), StorageError> {
    Ok((
        task_repo.list_by_project(project_id)?,
        task_repo.list_groups_by_project(project_id)?,
    ))
}

/// Shrinks both snapshots' task slots to only the tasks whose group membership
/// or sort order actually differs, so undoing an organization step updates a
/// handful of rows instead of every task in the project.
fn retain_changed_organization_slots(
    before: &mut ProjectOrganizationSnapshot,
    after: &mut ProjectOrganizationSnapshot,
) {
    let changed: HashSet<TaskId> = {
        let before_slots: HashMap<TaskId, &TaskOrderSlot> = before
            .slots
            .iter()
            .map(|slot| (slot.task_id, slot))
            .collect();
        let after_slots: HashMap<TaskId, &TaskOrderSlot> = after
            .slots
            .iter()
            .map(|slot| (slot.task_id, slot))
            .collect();
        before_slots
            .iter()
            .filter_map(|(task_id, slot)| {
                (after_slots.get(task_id).copied() != Some(*slot)).then_some(*task_id)
            })
            .chain(
                after_slots
                    .keys()
                    .filter(|task_id| !before_slots.contains_key(task_id))
                    .copied(),
            )
            .collect()
    };
    before.slots.retain(|slot| changed.contains(&slot.task_id));
    after.slots.retain(|slot| changed.contains(&slot.task_id));
}

fn task_result(
    task_repo: &TaskRepository,
    project_id: ProjectId,
    focus_task: Option<TaskId>,
    release_fallback_used: bool,
) -> Result<UndoExecutionResult, StorageError> {
    let (tasks, groups) = load_project_tasks(task_repo, project_id)?;
    Ok(UndoExecutionResult {
        update: Some(UndoDataUpdate::Full { tasks, groups }),
        reload_calendar: false,
        focus_task,
        release_fallback_used,
    })
}

fn calendar_result() -> UndoExecutionResult {
    UndoExecutionResult {
        update: None,
        reload_calendar: true,
        focus_task: None,
        release_fallback_used: false,
    }
}

fn execute_delete_tasks_undo(
    task_repo: &TaskRepository,
    project_id: ProjectId,
    deleted: &[Task],
    groups: &[TaskGroup],
    slots: &[TaskOrderSlot],
    overrides: &[WorkdayOverride],
    is_undo: bool,
) -> Result<UndoExecutionResult, StorageError> {
    let fell_back = if is_undo {
        task_repo.restore_deleted_tasks(project_id, deleted, groups, slots, overrides)?
    } else {
        let ids: Vec<TaskId> = deleted.iter().map(|task| task.id).collect();
        task_repo.delete_many(&ids)?;
        false
    };
    let (tasks, groups) = load_project_tasks(task_repo, project_id)?;
    Ok(UndoExecutionResult {
        update: Some(UndoDataUpdate::Full { tasks, groups }),
        reload_calendar: true,
        focus_task: deleted.first().map(|task| task.id),
        release_fallback_used: fell_back,
    })
}

fn execute_undo_op(
    task_repo: &TaskRepository,
    calendar_repo: &CalendarRepository,
    project_id: ProjectId,
    op: &UndoOp,
    direction: UndoDirection,
) -> Result<UndoExecutionResult, StorageError> {
    let is_undo = direction == UndoDirection::Undo;
    match op {
        UndoOp::TaskSnapshot { before, after } => {
            let snapshot = if is_undo { before } else { after };
            let fell_back = task_repo.restore_task_snapshot(snapshot)?;
            let mut restored = (**snapshot).clone();
            if fell_back {
                restored.release_id = None;
            }
            Ok(UndoExecutionResult {
                update: Some(UndoDataUpdate::SingleTask(Box::new(restored))),
                reload_calendar: false,
                focus_task: Some(snapshot.id),
                release_fallback_used: fell_back,
            })
        }
        UndoOp::CreateTask { snapshot } => {
            let fell_back = if is_undo {
                task_repo.delete_many(&[snapshot.id])?;
                false
            } else {
                task_repo.restore_task_snapshot(snapshot)?
            };
            task_result(task_repo, project_id, Some(snapshot.id), fell_back)
        }
        UndoOp::DeleteTasks {
            tasks: deleted,
            groups,
            slots,
            overrides,
        } => execute_delete_tasks_undo(
            task_repo, project_id, deleted, groups, slots, overrides, is_undo,
        ),
        UndoOp::Organization { before, after } => {
            let snapshot = if is_undo { before } else { after };
            task_repo.restore_project_organization(
                project_id,
                &snapshot.groups,
                &snapshot.slots,
            )?;
            task_result(task_repo, project_id, None, false)
        }
        UndoOp::GroupMeta {
            group_id,
            before_name,
            after_name,
            before_color,
            after_color,
        } => {
            let (name, color) = if is_undo {
                (before_name, *before_color)
            } else {
                (after_name, *after_color)
            };
            task_repo.restore_group_meta(*group_id, name, color)?;
            Ok(UndoExecutionResult {
                update: Some(UndoDataUpdate::GroupMeta {
                    group_id: *group_id,
                    name: name.clone(),
                    color_hex: color,
                }),
                reload_calendar: false,
                focus_task: None,
                release_fallback_used: false,
            })
        }
        UndoOp::AddWorkdayOverride { item } => {
            if is_undo {
                calendar_repo.delete_override(item.id)?;
            } else {
                calendar_repo.restore_override(item)?;
            }
            Ok(calendar_result())
        }
        UndoOp::DeleteWorkdayOverride { item } => {
            if is_undo {
                calendar_repo.restore_override(item)?;
            } else {
                calendar_repo.delete_override(item.id)?;
            }
            Ok(calendar_result())
        }
        UndoOp::BatchTaskFields { before, after } => {
            let slices = if is_undo { before } else { after };
            let fell_back = task_repo.restore_batch_task_fields(project_id, slices)?;
            task_result(task_repo, project_id, None, fell_back)
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{UNDO_STACK_LIMIT, UndoDirection, UndoEntry, UndoOp, UndoStack};
    use flux_core::{Task, TaskId, TaskPriority, TaskStatus};

    fn task(id: i64) -> Task {
        Task {
            id: TaskId(id),
            project_id: flux_core::ProjectId(1),
            title: format!("任务 {id}"),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            completed_at: None,
            start_date: flux_core::CivilDate::from_epoch_days(20_000),
            end_date: flux_core::CivilDate::from_epoch_days(20_003),
            status: TaskStatus::Pending,
            sort_order: id,
            group_id: None,
            stages: Vec::new(),
            milestones: Vec::new(),
            description: String::new(),
            links: Vec::new(),
            links_raw_corrupted: None,
        }
    }

    fn entry(id: i64) -> UndoEntry {
        UndoEntry {
            label: "测试操作",
            op: UndoOp::CreateTask {
                snapshot: Box::new(task(id)),
            },
        }
    }

    #[test]
    fn stack_caps_at_limit_and_evicts_oldest() {
        let mut stack = UndoStack::new();
        stack.reset_for_project(Some(flux_core::ProjectId(1)));
        for id in 0..(i64::try_from(UNDO_STACK_LIMIT).unwrap_or(10) + 2) {
            stack.push(entry(id));
        }
        let len = stack.undo.len();
        assert_eq!(len, UNDO_STACK_LIMIT);
        assert_eq!(
            stack.undo.front().map(|e| match &e.op {
                UndoOp::CreateTask { snapshot } => snapshot.id,
                _ => TaskId(-1),
            }),
            Some(TaskId(2))
        );
        assert_eq!(
            stack.undo.back().map(|e| match &e.op {
                UndoOp::CreateTask { snapshot } => snapshot.id,
                _ => TaskId(-1),
            }),
            Some(TaskId(11))
        );
    }

    #[test]
    fn new_write_clears_redo_and_failed_undo_restores_entry() {
        let mut stack = UndoStack::new();
        stack.reset_for_project(Some(flux_core::ProjectId(1)));
        stack.push(entry(1));
        stack.push(entry(2));
        let (tok, popped) = stack.begin(UndoDirection::Undo).expect("undo entry");
        stack.finish_success(tok, UndoDirection::Undo, popped);
        assert_eq!(stack.undo.len(), 1);
        assert_eq!(stack.redo.len(), 1);

        // A new write clears the redo stack.
        stack.push(entry(3));
        assert!(stack.redo.is_empty());

        // A failed undo puts the entry back on top of the undo stack.
        let (tok, popped) = stack.begin(UndoDirection::Undo).expect("undo entry");
        stack.finish_failure(tok, UndoDirection::Undo, popped);
        assert_eq!(stack.undo.len(), 2);
        assert!(stack.redo.is_empty());

        // Redo works after a successful undo.
        let (tok, popped) = stack.begin(UndoDirection::Undo).expect("undo entry");
        stack.finish_success(tok, UndoDirection::Undo, popped);
        let (tok, redo_entry) = stack.begin(UndoDirection::Redo).expect("redo entry");
        stack.finish_success(tok, UndoDirection::Redo, redo_entry);
        assert_eq!(stack.undo.len(), 2);
        assert!(stack.redo.is_empty());
    }

    #[test]
    fn switching_project_or_clearing_releases_in_flight_on_stale_completion() {
        let mut stack = UndoStack::new();
        stack.reset_for_project(Some(flux_core::ProjectId(1)));
        stack.push(entry(1));
        let (tok1, _entry1) = stack.begin(UndoDirection::Undo).expect("undo entry");
        assert!(stack.is_in_flight());
        assert!(stack.begin(UndoDirection::Undo).is_none());

        // Switching project keeps in_flight active until stale callback returns.
        stack.reset_for_project(Some(flux_core::ProjectId(2)));
        assert!(stack.undo.is_empty());
        assert!(stack.redo.is_empty());
        assert!(stack.is_in_flight());

        // Stale completion releases in_flight idempotently without mutating the new project stack.
        stack.release_in_flight(tok1);
        assert!(!stack.is_in_flight());
        assert!(stack.undo.is_empty());
        assert!(stack.redo.is_empty());

        // Clearing stack while in-flight also releases cleanly when stale callback returns.
        stack.push(entry(2));
        let (tok2, _entry2) = stack.begin(UndoDirection::Undo).expect("undo entry");
        assert!(stack.is_in_flight());
        stack.clear();
        assert!(stack.is_in_flight());
        // Releasing with wrong token is a no-op; releasing with matching token clears in_flight.
        stack.release_in_flight(tok1);
        assert!(stack.is_in_flight());
        stack.release_in_flight(tok2);
        assert!(!stack.is_in_flight());
    }

    #[test]
    fn organization_slots_retain_only_changed_rows() {
        use super::{ProjectOrganizationSnapshot, retain_changed_organization_slots};
        use flux_storage::TaskOrderSlot;

        let slot = |task_id, group_id, sort_order| TaskOrderSlot {
            task_id: TaskId(task_id),
            group_id,
            sort_order,
        };
        let mut before = ProjectOrganizationSnapshot {
            groups: Vec::new(),
            slots: vec![
                slot(1, None, 0),
                slot(2, Some(flux_core::TaskGroupId(1)), 1),
                slot(3, None, 2),
            ],
        };
        let mut after = ProjectOrganizationSnapshot {
            groups: Vec::new(),
            slots: vec![slot(1, None, 0), slot(2, None, 2), slot(3, None, 1)],
        };
        retain_changed_organization_slots(&mut before, &mut after);
        assert_eq!(
            before.slots,
            vec![
                slot(2, Some(flux_core::TaskGroupId(1)), 1),
                slot(3, None, 2),
            ]
        );
        assert_eq!(after.slots, vec![slot(2, None, 2), slot(3, None, 1)]);
    }
}
