use std::collections::HashMap;

use flux_core::{
    GanttTask, MilestoneKey, NewTask, ProjectId, SimpleDate, StageAction, StageId, StageKey,
    StageState, TaskGroup, TaskGroupId, TaskId, TaskMilestone, TaskPriority, TaskStage, TaskStatus,
    UpdateStage, UpdateStagePlan, UpdateStageWait, UpdateTask,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Database, StorageError};

const TASK_SELECT_COLUMNS: &str = "id, project_id, title, priority, assignees_json,
     dependencies_json, expected_launch_date, start_date, test_submit_date, end_date, status, sort_order, group_id";

const STAGE_SELECT_COLUMNS: &str = "id, task_id, stage_key, round, sort_order,
     planned_start, planned_end, ready_at, started_at, completed_at, skipped,
     wait_reason, note, assignees_json";

const MILESTONE_SELECT_COLUMNS: &str = "task_id, key, planned_date, actual_at";

/// Repository for managing `GanttTask` records belonging to a project.
#[derive(Clone)]
pub struct TaskRepository {
    db: Database,
}

impl TaskRepository {
    /// Creates a new `TaskRepository` backed by `db`.
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Lists all tasks for `project_id`, ordered by `sort_order ASC, id ASC`,
    /// with their delivery stages and milestones attached.
    pub fn list_by_project(&self, project_id: ProjectId) -> Result<Vec<GanttTask>, StorageError> {
        self.db.with_connection(|conn| {
            let sql = format!(
                "SELECT {TASK_SELECT_COLUMNS}
                 FROM gantt_tasks
                 WHERE project_id = ?1
                 ORDER BY sort_order ASC, id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![project_id.as_i64()], map_task_row)?;
            let mut tasks = Vec::new();
            for row in rows {
                tasks.push(row?);
            }
            drop(stmt);

            let mut stages = query_stages_for_project(conn, project_id)?;
            let mut milestones = query_milestones_for_project(conn, project_id)?;
            for task in &mut tasks {
                task.stages = stages.remove(&task.id).unwrap_or_default();
                task.milestones = milestones.remove(&task.id).unwrap_or_default();
            }
            Ok(tasks)
        })
    }

