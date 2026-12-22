use flux_core::{
    MAX_TASK_LINKS, NewTask, ProjectId, ProjectReleaseId, Task, TaskId, TaskLink, TaskPatch,
    fnv1a_64, normalize_assignees, validate_external_url,
};
use rusqlite::{OptionalExtension, params};

use crate::{Database, StorageError};

const TASK_LIST_BY_PROJECT_SQL: &str = "SELECT id, project_id, title, priority, assignees_json, release_id, completed_at, start_date, end_date, status, sort_order, group_id, description, links_json FROM gantt_tasks WHERE project_id = ?1 ORDER BY sort_order ASC, id ASC";
const TASK_BY_ID_SQL: &str = "SELECT id, project_id, title, priority, assignees_json, release_id, completed_at, start_date, end_date, status, sort_order, group_id, description, links_json FROM gantt_tasks WHERE id = ?1";
const STAGE_FOR_TASK_SQL: &str = "SELECT id, task_id, stage_key, sort_order, planned_end, ready_at, started_at, completed_at, skipped, wait_reason, note, assignees_json FROM task_stages WHERE task_id = ?1 ORDER BY sort_order ASC, id ASC";
const STAGE_BY_ID_SQL: &str = "SELECT id, task_id, stage_key, sort_order, planned_end, ready_at, started_at, completed_at, skipped, wait_reason, note, assignees_json FROM task_stages WHERE id = ?1 AND task_id = ?2";
const MILESTONE_FOR_TASK_SQL: &str = "SELECT task_id, key, planned_date, actual_at FROM task_milestones WHERE task_id = ?1 ORDER BY id ASC";

#[derive(Clone)]
pub struct TaskRepository {
    db: Database,
}

use crate::project_repo::upsert_members_active;
use groups::prune_undersized_groups;
use mapping::fetch_task_with_pipeline;
use mapping::map_task_row;
pub(crate) use mapping::parse_lenient_string_list;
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
            if let Some(rid) = release_id {
                ensure_release_belongs_to_project(tx, existing.project_id, rid)?;
            }
            let start = patch.start_date.unwrap_or(existing.start_date);
            let end = patch.end_date.unwrap_or(existing.end_date).max(start);
            let description = patch
                .description
                .clone()
                .unwrap_or_else(|| existing.description.clone());
            let links_json = if let Some(links) = &patch.links {
                if existing.links_raw_corrupted.is_some() {
                    return Err(StorageError::InvalidData(
                        "关联单据数据损坏，当前为只读状态".into(),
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
                    start.format_iso(),
                    end.format_iso(),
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

fn ensure_release_belongs_to_project(
    conn: &rusqlite::Connection,
    project_id: ProjectId,
    release_id: ProjectReleaseId,
) -> Result<(), StorageError> {
    let owner: Option<i64> = conn
        .prepare_cached("SELECT project_id FROM project_releases WHERE id = ?1")?
        .query_row(params![release_id.as_i64()], |row| row.get(0))
        .optional()?;
    if owner != Some(project_id.as_i64()) {
        return Err(StorageError::InvalidData(format!(
            "release {} does not belong to project {}",
            release_id.as_i64(),
            project_id.as_i64()
        )));
    }
    Ok(())
}

mod groups;
mod mapping;
mod stages;
mod undo;

pub use undo::TaskOrderSlot;

#[cfg(test)]
mod tests;
