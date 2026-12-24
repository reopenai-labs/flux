use super::TaskRepository;
use super::mapping::{serialize_links, serialize_string_list};
use crate::StorageError;
use crate::project_repo::upsert_members_active;
use flux_core::{
    CivilDate, ProjectId, ProjectReleaseId, Task, TaskFieldSlice, TaskGroup, TaskGroupId, TaskId,
    WorkdayOverride,
};
use rusqlite::{OptionalExtension, params};
use std::collections::{HashMap, HashSet};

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
    ///
    /// Returns `Ok(true)` if the snapshot referenced a deleted release and had to
    /// gracefully fall back to `release_id = None`.
    pub fn restore_task_snapshot(&self, task: &Task) -> Result<bool, StorageError> {
        self.db.with_transaction(|tx| {
            let fallback = write_task_snapshot(tx, task)?;
            super::groups::prune_undersized_groups(tx, task.project_id)?;
            Ok(fallback)
        })
    }

    /// Applies batch-edited task fields and stage planned ends in one transaction.
    pub fn apply_batch_task_fields(
        &self,
        project_id: ProjectId,
        slices: &[TaskFieldSlice],
    ) -> Result<bool, StorageError> {
        self.db.with_transaction(|tx| {
            let fallback = write_batch_task_fields(tx, project_id, slices, false)?;
            super::groups::prune_undersized_groups(tx, project_id)?;
            Ok(fallback)
        })
    }

    /// Restores batch-edited task fields and stage planned ends without triggering
    /// the stage-start auto-extension invariant.
    pub fn restore_batch_task_fields(
        &self,
        project_id: ProjectId,
        slices: &[TaskFieldSlice],
    ) -> Result<bool, StorageError> {
        self.db.with_transaction(|tx| {
            let fallback = write_batch_task_fields(tx, project_id, slices, true)?;
            super::groups::prune_undersized_groups(tx, project_id)?;
            Ok(fallback)
        })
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
    ) -> Result<bool, StorageError> {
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
            let mut release_fallback_used = false;
            for task in tasks {
                if write_task_snapshot(tx, task)? {
                    release_fallback_used = true;
                }
            }
            apply_slots(tx, project_id, slots)?;
            for item in overrides {
                if item.project_id != Some(project_id) {
                    return Err(StorageError::InvalidData(format!(
                        "override {} does not belong to project {}",
                        item.id,
                        project_id.as_i64()
                    )));
                }
                crate::calendar_repo::write_override_row(tx, item)?;
            }
            super::groups::prune_undersized_groups(tx, project_id)?;
            Ok(release_fallback_used)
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
                    tx.execute(
                        "UPDATE gantt_tasks SET group_id = NULL WHERE project_id = ?1 AND group_id = ?2",
                        params![project_id.as_i64(), id],
                    )?;
                    tx.execute("DELETE FROM task_groups WHERE id = ?1", params![id])?;
                }
            }
            for group in groups {
                upsert_group(tx, group)?;
            }
            apply_slots(tx, project_id, slots)?;
            super::groups::prune_undersized_groups(tx, project_id)?;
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
        if trimmed.is_empty() {
            return Err(StorageError::InvalidData(
                "task group name cannot be empty".into(),
            ));
        }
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

fn resolve_restorable_release_id(
    conn: &rusqlite::Connection,
    project_id: ProjectId,
    release_id: Option<ProjectReleaseId>,
) -> Result<(Option<ProjectReleaseId>, bool), StorageError> {
    let Some(rid) = release_id else {
        return Ok((None, false));
    };
    let exists: Option<i64> = conn
        .prepare_cached("SELECT project_id FROM project_releases WHERE id = ?1")?
        .query_row(params![rid.as_i64()], |row| row.get(0))
        .optional()?;
    match exists {
        Some(owner) if owner == project_id.as_i64() => Ok((Some(rid), false)),
        Some(_) => Err(StorageError::InvalidData(format!(
            "release {} belongs to another project",
            rid.as_i64()
        ))),
        None => Ok((None, true)),
    }
}

