use super::STAGE_BY_ID_SQL;
use super::TaskRepository;
use crate::StorageError;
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
                let expected_launch_raw: Option<String> = tx.query_row(
                    "SELECT expected_launch_date FROM gantt_tasks WHERE id = ?1",
                    params![task_id.as_i64()],
                    |row| row.get(0),
                )?;
                seed_default_milestones(
                    tx,
                    task_id,
                    expected_launch_raw
                        .as_deref()
                        .and_then(CivilDate::parse_iso),
                )?;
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
            let stage = load_stage(tx, task_id, stage_id)?;
            validate_stage_update(&stage, input)?;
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
            merge_stage_assignees_into_task(tx, task_id, &input.assignees, now)?;
            sync_next_stage_wait_anchor(tx, task_id, stage.sort_order, input.completed_at)?;
            sync_stage_milestone_actual(tx, task_id, &stage, input.completed_at)?;
            sync_task_status(tx, task_id, now)?;
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    pub fn update_stage_plan(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStagePlan,
        _now: i64,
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
            fetch_task_with_pipeline(tx, task_id)
        })
    }

    pub fn update_stage_wait(
        &self,
        task_id: TaskId,
        stage_id: StageId,
        input: &UpdateStageWait,
        _now: i64,
    ) -> Result<Task, StorageError> {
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
            fetch_task_with_pipeline(tx, task_id)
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
            let cached_stages = match action {
                StageAction::Start { stage_id } => {
                    apply_stage_start(tx, task_id, *stage_id, now)?;
                    None
                }
                StageAction::CompleteAndStart {
                    stage_id,
                    next_stage_id,
                } => {
                    apply_complete_and_start(tx, task_id, *stage_id, *next_stage_id, now)?;
                    None
                }
                StageAction::CompleteAndWait {
                    stage_id,
                    next_stage_id,
                    reason,
                } => {
                    apply_complete_and_wait(
                        tx,
                        task_id,
                        *stage_id,
                        *next_stage_id,
                        reason.as_deref(),
                        now,
                    )?;
                    None
                }
                StageAction::CompleteFinal { stage_id } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    complete_stage(tx, task_id, &stage, now)?;
                    None
                }
                StageAction::Skip { stage_id } => {
                    let stage = load_stage(tx, task_id, *stage_id)?;
                    skip_stage(tx, task_id, &stage, now)?;
                    None
                }
                StageAction::JumpTo {
                    stage_id,
                    target_stage_id,
                } => {
                    apply_jump_to(tx, task_id, *stage_id, *target_stage_id, now)?;
                    None
                }
                StageAction::SetStageState { stage_id, state } => {
                    apply_set_stage_state(tx, task_id, *stage_id, *state, now)?;
                    None
                }
                StageAction::RollbackTo { target_stage_id } => {
                    Some(apply_rollback_to(tx, task_id, *target_stage_id)?)
                }
                StageAction::ResetStage { stage_id } => {
                    apply_reset_stage(tx, task_id, *stage_id)?;
                    None
                }
                StageAction::Delete { stage_id } => {
                    apply_delete_stage(tx, task_id, *stage_id)?;
                    None
                }
            };

            if let Some(stages) = &cached_stages {
                sync_task_status_with_stages(tx, task_id, stages, now)?;
                fetch_task_with_pipeline_stages(tx, task_id, stages)
            } else {
                sync_task_status(tx, task_id, now)?;
                fetch_task_with_pipeline(tx, task_id)
            }
        })
    }
}

fn validate_stage_update(stage: &TaskStage, input: &UpdateStage) -> Result<(), StorageError> {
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
    Ok(())
}

/// Ensures any assignee added on a stage is also present in the task's assignee list.
fn merge_stage_assignees_into_task(
    conn: &Connection,
    task_id: TaskId,
    assignees: &[String],
    now: i64,
) -> Result<(), StorageError> {
    if assignees.is_empty() {
        return Ok(());
    }
    let task_assignees_raw: String = conn.query_row(
        "SELECT assignees_json FROM gantt_tasks WHERE id = ?1",
        params![task_id.as_i64()],
        |row| row.get(0),
    )?;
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
    if changed {
        let merged_json = serialize_string_list(&task_assignees, "assignees")?;
        conn.execute(
            "UPDATE gantt_tasks SET assignees_json = ?1, updated_at = ?2 WHERE id = ?3",
            params![merged_json, now, task_id.as_i64()],
        )?;
    }
    Ok(())
}

