use super::MILESTONE_FOR_TASK_SQL;
use super::STAGE_FOR_TASK_SQL;
use super::TASK_BY_ID_SQL;
use crate::StorageError;
use flux_core::CivilDate;
use flux_core::MilestoneKey;
use flux_core::ProjectId;
use flux_core::ProjectReleaseId;
use flux_core::StageId;
use flux_core::StageKey;
use flux_core::Task;
use flux_core::TaskGroupId;
use flux_core::TaskId;
use flux_core::TaskLink;
use flux_core::TaskMilestone;
use flux_core::TaskPriority;
use flux_core::TaskSchedule;
use flux_core::TaskStage;
use flux_core::TaskStatus;
use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Row;
use rusqlite::params;
use std::collections::HashMap;

pub(super) fn serialize_string_list(items: &[String], field: &str) -> Result<String, StorageError> {
    serde_json::to_string(items)
        .map_err(|err| StorageError::InvalidData(format!("failed to encode {field}: {err}")))
}

pub(super) fn serialize_links(
    links: &[TaskLink],
    raw_corrupted: Option<&str>,
) -> Result<String, StorageError> {
    if let Some(raw) = raw_corrupted {
        return Ok(raw.to_string());
    }
    serde_json::to_string(links)
        .map_err(|err| StorageError::InvalidData(format!("failed to encode links: {err}")))
}

pub(super) fn conversion_error(
    column: usize,
    ty: rusqlite::types::Type,
    message: String,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        ty,
        Box::new(StorageError::InvalidData(message)),
    )
}

pub(crate) fn parse_lenient_string_list(raw: &str, field: &str) -> Vec<String> {
    match serde_json::from_str::<Vec<String>>(raw) {
        Ok(items) => items,
        Err(err) => {
            tracing::warn!(
                field,
                error = %err,
                "failed to parse JSON string list; falling back to empty list"
            );
            Vec::new()
        }
    }
}

fn parse_string_list_strict(
    raw: &str,
    column: usize,
    field: &str,
) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str::<Vec<String>>(raw).map_err(|err| {
        conversion_error(
            column,
            rusqlite::types::Type::Text,
            format!("invalid {field}: {err}"),
        )
    })
}

pub(super) fn parse_optional_date(
    raw: Option<&str>,
    column: usize,
    field: &str,
) -> rusqlite::Result<Option<CivilDate>> {
    match raw {
        Some(value) => CivilDate::parse_iso(value).map(Some).ok_or_else(|| {
            conversion_error(
                column,
                rusqlite::types::Type::Text,
                format!("invalid {field} `{value}`"),
            )
        }),
        None => Ok(None),
    }
}

pub(super) fn map_task_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    let id = TaskId(row.get(0)?);
    let priority_raw: String = row.get(3)?;
    let priority = TaskPriority::parse(&priority_raw).ok_or_else(|| {
        conversion_error(
            3,
            rusqlite::types::Type::Text,
            format!("invalid priority `{priority_raw}`"),
        )
    })?;

    let assignees_raw: String = row.get(4)?;
    let assignees = parse_string_list_strict(&assignees_raw, 4, "task.assignees_json")?;

    let release_id_raw: Option<i64> = row.get(5)?;
    let completed_at_raw: Option<String> = row.get(6)?;
    let completed_at = parse_optional_date(completed_at_raw.as_deref(), 6, "completed_at")?;

    let start_raw: Option<String> = row.get(7)?;
    let end_raw: Option<String> = row.get(8)?;
    let schedule = match (start_raw, end_raw) {
        (None, None) => TaskSchedule::Backlog,
        (Some(start_str), Some(end_str)) => {
            let start_date = CivilDate::parse_iso(&start_str).ok_or_else(|| {
                conversion_error(
                    7,
                    rusqlite::types::Type::Text,
                    format!("invalid start_date `{start_str}`"),
                )
            })?;
            let end_date = CivilDate::parse_iso(&end_str).ok_or_else(|| {
                conversion_error(
                    8,
                    rusqlite::types::Type::Text,
                    format!("invalid end_date `{end_str}`"),
                )
            })?;
            TaskSchedule::Scheduled {
                start_date,
                end_date: end_date.max(start_date),
            }
        }
        _ => {
            return Err(conversion_error(
                7,
                rusqlite::types::Type::Null,
                "start_date and end_date must both be NULL or both non-NULL".to_string(),
            ));
        }
    };

    let status_raw: String = row.get(9)?;
    let status = TaskStatus::parse(&status_raw).ok_or_else(|| {
        conversion_error(
            9,
            rusqlite::types::Type::Text,
            format!("invalid status `{status_raw}`"),
        )
    })?;

    let group_id_raw: Option<i64> = row.get(11)?;
    let description: String = row.get(12)?;
    let links_raw: String = row.get(13)?;
    let (links, links_raw_corrupted) = match serde_json::from_str::<Vec<TaskLink>>(&links_raw) {
        Ok(links) => (links, None),
        Err(err) => {
            tracing::warn!(
                task_id = id.as_i64(),
                error = %err,
                "failed to parse task links_json; preserving raw value"
            );
            (Vec::new(), Some(links_raw))
        }
    };

    Ok(Task {
        id,
        project_id: ProjectId(row.get(1)?),
        title: row.get(2)?,
        priority,
        assignees,
        release_id: release_id_raw.map(ProjectReleaseId),
        completed_at,
        schedule,
        status,
        sort_order: row.get(10)?,
        group_id: group_id_raw.map(TaskGroupId),
        stages: Vec::new(),
        milestones: Vec::new(),
        description,
        links,
        links_raw_corrupted,
    })
}