    /// Creates a new task at the end of a project's Gantt chart, seeding its
    /// default delivery stages and milestone rows.
    pub fn create(&self, input: &NewTask) -> Result<GanttTask, StorageError> {
        let title = input.title.trim();
        let start = input.start_date;
        let end = input.end_date.max(start);
        let assignees_json = serialize_string_list(&input.assignees, "assignees")?;
        let dependencies_json = serialize_string_list(&input.dependencies, "dependencies")?;
        let expected_launch = input.expected_launch_date.map(SimpleDate::format_iso);
        let test_submit = input.test_submit_date.map(SimpleDate::format_iso);
        let progress = i64::from(input.status.progress_percent());

        self.db.with_transaction(|tx| {
            let next_order: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0)
                 FROM gantt_tasks WHERE project_id = ?1",
                params![input.project_id.as_i64()],
                |row| row.get(0),
            )?;

            tx.execute(
                "INSERT INTO gantt_tasks
                 (project_id, title, priority, assignees_json, dependencies_json,
                  expected_launch_date, start_date, test_submit_date, end_date, status, progress, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    input.project_id.as_i64(),
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    dependencies_json,
                    expected_launch,
                    start.format_iso(),
                    test_submit,
                    end.format_iso(),
                    input.status.as_str(),
                    progress,
                    next_order,
                ],
            )?;

            let task_id = TaskId(tx.last_insert_rowid());
            seed_default_stages(tx, task_id)?;
            seed_default_milestones(
                tx,
                task_id,
                input.test_submit_date,
                input.expected_launch_date,
            )?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    /// Updates an existing task's metadata, assignees, dependencies, schedule, and status.
    pub fn update(&self, id: TaskId, input: &UpdateTask) -> Result<GanttTask, StorageError> {
        let title = input.title.trim();
        let start = input.start_date;
        let end = input.end_date.max(start);
        let assignees_json = serialize_string_list(&input.assignees, "assignees")?;
        let dependencies_json = serialize_string_list(&input.dependencies, "dependencies")?;
        let expected_launch = input.expected_launch_date.map(SimpleDate::format_iso);
        let test_submit = input.test_submit_date.map(SimpleDate::format_iso);
        let progress = i64::from(input.status.progress_percent());

        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE gantt_tasks
                 SET title = ?1,
                     priority = ?2,
                     assignees_json = ?3,
                     dependencies_json = ?4,
                     expected_launch_date = ?5,
                     start_date = ?6,
                     test_submit_date = ?7,
                     end_date = ?8,
                     status = ?9,
                     progress = ?10,
                     updated_at = unixepoch()
                 WHERE id = ?11",
                params![
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    dependencies_json,
                    expected_launch,
                    start.format_iso(),
                    test_submit,
                    end.format_iso(),
                    input.status.as_str(),
                    progress,
                    id.as_i64(),
                ],
            )?;

            if affected == 0 {
                return Err(StorageError::NotFound(format!("task {}", id.as_i64())));
            }

            upsert_milestone_planned(tx, id, MilestoneKey::TestSubmit, input.test_submit_date)?;
            upsert_milestone_planned(tx, id, MilestoneKey::Release, input.expected_launch_date)?;

            fetch_task_with_pipeline(tx, id)
        })
    }

    /// Deletes a task by ID and removes any group that becomes empty.
    pub fn delete(&self, id: TaskId) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let project_id: Option<i64> = tx
                .query_row(
                    "SELECT project_id FROM gantt_tasks WHERE id = ?1",
                    params![id.as_i64()],
                    |row| row.get(0),
                )
                .optional()?;
            let affected = tx.execute(
                "DELETE FROM gantt_tasks WHERE id = ?1",
                params![id.as_i64()],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!("task {}", id.as_i64())));
            }
            if let Some(pid) = project_id {
                prune_empty_groups(tx, ProjectId(pid))?;
            }
            Ok(())
        })
    }

    /// Lists all task groups belonging to `project_id`, ordered by creation ID.
    pub fn list_groups_by_project(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<TaskGroup>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, name, color_hex
                 FROM task_groups
                 WHERE project_id = ?1
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![project_id.as_i64()], map_group_row)?;
            let mut groups = Vec::new();
            for row in rows {
                groups.push(row?);
            }
            Ok(groups)
        })
    }

    /// Atomically creates a new task group, assigns `member_ids` to it, updates
    /// project task order, and prunes any groups left empty.
    pub fn create_group(
        &self,
        project_id: ProjectId,
        name: &str,
        color_hex: u32,
        member_ids: &[TaskId],
        ordered_task_ids: &[TaskId],
    ) -> Result<TaskGroup, StorageError> {
        if member_ids.is_empty() {
            return Err(StorageError::InvalidData(
                "task group requires at least one task".into(),
            ));
        }
        let trimmed_name = name.trim();
        self.db.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO task_groups (project_id, name, color_hex)
                 VALUES (?1, ?2, ?3)",
                params![project_id.as_i64(), trimmed_name, i64::from(color_hex)],
            )?;
            let group_id = TaskGroupId(tx.last_insert_rowid());

            let mut assign_stmt = tx.prepare(
                "UPDATE gantt_tasks
                 SET group_id = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
            )?;
            for task_id in member_ids {
                assign_stmt.execute(params![
                    group_id.as_i64(),
                    task_id.as_i64(),
                    project_id.as_i64()
                ])?;
            }
            drop(assign_stmt);

            apply_task_order(tx, project_id, ordered_task_ids)?;
            prune_empty_groups(tx, project_id)?;

            Ok(TaskGroup {
                id: group_id,
                project_id,
                name: trimmed_name.to_string(),
                color_hex,
            })
        })
    }

    /// Renames an existing task group.
    pub fn rename_group(
        &self,
        group_id: TaskGroupId,
        name: &str,
    ) -> Result<TaskGroup, StorageError> {
        let trimmed = name.trim();
        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE task_groups
                 SET name = ?1, updated_at = unixepoch()
                 WHERE id = ?2",
                params![trimmed, group_id.as_i64()],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!(
                    "task group {}",
                    group_id.as_i64()
                )));
            }
            tx.query_row(
                "SELECT id, project_id, name, color_hex FROM task_groups WHERE id = ?1",
                params![group_id.as_i64()],
                map_group_row,
            )
            .map_err(StorageError::from)
        })
    }

    /// Updates a task group's accent color.
    pub fn update_group_color(
        &self,
        group_id: TaskGroupId,
        color_hex: u32,
    ) -> Result<TaskGroup, StorageError> {
        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE task_groups
                 SET color_hex = ?1, updated_at = unixepoch()
                 WHERE id = ?2",
                params![i64::from(color_hex), group_id.as_i64()],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!(
                    "task group {}",
                    group_id.as_i64()
                )));
            }
            tx.query_row(
                "SELECT id, project_id, name, color_hex FROM task_groups WHERE id = ?1",
                params![group_id.as_i64()],
                map_group_row,
            )
            .map_err(StorageError::from)
        })
    }

    /// Dissolves a task group while preserving all of its tasks as ungrouped rows.
    pub fn dissolve_group(&self, group_id: TaskGroupId) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            tx.execute(
                "UPDATE gantt_tasks SET group_id = NULL, updated_at = unixepoch()
                 WHERE group_id = ?1",
                params![group_id.as_i64()],
            )?;
            let affected = tx.execute(
                "DELETE FROM task_groups WHERE id = ?1",
                params![group_id.as_i64()],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!(
                    "task group {}",
                    group_id.as_i64()
                )));
            }
            Ok(())
        })
    }

    /// Updates a task's group membership (or clears it) alongside the full task
    /// display order, pruning any groups that become empty.
    pub fn set_task_group_and_reorder(
        &self,
        project_id: ProjectId,
        task_id: TaskId,
        group_id: Option<TaskGroupId>,
        ordered_task_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE gantt_tasks
                 SET group_id = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
                params![
                    group_id.map(TaskGroupId::as_i64),
                    task_id.as_i64(),
                    project_id.as_i64()
                ],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!("task {}", task_id.as_i64())));
            }
            apply_task_order(tx, project_id, ordered_task_ids)?;
            prune_empty_groups(tx, project_id)?;
            Ok(())
        })
    }

    /// Updates group membership for one or more tasks atomically alongside the
    /// full display order, dissolving any groups left with fewer than 2 tasks.
    pub fn move_tasks_group_and_reorder(
        &self,
        project_id: ProjectId,
        task_ids: &[TaskId],
        group_id: Option<TaskGroupId>,
        ordered_task_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let mut stmt = tx.prepare(
                "UPDATE gantt_tasks
                 SET group_id = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
            )?;
            for task_id in task_ids {
                stmt.execute(params![
                    group_id.map(TaskGroupId::as_i64),
                    task_id.as_i64(),
                    project_id.as_i64()
                ])?;
            }
            drop(stmt);
            apply_task_order(tx, project_id, ordered_task_ids)?;
            prune_empty_groups(tx, project_id)?;
            Ok(())
        })
    }

    /// Removes multiple tasks from their groups atomically, persists the updated
    /// display order, and dissolves any groups left with fewer than 2 tasks.
    pub fn remove_tasks_from_group(
        &self,
        project_id: ProjectId,
        task_ids: &[TaskId],
        ordered_task_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.move_tasks_group_and_reorder(project_id, task_ids, None, ordered_task_ids)
    }

    /// Persists the exact display order of tasks within a project atomically.
    pub fn reorder(
        &self,
        project_id: ProjectId,
        ordered_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let mut stmt = tx.prepare(
                "UPDATE gantt_tasks
                 SET sort_order = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
            )?;
            for (index, id) in ordered_ids.iter().enumerate() {
                let order = i64::try_from(index).unwrap_or(i64::MAX);
                stmt.execute(params![order, id.as_i64(), project_id.as_i64()])?;
            }
            Ok(())
        })
    }

    /// Lazily initializes the default delivery stages and milestone rows for a task
    /// that predates the pipeline schema.
    pub fn ensure_stages(&self, task_id: TaskId) -> Result<GanttTask, StorageError> {
        self.db.with_transaction(|tx| {
            let exists: i64 = tx.query_row(
                "SELECT COUNT(*) FROM gantt_tasks WHERE id = ?1",
                params![task_id.as_i64()],
                |row| row.get(0),
            )?;
            if exists == 0 {
                return Err(StorageError::NotFound(format!("task {}", task_id.as_i64())));
            }
            let stage_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM task_stages WHERE task_id = ?1",
                params![task_id.as_i64()],
                |row| row.get(0),
            )?;
            if stage_count == 0 {
                seed_default_stages(tx, task_id)?;
                let (test_submit_raw, expected_launch_raw): (Option<String>, Option<String>) = tx
                    .query_row(
                    "SELECT test_submit_date, expected_launch_date
                         FROM gantt_tasks WHERE id = ?1",
                    params![task_id.as_i64()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                seed_default_milestones(
                    tx,
                    task_id,
                    test_submit_raw.as_deref().and_then(SimpleDate::parse_iso),
                    expected_launch_raw
                        .as_deref()
                        .and_then(SimpleDate::parse_iso),
                )?;
            }
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    /// Updates editable attributes of a stage (actual start/end timestamps and note).
    /// The stage type is immutable; milestone actuals and task status stay in sync.
    pub fn update_stage(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStage,
        now: i64,
    ) -> Result<GanttTask, StorageError> {
        self.db.with_transaction(|tx| {
            let stage = load_stage(tx, task_id, stage_id)?;
            if input.completed_at.is_some() && input.started_at.is_none() {
                return Err(StorageError::InvalidData(
                    "a completed stage requires a start time".into(),
                ));
            }
            if let (Some(start), Some(end)) = (input.started_at, input.completed_at)
                && end < start
            {
                return Err(StorageError::InvalidData(
                    "completion time cannot be earlier than start time".into(),
                ));
            }
            let note = input
                .note
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let assignees_json = serialize_string_list(&input.assignees, "stage_assignees")?;
            tx.execute(
                "UPDATE task_stages
                 SET started_at = ?1, completed_at = ?2, note = ?3, assignees_json = ?4
                 WHERE id = ?5 AND task_id = ?6",
                params![
                    input.started_at,
                    input.completed_at,
                    note,
                    assignees_json,
                    stage.id.as_i64(),
                    task_id.as_i64(),
                ],
            )?;

            // Ensure any assignee added on a stage is also present in the task's assignee list.
            if !input.assignees.is_empty() {
                let task_assignees_raw: String = tx.query_row(
                    "SELECT assignees_json FROM gantt_tasks WHERE id = ?1",
                    params![task_id.as_i64()],
                    |row| row.get(0),
                )?;
                let mut task_assignees: Vec<String> =
                    serde_json::from_str(&task_assignees_raw).unwrap_or_default();
                let mut changed = false;
                for name in &input.assignees {
                    let trimmed = name.trim();
                    if !trimmed.is_empty()
                        && !task_assignees
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
                    {
                        task_assignees.push(trimmed.to_string());
                        changed = true;
                    }
                }
                if changed {
                    let merged_json = serialize_string_list(&task_assignees, "assignees")?;
                    tx.execute(
                        "UPDATE gantt_tasks SET assignees_json = ?1, updated_at = ?2 WHERE id = ?3",
                        params![merged_json, now, task_id.as_i64()],
                    )?;
                }
            }

            // The next stage becomes ready on the previous stage's completion day.
            // Keep its wait anchor in sync when the user corrects this stage's dates.
            let next_stage: Option<(i64, Option<i64>, Option<i64>)> = tx
                .query_row(
                    "SELECT id, ready_at, started_at
                     FROM task_stages
                     WHERE task_id = ?1 AND sort_order > ?2 AND skipped = 0
                     ORDER BY sort_order ASC, id ASC
                     LIMIT 1",
                    params![task_id.as_i64(), stage.sort_order],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            if let Some((next_id, next_ready_at, next_started_at)) = next_stage {
                match input.completed_at {
                    Some(completed_at) if next_ready_at.is_some() || next_started_at.is_some() => {
                        tx.execute(
                            "UPDATE task_stages SET ready_at = ?1
                             WHERE id = ?2 AND task_id = ?3",
                            params![completed_at, next_id, task_id.as_i64()],
                        )?;
                    }
                    None if next_started_at.is_none() && next_ready_at.is_some() => {
                        tx.execute(
                            "UPDATE task_stages
                             SET ready_at = NULL,
                                 wait_reason = NULL
                             WHERE id = ?1 AND task_id = ?2",
                            params![next_id, task_id.as_i64()],
                        )?;
                    }
                    _ => {}
                }
            }
            if let Some(key) = stage.stage_key.milestone() {
                match input.completed_at {
                    Some(completed_at) => {
                        upsert_milestone_actual(tx, task_id, key, completed_at)?;
                    }
                    None => {
                        tx.execute(
                            "UPDATE task_milestones SET actual_at = NULL
                             WHERE task_id = ?1 AND key = ?2",
                            params![task_id.as_i64(), key.as_str()],
                        )?;
                    }
                }
            }
            insert_stage_event(tx, task_id, stage.id, "stage_edited", now, "")?;
            sync_task_status(tx, task_id, now)?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    /// Updates the expected delivery date (`planned_end`) of any non-skipped
    /// stage, whether it is not started, waiting, in progress, or done.
    /// Timestamps and stage state are left untouched.
    pub fn update_stage_plan(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStagePlan,
        now: i64,
    ) -> Result<GanttTask, StorageError> {
        self.db.with_transaction(|tx| {
            let stage = load_stage(tx, task_id, stage_id)?;
            if stage.skipped {
                return Err(StorageError::InvalidData(format!(
                    "stage {} is skipped",
                    stage_id.as_i64()
                )));
            }
            tx.execute(
                "UPDATE task_stages SET planned_end = ?1
                 WHERE id = ?2 AND task_id = ?3",
                params![
                    input.planned_end.map(SimpleDate::format_iso),
                    stage.id.as_i64(),
                    task_id.as_i64(),
                ],
            )?;
            let note = match input.planned_end {
                Some(date) => format!("期望交付 {}", date.format_iso()),
                None => "清除期望交付日期".to_string(),
            };
            insert_stage_event(tx, task_id, stage.id, "stage_plan_updated", now, &note)?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    /// Updates the free-form wait reason text attached to a stage that has a
    /// wait record, whether it is still waiting or the wait has already ended.
    /// Timestamps and stage state are left untouched.
    pub fn update_stage_wait(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStageWait,
        now: i64,
    ) -> Result<GanttTask, StorageError> {
        self.db.with_transaction(|tx| {
            let stage = load_stage(tx, task_id, stage_id)?;
            if stage.skipped {
                return Err(StorageError::InvalidData(format!(
                    "stage {} is skipped and has no wait record",
                    stage_id.as_i64()
                )));
            }
            if stage.ready_at.is_none() {
                return Err(StorageError::InvalidData(format!(
                    "stage {} has no wait record",
                    stage_id.as_i64()
                )));
            }
            let reason = input
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            tx.execute(
                "UPDATE task_stages
                 SET wait_reason = ?1
                 WHERE id = ?2 AND task_id = ?3",
                params![reason, stage.id.as_i64(), task_id.as_i64()],
            )?;
            let note = reason.unwrap_or("未记录原因");
            insert_stage_event(tx, task_id, stage.id, "wait_info_edited", now, note)?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    /// Applies a pipeline transition (`start` / `complete` / `wait`) atomically,
    /// records stage events and milestone actuals, and keeps the legacy task status in sync.
    pub fn apply_stage_action(
        &self,
        task_id: TaskId,
        action: &StageAction,
        now: i64,
    ) -> Result<GanttTask, StorageError> {
        self.db.with_transaction(|tx| {
            let exists: i64 = tx.query_row(
                "SELECT COUNT(*) FROM gantt_tasks WHERE id = ?1",
                params![task_id.as_i64()],
                |row| row.get(0),
            )?;
            if exists == 0 {
                return Err(StorageError::NotFound(format!("task {}", task_id.as_i64())));
            }

            match action {
                StageAction::Start { stage_id } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    if stage.completed_at.is_some() {
                        return Err(StorageError::InvalidData(format!(
                            "stage {} is already completed",
                            stage_id.as_i64()
                        )));
                    }
                    if stage.started_at.is_none() {
                        if stage.ready_at.is_some() {
                            insert_stage_event(tx, task_id, *stage_id, "wait_ended", now, "")?;
                        }
                        tx.execute(
                            "UPDATE task_stages SET started_at = ?1
                             WHERE id = ?2 AND task_id = ?3",
                            params![now, stage_id.as_i64(), task_id.as_i64()],
                        )?;
                        insert_stage_event(tx, task_id, *stage_id, "stage_started", now, "")?;
                    }
                }
                StageAction::CompleteAndStart {
                    stage_id,
                    next_stage_id,
                } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    let next = load_stage(tx, task_id, *next_stage_id)?;
                    validate_next_stage(&stage, &next)?;
                    complete_stage(tx, task_id, &stage, now)?;
                    tx.execute(
                        "UPDATE task_stages
                         SET started_at = ?1,
                             ready_at = NULL,
                             wait_reason = NULL
                         WHERE id = ?2 AND task_id = ?3",
                        params![now, next.id.as_i64(), task_id.as_i64()],
                    )?;
                    insert_stage_event(tx, task_id, next.id, "stage_started", now, "")?;
                }
                StageAction::CompleteAndWait {
                    stage_id,
                    next_stage_id,
                    reason,
                } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    let next = load_stage(tx, task_id, *next_stage_id)?;
                    validate_next_stage(&stage, &next)?;
                    complete_stage(tx, task_id, &stage, now)?;
                    let reason = reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty());
                    tx.execute(
                        "UPDATE task_stages
                         SET ready_at = ?1,
                             started_at = NULL,
                             completed_at = NULL,
                             wait_reason = ?2
                         WHERE id = ?3 AND task_id = ?4",
                        params![now, reason, next.id.as_i64(), task_id.as_i64()],
                    )?;
                    insert_stage_event(
                        tx,
                        task_id,
                        next.id,
                        "wait_started",
                        now,
                        reason.unwrap_or(""),
                    )?;
                }
                StageAction::CompleteFinal { stage_id } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    complete_stage(tx, task_id, &stage, now)?;
                }
                StageAction::Skip { stage_id } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    skip_stage(tx, task_id, &stage, now)?;
                }
                StageAction::JumpTo {
                    stage_id,
                    target_stage_id,
                } => {
                    let current = load_stage(tx, task_id, *stage_id)?;
                    let target = load_stage(tx, task_id, *target_stage_id)?;
                    if target.sort_order <= current.sort_order {
                        return Err(StorageError::InvalidData(
                            "target stage must follow current stage".into(),
                        ));
                    }
                    if !matches!(target.state(), StageState::NotStarted | StageState::Waiting) {
                        return Err(StorageError::InvalidData(format!(
                            "target stage {} is already started, completed or skipped",
                            target.id.as_i64()
                        )));
                    }
                    if current.state() == StageState::InProgress {
                        complete_stage(tx, task_id, &current, now)?;
                    } else if current.state() != StageState::Done {
                        skip_stage(tx, task_id, &current, now)?;
                    }
                    let stages = query_stages_for_task(tx, task_id)?;
                    for stage in stages {
                        if stage.sort_order > current.sort_order
                            && stage.sort_order < target.sort_order
                            && !matches!(stage.state(), StageState::Done | StageState::Skipped)
                        {
                            skip_stage(tx, task_id, &stage, now)?;
                        }
                    }
                    if target.ready_at.is_some() {
                        insert_stage_event(tx, task_id, target.id, "wait_ended", now, "")?;
                    }
                    tx.execute(
                        "UPDATE task_stages SET started_at = ?1
                         WHERE id = ?2 AND task_id = ?3",
                        params![now, target.id.as_i64(), task_id.as_i64()],
                    )?;
                    insert_stage_event(tx, task_id, target.id, "stage_started", now, "")?;
                }
                StageAction::RollbackTo { target_stage_id } => {
                    let target = load_stage(tx, task_id, *target_stage_id)?;
                    let stages = query_stages_for_task(tx, task_id)?;
                    let current = stages
                        .iter()
                        .filter(|stage| {
                            !matches!(stage.state(), StageState::Done | StageState::Skipped)
                        })
                        .min_by_key(|stage| (stage.sort_order, stage.id.as_i64()));
                    if let Some(current) = current
                        && target.sort_order >= current.sort_order
                    {
                        return Err(StorageError::InvalidData(
                            "rollback target must be an earlier stage".into(),
                        ));
                    }
                    match target.state() {
                        StageState::Done => {
                            tx.execute(
                                "UPDATE task_stages SET completed_at = NULL
                                 WHERE id = ?1 AND task_id = ?2",
                                params![target.id.as_i64(), task_id.as_i64()],
                            )?;
                            insert_stage_event(tx, task_id, target.id, "stage_reopened", now, "")?;
                        }
                        StageState::Skipped => {
                            tx.execute(
                                "UPDATE task_stages SET skipped = 0
                                 WHERE id = ?1 AND task_id = ?2",
                                params![target.id.as_i64(), task_id.as_i64()],
                            )?;
                            insert_stage_event(tx, task_id, target.id, "stage_reopened", now, "")?;
                        }
                        StageState::InProgress | StageState::Waiting | StageState::NotStarted => {}
                    }
                    tx.execute(
                        "UPDATE task_stages
                         SET ready_at = NULL,
                             started_at = NULL,
                             completed_at = NULL,
                             skipped = 0,
                             wait_reason = NULL
                         WHERE task_id = ?1 AND sort_order > ?2",
                        params![task_id.as_i64(), target.sort_order],
                    )?;
                    let updated_stages = query_stages_for_task(tx, task_id)?;
                    for key in MilestoneKey::ALL {
                        let stage_key = milestone_stage_key(key);
                        let is_done = updated_stages.iter().any(|stage| {
                            stage.stage_key == stage_key && stage.state() == StageState::Done
                        });
                        if !is_done {
                            tx.execute(
                                "UPDATE task_milestones SET actual_at = NULL
                                 WHERE task_id = ?1 AND key = ?2",
                                params![task_id.as_i64(), key.as_str()],
                            )?;
                        }
                    }
                    insert_stage_event(
                        tx,
                        task_id,
                        target.id,
                        "flow_rolled_back",
                        now,
                        target.stage_key.label(),
                    )?;
                }
                StageAction::ResetStage { stage_id } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    if stage.completed_at.is_some() {
                        return Err(StorageError::InvalidData(format!(
                            "stage {} is completed and cannot be reset",
                            stage.id.as_i64()
                        )));
                    }
                    let current = query_stages_for_task(tx, task_id)?
                        .into_iter()
                        .filter(|candidate| {
                            !matches!(candidate.state(), StageState::Done | StageState::Skipped)
                        })
                        .min_by_key(|candidate| (candidate.sort_order, candidate.id.as_i64()));
                    if current.map(|candidate| candidate.id) != Some(stage.id) {
                        return Err(StorageError::InvalidData(
                            "only the current stage can be reset".into(),
                        ));
                    }
                    tx.execute(
                        "UPDATE task_stages
                         SET ready_at = NULL,
                             started_at = NULL,
                             completed_at = NULL,
                             skipped = 0,
                             wait_reason = NULL
                         WHERE id = ?1 AND task_id = ?2",
                        params![stage.id.as_i64(), task_id.as_i64()],
                    )?;
                    insert_stage_event(tx, task_id, stage.id, "stage_reset", now, "")?;
                }
                StageAction::Delete { stage_id } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    if stage.skipped {
                        return Err(StorageError::InvalidData(format!(
                            "stage {} is already deleted",
                            stage.id.as_i64()
                        )));
                    }
                    tx.execute(
                        "UPDATE task_stages
                         SET skipped = 1,
                             ready_at = NULL,
                             started_at = NULL,
                             completed_at = NULL,
                             wait_reason = NULL
                         WHERE id = ?1 AND task_id = ?2",
                        params![stage.id.as_i64(), task_id.as_i64()],
                    )?;
                    if let Some(key) = stage.stage_key.milestone() {
                        tx.execute(
                            "UPDATE task_milestones SET actual_at = NULL
                             WHERE task_id = ?1 AND key = ?2",
                            params![task_id.as_i64(), key.as_str()],
                        )?;
                    }
                    insert_stage_event(tx, task_id, stage.id, "stage_deleted", now, "")?;
                }
            }

            sync_task_status(tx, task_id, now)?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }
}

fn serialize_string_list(items: &[String], field: &str) -> Result<String, StorageError> {
    serde_json::to_string(items)
        .map_err(|err| StorageError::InvalidData(format!("failed to encode {field}: {err}")))
}

fn map_task_row(row: &Row<'_>) -> rusqlite::Result<GanttTask> {
    let priority_raw: String = row.get(3)?;
    let priority = TaskPriority::parse(&priority_raw).unwrap_or_default();

    let assignees_raw: String = row.get(4)?;
    let assignees: Vec<String> = serde_json::from_str(&assignees_raw).unwrap_or_default();

    let dependencies_raw: String = row.get(5)?;
    let dependencies: Vec<String> = serde_json::from_str(&dependencies_raw).unwrap_or_default();

    let expected_launch_raw: Option<String> = row.get(6)?;
    let expected_launch_date = expected_launch_raw
        .as_deref()
        .and_then(SimpleDate::parse_iso);

    let start_str: String = row.get(7)?;
    let test_submit_raw: Option<String> = row.get(8)?;
    let test_submit_date = test_submit_raw.as_deref().and_then(SimpleDate::parse_iso);
    let end_str: String = row.get(9)?;
    let start_date = SimpleDate::parse_iso(&start_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            7,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidData(format!(
                "invalid start_date `{start_str}`"
            ))),
        )
    })?;
    let end_date = SimpleDate::parse_iso(&end_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            9,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidData(format!(
                "invalid end_date `{end_str}`"
            ))),
        )
    })?;

    let status_raw: String = row.get(10)?;
    let status = TaskStatus::parse(&status_raw).unwrap_or_default();

    let group_id_raw: Option<i64> = row.get(12)?;

    Ok(GanttTask {
        id: TaskId(row.get(0)?),
        project_id: ProjectId(row.get(1)?),
        title: row.get(2)?,
        priority,
        assignees,
        dependencies,
        expected_launch_date,
        start_date,
        test_submit_date,
        end_date,
        status,
        sort_order: row.get(11)?,
        group_id: group_id_raw.map(TaskGroupId),
        stages: Vec::new(),
        milestones: Vec::new(),
    })
}

fn map_group_row(row: &Row<'_>) -> rusqlite::Result<TaskGroup> {
    let color_raw: i64 = row.get(3)?;
    let color_hex = u32::try_from(color_raw).unwrap_or(flux_core::GROUP_COLORS[0]);
    Ok(TaskGroup {
        id: TaskGroupId(row.get(0)?),
        project_id: ProjectId(row.get(1)?),
        name: row.get(2)?,
        color_hex,
    })
}

fn apply_task_order(
    tx: &rusqlite::Transaction<'_>,
    project_id: ProjectId,
    ordered_ids: &[TaskId],
) -> Result<(), StorageError> {
    let mut stmt = tx.prepare(
        "UPDATE gantt_tasks
         SET sort_order = ?1, updated_at = unixepoch()
         WHERE id = ?2 AND project_id = ?3",
    )?;
    for (index, id) in ordered_ids.iter().enumerate() {
        let order = i64::try_from(index).unwrap_or(i64::MAX);
        stmt.execute(params![order, id.as_i64(), project_id.as_i64()])?;
    }
    Ok(())
}

fn prune_empty_groups(
    tx: &rusqlite::Transaction<'_>,
    project_id: ProjectId,
) -> Result<(), StorageError> {
    // Any group left with fewer than 2 tasks is automatically dissolved.
    tx.execute(
        "UPDATE gantt_tasks
         SET group_id = NULL, updated_at = unixepoch()
         WHERE project_id = ?1
           AND group_id IN (
               SELECT g.id FROM task_groups g
               WHERE g.project_id = ?1
                 AND (SELECT COUNT(*) FROM gantt_tasks t WHERE t.group_id = g.id) < 2
           )",
        params![project_id.as_i64()],
    )?;
    tx.execute(
        "DELETE FROM task_groups
         WHERE project_id = ?1
           AND (SELECT COUNT(*) FROM gantt_tasks t WHERE t.group_id = task_groups.id) < 2",
        params![project_id.as_i64()],
    )?;
    Ok(())
}

fn map_stage_row(row: &Row<'_>) -> rusqlite::Result<TaskStage> {
    let stage_key_raw: String = row.get(2)?;
    let stage_key = StageKey::parse(&stage_key_raw).unwrap_or_default();

    let planned_start_raw: Option<String> = row.get(5)?;
    let planned_start = planned_start_raw.as_deref().and_then(SimpleDate::parse_iso);
    let planned_end_raw: Option<String> = row.get(6)?;
    let planned_end = planned_end_raw.as_deref().and_then(SimpleDate::parse_iso);

    let wait_reason: Option<String> = row.get(11)?;

    let skipped_raw: i64 = row.get(10)?;
    let assignees_json: String = row.get(13)?;
    let assignees: Vec<String> = serde_json::from_str(&assignees_json).unwrap_or_default();

    Ok(TaskStage {
        id: StageId(row.get(0)?),
        task_id: TaskId(row.get(1)?),
        stage_key,
        round: row.get(3)?,
        sort_order: row.get(4)?,
        planned_start,
        planned_end,
        ready_at: row.get(7)?,
        started_at: row.get(8)?,
        completed_at: row.get(9)?,
        skipped: skipped_raw != 0,
        wait_reason,
        note: row.get(12)?,
        assignees,
    })
}

fn map_milestone_row(row: &Row<'_>) -> rusqlite::Result<TaskMilestone> {
    let key_raw: String = row.get(1)?;
    let key = MilestoneKey::parse(&key_raw).unwrap_or(MilestoneKey::TestSubmit);
    let planned_raw: Option<String> = row.get(2)?;
    let planned_date = planned_raw.as_deref().and_then(SimpleDate::parse_iso);

    Ok(TaskMilestone {
        task_id: TaskId(row.get(0)?),
        key,
        planned_date,
        actual_at: row.get(3)?,
    })
}

fn query_stages_for_project(
    conn: &Connection,
    project_id: ProjectId,
) -> Result<HashMap<TaskId, Vec<TaskStage>>, StorageError> {
    let sql = "SELECT s.id, s.task_id, s.stage_key, s.round, s.sort_order,
                s.planned_start, s.planned_end, s.ready_at, s.started_at, s.completed_at,
                s.skipped, s.wait_reason, s.note, s.assignees_json
         FROM task_stages s
         JOIN gantt_tasks t ON t.id = s.task_id
         WHERE t.project_id = ?1
         ORDER BY s.task_id ASC, s.sort_order ASC, s.id ASC";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![project_id.as_i64()], map_stage_row)?;
    let mut map: HashMap<TaskId, Vec<TaskStage>> = HashMap::new();
    for row in rows {
        let stage = row?;
        map.entry(stage.task_id).or_default().push(stage);
    }
    Ok(map)
}

fn query_stages_for_task(
    conn: &Connection,
    task_id: TaskId,
) -> Result<Vec<TaskStage>, StorageError> {
    let sql = format!(
        "SELECT {STAGE_SELECT_COLUMNS}
         FROM task_stages
         WHERE task_id = ?1
         ORDER BY sort_order ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![task_id.as_i64()], map_stage_row)?;
    let mut stages = Vec::new();
    for row in rows {
        stages.push(row?);
    }
    Ok(stages)
}

fn query_milestones_for_project(
    conn: &Connection,
    project_id: ProjectId,
) -> Result<HashMap<TaskId, Vec<TaskMilestone>>, StorageError> {
    let sql = "SELECT m.task_id, m.key, m.planned_date, m.actual_at
         FROM task_milestones m
         JOIN gantt_tasks t ON t.id = m.task_id
         WHERE t.project_id = ?1
         ORDER BY m.task_id ASC, m.id ASC";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![project_id.as_i64()], map_milestone_row)?;
    let mut map: HashMap<TaskId, Vec<TaskMilestone>> = HashMap::new();
    for row in rows {
        let milestone = row?;
        map.entry(milestone.task_id).or_default().push(milestone);
    }
    Ok(map)
}

fn query_milestones_for_task(
    conn: &Connection,
    task_id: TaskId,
) -> Result<Vec<TaskMilestone>, StorageError> {
    let sql = format!(
        "SELECT {MILESTONE_SELECT_COLUMNS}
         FROM task_milestones
         WHERE task_id = ?1
         ORDER BY id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![task_id.as_i64()], map_milestone_row)?;
    let mut milestones = Vec::new();
    for row in rows {
        milestones.push(row?);
    }
    Ok(milestones)
}

fn fetch_task_with_pipeline(conn: &Connection, task_id: TaskId) -> Result<GanttTask, StorageError> {
    let sql = format!("SELECT {TASK_SELECT_COLUMNS} FROM gantt_tasks WHERE id = ?1");
    let mut task = conn
        .query_row(&sql, params![task_id.as_i64()], map_task_row)
        .optional()?
        .ok_or_else(|| StorageError::NotFound(format!("task {}", task_id.as_i64())))?;
    task.stages = query_stages_for_task(conn, task_id)?;
    task.milestones = query_milestones_for_task(conn, task_id)?;
    Ok(task)
}

fn seed_default_stages(conn: &Connection, task_id: TaskId) -> Result<(), StorageError> {
    for key in StageKey::ALL {
        conn.execute(
            "INSERT INTO task_stages (task_id, stage_key, round, sort_order)
             VALUES (?1, ?2, 1, ?3)",
            params![
                task_id.as_i64(),
                key.as_str(),
                i64::try_from(key.sort_index()).unwrap_or(0),
            ],
        )?;
    }
    Ok(())
}

fn seed_default_milestones(
    conn: &Connection,
    task_id: TaskId,
    test_submit_date: Option<SimpleDate>,
    release_planned: Option<SimpleDate>,
) -> Result<(), StorageError> {
    for key in MilestoneKey::ALL {
        let planned_date = match key {
            MilestoneKey::TestSubmit => test_submit_date,
            MilestoneKey::UatDelivery => None,
            MilestoneKey::Release => release_planned,
        };
        conn.execute(
            "INSERT OR IGNORE INTO task_milestones (task_id, key, planned_date)
             VALUES (?1, ?2, ?3)",
            params![
                task_id.as_i64(),
                key.as_str(),
                planned_date.map(SimpleDate::format_iso),
            ],
        )?;
    }
    Ok(())
}

fn load_stage(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
) -> Result<TaskStage, StorageError> {
    let sql = format!(
        "SELECT {STAGE_SELECT_COLUMNS}
         FROM task_stages
         WHERE id = ?1 AND task_id = ?2"
    );
    conn.query_row(
        &sql,
        params![stage_id.as_i64(), task_id.as_i64()],
        map_stage_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::NotFound(format!("stage {}", stage_id.as_i64())))
}

fn validate_next_stage(current: &TaskStage, next: &TaskStage) -> Result<(), StorageError> {
    if next.sort_order <= current.sort_order {
        return Err(StorageError::InvalidData(
            "next stage must follow current stage".into(),
        ));
    }
    if next.started_at.is_some() || next.completed_at.is_some() {
        return Err(StorageError::InvalidData(format!(
            "next stage {} is already started or completed",
            next.id.as_i64()
        )));
    }
    Ok(())
}

fn complete_stage(
    conn: &Connection,
    task_id: TaskId,
    stage: &TaskStage,
    now: i64,
) -> Result<(), StorageError> {
    if stage.completed_at.is_some() {
        return Err(StorageError::InvalidData(format!(
            "stage {} is already completed",
            stage.id.as_i64()
        )));
    }
    conn.execute(
        "UPDATE task_stages
         SET started_at = COALESCE(started_at, ?1),
             completed_at = ?1
         WHERE id = ?2 AND task_id = ?3",
        params![now, stage.id.as_i64(), task_id.as_i64()],
    )?;
    insert_stage_event(conn, task_id, stage.id, "stage_completed", now, "")?;
    if let Some(milestone_key) = stage.stage_key.milestone() {
        upsert_milestone_actual(conn, task_id, milestone_key, now)?;
        insert_stage_event(
            conn,
            task_id,
            stage.id,
            "milestone_reached",
            now,
            milestone_key.label(),
        )?;
    }
    Ok(())
}

fn skip_stage(
    conn: &Connection,
    task_id: TaskId,
    stage: &TaskStage,
    now: i64,
) -> Result<(), StorageError> {
    if stage.completed_at.is_some() {
        return Err(StorageError::InvalidData(format!(
            "stage {} is already completed and cannot be skipped",
            stage.id.as_i64()
        )));
    }
    if stage.skipped {
        return Err(StorageError::InvalidData(format!(
            "stage {} is already skipped",
            stage.id.as_i64()
        )));
    }
    conn.execute(
        "UPDATE task_stages
         SET skipped = 1,
             ready_at = NULL,
             wait_reason = NULL
         WHERE id = ?1 AND task_id = ?2",
        params![stage.id.as_i64(), task_id.as_i64()],
    )?;
    insert_stage_event(conn, task_id, stage.id, "stage_skipped", now, "")?;
    Ok(())
}

fn insert_stage_event(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    kind: &str,
    occurred_at: i64,
    note: &str,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO task_stage_events (task_id, stage_id, kind, occurred_at, actor, note)
         VALUES (?1, ?2, ?3, ?4, '', ?5)",
        params![task_id.as_i64(), stage_id.as_i64(), kind, occurred_at, note,],
    )?;
    Ok(())
}