/// The next stage becomes ready on the previous stage's completion day.
/// Keep its wait anchor in sync when the user corrects this stage's dates.
fn sync_next_stage_wait_anchor(
    conn: &Connection,
    task_id: TaskId,
    sort_order: i64,
    completed_at: Option<i64>,
) -> Result<(), StorageError> {
    let next_stage: Option<(i64, Option<i64>, Option<i64>)> = conn
        .query_row(
            "SELECT id, ready_at, started_at
             FROM task_stages
             WHERE task_id = ?1 AND sort_order > ?2 AND skipped = 0
             ORDER BY sort_order ASC, id ASC
             LIMIT 1",
            params![task_id.as_i64(), sort_order],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((next_id, next_ready_at, next_started_at)) = next_stage else {
        return Ok(());
    };
    match completed_at {
        Some(completed_at) if next_ready_at.is_some() || next_started_at.is_some() => {
            conn.execute(
                "UPDATE task_stages SET ready_at = ?1
                 WHERE id = ?2 AND task_id = ?3",
                params![completed_at, next_id, task_id.as_i64()],
            )?;
        }
        None if next_started_at.is_none() && next_ready_at.is_some() => {
            conn.execute(
                "UPDATE task_stages
                 SET ready_at = NULL,
                     wait_reason = NULL
                 WHERE id = ?1 AND task_id = ?2",
                params![next_id, task_id.as_i64()],
            )?;
        }
        _ => {}
    }
    Ok(())
}

fn sync_stage_milestone_actual(
    conn: &Connection,
    task_id: TaskId,
    stage: &TaskStage,
    completed_at: Option<i64>,
) -> Result<(), StorageError> {
    let Some(key) = stage.stage_key.milestone() else {
        return Ok(());
    };
    match completed_at {
        Some(completed_at) => upsert_milestone_actual(conn, task_id, key, completed_at)?,
        None => {
            conn.execute(
                "UPDATE task_milestones SET actual_at = NULL
                 WHERE task_id = ?1 AND key = ?2",
                params![task_id.as_i64(), key.as_str()],
            )?;
        }
    }
    Ok(())
}

fn apply_stage_start(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    now: i64,
) -> Result<(), StorageError> {
    let stage = load_stage(conn, task_id, stage_id)?;
    if stage.skipped {
        return Err(StorageError::InvalidData(format!(
            "stage {} is skipped",
            stage_id.as_i64()
        )));
    }
    if stage.completed_at.is_some() {
        return Err(StorageError::InvalidData(format!(
            "stage {} is already completed",
            stage_id.as_i64()
        )));
    }
    if stage.started_at.is_none() {
        conn.execute(
            "UPDATE task_stages SET started_at = ?1
             WHERE id = ?2 AND task_id = ?3",
            params![now, stage_id.as_i64(), task_id.as_i64()],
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
    let stage = load_stage(conn, task_id, stage_id)?;
    let next = load_stage(conn, task_id, next_stage_id)?;
    validate_next_stage(&stage, &next)?;
    complete_stage(conn, task_id, &stage, now)?;
    conn.execute(
        "UPDATE task_stages
         SET started_at = ?1,
             ready_at = NULL,
             wait_reason = NULL
         WHERE id = ?2 AND task_id = ?3",
        params![now, next.id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
}

fn apply_complete_and_wait(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    next_stage_id: StageId,
    reason: Option<&str>,
    now: i64,
) -> Result<(), StorageError> {
    let stage = load_stage(conn, task_id, stage_id)?;
    let next = load_stage(conn, task_id, next_stage_id)?;
    validate_next_stage(&stage, &next)?;
    complete_stage(conn, task_id, &stage, now)?;
    let reason = reason.map(str::trim).filter(|value| !value.is_empty());
    conn.execute(
        "UPDATE task_stages
         SET ready_at = ?1,
             started_at = NULL,
             completed_at = NULL,
             wait_reason = ?2
         WHERE id = ?3 AND task_id = ?4",
        params![now, reason, next.id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
}

fn apply_jump_to(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
    target_stage_id: StageId,
    now: i64,
) -> Result<(), StorageError> {
    let current = load_stage(conn, task_id, stage_id)?;
    let target = load_stage(conn, task_id, target_stage_id)?;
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
        complete_stage(conn, task_id, &current, now)?;
    } else if current.state() != StageState::Done {
        skip_stage(conn, task_id, &current, now)?;
    }
    let stages = query_stages_for_task(conn, task_id)?;
    for stage in stages {
        if stage.sort_order > current.sort_order
            && stage.sort_order < target.sort_order
            && !matches!(stage.state(), StageState::Done | StageState::Skipped)
        {
            skip_stage(conn, task_id, &stage, now)?;
        }
    }
    conn.execute(
        "UPDATE task_stages SET started_at = ?1
         WHERE id = ?2 AND task_id = ?3",
        params![now, target.id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
}

fn apply_set_stage_state(
    conn: &Connection,
    task_id: TaskId,
    target_stage_id: StageId,
    target_state: StageState,
    now: i64,
) -> Result<(), StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let target = stages
        .iter()
        .find(|stage| stage.id == target_stage_id)
        .cloned()
        .ok_or_else(|| StorageError::NotFound(format!("stage {}", target_stage_id.as_i64())))?;
    let current = stages
        .iter()
        .filter(|stage| !matches!(stage.state(), StageState::Done | StageState::Skipped))
        .min_by_key(|stage| (stage.sort_order, stage.id.as_i64()));
    let Some(current) = current else {
        return Err(StorageError::InvalidData(
            "all stages are already finished".into(),
        ));
    };
    let current_key = (current.sort_order, current.id.as_i64());
    let target_key = (target.sort_order, target.id.as_i64());
    if target_key < current_key {
        return Err(StorageError::InvalidData(
            "target stage must not precede current stage".into(),
        ));
    }
    let mut predecessor_completed = false;
    if current.id != target.id {
        if current.state() == StageState::InProgress {
            complete_stage(conn, task_id, current, now)?;
            predecessor_completed = true;
        } else {
            skip_stage(conn, task_id, current, now)?;
        }
        for stage in &stages {
            let stage_key = (stage.sort_order, stage.id.as_i64());
            if stage_key > current_key
                && stage_key < target_key
                && !matches!(stage.state(), StageState::Done | StageState::Skipped)
            {
                skip_stage(conn, task_id, stage, now)?;
            }
        }
    }
    // A stage reached directly after completing its predecessor is ready but
    // waiting to start, which the UI presents as a single "未开始" state.
    let effective_state = if target_state == StageState::NotStarted && predecessor_completed {
        StageState::Waiting
    } else {
        target_state
    };
    apply_target_stage_state(conn, task_id, &target, effective_state, now)
}

fn apply_target_stage_state(
    conn: &Connection,
    task_id: TaskId,
    stage: &TaskStage,
    target_state: StageState,
    now: i64,
) -> Result<(), StorageError> {
    if stage.state() == target_state {
        return Ok(());
    }
    match target_state {
        StageState::NotStarted => {
            conn.execute(
                "UPDATE task_stages
                 SET ready_at = NULL,
                     started_at = NULL,
                     completed_at = NULL,
                     skipped = 0,
                     wait_reason = NULL
                 WHERE id = ?1 AND task_id = ?2",
                params![stage.id.as_i64(), task_id.as_i64()],
            )?;
            clear_stage_milestone_actual(conn, task_id, stage)?;
        }
        StageState::Waiting => {
            conn.execute(
                "UPDATE task_stages
                 SET ready_at = ?1,
                     started_at = NULL,
                     completed_at = NULL,
                     skipped = 0,
                     wait_reason = NULL
                 WHERE id = ?2 AND task_id = ?3",
                params![now, stage.id.as_i64(), task_id.as_i64()],
            )?;
            clear_stage_milestone_actual(conn, task_id, stage)?;
        }
        StageState::InProgress => {
            conn.execute(
                "UPDATE task_stages
                 SET started_at = COALESCE(started_at, ?1),
                     completed_at = NULL,
                     skipped = 0
                 WHERE id = ?2 AND task_id = ?3",
                params![now, stage.id.as_i64(), task_id.as_i64()],
            )?;
            clear_stage_milestone_actual(conn, task_id, stage)?;
        }
        StageState::Done => {
            conn.execute(
                "UPDATE task_stages
                 SET skipped = 0,
                     started_at = COALESCE(started_at, ?1),
                     completed_at = ?1
                 WHERE id = ?2 AND task_id = ?3",
                params![now, stage.id.as_i64(), task_id.as_i64()],
            )?;
            if let Some(key) = stage.stage_key.milestone() {
                upsert_milestone_actual(conn, task_id, key, now)?;
            }
        }
        StageState::Skipped => {
            conn.execute(
                "UPDATE task_stages
                 SET skipped = 1,
                     ready_at = NULL,
                     started_at = NULL,
                     completed_at = NULL,
                     wait_reason = NULL
                 WHERE id = ?1 AND task_id = ?2",
                params![stage.id.as_i64(), task_id.as_i64()],
            )?;
            clear_stage_milestone_actual(conn, task_id, stage)?;
        }
    }
    Ok(())
}

fn clear_stage_milestone_actual(
    conn: &Connection,
    task_id: TaskId,
    stage: &TaskStage,
) -> Result<(), StorageError> {
    let Some(key) = stage.stage_key.milestone() else {
        return Ok(());
    };
    conn.execute(
        "UPDATE task_milestones SET actual_at = NULL
         WHERE task_id = ?1 AND key = ?2",
        params![task_id.as_i64(), key.as_str()],
    )?;
    Ok(())
}

fn apply_rollback_to(
    conn: &Connection,
    task_id: TaskId,
    target_stage_id: StageId,
) -> Result<Vec<TaskStage>, StorageError> {
    let stages = query_stages_for_task(conn, task_id)?;
    let target = stages
        .iter()
        .find(|stage| stage.id == target_stage_id)
        .cloned()
        .ok_or_else(|| StorageError::NotFound(format!("stage {}", target_stage_id.as_i64())))?;
    let current = stages
        .iter()
        .filter(|stage| !matches!(stage.state(), StageState::Done | StageState::Skipped))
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
         WHERE task_id = ?1 AND sort_order > ?2",
        params![task_id.as_i64(), target.sort_order],
    )?;
    let updated_stages = query_stages_for_task(conn, task_id)?;
    for key in MilestoneKey::ALL {
        let stage_key = milestone_stage_key(key);
        let is_done = updated_stages
            .iter()
            .any(|stage| stage.stage_key == stage_key && stage.state() == StageState::Done);
        if !is_done {
            conn.execute(
                "UPDATE task_milestones SET actual_at = NULL
                 WHERE task_id = ?1 AND key = ?2",
                params![task_id.as_i64(), key.as_str()],
            )?;
        }
    }
    Ok(updated_stages)
}

fn apply_reset_stage(
    conn: &Connection,
    task_id: TaskId,
    stage_id: StageId,
) -> Result<(), StorageError> {
    let stage = load_stage(conn, task_id, stage_id)?;
    if stage.completed_at.is_some() {
        return Err(StorageError::InvalidData(format!(
            "stage {} is completed and cannot be reset",
            stage.id.as_i64()
        )));
    }
    let current = query_stages_for_task(conn, task_id)?
        .into_iter()
        .filter(|candidate| !matches!(candidate.state(), StageState::Done | StageState::Skipped))
        .min_by_key(|candidate| (candidate.sort_order, candidate.id.as_i64()));
    if current.map(|candidate| candidate.id) != Some(stage.id) {
        return Err(StorageError::InvalidData(
            "only the current stage can be reset".into(),
        ));
    }
    conn.execute(
        "UPDATE task_stages
         SET ready_at = NULL,
             started_at = NULL,
             completed_at = NULL,
             skipped = 0,
             wait_reason = NULL
         WHERE id = ?1 AND task_id = ?2",
        params![stage.id.as_i64(), task_id.as_i64()],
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
            stage.id.as_i64()
        )));
    }
    conn.execute(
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
        conn.execute(
            "UPDATE task_milestones SET actual_at = NULL
             WHERE task_id = ?1 AND key = ?2",
            params![task_id.as_i64(), key.as_str()],
        )?;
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

pub(super) fn validate_next_stage(
    current: &TaskStage,
    next: &TaskStage,
) -> Result<(), StorageError> {
    if next.sort_order <= current.sort_order {
        return Err(StorageError::InvalidData(
            "next stage must follow current stage".into(),
        ));
    }
    if next.skipped {
        return Err(StorageError::InvalidData(format!(
            "next stage {} is skipped",
            next.id.as_i64()
        )));
    }
    if next.started_at.is_some() || next.completed_at.is_some() {
        return Err(StorageError::InvalidData(format!(
            "next stage {} is already started or completed",
            next.id.as_i64()
        )));
    }
    Ok(())
}

pub(super) fn complete_stage(
    conn: &Connection,
    task_id: TaskId,
    stage: &TaskStage,
    now: i64,
) -> Result<(), StorageError> {
    if stage.skipped {
        return Err(StorageError::InvalidData(format!(
            "stage {} is skipped",
            stage.id.as_i64()
        )));
    }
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
    if let Some(milestone_key) = stage.stage_key.milestone() {
        upsert_milestone_actual(conn, task_id, milestone_key, now)?;
    }
    Ok(())
}

pub(super) fn skip_stage(
    conn: &Connection,
    task_id: TaskId,
    stage: &TaskStage,
    now: i64,
) -> Result<(), StorageError> {
    let _ = now;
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
             started_at = NULL,
             wait_reason = NULL
         WHERE id = ?1 AND task_id = ?2",
        params![stage.id.as_i64(), task_id.as_i64()],
    )?;
    Ok(())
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
    match key {
        MilestoneKey::TestSubmit => StageKey::Dev,
        MilestoneKey::UatDelivery => StageKey::Test,
        MilestoneKey::Release => StageKey::Release,
    }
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
    if stages
        .iter()
        .all(|stage| matches!(stage.state(), StageState::NotStarted))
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
    conn.execute(
        "UPDATE gantt_tasks SET status = ?1, updated_at = ?2 WHERE id = ?3",
        params![status.as_str(), now, task_id.as_i64()],
    )?;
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