pub(super) fn map_stage_row(row: &Row<'_>) -> rusqlite::Result<TaskStage> {
    let stage_key_raw: String = row.get(2)?;
    let stage_key = StageKey::parse(&stage_key_raw).ok_or_else(|| {
        conversion_error(
            2,
            rusqlite::types::Type::Text,
            format!("invalid stage_key `{stage_key_raw}`"),
        )
    })?;

    let planned_end_raw: Option<String> = row.get(4)?;
    let planned_end = parse_optional_date(planned_end_raw.as_deref(), 4, "planned_end")?;
    let wait_reason: Option<String> = row.get(9)?;
    let skipped_raw: i64 = row.get(8)?;
    let assignees_json: String = row.get(11)?;
    let assignees = parse_string_list_strict(&assignees_json, 11, "stage.assignees_json")?;

    Ok(TaskStage {
        id: StageId(row.get(0)?),
        task_id: TaskId(row.get(1)?),
        stage_key,
        sort_order: row.get(3)?,
        planned_end,
        ready_at: row.get(5)?,
        started_at: row.get(6)?,
        completed_at: row.get(7)?,
        skipped: skipped_raw != 0,
        wait_reason,
        note: row.get(10)?,
        assignees,
    })
}

pub(super) fn map_milestone_row(row: &Row<'_>) -> rusqlite::Result<TaskMilestone> {
    let key_raw: String = row.get(1)?;
    let key = MilestoneKey::parse(&key_raw).ok_or_else(|| {
        conversion_error(
            1,
            rusqlite::types::Type::Text,
            format!("invalid milestone key `{key_raw}`"),
        )
    })?;
    let planned_raw: Option<String> = row.get(2)?;
    let planned_date = parse_optional_date(planned_raw.as_deref(), 2, "planned_date")?;

    Ok(TaskMilestone {
        task_id: TaskId(row.get(0)?),
        key,
        planned_date,
        actual_at: row.get(3)?,
    })
}

pub(super) fn query_stages_for_project(
    conn: &Connection,
    project_id: ProjectId,
) -> Result<HashMap<TaskId, Vec<TaskStage>>, StorageError> {
    let sql = "SELECT s.id, s.task_id, s.stage_key, s.sort_order, s.planned_end,
                s.ready_at, s.started_at, s.completed_at, s.skipped, s.wait_reason,
                s.note, s.assignees_json
         FROM task_stages s
         JOIN gantt_tasks t ON t.id = s.task_id
         WHERE t.project_id = ?1
         ORDER BY s.task_id ASC, s.sort_order ASC, s.id ASC";
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params![project_id.as_i64()], map_stage_row)?;
    let mut map: HashMap<TaskId, Vec<TaskStage>> = HashMap::new();
    for row in rows {
        let stage = row?;
        map.entry(stage.task_id).or_default().push(stage);
    }
    Ok(map)
}

pub(super) fn query_stages_for_task(
    conn: &Connection,
    task_id: TaskId,
) -> Result<Vec<TaskStage>, StorageError> {
    let mut stmt = conn.prepare_cached(STAGE_FOR_TASK_SQL)?;
    let rows = stmt.query_map(params![task_id.as_i64()], map_stage_row)?;
    let mut stages = Vec::new();
    for row in rows {
        stages.push(row?);
    }
    Ok(stages)
}

pub(super) fn query_milestones_for_project(
    conn: &Connection,
    project_id: ProjectId,
) -> Result<HashMap<TaskId, Vec<TaskMilestone>>, StorageError> {
    let sql = "SELECT m.task_id, m.key, m.planned_date, m.actual_at
         FROM task_milestones m
         JOIN gantt_tasks t ON t.id = m.task_id
         WHERE t.project_id = ?1
         ORDER BY m.task_id ASC, m.id ASC";
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params![project_id.as_i64()], map_milestone_row)?;
    let mut map: HashMap<TaskId, Vec<TaskMilestone>> = HashMap::new();
    for row in rows {
        let milestone = row?;
        map.entry(milestone.task_id).or_default().push(milestone);
    }
    Ok(map)
}

pub(super) fn query_milestones_for_task(
    conn: &Connection,
    task_id: TaskId,
) -> Result<Vec<TaskMilestone>, StorageError> {
    let mut stmt = conn.prepare_cached(MILESTONE_FOR_TASK_SQL)?;
    let rows = stmt.query_map(params![task_id.as_i64()], map_milestone_row)?;
    let mut milestones = Vec::new();
    for row in rows {
        milestones.push(row?);
    }
    Ok(milestones)
}

pub(super) fn fetch_task_with_pipeline(
    conn: &Connection,
    task_id: TaskId,
) -> Result<Task, StorageError> {
    let mut stmt = conn.prepare_cached(TASK_BY_ID_SQL)?;
    let mut task = stmt
        .query_row(params![task_id.as_i64()], map_task_row)
        .optional()?
        .ok_or_else(|| StorageError::NotFound(format!("task {}", task_id.as_i64())))?;
    drop(stmt);
    task.stages = query_stages_for_task(conn, task_id)?;
    task.milestones = query_milestones_for_task(conn, task_id)?;
    Ok(task)
}

pub(super) fn fetch_task_with_pipeline_stages(
    conn: &Connection,
    task_id: TaskId,
    stages: &[TaskStage],
) -> Result<Task, StorageError> {
    let mut stmt = conn.prepare_cached(TASK_BY_ID_SQL)?;
    let mut task = stmt
        .query_row(params![task_id.as_i64()], map_task_row)
        .optional()?
        .ok_or_else(|| StorageError::NotFound(format!("task {}", task_id.as_i64())))?;
    drop(stmt);
    task.stages = stages.to_vec();
    task.milestones = query_milestones_for_task(conn, task_id)?;
    Ok(task)
}