fn write_batch_task_fields(
    tx: &rusqlite::Transaction<'_>,
    project_id: ProjectId,
    slices: &[TaskFieldSlice],
    allow_deleted_release_fallback: bool,
) -> Result<bool, StorageError> {
    let mut release_fallback_used = false;
    let mut release_cache: HashMap<ProjectReleaseId, Option<ProjectReleaseId>> = HashMap::new();
    for slice in slices {
        let row_meta: Option<(i64, String)> = tx
            .prepare_cached("SELECT project_id, status FROM gantt_tasks WHERE id = ?1")?
            .query_row(params![slice.task_id.as_i64()], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((owner, current_status)) = row_meta else {
            return Err(StorageError::InvalidData(format!(
                "task {} does not belong to project {}",
                slice.task_id.as_i64(),
                project_id.as_i64()
            )));
        };
        if owner != project_id.as_i64() {
            return Err(StorageError::InvalidData(format!(
                "task {} does not belong to project {}",
                slice.task_id.as_i64(),
                project_id.as_i64()
            )));
        }
        if !allow_deleted_release_fallback && slice.schedule.is_backlog() {
            let has_started_stage: bool = tx.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM task_stages
                    WHERE task_id = ?1
                      AND skipped = 0
                      AND (started_at IS NOT NULL OR completed_at IS NOT NULL)
                )",
                params![slice.task_id.as_i64()],
                |row| row.get(0),
            )?;
            if current_status != "pending" || has_started_stage {
                return Err(StorageError::InvalidData(
                    "进行中或已上线任务不能批量设为未排期规划事项".into(),
                ));
            }
        }
        validate_schedule_order(slice.task_id, slice.schedule)?;
        let effective_release_id = if let Some(rid) = slice.release_id {
            if let Some(cached) = release_cache.get(&rid) {
                if cached.is_none() {
                    release_fallback_used = true;
                }
                *cached
            } else {
                let (resolved, fell_back) =
                    resolve_restorable_release_id(tx, project_id, Some(rid))?;
                if fell_back && !allow_deleted_release_fallback {
                    return Err(StorageError::InvalidData(format!(
                        "release {} does not belong to project {}",
                        rid.as_i64(),
                        project_id.as_i64()
                    )));
                }
                if fell_back {
                    release_fallback_used = true;
                }
                release_cache.insert(rid, resolved);
                resolved
            }
        } else {
            None
        };
        let assignees_json = serialize_string_list(&slice.assignees, "assignees")?;
        let (start_iso, end_iso) = schedule_to_iso_pair(slice.schedule);
        tx.prepare_cached(
            "UPDATE gantt_tasks
             SET priority = ?1,
                 assignees_json = ?2,
                 start_date = ?3,
                 end_date = ?4,
                 release_id = ?5,
                 updated_at = unixepoch()
             WHERE id = ?6",
        )?
        .execute(params![
            slice.priority.as_str(),
            assignees_json,
            start_iso,
            end_iso,
            effective_release_id.map(ProjectReleaseId::as_i64),
            slice.task_id.as_i64(),
        ])?;
        upsert_members_active(tx, project_id, &slice.assignees)?;
        update_batch_stage_planned_ends(tx, slice.task_id, &slice.stage_planned_ends)?;
    }
    Ok(release_fallback_used)
}

fn update_batch_stage_planned_ends(
    tx: &rusqlite::Transaction<'_>,
    task_id: TaskId,
    stage_planned_ends: &[(flux_core::StageId, Option<CivilDate>)],
) -> Result<(), StorageError> {
    let mut stage_stmt = tx.prepare_cached(
        "UPDATE task_stages SET planned_end = ?1 WHERE id = ?2 AND task_id = ?3 AND skipped = 0",
    )?;
    let mut stage_key_stmt = tx.prepare_cached(
        "SELECT stage_key FROM task_stages WHERE id = ?1 AND task_id = ?2 AND skipped = 0",
    )?;
    for (stage_id, planned_end) in stage_planned_ends {
        let affected = stage_stmt.execute(params![
            planned_end.map(CivilDate::format_iso),
            stage_id.as_i64(),
            task_id.as_i64(),
        ])?;
        if affected == 0 {
            return Err(StorageError::InvalidData(format!(
                "stage {} is missing or skipped",
                stage_id.as_i64()
            )));
        }
        let stage_key_raw: String = stage_key_stmt
            .query_row(params![stage_id.as_i64(), task_id.as_i64()], |row| {
                row.get(0)
            })?;
        if flux_core::StageKey::parse(&stage_key_raw) == Some(flux_core::StageKey::Release) {
            super::stages::upsert_milestone_planned(
                tx,
                task_id,
                flux_core::MilestoneKey::Release,
                *planned_end,
            )?;
        }
    }
    Ok(())
}

