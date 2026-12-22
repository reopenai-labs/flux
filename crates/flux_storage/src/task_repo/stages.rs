use super::STAGE_BY_ID_SQL;
use super::TaskRepository;
use crate::StorageError;
use crate::project_repo::upsert_members_active;
use flux_core::CivilDate;
use flux_core::MilestoneKey;
use flux_core::StageAction;
use flux_core::StageId;
use flux_core::StageKey;
use flux_core::StageState;
use flux_core::Task;
use flux_core::TaskId;
use flux_core::TaskStage;
use flux_core::TaskStatus;
use flux_core::UpdateStage;
use flux_core::UpdateStagePlan;
use flux_core::UpdateStageWait;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::params;

use super::mapping::fetch_task_with_pipeline;
use super::mapping::fetch_task_with_pipeline_stages;
use super::mapping::map_stage_row;
use super::mapping::query_stages_for_task;
use super::mapping::serialize_string_list;

impl TaskRepository {
    pub fn ensure_stages(&self, task_id: TaskId) -> Result<Task, StorageError> {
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
                seed_default_milestones(tx, task_id, None)?;
            }
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    pub fn update_stage(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStage,
        now: i64,
    ) -> Result<Task, StorageError> {
        self.db.with_transaction(|tx| {
            update_stage_record(tx, task_id, stage_id, input, now)?;
            let stages = finalize_stage_transaction(tx, task_id, now)?;
            extend_task_start_date(tx, task_id, now)?;
            fetch_task_with_pipeline_stages(tx, task_id, &stages)
        })
    }

    /// Updates stage fields and optional wait metadata inside a single transaction.
    ///
    /// If the wait update is rejected, the stage edit is rolled back as well so
    /// callers never observe a partially committed stage update.
    pub fn update_stage_with_wait(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStage,
        wait_update: Option<&UpdateStageWait>,
        now: i64,
    ) -> Result<Task, StorageError> {
        self.db.with_transaction(|tx| {
            update_stage_record(tx, task_id, stage_id, input, now)?;
            let mut stages = finalize_stage_transaction(tx, task_id, now)?;
            if let Some(wait_update) = wait_update {
                apply_stage_wait_update(tx, task_id, stage_id, wait_update, &mut stages)?;
            }
            extend_task_start_date(tx, task_id, now)?;
            fetch_task_with_pipeline_stages(tx, task_id, &stages)
        })
    }

    pub fn update_stage_plan(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStagePlan,
        now: i64,
    ) -> Result<Task, StorageError> {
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
                    input.planned_end.map(CivilDate::format_iso),
                    stage.id.as_i64(),
                    task_id.as_i64(),
                ],
            )?;
            if stage.stage_key == StageKey::Release {
                tx.execute(
                    "UPDATE gantt_tasks SET updated_at = ?1 WHERE id = ?2",
                    params![now, task_id.as_i64()],
                )?;
                upsert_milestone_planned(tx, task_id, MilestoneKey::Release, input.planned_end)?;
            }
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    pub fn update_stage_wait(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStageWait,
        now: i64,
    ) -> Result<Task, StorageError> {
        self.db.with_transaction(|tx| {
            let mut stages = query_stages_for_task(tx, task_id)?;
            apply_stage_wait_update(tx, task_id, stage_id, input, &mut stages)?;
            let stages = finalize_stage_transaction(tx, task_id, now)?;
            fetch_task_with_pipeline_stages(tx, task_id, &stages)
        })
    }

    pub fn apply_stage_action(
        &self,
        task_id: TaskId,
        action: &StageAction,
        now: i64,
    ) -> Result<Task, StorageError> {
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
                StageAction::Start { stage_id } => apply_start(tx, task_id, *stage_id, now)?,
                StageAction::Complete {
                    stage_id,
                    next_wait_reason,
                } => apply_complete(tx, task_id, *stage_id, next_wait_reason.as_deref(), now)?,
                StageAction::CompleteAndStart {
                    stage_id,
                    next_stage_id,
                } => apply_complete_and_start(tx, task_id, *stage_id, *next_stage_id, now)?,
                StageAction::JumpTo {
                    target_stage_id,
                    start_immediately,
                } => {
                    apply_jump_to(tx, task_id, *target_stage_id, *start_immediately, now)?;
                }
                StageAction::ResetStage { stage_id } => apply_reset_stage(tx, task_id, *stage_id)?,
                StageAction::RollbackTo { target_stage_id } => {
                    apply_rollback_to(tx, task_id, *target_stage_id)?;
                }
                StageAction::Delete { stage_id } => apply_delete_stage(tx, task_id, *stage_id)?,
            }
            let stages = finalize_stage_transaction(tx, task_id, now)?;
            extend_task_start_date(tx, task_id, now)?;
            fetch_task_with_pipeline_stages(tx, task_id, &stages)
        })
    }
}