fn upsert_milestone_actual(
    conn: &Connection,
    task_id: TaskId,
    key: MilestoneKey,
    actual_at: i64,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO task_milestones (task_id, key, planned_date, actual_at)
         VALUES (?1, ?2, NULL, ?3)
         ON CONFLICT(task_id, key) DO UPDATE SET actual_at = excluded.actual_at",
        params![task_id.as_i64(), key.as_str(), actual_at],
    )?;
    Ok(())
}

fn upsert_milestone_planned(
    conn: &Connection,
    task_id: TaskId,
    key: MilestoneKey,
    planned_date: Option<SimpleDate>,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO task_milestones (task_id, key, planned_date)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(task_id, key) DO UPDATE SET planned_date = excluded.planned_date",
        params![
            task_id.as_i64(),
            key.as_str(),
            planned_date.map(SimpleDate::format_iso),
        ],
    )?;
    Ok(())
}

fn milestone_stage_key(key: MilestoneKey) -> StageKey {
    match key {
        MilestoneKey::TestSubmit => StageKey::Dev,
        MilestoneKey::UatDelivery => StageKey::Test,
        MilestoneKey::Release => StageKey::Release,
    }
}

fn derive_status_and_progress(stages: &[TaskStage]) -> (TaskStatus, i64) {
    let total = stages.len();
    if total == 0 {
        return (TaskStatus::Pending, 0);
    }
    let completed = stages
        .iter()
        .filter(|stage| matches!(stage.state(), StageState::Done | StageState::Skipped))
        .count();
    let progress = i64::try_from(completed * 100 / total).unwrap_or(0);
    let current = stages
        .iter()
        .filter(|stage| !matches!(stage.state(), StageState::Done | StageState::Skipped))
        .min_by_key(|stage| (stage.sort_order, stage.id.as_i64()));
    let Some(current) = current else {
        return (TaskStatus::Done, 100);
    };
    if stages
        .iter()
        .all(|stage| matches!(stage.state(), StageState::NotStarted))
    {
        return (TaskStatus::Pending, 0);
    }
    let status = match current.stage_key {
        StageKey::Design | StageKey::Dev | StageKey::Integration => TaskStatus::InProgress,
        StageKey::Test => TaskStatus::Testing,
        StageKey::Uat | StageKey::Release => TaskStatus::Uat,
    };
    (status, progress)
}

