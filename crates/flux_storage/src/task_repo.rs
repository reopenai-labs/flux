use flux_core::{
    MAX_TASK_LINKS, NewBacklogTask, NewTask, ProjectId, ProjectReleaseId, Task, TaskId, TaskLink,
    TaskPatch, TaskSchedule, fnv1a_64, normalize_assignees, validate_external_url,
};
use rusqlite::{OptionalExtension, params};

use crate::{Database, StorageError};

const TASK_LIST_BY_PROJECT_SQL: &str = "SELECT id, project_id, title, priority, assignees_json, release_id, completed_at, start_date, end_date, status, sort_order, group_id, description, links_json FROM gantt_tasks WHERE project_id = ?1 ORDER BY sort_order ASC, id ASC";
const TASK_BY_ID_SQL: &str = "SELECT id, project_id, title, priority, assignees_json, release_id, completed_at, start_date, end_date, status, sort_order, group_id, description, links_json FROM gantt_tasks WHERE id = ?1";
const STAGE_FOR_TASK_SQL: &str = "SELECT id, task_id, stage_key, sort_order, planned_end, ready_at, started_at, completed_at, skipped, wait_reason, note, assignees_json, blocked FROM task_stages WHERE task_id = ?1 ORDER BY sort_order ASC, id ASC";
const STAGE_BY_ID_SQL: &str = "SELECT id, task_id, stage_key, sort_order, planned_end, ready_at, started_at, completed_at, skipped, wait_reason, note, assignees_json, blocked FROM task_stages WHERE id = ?1 AND task_id = ?2";
const MILESTONE_FOR_TASK_SQL: &str = "SELECT task_id, key, planned_date, actual_at FROM task_milestones WHERE task_id = ?1 ORDER BY id ASC";

#[derive(Clone)]
pub struct TaskRepository {
    db: Database,
}