fn validate_schedule_order(
    task_id: TaskId,
    schedule: flux_core::TaskSchedule,
) -> Result<(), StorageError> {
    if let flux_core::TaskSchedule::Scheduled {
        start_date,
        end_date,
    } = schedule
        && end_date < start_date
    {
        return Err(StorageError::InvalidData(format!(
            "task {} end_date {} precedes start_date {}",
            task_id.as_i64(),
            end_date.format_iso(),
            start_date.format_iso()
        )));
    }
    Ok(())
}

fn schedule_to_iso_pair(schedule: flux_core::TaskSchedule) -> (Option<String>, Option<String>) {
    match schedule {
        flux_core::TaskSchedule::Backlog => (None, None),
        flux_core::TaskSchedule::Scheduled {
            start_date,
            end_date,
        } => (Some(start_date.format_iso()), Some(end_date.format_iso())),
    }
}

fn validate_task_snapshot(conn: &rusqlite::Connection, task: &Task) -> Result<(), StorageError> {
    validate_schedule_order(task.id, task.schedule)?;
    let existing_owner: Option<i64> = conn
        .prepare_cached("SELECT project_id FROM gantt_tasks WHERE id = ?1")?
        .query_row(params![task.id.as_i64()], |row| row.get(0))
        .optional()?;
    if let Some(owner) = existing_owner
        && owner != task.project_id.as_i64()
    {
        return Err(StorageError::InvalidData(format!(
            "task {} already belongs to project {}",
            task.id.as_i64(),
            owner
        )));
    }
    if let Some(group_id) = task.group_id {
        let group_owner: Option<i64> = conn
            .prepare_cached("SELECT project_id FROM task_groups WHERE id = ?1")?
            .query_row(params![group_id.as_i64()], |row| row.get(0))
            .optional()?;
        if group_owner != Some(task.project_id.as_i64()) {
            return Err(StorageError::InvalidData(format!(
                "group {} does not belong to project {}",
                group_id.as_i64(),
                task.project_id.as_i64()
            )));
        }
    }
    let mut seen_stage_keys = HashSet::with_capacity(task.stages.len());
    for stage in &task.stages {
        if !seen_stage_keys.insert(stage.stage_key) {
            return Err(StorageError::InvalidData(format!(
                "duplicate stage {:?} in task {} snapshot",
                stage.stage_key,
                task.id.as_i64()
            )));
        }
        if let (Some(started), Some(completed)) = (stage.started_at, stage.completed_at)
            && completed < started
        {
            return Err(StorageError::InvalidData(format!(
                "stage {} completed_at precedes started_at in task {} snapshot",
                stage.id.as_i64(),
                task.id.as_i64()
            )));
        }
    }
    let mut ordered_stages: Vec<&flux_core::TaskStage> =
        task.stages.iter().filter(|stage| !stage.skipped).collect();
    ordered_stages.sort_by_key(|stage| (stage.sort_order, stage.id.as_i64()));
    let mut prev_completed: Option<i64> = None;
    for stage in ordered_stages {
        if let Some(started) = stage.started_at
            && let Some(prev) = prev_completed
            && started < prev
        {
            return Err(StorageError::InvalidData(format!(
                "stage {} started_at precedes previous stage completion in task {} snapshot",
                stage.id.as_i64(),
                task.id.as_i64()
            )));
        }
        if let Some(completed) = stage.completed_at {
            prev_completed = Some(prev_completed.map_or(completed, |prev| prev.max(completed)));
        }
    }
    Ok(())
}