fn sync_task_status(conn: &Connection, task_id: TaskId, now: i64) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let (status, progress) = derive_status_and_progress(&stages);
    conn.execute(
        "UPDATE gantt_tasks SET status = ?1, progress = ?2, updated_at = ?3 WHERE id = ?4",
        params![status.as_str(), progress, now, task_id.as_i64()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use flux_core::{
        MilestoneKey, NewProject, NewTask, PROJECT_COLORS, ProjectId, SimpleDate, StageAction,
        StageKey, StageState, TaskPriority, TaskStatus, UpdateStage, UpdateStageWait, UpdateTask,
        WorkCalendar, unix_day_start,
    };

    use crate::{Database, ProjectRepository, TaskRepository};

    fn day(n: i64) -> SimpleDate {
        SimpleDate::from_epoch_days(20_000 + n)
    }

    fn day_ts(n: i64) -> i64 {
        unix_day_start(day(n))
    }

    #[test]
    fn crud_tasks_with_full_fields_and_cascade_delete() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db.clone());

        let project = project_repo.create(&NewProject {
            name: "Roadmap".into(),
            description: "Q1".into(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;

        let start = SimpleDate::parse_iso("2026-12-14").ok_or("valid date")?;
        let test_submit = start.add_days(3);
        let launch = start.add_days(6);
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Design Gantt".into(),
            priority: TaskPriority::P0,
            assignees: vec!["张三".into(), "李四".into()],
            dependencies: vec!["支付网关".into(), "安全评审".into()],
            expected_launch_date: Some(launch),
            start_date: start,
            test_submit_date: Some(test_submit),
            end_date: start.add_days(4),
            status: TaskStatus::InProgress,
        })?;
        assert_eq!(task.priority, TaskPriority::P0);
        assert_eq!(task.assignees, vec!["张三", "李四"]);
        assert_eq!(task.dependencies, vec!["支付网关", "安全评审"]);
        assert_eq!(task.expected_launch_date, Some(launch));
        assert_eq!(task.test_submit_date, Some(test_submit));
        assert_eq!(task.status, TaskStatus::InProgress);
        assert_eq!(task.duration_workdays(&WorkCalendar::weekday_only()), 5);
        assert!(!task.is_launch_at_risk());
        assert_eq!(task.stages.len(), StageKey::ALL.len());
        assert_eq!(task.stages[0].stage_key, StageKey::Design);
        assert_eq!(task.stages[0].state(), StageState::NotStarted);
        assert_eq!(task.milestones.len(), MilestoneKey::ALL.len());
        assert_eq!(
            task.milestone(MilestoneKey::TestSubmit)
                .and_then(|m| m.planned_date),
            Some(test_submit)
        );

        let updated = task_repo.update(
            task.id,
            &UpdateTask {
                title: "Implement Gantt".into(),
                priority: TaskPriority::P2,
                assignees: vec!["王五".into()],
                dependencies: vec!["第三方SDK".into()],
                expected_launch_date: Some(start.add_days(5)),
                start_date: start.add_days(1),
                test_submit_date: Some(start.add_days(4)),
                end_date: start.add_days(7),
                status: TaskStatus::Uat,
            },
        )?;
        assert_eq!(updated.title, "Implement Gantt");
        assert_eq!(updated.priority, TaskPriority::P2);
        assert_eq!(updated.assignees, vec!["王五"]);
        assert_eq!(updated.dependencies, vec!["第三方SDK"]);
        assert_eq!(updated.test_submit_date, Some(start.add_days(4)));
        assert_eq!(updated.status, TaskStatus::Uat);
        assert!(updated.is_launch_at_risk());
        assert_eq!(task_repo.list_by_project(project.id)?.len(), 1);

        let second = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Second Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: start,
            test_submit_date: None,
            end_date: start.add_days(2),
            status: TaskStatus::Pending,
        })?;
        task_repo.reorder(project.id, &[second.id, task.id])?;
        let reordered = task_repo.list_by_project(project.id)?;
        assert_eq!(reordered[0].id, second.id);
        assert_eq!(reordered[1].id, task.id);
        assert_eq!(reordered[0].stages.len(), StageKey::ALL.len());

        project_repo.delete(project.id)?;
        assert_eq!(task_repo.list_by_project(project.id)?.len(), 0);
        let remaining_stages: i64 = db.with_connection(|conn| {
            let count = conn.query_row("SELECT COUNT(*) FROM task_stages", [], |row| row.get(0))?;
            Ok(count)
        })?;
        assert_eq!(remaining_stages, 0);
        Ok(())
    }

    #[test]
    fn pipeline_actions_record_waits_events_and_milestones()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db.clone());

        let project = project_repo.create(&NewProject {
            name: "Pipeline".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Delivery".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: vec!["支付网关组".into()],
            expected_launch_date: Some(day(12)),
            start_date: day(0),
            test_submit_date: Some(day(3)),
            end_date: day(10),
            status: TaskStatus::Pending,
        })?;
        let stage_id = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
            task.stages
                .iter()
                .find(|stage| stage.stage_key == key)
                .map(|stage| stage.id)
                .ok_or_else(|| "missing stage".into())
        };
        let design = stage_id(StageKey::Design)?;
        let dev = stage_id(StageKey::Dev)?;
        let integration = stage_id(StageKey::Integration)?;

        assert_eq!(task.stage_display_label(), "待方案设计");

        // Start design, complete and immediately start dev.
        let started =
            task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: design }, 100)?;
        assert_eq!(started.stage_display_label(), "方案设计中");

        let moved = task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: design,
                next_stage_id: dev,
            },
            day_ts(1),
        )?;
        assert_eq!(moved.stage_display_label(), "开发中");
        let dev_stage = moved
            .stages
            .iter()
            .find(|stage| stage.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.started_date(), Some(day(1)));

        // Complete dev and leave integration waiting for the partner.
        let waiting = task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndWait {
                stage_id: dev,
                next_stage_id: integration,
                reason: Some("等待支付网关组".into()),
            },
            day_ts(3),
        )?;
        assert_eq!(waiting.stage_display_label(), "等待联调");
        let integration_stage = waiting
            .stages
            .iter()
            .find(|stage| stage.stage_key == StageKey::Integration)
            .ok_or("integration stage")?;
        assert_eq!(integration_stage.state(), StageState::Waiting);
        assert_eq!(integration_stage.ready_date(), Some(day(3)));
        assert_eq!(
            integration_stage.wait_reason.as_deref(),
            Some("等待支付网关组")
        );
        assert_eq!(
            integration_stage.wait_workdays(day(6), &WorkCalendar::weekday_only(), ProjectId(1)),
            3
        );
        assert_eq!(
            waiting
                .milestone(MilestoneKey::TestSubmit)
                .and_then(flux_core::TaskMilestone::actual_date),
            Some(day(3))
        );

        // Start integration on day 6: wait closes.
        let resumed = task_repo.apply_stage_action(
            task.id,
            &StageAction::Start {
                stage_id: integration,
            },
            day_ts(6),
        )?;
        let integration_stage = resumed
            .stages
            .iter()
            .find(|stage| stage.stage_key == StageKey::Integration)
            .ok_or("integration stage")?;
        assert_eq!(integration_stage.state(), StageState::InProgress);
        assert_eq!(integration_stage.started_date(), Some(day(6)));
        // Ready on day 3, started on day 6: only days 4 and 5 were waiting days.
        assert_eq!(
            integration_stage.wait_workdays(day(6), &WorkCalendar::weekday_only(), ProjectId(1)),
            2
        );

        // Complete the remaining stages through release.
        let test = stage_id(StageKey::Test)?;
        let uat = stage_id(StageKey::Uat)?;
        let release = stage_id(StageKey::Release)?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: integration,
                next_stage_id: test,
            },
            day_ts(8),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: test,
                next_stage_id: uat,
            },
            day_ts(10),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: uat,
                next_stage_id: release,
            },
            day_ts(11),
        )?;
        let done = task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteFinal { stage_id: release },
            day_ts(12),
        )?;
        assert!(done.is_pipeline_done());
        assert_eq!(done.stage_display_label(), "已上线");
        assert_eq!(done.status, TaskStatus::Done);
        assert_eq!(
            done.milestone(MilestoneKey::UatDelivery)
                .and_then(flux_core::TaskMilestone::actual_date),
            Some(day(10))
        );
        assert_eq!(
            done.milestone(MilestoneKey::Release)
                .and_then(|m| m.actual_at),
            Some(day_ts(12))
        );

        // Events were appended for every transition.
        let event_kinds: Vec<String> = db.with_connection(|conn| {
            let mut stmt = conn
                .prepare("SELECT kind FROM task_stage_events WHERE task_id = ?1 ORDER BY id ASC")?;
            let rows = stmt.query_map([task.id.as_i64()], |row| row.get(0))?;
            let mut kinds = Vec::new();
            for row in rows {
                kinds.push(row?);
            }
            Ok(kinds)
        })?;
        assert!(event_kinds.contains(&"wait_started".to_string()));
        assert!(event_kinds.contains(&"wait_ended".to_string()));
        assert!(event_kinds.contains(&"milestone_reached".to_string()));

        // List reload keeps stages and milestones wired up.
        let listed = task_repo.list_by_project(project.id)?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].stages.len(), StageKey::ALL.len());
        assert!(listed[0].is_pipeline_done());
        Ok(())
    }

    #[test]
    fn skip_and_jump_to_later_stages() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Skip".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Skip stages".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(5),
            status: TaskStatus::Pending,
        })?;
        let id_of = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
            task.stages
                .iter()
                .find(|stage| stage.stage_key == key)
                .map(|stage| stage.id)
                .ok_or_else(|| "missing stage".into())
        };
        let design = id_of(StageKey::Design)?;
        let test = id_of(StageKey::Test)?;
        let uat = id_of(StageKey::Uat)?;
        let release = id_of(StageKey::Release)?;

        // Jump from pending design straight to test: design/dev/integration are skipped.
        let jumped = task_repo.apply_stage_action(
            task.id,
            &StageAction::JumpTo {
                stage_id: design,
                target_stage_id: test,
            },
            day_ts(1),
        )?;
        assert_eq!(jumped.stage_display_label(), "测试中");
        let by_key = |task: &flux_core::GanttTask, key: StageKey| {
            task.stages
                .iter()
                .find(|stage| stage.stage_key == key)
                .cloned()
        };
        assert_eq!(
            by_key(&jumped, StageKey::Design).map(|s| s.state()),
            Some(StageState::Skipped)
        );
        assert_eq!(
            by_key(&jumped, StageKey::Dev).map(|s| s.state()),
            Some(StageState::Skipped)
        );
        assert_eq!(
            by_key(&jumped, StageKey::Integration).map(|s| s.state()),
            Some(StageState::Skipped)
        );
        assert_eq!(
            by_key(&jumped, StageKey::Test).map(|s| s.state()),
            Some(StageState::InProgress)
        );

        // Skip an in-progress stage without completing it.
        let skipped = task_repo.apply_stage_action(
            task.id,
            &StageAction::Skip { stage_id: test },
            day_ts(2),
        )?;
        assert_eq!(skipped.stage_display_label(), "待UAT");
        assert_eq!(
            by_key(&skipped, StageKey::Test).map(|s| s.state()),
            Some(StageState::Skipped)
        );

        // Jump from a later stage completes current in-progress stages when needed and starts target.
        task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: uat }, day_ts(2))?;
        let jumped_release = task_repo.apply_stage_action(
            task.id,
            &StageAction::JumpTo {
                stage_id: uat,
                target_stage_id: release,
            },
            day_ts(3),
        )?;
        assert_eq!(jumped_release.stage_display_label(), "上线中");
        assert_eq!(
            by_key(&jumped_release, StageKey::Uat).map(|s| s.state()),
            Some(StageState::Done)
        );
        assert_eq!(
            by_key(&jumped_release, StageKey::Release).map(|s| s.state()),
            Some(StageState::InProgress)
        );

        // Skipping the final release stage finishes the pipeline as 已完成 (not 已上线).
        let finished = task_repo.apply_stage_action(
            task.id,
            &StageAction::Skip { stage_id: release },
            day_ts(4),
        )?;
        assert_eq!(finished.stage_display_label(), "已完成");
        assert!(finished.is_pipeline_done());
        assert_eq!(finished.status, TaskStatus::Done);
        Ok(())
    }

    #[test]
    fn rollback_and_reset_stage_restores_previous_states() -> Result<(), Box<dyn std::error::Error>>
    {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Rollback".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Rollback task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(5),
            status: TaskStatus::Pending,
        })?;
        let id_of = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
            task.stages
                .iter()
                .find(|stage| stage.stage_key == key)
                .map(|stage| stage.id)
                .ok_or_else(|| "missing stage".into())
        };
        let design = id_of(StageKey::Design)?;
        let dev = id_of(StageKey::Dev)?;
        let integration = id_of(StageKey::Integration)?;
        let test = id_of(StageKey::Test)?;
        let uat = id_of(StageKey::Uat)?;
        let release = id_of(StageKey::Release)?;
        let by_key = |task: &flux_core::GanttTask, key: StageKey| {
            task.stages
                .iter()
                .find(|stage| stage.stage_key == key)
                .cloned()
        };

        task_repo.apply_stage_action(
            task.id,
            &StageAction::Start { stage_id: design },
            day_ts(1),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: design,
                next_stage_id: dev,
            },
            day_ts(2),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: dev,
                next_stage_id: integration,
            },
            day_ts(3),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: integration,
                next_stage_id: test,
            },
            day_ts(4),
        )?;
        let testing = task_repo.list_by_project(project.id)?.remove(0);
        assert_eq!(testing.stage_display_label(), "测试中");
        assert!(
            testing
                .milestone(MilestoneKey::TestSubmit)
                .and_then(|m| m.actual_at)
                .is_some()
        );

        // Roll back from testing to integration: integration reopens in progress, test is cleared.
        let rolled = task_repo.apply_stage_action(
            task.id,
            &StageAction::RollbackTo {
                target_stage_id: integration,
            },
            day_ts(5),
        )?;
        assert_eq!(rolled.stage_display_label(), "联调中");
        assert_eq!(
            by_key(&rolled, StageKey::Integration).map(|s| s.state()),
            Some(StageState::InProgress)
        );
        assert_eq!(
            by_key(&rolled, StageKey::Test).map(|s| s.state()),
            Some(StageState::NotStarted)
        );
        assert!(
            by_key(&rolled, StageKey::Test)
                .and_then(|s| s.started_at)
                .is_none()
        );
        assert!(
            rolled
                .milestone(MilestoneKey::TestSubmit)
                .and_then(|m| m.actual_at)
                .is_some()
        );

        // Reset the current integration stage back to not-started.
        let reset = task_repo.apply_stage_action(
            task.id,
            &StageAction::ResetStage {
                stage_id: integration,
            },
            day_ts(5),
        )?;
        assert_eq!(reset.stage_display_label(), "待联调");
        assert_eq!(
            by_key(&reset, StageKey::Integration).map(|s| s.state()),
            Some(StageState::NotStarted)
        );

        // Advance again to UAT, then roll back to test: UAT delivery milestone must be cleared.
        task_repo.apply_stage_action(
            task.id,
            &StageAction::Start {
                stage_id: integration,
            },
            day_ts(6),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: integration,
                next_stage_id: test,
            },
            day_ts(7),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: test,
                next_stage_id: uat,
            },
            day_ts(8),
        )?;
        let rolled_test = task_repo.apply_stage_action(
            task.id,
            &StageAction::RollbackTo {
                target_stage_id: test,
            },
            day_ts(9),
        )?;
        assert_eq!(rolled_test.stage_display_label(), "测试中");
        assert_eq!(
            by_key(&rolled_test, StageKey::Uat).map(|s| s.state()),
            Some(StageState::NotStarted)
        );
        assert!(
            rolled_test
                .milestone(MilestoneKey::UatDelivery)
                .and_then(|m| m.actual_at)
                .is_none()
        );

        // Complete everything, then roll back from 已上线 to test.
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: test,
                next_stage_id: uat,
            },
            day_ts(10),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: uat,
                next_stage_id: release,
            },
            day_ts(11),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteFinal { stage_id: release },
            day_ts(12),
        )?;
        let rolled_from_done = task_repo.apply_stage_action(
            task.id,
            &StageAction::RollbackTo {
                target_stage_id: test,
            },
            day_ts(13),
        )?;
        assert_eq!(rolled_from_done.stage_display_label(), "测试中");
        assert_eq!(
            by_key(&rolled_from_done, StageKey::Release).map(|s| s.state()),
            Some(StageState::NotStarted)
        );
        assert!(
            rolled_from_done
                .milestone(MilestoneKey::Release)
                .and_then(|m| m.actual_at)
                .is_none()
        );
        assert!(
            rolled_from_done
                .milestone(MilestoneKey::UatDelivery)
                .and_then(|m| m.actual_at)
                .is_none()
        );
        assert!(
            rolled_from_done
                .milestone(MilestoneKey::TestSubmit)
                .and_then(|m| m.actual_at)
                .is_some()
        );
        Ok(())
    }

    #[test]
    fn update_stage_dates_and_delete_stage() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Edit".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Edit task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(5),
            status: TaskStatus::Pending,
        })?;
        let id_of = |key: StageKey| -> Result<flux_core::StageId, Box<dyn std::error::Error>> {
            task.stages
                .iter()
                .find(|stage| stage.stage_key == key)
                .map(|stage| stage.id)
                .ok_or_else(|| "missing stage".into())
        };
        let design = id_of(StageKey::Design)?;
        let dev = id_of(StageKey::Dev)?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::Start { stage_id: design },
            day_ts(1),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: design,
                next_stage_id: dev,
            },
            day_ts(2),
        )?;

        let noon = |n: i64| unix_day_start(day(n)).saturating_add(43_200);
        let edited = task_repo.update_stage(
            task.id,
            dev,
            &UpdateStage {
                started_at: Some(noon(2)),
                completed_at: Some(noon(5)),
                note: Some("延后两天".into()),
                assignees: vec!["张三".into(), "李四".into()],
            },
            day_ts(6),
        )?;
        let dev_stage = edited
            .stages
            .iter()
            .find(|stage| stage.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.started_at, Some(noon(2)));
        assert_eq!(dev_stage.completed_at, Some(noon(5)));
        assert_eq!(dev_stage.note.as_deref(), Some("延后两天"));
        assert_eq!(dev_stage.assignees, vec!["张三", "李四"]);
        assert_eq!(edited.assignees, vec!["张三", "李四"]);
        assert_eq!(
            edited
                .milestone(MilestoneKey::TestSubmit)
                .and_then(|m| m.actual_at),
            Some(noon(5))
        );

        // Adding another stage assignee merges without duplicating existing task assignees.
        let merged = task_repo.update_stage(
            task.id,
            dev,
            &UpdateStage {
                started_at: Some(noon(2)),
                completed_at: Some(noon(5)),
                note: Some("延后两天".into()),
                assignees: vec!["张三".into(), "王五".into()],
            },
            day_ts(6),
        )?;
        assert_eq!(merged.assignees, vec!["张三", "李四", "王五"]);

        // Clearing stage assignees keeps existing task assignees intact.
        let reopened = task_repo.update_stage(
            task.id,
            dev,
            &UpdateStage {
                started_at: Some(noon(2)),
                completed_at: None,
                note: None,
                assignees: Vec::new(),
            },
            day_ts(7),
        )?;
        assert_eq!(reopened.assignees, vec!["张三", "李四", "王五"]);
        assert_eq!(
            reopened
                .milestone(MilestoneKey::TestSubmit)
                .and_then(|m| m.actual_at),
            None
        );

        // Delete removes the stage from the flow even when it was in progress.
        let deleted = task_repo.apply_stage_action(
            task.id,
            &StageAction::Delete { stage_id: dev },
            day_ts(8),
        )?;
        let dev_stage = deleted
            .stages
            .iter()
            .find(|stage| stage.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.state(), StageState::Skipped);
        assert_eq!(deleted.stage_display_label(), "待联调");
        Ok(())
    }

    #[test]
    fn editing_stage_completion_resyncs_next_stage_wait_anchor()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Wait anchor".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(5),
            status: TaskStatus::Pending,
        })?;
        let design = task.stages[0].id;
        let dev = task.stages[1].id;

        task_repo.apply_stage_action(
            task.id,
            &StageAction::Start { stage_id: design },
            day_ts(1),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndWait {
                stage_id: design,
                next_stage_id: dev,
                reason: Some("等待环境就绪".into()),
            },
            day_ts(2),
        )?;

        let noon = |n: i64| unix_day_start(day(n)).saturating_add(43_200);
        let edited = task_repo.update_stage(
            task.id,
            design,
            &UpdateStage {
                started_at: Some(noon(1)),
                completed_at: Some(noon(3)),
                note: None,
                assignees: Vec::new(),
            },
            day_ts(4),
        )?;
        let dev_stage = edited
            .stages
            .iter()
            .find(|s| s.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.ready_date(), Some(day(3)));
        assert_eq!(dev_stage.state(), StageState::Waiting);

        // Reopening the completed stage clears the waiting successor's wait state.
        let reopened = task_repo.update_stage(
            task.id,
            design,
            &UpdateStage {
                started_at: Some(noon(1)),
                completed_at: None,
                note: None,
                assignees: Vec::new(),
            },
            day_ts(4),
        )?;
        let dev_stage = reopened
            .stages
            .iter()
            .find(|s| s.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.ready_date(), None);
        assert_eq!(dev_stage.state(), StageState::NotStarted);
        assert_eq!(dev_stage.wait_reason, None);

        // Re-complete design, then backdate/forward-date its completion after dev started.
        task_repo.update_stage(
            task.id,
            design,
            &UpdateStage {
                started_at: Some(noon(1)),
                completed_at: Some(noon(3)),
                note: None,
                assignees: Vec::new(),
            },
            day_ts(4),
        )?;
        task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: dev }, day_ts(5))?;
        let resynced = task_repo.update_stage(
            task.id,
            design,
            &UpdateStage {
                started_at: Some(noon(1)),
                completed_at: Some(noon(4)),
                note: None,
                assignees: Vec::new(),
            },
            day_ts(5),
        )?;
        let dev_stage = resynced
            .stages
            .iter()
            .find(|s| s.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.ready_date(), Some(day(4)));
        assert_eq!(
            dev_stage.wait_workdays(day(5), &WorkCalendar::weekday_only(), ProjectId(1)),
            0
        );

        let resynced = task_repo.update_stage(
            task.id,
            design,
            &UpdateStage {
                started_at: Some(noon(1)),
                completed_at: Some(noon(3)),
                note: None,
                assignees: Vec::new(),
            },
            day_ts(5),
        )?;
        let dev_stage = resynced
            .stages
            .iter()
            .find(|s| s.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.ready_date(), Some(day(3)));
        assert_eq!(
            dev_stage.wait_workdays(day(5), &WorkCalendar::weekday_only(), ProjectId(1)),
            1
        );
        Ok(())
    }

    #[test]
    fn stage_expected_delivery_can_be_set_updated_and_cleared()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Expected".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(5),
            status: TaskStatus::Pending,
        })?;
        let design = task.stages[0].id;
        assert_eq!(task.stages[0].planned_end, None);

        let updated = task_repo.update_stage_plan(
            task.id,
            design,
            &flux_core::UpdateStagePlan {
                planned_end: Some(day(4)),
            },
            day_ts(1),
        )?;
        assert_eq!(updated.stages[0].planned_end, Some(day(4)));

        let moved = task_repo.update_stage_plan(
            task.id,
            design,
            &flux_core::UpdateStagePlan {
                planned_end: Some(day(6)),
            },
            day_ts(2),
        )?;
        assert_eq!(moved.stages[0].planned_end, Some(day(6)));

        let cleared = task_repo.update_stage_plan(
            task.id,
            design,
            &flux_core::UpdateStagePlan { planned_end: None },
            day_ts(3),
        )?;
        assert_eq!(cleared.stages[0].planned_end, None);
        Ok(())
    }

    #[test]
    fn wait_info_can_be_updated_before_and_after_wait_ends()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Wait info".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(5),
            status: TaskStatus::Pending,
        })?;
        let design = task.stages[0].id;
        let dev = task.stages[1].id;
        let integration = task.stages[2].id;

        task_repo.apply_stage_action(
            task.id,
            &StageAction::Start { stage_id: design },
            day_ts(1),
        )?;
        task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndWait {
                stage_id: design,
                next_stage_id: dev,
                reason: Some("等待环境就绪".into()),
            },
            day_ts(2),
        )?;

        // Edit while still waiting.
        let waiting = task_repo.update_stage_wait(
            task.id,
            dev,
            &UpdateStageWait {
                reason: Some("  等支付网关组联调环境  ".into()),
            },
            day_ts(3),
        )?;
        let dev_stage = waiting
            .stages
            .iter()
            .find(|stage| stage.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(
            dev_stage.wait_reason.as_deref(),
            Some("等支付网关组联调环境")
        );
        assert_eq!(dev_stage.ready_date(), Some(day(2)));
        assert_eq!(dev_stage.state(), StageState::Waiting);

        // Wait has ended; the historical wait info stays editable.
        task_repo.apply_stage_action(task.id, &StageAction::Start { stage_id: dev }, day_ts(4))?;
        let edited = task_repo.update_stage_wait(
            task.id,
            dev,
            &UpdateStageWait {
                reason: Some("等待发布窗口".into()),
            },
            day_ts(5),
        )?;
        let dev_stage = edited
            .stages
            .iter()
            .find(|stage| stage.stage_key == StageKey::Dev)
            .ok_or("dev stage")?;
        assert_eq!(dev_stage.wait_reason.as_deref(), Some("等待发布窗口"));
        assert_eq!(dev_stage.started_date(), Some(day(4)));
        assert_eq!(
            dev_stage.wait_workdays(day(5), &WorkCalendar::weekday_only(), ProjectId(1)),
            1
        );

        // A stage without a wait record cannot be edited through this path.
        let rejected = task_repo.update_stage_wait(
            task.id,
            integration,
            &UpdateStageWait {
                reason: Some("其他原因".into()),
            },
            day_ts(5),
        );
        assert!(rejected.is_err());
        Ok(())
    }

    #[test]
    fn invalid_transitions_are_rejected() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Guards".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: day(0),
            test_submit_date: None,
            end_date: day(2),
            status: TaskStatus::Pending,
        })?;
        let design = task.stages[0].id;
        let dev = task.stages[1].id;

        // Completing backwards is invalid.
        let result = task_repo.apply_stage_action(
            task.id,
            &StageAction::CompleteAndStart {
                stage_id: dev,
                next_stage_id: design,
            },
            day_ts(1),
        );
        assert!(result.is_err());

        // Unknown task is rejected.
        let missing = task_repo.apply_stage_action(
            flux_core::TaskId(9999),
            &StageAction::CompleteFinal { stage_id: design },
            day_ts(1),
        );
        assert!(missing.is_err());
        Ok(())
    }

    #[test]
    fn task_groups_crud_reorder_and_auto_prune() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Groups".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let make_task = |title: &str| {
            task_repo.create(&NewTask {
                project_id: project.id,
                title: title.into(),
                priority: TaskPriority::P1,
                assignees: Vec::new(),
                dependencies: Vec::new(),
                expected_launch_date: None,
                start_date: day(0),
                test_submit_date: None,
                end_date: day(3),
                status: TaskStatus::Pending,
            })
        };
        let web = make_task("Web 端")?;
        let solo = make_task("独立任务")?;
        let app = make_task("App 端")?;

        let group = task_repo.create_group(
            project.id,
            "支付改版",
            flux_core::GROUP_COLORS[1],
            &[web.id, app.id],
            &[web.id, app.id, solo.id],
        )?;
        assert_eq!(group.name, "支付改版");
        assert_eq!(group.color_hex, flux_core::GROUP_COLORS[1]);

        let tasks = task_repo.list_by_project(project.id)?;
        assert_eq!(tasks[0].id, web.id);
        assert_eq!(tasks[0].group_id, Some(group.id));
        assert_eq!(tasks[1].id, app.id);
        assert_eq!(tasks[1].group_id, Some(group.id));
        assert_eq!(tasks[2].id, solo.id);
        assert_eq!(tasks[2].group_id, None);

        let renamed = task_repo.rename_group(group.id, "订单支付 2.0")?;
        assert_eq!(renamed.name, "订单支付 2.0");
        let recolored = task_repo.update_group_color(group.id, flux_core::GROUP_COLORS[3])?;
        assert_eq!(recolored.color_hex, flux_core::GROUP_COLORS[3]);

        // Removing one task from a 2-task group leaves < 2 tasks and dissolves the group.
        task_repo.set_task_group_and_reorder(
            project.id,
            web.id,
            None,
            &[web.id, app.id, solo.id],
        )?;
        assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 0);
        let after_auto_dissolve = task_repo.list_by_project(project.id)?;
        assert!(after_auto_dissolve.iter().all(|t| t.group_id.is_none()));

        // Creating and dissolving a group keeps all tasks intact.
        let group2 = task_repo.create_group(
            project.id,
            "搜索优化",
            flux_core::GROUP_COLORS[0],
            &[web.id, solo.id],
            &[web.id, solo.id, app.id],
        )?;
        task_repo.dissolve_group(group2.id)?;
        assert_eq!(task_repo.list_groups_by_project(project.id)?.len(), 0);
        let after_dissolve = task_repo.list_by_project(project.id)?;
        assert_eq!(after_dissolve.len(), 3);
        assert!(after_dissolve.iter().all(|t| t.group_id.is_none()));
        Ok(())
    }
}
