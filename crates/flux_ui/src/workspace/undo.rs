use super::WorkspaceView;
use flux_core::{ProjectId, Task, TaskGroup, TaskGroupId, TaskId, WorkdayOverride};
use flux_storage::{CalendarRepository, StorageError, TaskOrderSlot, TaskRepository};
use gpui::Context;
use std::collections::VecDeque;
use std::time::Duration;
use tracing::error;

const UNDO_STACK_LIMIT: usize = 10;

/// Full group list plus task membership/order slots used to restore organization state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProjectOrganizationSnapshot {
    pub(super) groups: Vec<TaskGroup>,
    pub(super) slots: Vec<TaskOrderSlot>,
}

#[derive(Clone)]
pub(super) enum UndoOp {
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
    in_flight: bool,
    generation: u64,
}

impl UndoStack {
    pub(super) fn new() -> Self {
        Self {
            project_id: None,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            in_flight: false,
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
        self.in_flight = false;
    }

    pub(super) fn push(&mut self, entry: UndoEntry) {
        if self.undo.len() >= UNDO_STACK_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(entry);
        self.redo.clear();
    }

    fn begin(&mut self, direction: UndoDirection) -> Option<UndoEntry> {
        if self.in_flight {
            return None;
        }
        let entry = match direction {
            UndoDirection::Undo => self.undo.pop_back()?,
            UndoDirection::Redo => self.redo.pop_back()?,
        };
        self.in_flight = true;
        Some(entry)
    }

    fn finish_success(&mut self, direction: UndoDirection, entry: UndoEntry) {
        let target = match direction {
            UndoDirection::Undo => &mut self.redo,
            UndoDirection::Redo => &mut self.undo,
        };
        if target.len() >= UNDO_STACK_LIMIT {
            target.pop_front();
        }
        target.push_back(entry);
        self.in_flight = false;
    }

    fn finish_failure(&mut self, direction: UndoDirection, entry: UndoEntry) {
        let target = match direction {
            UndoDirection::Undo => &mut self.undo,
            UndoDirection::Redo => &mut self.redo,
        };
        target.push_back(entry);
        self.in_flight = false;
    }

    const fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) const fn is_in_flight(&self) -> bool {
        self.in_flight
    }
}

pub(super) struct UndoExecutionResult {
    pub(super) tasks: Option<(Vec<Task>, Vec<TaskGroup>)>,
    pub(super) reload_calendar: bool,
    pub(super) focus_task: Option<TaskId>,
}

pub(super) struct DeleteUndoSnapshot {
    pub(super) tasks: Vec<Task>,
    pub(super) groups: Vec<TaskGroup>,
    pub(super) slots: Vec<TaskOrderSlot>,
    pub(super) overrides: Vec<WorkdayOverride>,
}

impl WorkspaceView {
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

    pub(super) fn push_undo(&mut self, label: &'static str, op: UndoOp) {
        self.undo_stack.push(UndoEntry { label, op });
    }

    pub(super) fn push_organization_undo(
        &mut self,
        label: &'static str,
        before: ProjectOrganizationSnapshot,
    ) {
        let after = self.capture_organization_snapshot();
        if before != after {
            self.push_undo(
                label,
                UndoOp::Organization {
                    before: Box::new(before),
                    after: Box::new(after),
                },
            );
        }
    }

    pub(crate) fn handle_undo(&mut self, cx: &mut Context<'_, Self>) {
        self.run_undo_redo(UndoDirection::Undo, cx);
    }

    pub(crate) fn handle_redo(&mut self, cx: &mut Context<'_, Self>) {
        self.run_undo_redo(UndoDirection::Redo, cx);
    }

