use flux_core::{CivilDate, MilestoneKey, NewTask, ProjectId, Task, TaskId, UpdateTask};
use rusqlite::{OptionalExtension, params};

use crate::{Database, StorageError};

const TASK_LIST_BY_PROJECT_SQL: &str = "SELECT id, project_id, title, priority, assignees_json, remarks_json, expected_launch_date, start_date, end_date, status, sort_order, group_id FROM gantt_tasks WHERE project_id = ?1 ORDER BY sort_order ASC, id ASC";
const TASK_BY_ID_SQL: &str = "SELECT id, project_id, title, priority, assignees_json, remarks_json, expected_launch_date, start_date, end_date, status, sort_order, group_id FROM gantt_tasks WHERE id = ?1";
const STAGE_FOR_TASK_SQL: &str = "SELECT id, task_id, stage_key, sort_order, planned_end, ready_at, started_at, completed_at, skipped, wait_reason, note, assignees_json FROM task_stages WHERE task_id = ?1 ORDER BY sort_order ASC, id ASC";
const STAGE_BY_ID_SQL: &str = "SELECT id, task_id, stage_key, sort_order, planned_end, ready_at, started_at, completed_at, skipped, wait_reason, note, assignees_json FROM task_stages WHERE id = ?1 AND task_id = ?2";
const MILESTONE_FOR_TASK_SQL: &str = "SELECT task_id, key, planned_date, actual_at FROM task_milestones WHERE task_id = ?1 ORDER BY id ASC";

#[derive(Clone)]
pub struct TaskRepository {
    db: Database,
}

use groups::prune_undersized_groups;
use mapping::fetch_task_with_pipeline;
use mapping::map_task_row;
use mapping::query_milestones_for_project;
use mapping::query_stages_for_project;
use mapping::serialize_string_list;
pub(crate) use stages::backfill_stage_invariants;
use stages::seed_default_milestones;
use stages::seed_default_stages;
use stages::sync_task_status;
use stages::upsert_milestone_planned;

impl TaskRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn list_by_project(&self, project_id: ProjectId) -> Result<Vec<Task>, StorageError> {
        self.db.with_read_transaction(|conn| {
            let mut stmt = conn.prepare_cached(TASK_LIST_BY_PROJECT_SQL)?;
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

    pub fn create(&self, input: &NewTask) -> Result<Task, StorageError> {
        let title = input.title.trim();
        let start = input.start_date;
        let end = input.end_date.max(start);
        let assignees_json = serialize_string_list(&input.assignees, "assignees")?;
        let remarks_json = serialize_string_list(&input.remarks, "remarks")?;
        let expected_launch = input.expected_launch_date.map(CivilDate::format_iso);

        self.db.with_transaction(|tx| {
            let next_order: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0)
                 FROM gantt_tasks WHERE project_id = ?1",
                params![input.project_id.as_i64()],
                |row| row.get(0),
            )?;

            tx.execute(
                "INSERT INTO gantt_tasks
                 (project_id, title, priority, assignees_json, remarks_json,
                  expected_launch_date, start_date, end_date, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    input.project_id.as_i64(),
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    remarks_json,
                    expected_launch,
                    start.format_iso(),
                    end.format_iso(),
                    next_order,
                ],
            )?;

            let task_id = TaskId(tx.last_insert_rowid());
            seed_default_stages(tx, task_id)?;
            seed_default_milestones(tx, task_id, input.expected_launch_date)?;
            sync_task_status(tx, task_id, flux_core::now_unix_seconds())?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    pub fn update(&self, id: TaskId, input: &UpdateTask) -> Result<Task, StorageError> {
        let title = input.title.trim();
        let start = input.start_date;
        let end = input.end_date.max(start);
        let assignees_json = serialize_string_list(&input.assignees, "assignees")?;
        let remarks_json = serialize_string_list(&input.remarks, "remarks")?;
        let expected_launch = input.expected_launch_date.map(CivilDate::format_iso);

        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE gantt_tasks
                 SET title = ?1,
                     priority = ?2,
                     assignees_json = ?3,
                     remarks_json = ?4,
                     expected_launch_date = ?5,
                     start_date = ?6,
                     end_date = ?7,
                     updated_at = unixepoch()
                 WHERE id = ?8",
                params![
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    remarks_json,
                    expected_launch,
                    start.format_iso(),
                    end.format_iso(),
                    id.as_i64(),
                ],
            )?;

            if affected == 0 {
                return Err(StorageError::NotFound(format!("task {}", id.as_i64())));
            }

            upsert_milestone_planned(tx, id, MilestoneKey::Release, input.expected_launch_date)?;
            sync_task_status(tx, id, flux_core::now_unix_seconds())?;

            fetch_task_with_pipeline(tx, id)
        })
    }

    pub fn delete_many(&self, ids: &[TaskId]) -> Result<(), StorageError> {
        if ids.is_empty() {
            return Ok(());
        }
        self.db.with_transaction(|tx| {
            let mut project_ids: Vec<ProjectId> = Vec::new();
            let mut deleted = 0_usize;
            for id in ids {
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
                deleted += affected;
                if affected > 0
                    && let Some(pid) = project_id
                {
                    let pid = ProjectId(pid);
                    if !project_ids.contains(&pid) {
                        project_ids.push(pid);
                    }
                }
            }
            if deleted == 0 {
                return Err(StorageError::NotFound("tasks".into()));
            }
            for pid in project_ids {
                prune_undersized_groups(tx, pid)?;
            }
            Ok(())
        })
    }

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
                prune_undersized_groups(tx, ProjectId(pid))?;
            }
            Ok(())
        })
    }
}

mod groups;
mod mapping;
mod stages;
mod undo;

pub use undo::TaskOrderSlot;

#[cfg(test)]
mod tests;
