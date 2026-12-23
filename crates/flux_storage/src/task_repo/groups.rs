use super::TaskRepository;
use crate::StorageError;
use flux_core::ProjectId;
use flux_core::TaskGroup;
use flux_core::TaskGroupId;
use flux_core::TaskId;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Row;
use rusqlite::params;
use std::collections::HashSet;

use super::mapping::conversion_error;

impl TaskRepository {
    pub fn list_groups_by_project(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<TaskGroup>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(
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

    pub fn create_group(
        &self,
        project_id: ProjectId,
        name: &str,
        color_hex: u32,
        member_ids: &[TaskId],
        ordered_task_ids: &[TaskId],
    ) -> Result<TaskGroup, StorageError> {
        let mut unique_members: Vec<TaskId> = Vec::with_capacity(member_ids.len());
        let mut seen: HashSet<TaskId> = HashSet::with_capacity(member_ids.len());
        for task_id in member_ids {
            if seen.insert(*task_id) {
                unique_members.push(*task_id);
            }
        }
        if unique_members.len() < 2 {
            return Err(StorageError::InvalidData(
                "task group requires at least 2 distinct tasks".into(),
            ));
        }
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err(StorageError::InvalidData(
                "task group name cannot be empty".into(),
            ));
        }
        self.db.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO task_groups (project_id, name, color_hex)
                 VALUES (?1, ?2, ?3)",
                params![project_id.as_i64(), trimmed_name, i64::from(color_hex)],
            )?;
            let group_id = TaskGroupId(tx.last_insert_rowid());

            let mut assign_stmt = tx.prepare_cached(
                "UPDATE gantt_tasks
                 SET group_id = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
            )?;
            let mut updated = 0_usize;
            for task_id in &unique_members {
                let rows = assign_stmt.execute(params![
                    group_id.as_i64(),
                    task_id.as_i64(),
                    project_id.as_i64()
                ])?;
                if rows == 0 {
                    return Err(StorageError::InvalidData(format!(
                        "task {} does not belong to project {}",
                        task_id.as_i64(),
                        project_id.as_i64()
                    )));
                }
                updated += rows;
            }
            drop(assign_stmt);
            if updated < 2 {
                return Err(StorageError::InvalidData(format!(
                    "task group requires at least 2 tasks in project {}",
                    project_id.as_i64()
                )));
            }

            apply_task_order(tx, project_id, ordered_task_ids)?;
            prune_undersized_groups(tx, project_id)?;

            Ok(TaskGroup {
                id: group_id,
                project_id,
                name: trimmed_name.to_string(),
                color_hex,
            })
        })
    }

    pub fn rename_group(
        &self,
        group_id: TaskGroupId,
        name: &str,
    ) -> Result<TaskGroup, StorageError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(StorageError::InvalidData(
                "task group name cannot be empty".into(),
            ));
        }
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

    pub fn dissolve_group(&self, group_id: TaskGroupId) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let project_id: Option<i64> = tx
                .query_row(
                    "SELECT project_id FROM task_groups WHERE id = ?1",
                    params![group_id.as_i64()],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(project_id) = project_id else {
                return Err(StorageError::NotFound(format!(
                    "task group {}",
                    group_id.as_i64()
                )));
            };
            tx.execute(
                "UPDATE gantt_tasks SET group_id = NULL, updated_at = unixepoch()
                 WHERE group_id = ?1 AND project_id = ?2",
                params![group_id.as_i64(), project_id],
            )?;
            tx.execute(
                "DELETE FROM task_groups WHERE id = ?1 AND project_id = ?2",
                params![group_id.as_i64(), project_id],
            )?;
            Ok(())
        })
    }

    pub fn set_task_group_and_reorder(
        &self,
        project_id: ProjectId,
        task_id: TaskId,
        group_id: Option<TaskGroupId>,
        ordered_task_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            if let Some(group_id) = group_id {
                ensure_group_in_project(tx, project_id, group_id)?;
            }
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
            prune_undersized_groups(tx, project_id)?;
            Ok(())
        })
    }

    pub fn move_tasks_group_and_reorder(
        &self,
        project_id: ProjectId,
        task_ids: &[TaskId],
        group_id: Option<TaskGroupId>,
        ordered_task_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            if let Some(group_id) = group_id {
                ensure_group_in_project(tx, project_id, group_id)?;
            }
            let mut stmt = tx.prepare_cached(
                "UPDATE gantt_tasks
                 SET group_id = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
            )?;
            for task_id in task_ids {
                let affected = stmt.execute(params![
                    group_id.map(TaskGroupId::as_i64),
                    task_id.as_i64(),
                    project_id.as_i64()
                ])?;
                if affected == 0 {
                    return Err(StorageError::InvalidData(format!(
                        "task {} does not belong to project {}",
                        task_id.as_i64(),
                        project_id.as_i64()
                    )));
                }
            }
            drop(stmt);
            apply_task_order(tx, project_id, ordered_task_ids)?;
            prune_undersized_groups(tx, project_id)?;
            Ok(())
        })
    }

    pub fn remove_tasks_from_group(
        &self,
        project_id: ProjectId,
        task_ids: &[TaskId],
        ordered_task_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.move_tasks_group_and_reorder(project_id, task_ids, None, ordered_task_ids)
    }

    pub fn reorder(
        &self,
        project_id: ProjectId,
        ordered_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.db
            .with_transaction(|tx| apply_task_order(tx, project_id, ordered_ids))
    }
}

