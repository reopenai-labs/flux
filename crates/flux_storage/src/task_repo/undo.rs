use super::TaskRepository;
use super::mapping::serialize_string_list;
use crate::StorageError;
use flux_core::{CivilDate, ProjectId, Task, TaskGroup, TaskGroupId, TaskId, WorkdayOverride};
use rusqlite::params;
use std::collections::HashSet;

/// One task's group membership and display order captured for undo/redo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskOrderSlot {
    pub task_id: TaskId,
    pub group_id: Option<TaskGroupId>,
    pub sort_order: i64,
}

impl TaskRepository {
    /// Restores a task and its full pipeline (stages and milestones) by snapshot,
    /// preserving the original task/stage primary keys.
    pub fn restore_task_snapshot(&self, task: &Task) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| write_task_snapshot(tx, task))
    }

    /// Restores soft-deleted tasks together with the group list, task slots,
    /// and task-level workday overrides captured before deletion.
    pub fn restore_deleted_tasks(
        &self,
        project_id: ProjectId,
        tasks: &[Task],
        groups: &[TaskGroup],
        slots: &[TaskOrderSlot],
        overrides: &[WorkdayOverride],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            for task in tasks {
                if task.project_id != project_id {
                    return Err(StorageError::InvalidData(format!(
                        "task {} does not belong to project {}",
                        task.id.as_i64(),
                        project_id.as_i64()
                    )));
                }
            }
            for group in groups {
                if group.project_id != project_id {
                    return Err(StorageError::InvalidData(format!(
                        "group {} does not belong to project {}",
                        group.id.as_i64(),
                        project_id.as_i64()
                    )));
                }
                upsert_group(tx, group)?;
            }
            for task in tasks {
                write_task_snapshot(tx, task)?;
            }
            apply_slots(tx, slots)?;
            for item in overrides {
                crate::calendar_repo::write_override_row(tx, item)?;
            }
            Ok(())
        })
    }

    /// Replaces the project's groups and affected task slots with a captured snapshot.
    pub fn restore_project_organization(
        &self,
        project_id: ProjectId,
        groups: &[TaskGroup],
        slots: &[TaskOrderSlot],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let mut keep: HashSet<i64> = HashSet::with_capacity(groups.len());
            for group in groups {
                if group.project_id != project_id {
                    return Err(StorageError::InvalidData(format!(
                        "group {} does not belong to project {}",
                        group.id.as_i64(),
                        project_id.as_i64()
                    )));
                }
                if !keep.insert(group.id.as_i64()) {
                    return Err(StorageError::InvalidData(format!(
                        "duplicate task group {} in snapshot",
                        group.id.as_i64()
                    )));
                }
            }
            let existing: Vec<i64> = tx
                .prepare_cached("SELECT id FROM task_groups WHERE project_id = ?1")?
                .query_map(params![project_id.as_i64()], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            for id in existing {
                if !keep.contains(&id) {
                    tx.execute("DELETE FROM task_groups WHERE id = ?1", params![id])?;
                }
            }
            for group in groups {
                upsert_group(tx, group)?;
            }
            apply_slots(tx, slots)?;
            Ok(())
        })
    }

    /// Restores a task group's name and color by id.
    pub fn restore_group_meta(
        &self,
        group_id: TaskGroupId,
        name: &str,
        color_hex: u32,
    ) -> Result<(), StorageError> {
        let trimmed = name.trim();
        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE task_groups
                 SET name = ?1, color_hex = ?2, updated_at = unixepoch()
                 WHERE id = ?3",
                params![trimmed, i64::from(color_hex), group_id.as_i64()],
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
}

fn write_task_snapshot(conn: &rusqlite::Connection, task: &Task) -> Result<(), StorageError> {
    let assignees_json = serialize_string_list(&task.assignees, "assignees")?;
    let remarks_json = serialize_string_list(&task.remarks, "remarks")?;
    let expected_launch = task.expected_launch_date.map(CivilDate::format_iso);
    conn.execute(
        "INSERT INTO gantt_tasks
            (id, project_id, title, priority, assignees_json, remarks_json,
             expected_launch_date, start_date, end_date, status, sort_order, group_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(id) DO UPDATE SET
             project_id = excluded.project_id,
             title = excluded.title,
             priority = excluded.priority,
             assignees_json = excluded.assignees_json,
             remarks_json = excluded.remarks_json,
             expected_launch_date = excluded.expected_launch_date,
             start_date = excluded.start_date,
             end_date = excluded.end_date,
             status = excluded.status,
             sort_order = excluded.sort_order,
             group_id = excluded.group_id,
             updated_at = unixepoch()",
        params![
            task.id.as_i64(),
            task.project_id.as_i64(),
            task.title,
            task.priority.as_str(),
            assignees_json,
            remarks_json,
            expected_launch,
            task.start_date.format_iso(),
            task.end_date.format_iso(),
            task.status.as_str(),
            task.sort_order,
            task.group_id.map(TaskGroupId::as_i64),
        ],
    )?;

    conn.execute(
        "DELETE FROM task_stages WHERE task_id = ?1",
        params![task.id.as_i64()],
    )?;
    conn.execute(
        "DELETE FROM task_milestones WHERE task_id = ?1",
        params![task.id.as_i64()],
    )?;

    let mut stage_stmt = conn.prepare_cached(
        "INSERT INTO task_stages
            (id, task_id, stage_key, sort_order, planned_end, ready_at, started_at,
             completed_at, skipped, wait_reason, note, assignees_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for stage in &task.stages {
        let stage_assignees = serialize_string_list(&stage.assignees, "stage_assignees")?;
        stage_stmt.execute(params![
            stage.id.as_i64(),
            task.id.as_i64(),
            stage.stage_key.as_str(),
            stage.sort_order,
            stage.planned_end.map(CivilDate::format_iso),
            stage.ready_at,
            stage.started_at,
            stage.completed_at,
            i64::from(stage.skipped),
            stage.wait_reason,
            stage.note,
            stage_assignees,
        ])?;
    }
    drop(stage_stmt);

    let mut milestone_stmt = conn.prepare_cached(
        "INSERT INTO task_milestones (task_id, key, planned_date, actual_at)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for milestone in &task.milestones {
        milestone_stmt.execute(params![
            task.id.as_i64(),
            milestone.key.as_str(),
            milestone.planned_date.map(CivilDate::format_iso),
            milestone.actual_at,
        ])?;
    }
    Ok(())
}

fn upsert_group(conn: &rusqlite::Connection, group: &TaskGroup) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO task_groups (id, project_id, name, color_hex)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET
             project_id = excluded.project_id,
             name = excluded.name,
             color_hex = excluded.color_hex,
             updated_at = unixepoch()",
        params![
            group.id.as_i64(),
            group.project_id.as_i64(),
            group.name,
            i64::from(group.color_hex),
        ],
    )?;
    Ok(())
}

fn apply_slots(conn: &rusqlite::Connection, slots: &[TaskOrderSlot]) -> Result<(), StorageError> {
    let mut stmt = conn.prepare_cached(
        "UPDATE gantt_tasks
         SET group_id = ?1, sort_order = ?2, updated_at = unixepoch()
         WHERE id = ?3",
    )?;
    for slot in slots {
        let affected = stmt.execute(params![
            slot.group_id.map(TaskGroupId::as_i64),
            slot.sort_order,
            slot.task_id.as_i64(),
        ])?;
        if affected == 0 {
            return Err(StorageError::NotFound(format!(
                "task {}",
                slot.task_id.as_i64()
            )));
        }
    }
    Ok(())
}