fn update_stage_record(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    input: &UpdateStage,
    now: i64,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let stage = find_stage(&stages, stage_id)?;
    validate_stage_update(&stages, &stage, input)?;
    let note = input
        .note
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let assignees_json = serialize_string_list(&input.assignees, "stage_assignees")?;
    conn.execute(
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
    merge_stage_assignees_into_task(conn, task_id, &input.assignees, now)?;
    Ok(())
}

fn apply_stage_wait_update(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    input: &UpdateStageWait,
    stages: &mut [TaskStage],
) -> Result<(), StorageError> {
    let Some(stage) = stages.iter_mut().find(|stage| stage.id == stage_id) else {
        return Err(StorageError::NotFound(format!(
            "stage {}",
            stage_id.as_i64()
        )));
    };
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
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    conn.execute(
        "UPDATE task_stages
         SET wait_reason = ?1
         WHERE id = ?2 AND task_id = ?3",
        params![reason.as_deref(), stage.id.as_i64(), task_id.as_i64()],
    )?;
    stage.wait_reason = reason;
    Ok(())
}

fn validate_stage_update(
    stages: &[TaskStage],
    stage: &TaskStage,
    input: &UpdateStage,
) -> Result<(), StorageError> {
    if stage.skipped {
        return Err(StorageError::InvalidData(format!(
            "stage {} is skipped",
            stage.id.as_i64()
        )));
    }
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
    let stage_key = (stage.sort_order, stage.id.as_i64());
    if input.started_at.is_some() || input.completed_at.is_some() {
        let has_unfinished_predecessor = stages.iter().any(|candidate| {
            let candidate_key = (candidate.sort_order, candidate.id.as_i64());
            candidate_key < stage_key && !candidate.skipped && candidate.completed_at.is_none()
        });
        if has_unfinished_predecessor {
            return Err(StorageError::InvalidData(format!(
                "stage {} has unfinished preceding stages",
                stage.id.as_i64()
            )));
        }
    }
    if stage.completed_at.is_some() && input.completed_at.is_none() {
        let has_later_progress = stages.iter().any(|candidate| {
            let candidate_key = (candidate.sort_order, candidate.id.as_i64());
            candidate_key > stage_key
                && !candidate.skipped
                && (candidate.started_at.is_some() || candidate.completed_at.is_some())
        });
        if has_later_progress {
            return Err(StorageError::InvalidData(format!(
                "stage {} cannot be reopened while later stages have progress; use rollback",
                stage.id.as_i64()
            )));
        }
    }
    Ok(())
}

/// Ensures any assignee added on a stage is also present in the task's assignee list,
/// and registers all assignees in the project member directory.
fn merge_stage_assignees_into_task(
    conn: &Connection,
    task_id: TaskId,
    assignees: &[String],
    now: i64,
) -> Result<(), StorageError> {
    if assignees.is_empty() {
        return Ok(());
    }
    let (task_assignees_raw, project_id_raw): (String, i64) = conn.query_row(
        "SELECT assignees_json, project_id FROM gantt_tasks WHERE id = ?1",
        params![task_id.as_i64()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let project_id = flux_core::ProjectId(project_id_raw);
    upsert_members_active(conn, project_id, assignees)?;
    let mut task_assignees: Vec<String> = serde_json::from_str(&task_assignees_raw)
        .map_err(|err| StorageError::InvalidData(format!("invalid task assignees_json: {err}")))?;
    let mut changed = false;
    for name in assignees {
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
    upsert_members_active(conn, project_id, &task_assignees)?;
    if changed {
        let merged_json = serialize_string_list(&task_assignees, "assignees")?;
        conn.execute(
            "UPDATE gantt_tasks SET assignees_json = ?1, updated_at = ?2 WHERE id = ?3",
            params![merged_json, now, task_id.as_i64()],
        )?;
    }
    Ok(())
}

fn find_stage(stages: &[TaskStage], stage_id: StageId) -> Result<TaskStage, StorageError> {
    stages
        .iter()
        .find(|stage| stage.id == stage_id)
        .cloned()
        .ok_or_else(|| StorageError::NotFound(format!("stage {}", stage_id.as_i64())))
}

fn current_active_stage(stages: &[TaskStage]) -> Option<&TaskStage> {
    stages
        .iter()
        .filter(|stage| !matches!(stage.state(), StageState::Done | StageState::Skipped))
        .min_by_key(|stage| stage.order_key())
}

fn require_current_stage(
    stages: &[TaskStage],
    stage_id: StageId,
) -> Result<TaskStage, StorageError> {
    let stage = find_stage(stages, stage_id)?;
    let current = current_active_stage(stages)
        .ok_or_else(|| StorageError::InvalidData("all stages are already finished".into()))?;
    if current.id != stage.id {
        return Err(StorageError::InvalidData(format!(
            "stage {} is not the current stage",
            stage_id.as_i64()
        )));
    }
    Ok(stage)
}

fn next_unskipped_after<'a>(stages: &'a [TaskStage], stage: &TaskStage) -> Option<&'a TaskStage> {
    let current_key = stage.order_key();
    stages
        .iter()
        .filter(|candidate| candidate.order_key() > current_key && !candidate.skipped)
        .min_by_key(|candidate| candidate.order_key())
}

fn mark_stage_skipped(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
) -> Result<(), StorageError> {
    conn.execute(
        "UPDATE task_stages
         SET skipped = 1,
             ready_at = NULL,
             started_at = NULL,
             completed_at = NULL,
             wait_reason = NULL
         WHERE id = ?1 AND task_id = ?2",
        params![stage_id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
}

fn apply_start(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    now: i64,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let stage = require_current_stage(&stages, stage_id)?;
    if !matches!(stage.state(), StageState::NotStarted | StageState::Waiting) {
        return Err(StorageError::InvalidData(format!(
            "stage {} can only be started from NotStarted or Waiting",
            stage_id.as_i64()
        )));
    }
    conn.execute(
        "UPDATE task_stages SET started_at = ?1 WHERE id = ?2 AND task_id = ?3",
        params![now, stage.id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
}

fn apply_complete(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    next_wait_reason: Option<&str>,
    now: i64,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let stage = require_current_stage(&stages, stage_id)?;
    if stage.state() != StageState::InProgress {
        return Err(StorageError::InvalidData(format!(
            "stage {} is not in progress",
            stage_id.as_i64()
        )));
    }
    let stage_key = stage.order_key();
    let next_stage = stages
        .iter()
        .filter(|candidate| {
            candidate.order_key() > stage_key
                && !candidate.skipped
                && candidate.started_at.is_none()
                && candidate.completed_at.is_none()
        })
        .min_by_key(|candidate| candidate.order_key())
        .cloned();
    conn.execute(
        "UPDATE task_stages SET completed_at = ?1 WHERE id = ?2 AND task_id = ?3",
        params![now, stage.id.as_i64(), task_id.as_i64()],
    )?;
    if let Some(reason) = next_wait_reason
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && let Some(next) = next_stage
    {
        conn.execute(
            "UPDATE task_stages SET wait_reason = ?1 WHERE id = ?2 AND task_id = ?3",
            params![reason, next.id.as_i64(), task_id.as_i64()],
        )?;
    }
    Ok(())
}

fn apply_complete_and_start(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    next_stage_id: StageId,
    now: i64,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let stage = require_current_stage(&stages, stage_id)?;
    if stage.state() != StageState::InProgress {
        return Err(StorageError::InvalidData(format!(
            "stage {} is not in progress",
            stage_id.as_i64()
        )));
    }
    let next = find_stage(&stages, next_stage_id)?;
    let expected_next = next_unskipped_after(&stages, &stage)
        .ok_or_else(|| StorageError::InvalidData("no next stage is available".into()))?;
    if expected_next.id != next.id {
        return Err(StorageError::InvalidData(format!(
            "stage {} is not the next unskipped stage",
            next_stage_id.as_i64()
        )));
    }
    if !matches!(next.state(), StageState::NotStarted | StageState::Waiting) {
        return Err(StorageError::InvalidData(format!(
            "stage {} must not be started, completed or skipped",
            next_stage_id.as_i64()
        )));
    }
    conn.execute(
        "UPDATE task_stages SET completed_at = ?1 WHERE id = ?2 AND task_id = ?3",
        params![now, stage.id.as_i64(), task_id.as_i64()],
    )?;
    conn.execute(
        "UPDATE task_stages
         SET started_at = ?1, wait_reason = NULL
         WHERE id = ?2 AND task_id = ?3",
        params![now, next.id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
}

fn apply_jump_to(
    conn: &Connection,
    task_id: TaskId,
    target_stage_id: StageId,
    start_immediately: bool,
    now: i64,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let target = find_stage(&stages, target_stage_id)?;
    let current = current_active_stage(&stages)
        .ok_or_else(|| StorageError::InvalidData("all stages are already finished".into()))?;
    let current_key = current.order_key();
    let target_key = target.order_key();
    if target_key <= current_key {
        return Err(StorageError::InvalidData(
            "jump target must follow the current stage".into(),
        ));
    }
    if !matches!(target.state(), StageState::NotStarted | StageState::Waiting) {
        return Err(StorageError::InvalidData(format!(
            "jump target {} is already started, completed or skipped",
            target_stage_id.as_i64()
        )));
    }
    if current.state() == StageState::InProgress {
        conn.execute(
            "UPDATE task_stages SET completed_at = ?1 WHERE id = ?2 AND task_id = ?3",
            params![now, current.id.as_i64(), task_id.as_i64()],
        )?;
    } else {
        mark_stage_skipped(conn, task_id, current.id)?;
    }
    for stage in &stages {
        let key = stage.order_key();
        if key > current_key
            && key < target_key
            && !matches!(stage.state(), StageState::Done | StageState::Skipped)
        {
            mark_stage_skipped(conn, task_id, stage.id)?;
        }
    }
    if start_immediately {
        conn.execute(
            "UPDATE task_stages SET started_at = ?1 WHERE id = ?2 AND task_id = ?3",
            params![now, target.id.as_i64(), task_id.as_i64()],
        )?;
    }
    Ok(())
}

fn apply_reset_stage(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let stage = require_current_stage(&stages, stage_id)?;
    if stage.state() != StageState::InProgress {
        return Err(StorageError::InvalidData(format!(
            "only an in-progress current stage can be reset: {}",
            stage_id.as_i64()
        )));
    }
    conn.execute(
        "UPDATE task_stages SET started_at = NULL WHERE id = ?1 AND task_id = ?2",
        params![stage.id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
}

fn apply_rollback_to(
    conn: &Connection,
    task_id: TaskId,
    target_stage_id: StageId,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let target = find_stage(&stages, target_stage_id)?;
    let current = current_active_stage(&stages);
    if let Some(current) = current
        && target.order_key() >= current.order_key()
    {
        return Err(StorageError::InvalidData(
            "rollback target must precede the current stage".into(),
        ));
    }
    match target.state() {
        StageState::Done => {
            conn.execute(
                "UPDATE task_stages SET completed_at = NULL
                 WHERE id = ?1 AND task_id = ?2",
                params![target.id.as_i64(), task_id.as_i64()],
            )?;
        }
        StageState::Skipped => {
            conn.execute(
                "UPDATE task_stages SET skipped = 0
                 WHERE id = ?1 AND task_id = ?2",
                params![target.id.as_i64(), task_id.as_i64()],
            )?;
        }
        StageState::InProgress | StageState::Waiting | StageState::NotStarted => {}
    }
    conn.execute(
        "UPDATE task_stages
         SET ready_at = NULL,
             started_at = NULL,
             completed_at = NULL,
             skipped = 0,
             wait_reason = NULL
         WHERE task_id = ?1
           AND (sort_order > ?2 OR (sort_order = ?2 AND id > ?3))",
        params![task_id.as_i64(), target.sort_order, target.id.as_i64()],
    )?;
    Ok(())
}

fn apply_delete_stage(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
) -> Result<(), StorageError> {
    let stage = load_stage(conn, task_id, stage_id)?;
    if stage.skipped {
        return Err(StorageError::InvalidData(format!(
            "stage {} is already deleted",
            stage_id.as_i64()
        )));
    }
    mark_stage_skipped(conn, task_id, stage.id)?;
    Ok(())
}

/// Enforces the single waiting-anchor invariant for every stage of a task.
///
/// The active stage (first non-done, non-skipped stage) is ready on the previous
/// completed stage's completion day; stages after it are never ready. Any time
/// `ready_at` becomes `NULL`, `wait_reason` is cleared alongside it.
fn reconcile_wait_anchors(
    conn: &Connection,
    task_id: TaskId,
    stages: &mut [TaskStage],
) -> Result<(), StorageError> {
    let mut last_completed_at: Option<i64> = None;
    let mut seen_active = false;
    for stage in stages.iter_mut() {
        let (expected_ready, clear_reason) = if stage.skipped {
            (None, true)
        } else if !seen_active {
            if let Some(ts) = stage.completed_at {
                let expected = last_completed_at;
                last_completed_at = Some(ts);
                (expected, expected.is_none())
            } else {
                seen_active = true;
                let expected = last_completed_at;
                (expected, expected.is_none())
            }
        } else {
            (None, true)
        };
        let ready_changed = stage.ready_at != expected_ready;
        let reason_changed = clear_reason && stage.wait_reason.is_some();
        if !ready_changed && !reason_changed {
            continue;
        }
        if clear_reason {
            conn.execute(
                "UPDATE task_stages
                 SET ready_at = ?1, wait_reason = NULL
                 WHERE id = ?2 AND task_id = ?3",
                params![expected_ready, stage.id.as_i64(), task_id.as_i64()],
            )?;
            stage.wait_reason = None;
        } else {
            conn.execute(
                "UPDATE task_stages SET ready_at = ?1
                 WHERE id = ?2 AND task_id = ?3",
                params![expected_ready, stage.id.as_i64(), task_id.as_i64()],
            )?;
        }
        stage.ready_at = expected_ready;
    }
    Ok(())
}

/// Syncs milestone actual timestamps with the completed state of their stages.
fn sync_milestones(
    conn: &Connection,
    task_id: TaskId,
    stages: &[TaskStage],
) -> Result<(), StorageError> {
    for key in MilestoneKey::ALL {
        let expected = stages
            .iter()
            .find(|stage| stage.stage_key == milestone_stage_key(key))
            .filter(|stage| !stage.skipped)
            .and_then(|stage| stage.completed_at);
        let existing: Option<Option<i64>> = conn
            .query_row(
                "SELECT actual_at FROM task_milestones WHERE task_id = ?1 AND key = ?2",
                params![task_id.as_i64(), key.as_str()],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?;
        let existing = existing.flatten();
        match (expected, existing) {
            (Some(ts), current) if current != Some(ts) => {
                upsert_milestone_actual(conn, task_id, key, ts)?;
            }
            (None, Some(_)) => {
                conn.execute(
                    "UPDATE task_milestones SET actual_at = NULL
                     WHERE task_id = ?1 AND key = ?2",
                    params![task_id.as_i64(), key.as_str()],
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn extend_task_start_date(
    conn: &Connection,
    task_id: TaskId,
    now: i64,
) -> Result<(), StorageError> {
    let start_raw: Option<String> = conn
        .query_row(
            "SELECT start_date FROM gantt_tasks WHERE id = ?1",
            params![task_id.as_i64()],
            |row| row.get(0),
        )
        .optional()?;
    let Some(start_raw) = start_raw else {
        return Ok(());
    };
    let Some(current_start) = CivilDate::parse_iso(&start_raw) else {
        return Ok(());
    };
    let stages = query_stages_for_task(conn, task_id)?;
    let earliest = stages
        .iter()
        .filter(|stage| !stage.skipped)
        .filter_map(TaskStage::started_date)
        .min();
    if let Some(earliest) = earliest
        && earliest < current_start
    {
        conn.execute(
            "UPDATE gantt_tasks
             SET start_date = ?1, updated_at = ?2
             WHERE id = ?3",
            params![earliest.format_iso(), now, task_id.as_i64()],
        )?;
    }
    Ok(())
}

fn finalize_stage_transaction(
    conn: &Connection,
    task_id: TaskId,
    now: i64,
) -> Result<Vec<TaskStage>, StorageError> {
    let mut stages = query_stages_for_task(conn, task_id)?;
    reconcile_wait_anchors(conn, task_id, &mut stages)?;
    sync_milestones(conn, task_id, &stages)?;
    sync_task_status_with_stages(conn, task_id, &stages, now)?;
    Ok(stages)
}

/// Idempotent backfill repairing wait anchors and milestones for stored tasks.
///
/// Preserves `gantt_tasks.updated_at` and performs no writes when data is already
/// consistent. `Database::open` guards this with a one-time marker in `app_meta`.
pub(crate) fn backfill_stage_invariants(conn: &Connection) -> Result<(), StorageError> {
    let task_ids = {
        let mut stmt = conn.prepare_cached("SELECT id FROM gantt_tasks ORDER BY id ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
        rows.collect::<Result<Vec<i64>, rusqlite::Error>>()?
    };
    for raw_id in task_ids {
        let task_id = TaskId(raw_id);
        let mut stages = query_stages_for_task(conn, task_id)?;
        if stages.is_empty() {
            continue;
        }
        reconcile_wait_anchors(conn, task_id, &mut stages)?;
        sync_milestones(conn, task_id, &stages)?;
        let status = derive_status(&stages);
        if status == TaskStatus::Done {
            let completed_date = stages
                .iter()
                .filter(|stage| !stage.skipped)
                .filter_map(|stage| stage.completed_at)
                .max()
                .map(|ts| flux_core::date_from_unix(ts).format_iso());
            conn.execute(
                "UPDATE gantt_tasks
                 SET status = ?1,
                     completed_at = COALESCE(?2, completed_at)
                 WHERE id = ?3 AND (status <> ?1 OR (completed_at IS NULL AND ?2 IS NOT NULL))",
                params![status.as_str(), completed_date, task_id.as_i64()],
            )?;
        } else {
            conn.execute(
                "UPDATE gantt_tasks
                 SET status = ?1, completed_at = NULL
                 WHERE id = ?2 AND (status <> ?1 OR completed_at IS NOT NULL)",
                params![status.as_str(), task_id.as_i64()],
            )?;
        }
    }
    Ok(())
}

pub(super) fn seed_default_stages(conn: &Connection, task_id: TaskId) -> Result<(), StorageError> {
    let mut stmt = conn.prepare_cached(
        "INSERT INTO task_stages (task_id, stage_key, sort_order)
         VALUES (?1, ?2, ?3)",
    )?;
    for key in StageKey::ALL {
        stmt.execute(params![
            task_id.as_i64(),
            key.as_str(),
            i64::try_from(key.sort_index()).unwrap_or(0),
        ])?;
    }
    Ok(())
}

pub(super) fn seed_default_milestones(
    conn: &Connection,
    task_id: TaskId,
    release_planned: Option<CivilDate>,
) -> Result<(), StorageError> {
    let mut stmt = conn.prepare_cached(
        "INSERT OR IGNORE INTO task_milestones (task_id, key, planned_date)
         VALUES (?1, ?2, ?3)",
    )?;
    for key in MilestoneKey::ALL {
        let planned_date = match key {
            MilestoneKey::Release => release_planned,
            MilestoneKey::TestSubmit | MilestoneKey::UatDelivery => None,
        };
        stmt.execute(params![
            task_id.as_i64(),
            key.as_str(),
            planned_date.map(CivilDate::format_iso),
        ])?;
    }
    Ok(())
}

pub(super) fn load_stage(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
) -> Result<TaskStage, StorageError> {
    let mut stmt = conn.prepare_cached(STAGE_BY_ID_SQL)?;
    stmt.query_row(params![stage_id.as_i64(), task_id.as_i64()], map_stage_row)
        .optional()?
        .ok_or_else(|| StorageError::NotFound(format!("stage {}", stage_id.as_i64())))
}

pub(super) fn upsert_milestone_actual(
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

pub(super) fn upsert_milestone_planned(
    conn: &Connection,
    task_id: TaskId,
    key: MilestoneKey,
    planned_date: Option<CivilDate>,
) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO task_milestones (task_id, key, planned_date)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(task_id, key) DO UPDATE SET planned_date = excluded.planned_date",
        params![
            task_id.as_i64(),
            key.as_str(),
            planned_date.map(CivilDate::format_iso),
        ],
    )?;
    Ok(())
}

pub(super) fn milestone_stage_key(key: MilestoneKey) -> StageKey {
    key.stage_key()
}

pub(super) fn derive_status(stages: &[TaskStage]) -> TaskStatus {
    if stages.is_empty() {
        return TaskStatus::Pending;
    }
    let current = stages
        .iter()
        .filter(|stage| !matches!(stage.state(), StageState::Done | StageState::Skipped))
        .min_by_key(|stage| (stage.sort_order, stage.id.as_i64()));
    let Some(current) = current else {
        return TaskStatus::Done;
    };
    if !stages
        .iter()
        .any(|stage| matches!(stage.state(), StageState::Done | StageState::InProgress))
    {
        return TaskStatus::Pending;
    }
    match current.stage_key {
        StageKey::Design | StageKey::Dev | StageKey::Integration => TaskStatus::InProgress,
        StageKey::Test => TaskStatus::Testing,
        StageKey::Uat | StageKey::Release => TaskStatus::Uat,
    }
}

pub(super) fn sync_task_status_with_stages(
    conn: &Connection,
    task_id: TaskId,
    stages: &[TaskStage],
    now: i64,
) -> Result<(), StorageError> {
    let status = derive_status(stages);
    if status == TaskStatus::Done {
        let completed_date = stages
            .iter()
            .filter(|stage| !stage.skipped)
            .filter_map(|stage| stage.completed_at)
            .max()
            .map_or_else(|| flux_core::date_from_unix(now), flux_core::date_from_unix)
            .format_iso();
        conn.execute(
            "UPDATE gantt_tasks
             SET status = ?1,
                 completed_at = ?2,
                 updated_at = ?3
             WHERE id = ?4",
            params![status.as_str(), completed_date, now, task_id.as_i64()],
        )?;
    } else {
        conn.execute(
            "UPDATE gantt_tasks
             SET status = ?1,
                 completed_at = NULL,
                 updated_at = ?2
             WHERE id = ?3",
            params![status.as_str(), now, task_id.as_i64()],
        )?;
    }
    Ok(())
}

pub(super) fn sync_task_status(
    conn: &Connection,
    task_id: TaskId,
    now: i64,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    sync_task_status_with_stages(conn, task_id, &stages, now)
}