pub(super) fn map_group_row(row: &Row<'_>) -> rusqlite::Result<TaskGroup> {
    let color_raw: i64 = row.get(3)?;
    let color_hex = u32::try_from(color_raw).map_err(|_| {
        conversion_error(
            3,
            rusqlite::types::Type::Integer,
            format!("invalid group color_hex `{color_raw}`"),
        )
    })?;
    Ok(TaskGroup {
        id: TaskGroupId(row.get(0)?),
        project_id: ProjectId(row.get(1)?),
        name: row.get(2)?,
        color_hex,
    })
}

pub(super) fn ensure_group_in_project(
    conn: &Connection,
    project_id: ProjectId,
    group_id: TaskGroupId,
) -> Result<(), StorageError> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM task_groups WHERE id = ?1 AND project_id = ?2",
        params![group_id.as_i64(), project_id.as_i64()],
        |row| row.get(0),
    )?;
    if exists == 0 {
        return Err(StorageError::InvalidData(format!(
            "task group {} does not belong to project {}",
            group_id.as_i64(),
            project_id.as_i64()
        )));
    }
    Ok(())
}

pub(super) fn apply_task_order(
    tx: &rusqlite::Transaction<'_>,
    project_id: ProjectId,
    ordered_ids: &[TaskId],
) -> Result<(), StorageError> {
    let existing: Vec<TaskId> = tx
        .prepare_cached(
            "SELECT id FROM gantt_tasks WHERE project_id = ?1 ORDER BY sort_order ASC, id ASC",
        )?
        .query_map(params![project_id.as_i64()], |row| Ok(TaskId(row.get(0)?)))?
        .collect::<Result<_, _>>()?;
    let existing_set: HashSet<TaskId> = existing.iter().copied().collect();
    let mut seen: HashSet<TaskId> = HashSet::with_capacity(ordered_ids.len());
    for id in ordered_ids {
        if !seen.insert(*id) {
            return Err(StorageError::InvalidData(format!(
                "duplicate task id {} in order",
                id.as_i64()
            )));
        }
        if !existing_set.contains(id) {
            return Err(StorageError::NotFound(format!("task {}", id.as_i64())));
        }
    }
    let mut stmt = tx.prepare_cached(
        "UPDATE gantt_tasks
         SET sort_order = ?1, updated_at = unixepoch()
         WHERE id = ?2 AND project_id = ?3",
    )?;
    for (index, id) in ordered_ids
        .iter()
        .copied()
        .chain(existing.into_iter().filter(|id| !seen.contains(id)))
        .enumerate()
    {
        let order = i64::try_from(index).unwrap_or(i64::MAX);
        stmt.execute(params![order, id.as_i64(), project_id.as_i64()])?;
    }
    Ok(())
}

pub(super) fn prune_undersized_groups(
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