use crate::project_repo::upsert_members_active;
use groups::prune_undersized_groups;
use mapping::fetch_task_with_pipeline;
use mapping::map_task_row;
use mapping::query_milestones_for_project;
use mapping::query_stages_for_project;
use mapping::serialize_links;
use mapping::serialize_string_list;
pub(crate) use stages::backfill_stage_invariants;
use stages::seed_default_milestones;
use stages::seed_default_stages;
use stages::sync_task_status;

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
        if title.is_empty() {
            return Err(StorageError::InvalidData("任务名称不能为空".into()));
        }
        let start = input.start_date;
        let end = input.end_date.max(start);
        let assignees = normalize_assignees(&input.assignees);
        let assignees_json = serialize_string_list(&assignees, "assignees")?;

        self.db.with_transaction(|tx| {
            if let Some(release_id) = input.release_id {
                ensure_release_belongs_to_project(tx, input.project_id, release_id)?;
            }
            let next_order: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0)
                 FROM gantt_tasks WHERE project_id = ?1",
                params![input.project_id.as_i64()],
                |row| row.get(0),
            )?;

            tx.execute(
                "INSERT INTO gantt_tasks
                 (project_id, title, priority, assignees_json,
                  release_id, start_date, end_date, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    input.project_id.as_i64(),
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    input.release_id.map(ProjectReleaseId::as_i64),
                    start.format_iso(),
                    end.format_iso(),
                    next_order,
                ],
            )?;
            let task_id = TaskId(tx.last_insert_rowid());
            upsert_members_active(tx, input.project_id, &assignees)?;
            seed_default_stages(tx, task_id)?;
            seed_default_milestones(tx, task_id, None)?;
            sync_task_status(tx, task_id, flux_core::now_unix_seconds())?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    /// Creates an unscheduled Planning Backlog (规划事项) task with `start_date = NULL, end_date = NULL`.
    pub fn create_backlog(&self, input: &NewBacklogTask) -> Result<Task, StorageError> {
        let title = input.title.trim();
        if title.is_empty() {
            return Err(StorageError::InvalidData("任务名称不能为空".into()));
        }
        let assignees = normalize_assignees(&input.assignees);
        let assignees_json = serialize_string_list(&assignees, "assignees")?;

        self.db.with_transaction(|tx| {
            if let Some(release_id) = input.release_id {
                ensure_release_belongs_to_project(tx, input.project_id, release_id)?;
            }
            let next_order: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0)
                 FROM gantt_tasks WHERE project_id = ?1",
                params![input.project_id.as_i64()],
                |row| row.get(0),
            )?;

            tx.execute(
                "INSERT INTO gantt_tasks
                 (project_id, title, priority, assignees_json,
                  release_id, start_date, end_date, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, ?6)",
                params![
                    input.project_id.as_i64(),
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    input.release_id.map(ProjectReleaseId::as_i64),
                    next_order,
                ],
            )?;
            let task_id = TaskId(tx.last_insert_rowid());
            upsert_members_active(tx, input.project_id, &assignees)?;
            seed_default_stages(tx, task_id)?;
            seed_default_milestones(tx, task_id, None)?;
            sync_task_status(tx, task_id, flux_core::now_unix_seconds())?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    /// Applies a field-level patch merged against the latest stored row in one transaction.
    pub fn patch_task(&self, id: TaskId, patch: &TaskPatch) -> Result<Task, StorageError> {
        self.db.with_transaction(|tx| {
            let existing = fetch_task_with_pipeline(tx, id)?;
            let title = if let Some(raw) = &patch.title {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(StorageError::InvalidData("任务名称不能为空".into()));
                }
                trimmed.to_string()
            } else {
                existing.title.clone()
            };
            let priority = patch.priority.unwrap_or(existing.priority);
            let assignees = match &patch.assignees {
                Some(items) => normalize_assignees(items),
                None => existing.assignees.clone(),
            };
            let release_id = patch.release_id.unwrap_or(existing.release_id);
            let mut bound_release_date: Option<flux_core::CivilDate> = None;
            if let Some(rid) = release_id {
                bound_release_date =
                    ensure_release_belongs_to_project(tx, existing.project_id, rid)?;
            }
            let schedule = resolve_patched_schedule(&existing, bound_release_date, patch)?;
            let (start_iso, end_iso) = match schedule {
                TaskSchedule::Backlog => (None, None),
                TaskSchedule::Scheduled {
                    start_date,
                    end_date,
                } => (Some(start_date.format_iso()), Some(end_date.format_iso())),
            };
            let description = patch
                .description
                .clone()
                .unwrap_or_else(|| existing.description.clone());
            let links_json = if let Some(links) = &patch.links {
                if existing.links_raw_corrupted.is_some() {
                    return Err(StorageError::InvalidData(
                        "关联链接数据损坏，当前为只读状态".into(),
                    ));
                }
                if links.len() > MAX_TASK_LINKS {
                    return Err(StorageError::InvalidData(format!(
                        "单个任务最多关联 {MAX_TASK_LINKS} 条单据"
                    )));
                }
                let mut normalized = Vec::with_capacity(links.len());
                for link in links {
                    let title = link.title.trim();
                    if title.is_empty() {
                        return Err(StorageError::InvalidData("单据名称不能为空".into()));
                    }
                    let url = validate_external_url(&link.url)
                        .map_err(|err| StorageError::InvalidData(err.to_string()))?;
                    normalized.push(TaskLink {
                        title: title.to_string(),
                        url,
                    });
                }
                serialize_links(&normalized, None)?
            } else {
                serialize_links(&existing.links, existing.links_raw_corrupted.as_deref())?
            };
            let assignees_json = serialize_string_list(&assignees, "assignees")?;

            let affected = tx.execute(
                "UPDATE gantt_tasks
                 SET title = ?1,
                     priority = ?2,
                     assignees_json = ?3,
                     release_id = ?4,
                     start_date = ?5,
                     end_date = ?6,
                     description = ?7,
                     links_json = ?8,
                     updated_at = unixepoch()
                 WHERE id = ?9",
                params![
                    title,
                    priority.as_str(),
                    assignees_json,
                    release_id.map(ProjectReleaseId::as_i64),
                    start_iso,
                    end_iso,
                    description,
                    links_json,
                    id.as_i64(),
                ],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!("task {}", id.as_i64())));
            }
            upsert_members_active(tx, existing.project_id, &assignees)?;
            fetch_task_with_pipeline(tx, id)
        })
    }

    /// Toggles one Markdown task-list marker after verifying the base description hash.
    pub fn toggle_checklist_range(
        &self,
        task_id: TaskId,
        expected_base_hash: u64,
        expected_base_len: usize,
        byte_range: std::ops::Range<usize>,
        target_checked: bool,
    ) -> Result<Task, StorageError> {
        self.db.with_transaction(|tx| {
            let current: Option<String> = tx
                .query_row(
                    "SELECT description FROM gantt_tasks WHERE id = ?1",
                    params![task_id.as_i64()],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(description) = current else {
                return Err(StorageError::NotFound(format!("task {}", task_id.as_i64())));
            };
            if description.len() != expected_base_len
                || fnv1a_64(description.as_bytes()) != expected_base_hash
            {
                return Err(StorageError::Conflict(
                    "description changed before checklist toggle".into(),
                ));
            }
            let bytes = description.as_bytes();
            if byte_range.start > byte_range.end
                || byte_range.end > bytes.len()
                || byte_range.end.saturating_sub(byte_range.start) != 3
                || !description.is_char_boundary(byte_range.start)
                || !description.is_char_boundary(byte_range.end)
            {
                return Err(StorageError::Conflict(
                    "invalid checklist byte range".into(),
                ));
            }
            let marker = &bytes[byte_range.start..byte_range.end];
            if !matches!(marker, b"[ ]" | b"[x]" | b"[X]") {
                return Err(StorageError::Conflict(
                    "checklist range is not a task list marker".into(),
                ));
            }
            let replacement = if target_checked { "[x]" } else { "[ ]" };
            let mut next = String::with_capacity(description.len());
            next.push_str(&description[..byte_range.start]);
            next.push_str(replacement);
            next.push_str(&description[byte_range.end..]);
            tx.execute(
                "UPDATE gantt_tasks SET description = ?1, updated_at = unixepoch() WHERE id = ?2",
                params![next, task_id.as_i64()],
            )?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    pub fn delete_many(&self, ids: &[TaskId]) -> Result<(), StorageError> {
        if ids.is_empty() {
            return Ok(());
        }
        self.db.with_transaction(|tx| {
            let mut project_ids: std::collections::HashSet<ProjectId> =
                std::collections::HashSet::new();
            let mut deleted = 0_usize;
            for chunk in ids.chunks(500) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(", ");
                let raw_ids: Vec<rusqlite::types::Value> = chunk
                    .iter()
                    .map(|id| rusqlite::types::Value::Integer(id.as_i64()))
                    .collect();
                let select_sql = format!(
                    "SELECT DISTINCT project_id FROM gantt_tasks WHERE id IN ({placeholders})"
                );
                {
                    let mut stmt = tx.prepare(&select_sql)?;
                    let rows = stmt
                        .query_map(rusqlite::params_from_iter(raw_ids.iter()), |row| {
                            row.get::<_, i64>(0)
                        })?;
                    for row in rows {
                        project_ids.insert(ProjectId(row?));
                    }
                }
                let delete_sql = format!("DELETE FROM gantt_tasks WHERE id IN ({placeholders})");
                deleted += tx.execute(&delete_sql, rusqlite::params_from_iter(raw_ids.iter()))?;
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

fn resolve_patched_schedule(
    existing: &Task,
    bound_release_date: Option<flux_core::CivilDate>,
    patch: &TaskPatch,
) -> Result<TaskSchedule, StorageError> {
    let has_started_stage = existing.stages.iter().any(|stage| {
        !stage.skipped && (stage.started_at.is_some() || stage.completed_at.is_some())
    });
    if patch.schedule.is_none() && patch.start_date.is_none() && patch.end_date.is_none() {
        match patch.release_id {
            Some(None) if existing.status != flux_core::TaskStatus::Done && !has_started_stage => {
                return Ok(TaskSchedule::Backlog);
            }
            Some(Some(_)) if existing.schedule.is_backlog() => {
                let today = flux_core::CivilDate::today();
                let earliest_started = existing
                    .stages
                    .iter()
                    .filter(|stage| !stage.skipped)
                    .filter_map(flux_core::TaskStage::started_date)
                    .min();
                let start_date = earliest_started.map_or(today, |d| d.min(today));
                let end_date = bound_release_date
                    .filter(|&d| d >= start_date)
                    .unwrap_or_else(|| today.add_days(4).max(start_date));
                return Ok(TaskSchedule::Scheduled {
                    start_date,
                    end_date,
                });
            }
            _ => {}
        }
    }
    if let Some(explicit) = patch.schedule {
        if explicit.is_backlog() {
            if existing.status == flux_core::TaskStatus::Done {
                return Err(StorageError::InvalidData(
                    "已上线任务不能移入规划事项".into(),
                ));
            }
            let has_started_stage = existing
                .stages
                .iter()
                .any(|s| !s.skipped && (s.started_at.is_some() || s.completed_at.is_some()));
            if has_started_stage {
                return Err(StorageError::InvalidData(
                    "已有开始或完成阶段的任务不能移入规划事项".into(),
                ));
            }
        }
        return Ok(match explicit {
            TaskSchedule::Backlog => TaskSchedule::Backlog,
            TaskSchedule::Scheduled {
                start_date,
                end_date,
            } => TaskSchedule::Scheduled {
                start_date,
                end_date: end_date.max(start_date),
            },
        });
    }
    if patch.start_date.is_some() || patch.end_date.is_some() {
        return match existing.schedule {
            TaskSchedule::Scheduled {
                start_date: cur_start,
                end_date: cur_end,
            } => {
                let start_date = patch.start_date.unwrap_or(cur_start);
                let end_date = patch.end_date.unwrap_or(cur_end).max(start_date);
                Ok(TaskSchedule::Scheduled {
                    start_date,
                    end_date,
                })
            }
            TaskSchedule::Backlog => {
                let Some(start_date) = patch.start_date.or(patch.end_date) else {
                    return Err(StorageError::InvalidData(
                        "规划事项排期需要同时提供起止日期".into(),
                    ));
                };
                let end_date = patch.end_date.unwrap_or(start_date).max(start_date);
                Ok(TaskSchedule::Scheduled {
                    start_date,
                    end_date,
                })
            }
        };
    }
    Ok(existing.schedule)
}

fn ensure_release_belongs_to_project(
    conn: &rusqlite::Connection,
    project_id: ProjectId,
    release_id: ProjectReleaseId,
) -> Result<Option<flux_core::CivilDate>, StorageError> {
    let row: Option<(i64, Option<String>)> = conn
        .prepare_cached("SELECT project_id, release_date FROM project_releases WHERE id = ?1")?
        .query_row(params![release_id.as_i64()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    match row {
        Some((owner, date_raw)) if owner == project_id.as_i64() => Ok(date_raw
            .as_deref()
            .and_then(flux_core::CivilDate::parse_iso)),
        _ => Err(StorageError::InvalidData(format!(
            "release {} does not belong to project {}",
            release_id.as_i64(),
            project_id.as_i64()
        ))),
    }
}

mod groups;
mod mapping;
mod stages;
mod undo;

pub use undo::TaskOrderSlot;

#[cfg(test)]
mod tests;