fn write_task_snapshot(conn: &rusqlite::Connection, task: &Task) -> Result<bool, StorageError> {
    validate_task_snapshot(conn, task)?;
    let (effective_release_id, release_fallback_used) =
        resolve_restorable_release_id(conn, task.project_id, task.release_id)?;
    let assignees_json = serialize_string_list(&task.assignees, "assignees")?;
    let links_json = serialize_links(&task.links, task.links_raw_corrupted.as_deref())?;
    let completed_at = task.completed_at.map(CivilDate::format_iso);
    let (start_iso, end_iso) = schedule_to_iso_pair(task.schedule);
    conn.execute(
        "INSERT INTO gantt_tasks
            (id, project_id, title, priority, assignees_json,
             release_id, completed_at, start_date, end_date, status, sort_order, group_id,
             description, links_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(id) DO UPDATE SET
             project_id = excluded.project_id,
             title = excluded.title,
             priority = excluded.priority,
             assignees_json = excluded.assignees_json,
             release_id = excluded.release_id,
             completed_at = excluded.completed_at,
             start_date = excluded.start_date,
             end_date = excluded.end_date,
             status = excluded.status,
             sort_order = excluded.sort_order,
             group_id = excluded.group_id,
             description = excluded.description,
             links_json = excluded.links_json,
             updated_at = unixepoch()",
        params![
            task.id.as_i64(),
            task.project_id.as_i64(),
            task.title,
            task.priority.as_str(),
            assignees_json,
            effective_release_id.map(ProjectReleaseId::as_i64),
            completed_at,
            start_iso,
            end_iso,
            task.status.as_str(),
            task.sort_order,
            task.group_id.map(TaskGroupId::as_i64),
            task.description,
            links_json,
        ],
    )?;
    upsert_members_active(conn, task.project_id, &task.assignees)?;
    for stage in &task.stages {
        upsert_members_active(conn, task.project_id, &stage.assignees)?;
    }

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
             completed_at, skipped, wait_reason, note, assignees_json, blocked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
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
            i64::from(stage.blocked),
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
    drop(milestone_stmt);
    if !task.stages.is_empty() {
        super::stages::sync_task_status(conn, task.id, flux_core::now_unix_seconds())?;
    }
    Ok(release_fallback_used)
}

fn upsert_group(conn: &rusqlite::Connection, group: &TaskGroup) -> Result<(), StorageError> {
    let existing_owner: Option<i64> = conn
        .query_row(
            "SELECT project_id FROM task_groups WHERE id = ?1",
            params![group.id.as_i64()],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(owner) = existing_owner
        && owner != group.project_id.as_i64()
    {
        return Err(StorageError::InvalidData(format!(
            "task group {} belongs to another project",
            group.id.as_i64()
        )));
    }
    conn.execute(
        "INSERT INTO task_groups (id, project_id, name, color_hex)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET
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

fn apply_slots(
    conn: &rusqlite::Connection,
    project_id: ProjectId,
    slots: &[TaskOrderSlot],
) -> Result<(), StorageError> {
    let mut group_check =
        conn.prepare_cached("SELECT project_id FROM task_groups WHERE id = ?1")?;
    let mut stmt = conn.prepare_cached(
        "UPDATE gantt_tasks
         SET group_id = ?1, sort_order = ?2, updated_at = unixepoch()
         WHERE id = ?3 AND project_id = ?4",
    )?;
    for slot in slots {
        if let Some(group_id) = slot.group_id {
            let group_owner: Option<i64> = group_check
                .query_row(params![group_id.as_i64()], |row| row.get(0))
                .optional()?;
            if group_owner != Some(project_id.as_i64()) {
                return Err(StorageError::InvalidData(format!(
                    "group {} does not belong to project {}",
                    group_id.as_i64(),
                    project_id.as_i64()
                )));
            }
        }
        let affected = stmt.execute(params![
            slot.group_id.map(TaskGroupId::as_i64),
            slot.sort_order,
            slot.task_id.as_i64(),
            project_id.as_i64(),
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