    fn can_handle_undo_redo(&self) -> bool {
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
            && self.active_drag.is_none()
            && self.pending_stage_tasks.is_empty()
            && self.stage_write_queue.is_empty()
            && !self.stage_write_in_flight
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
        let Some(entry) = self.undo_stack.begin(direction) else {
            return;
        };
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
                this.finish_undo_redo(direction, generation, project_id, entry, result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_undo_redo(
        &mut self,
        direction: UndoDirection,
        generation: u64,
        project_id: ProjectId,
        entry: UndoEntry,
        result: Result<UndoExecutionResult, StorageError>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.undo_stack.generation() != generation
            || self.selected_project_id != Some(project_id)
        {
            return;
        }
        let label = entry.label;
        match result {
            Ok(outcome) => {
                self.undo_stack.finish_success(direction, entry);
                if let Some((tasks, groups)) = outcome.tasks {
                    self.task_groups = groups;
                    self.apply_tasks_and_adapt_timeline(tasks);
                    self.retain_valid_selection();
                }
                if let Some(task_id) = outcome.focus_task
                    && self.tasks.iter().any(|task| task.id == task_id)
                {
                    self.selected_task_id = Some(task_id);
                    self.selected_task_ids = vec![task_id];
                }
                if outcome.reload_calendar {
                    self.reload_calendar(cx);
                }
                self.status_message = None;
                self.show_undo_notice(format!("已{}：{label}", direction.past_tense()), cx);
            }
            Err(err) => {
                error!(error = %err, "failed to apply undo/redo");
                self.undo_stack.finish_failure(direction, entry);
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
    }

    fn show_undo_notice(&mut self, message: String, cx: &mut Context<'_, Self>) {
        self.undo_notice_token = self.undo_notice_token.wrapping_add(1);
        let token = self.undo_notice_token;
        self.undo_notice = Some(message);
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

fn task_result(
    task_repo: &TaskRepository,
    project_id: ProjectId,
    focus_task: Option<TaskId>,
) -> Result<UndoExecutionResult, StorageError> {
    let (tasks, groups) = load_project_tasks(task_repo, project_id)?;
    Ok(UndoExecutionResult {
        tasks: Some((tasks, groups)),
        reload_calendar: false,
        focus_task,
    })
}

fn calendar_result() -> UndoExecutionResult {
    UndoExecutionResult {
        tasks: None,
        reload_calendar: true,
        focus_task: None,
    }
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
            task_repo.restore_task_snapshot(snapshot)?;
            task_result(task_repo, project_id, Some(snapshot.id))
        }
        UndoOp::CreateTask { snapshot } => {
            if is_undo {
                task_repo.delete_many(&[snapshot.id])?;
            } else {
                task_repo.restore_task_snapshot(snapshot)?;
            }
            task_result(task_repo, project_id, Some(snapshot.id))
        }
        UndoOp::DeleteTasks {
            tasks: deleted,
            groups,
            slots,
            overrides,
        } => {
            if is_undo {
                task_repo.restore_deleted_tasks(project_id, deleted, groups, slots, overrides)?;
            } else {
                let ids: Vec<TaskId> = deleted.iter().map(|task| task.id).collect();
                task_repo.delete_many(&ids)?;
            }
            let (tasks, groups) = load_project_tasks(task_repo, project_id)?;
            Ok(UndoExecutionResult {
                tasks: Some((tasks, groups)),
                reload_calendar: true,
                focus_task: deleted.first().map(|task| task.id),
            })
        }
        UndoOp::Organization { before, after } => {
            let snapshot = if is_undo { before } else { after };
            task_repo.restore_project_organization(
                project_id,
                &snapshot.groups,
                &snapshot.slots,
            )?;
            task_result(task_repo, project_id, None)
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
            task_result(task_repo, project_id, None)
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
            remarks: Vec::new(),
            expected_launch_date: None,
            start_date: flux_core::CivilDate::from_epoch_days(20_000),
            end_date: flux_core::CivilDate::from_epoch_days(20_003),
            status: TaskStatus::Pending,
            sort_order: id,
            group_id: None,
            stages: Vec::new(),
            milestones: Vec::new(),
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
        let popped = stack.begin(UndoDirection::Undo).expect("undo entry");
        stack.finish_success(UndoDirection::Undo, popped);
        assert_eq!(stack.undo.len(), 1);
        assert_eq!(stack.redo.len(), 1);

        // A new write clears the redo stack.
        stack.push(entry(3));
        assert!(stack.redo.is_empty());

        // A failed undo puts the entry back on top of the undo stack.
        let popped = stack.begin(UndoDirection::Undo).expect("undo entry");
        stack.finish_failure(UndoDirection::Undo, popped);
        assert_eq!(stack.undo.len(), 2);
        assert!(stack.redo.is_empty());

        // Redo works after a successful undo.
        let popped = stack.begin(UndoDirection::Undo).expect("undo entry");
        stack.finish_success(UndoDirection::Undo, popped);
        let redo_entry = stack.begin(UndoDirection::Redo).expect("redo entry");
        stack.finish_success(UndoDirection::Redo, redo_entry);
        assert_eq!(stack.undo.len(), 2);
        assert!(stack.redo.is_empty());
    }

    #[test]
    fn switching_project_resets_stack_and_in_flight_guard() {
        let mut stack = UndoStack::new();
        stack.reset_for_project(Some(flux_core::ProjectId(1)));
        stack.push(entry(1));
        let _ = stack.begin(UndoDirection::Undo);
        assert!(stack.is_in_flight());
        assert!(stack.begin(UndoDirection::Undo).is_none());
        stack.reset_for_project(Some(flux_core::ProjectId(2)));
        assert!(stack.undo.is_empty());
        assert!(stack.redo.is_empty());
        assert!(!stack.is_in_flight());
    }
}
