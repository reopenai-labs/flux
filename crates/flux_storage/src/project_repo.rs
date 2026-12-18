use std::collections::{HashMap, HashSet};

use flux_core::{
    CivilDate, MemberStatus, NewProject, Project, ProjectId, ProjectMember, ProjectRelease,
    ProjectReleaseId, ProjectTaskSummary, UpdateProject,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Database, StorageError};

const PROJECT_LIST_SQL: &str = "SELECT id, name, description, color_hex, current_version, task_space_url, sort_order FROM projects ORDER BY sort_order ASC, id ASC";
const PROJECT_BY_ID_SQL: &str = "SELECT id, name, description, color_hex, current_version, task_space_url, sort_order FROM projects WHERE id = ?1";
const RELEASE_LIST_BY_PROJECT_SQL: &str = "SELECT id, project_id, version, release_date, released FROM project_releases WHERE project_id = ?1 ORDER BY release_date IS NULL ASC, release_date ASC, id ASC";
const RELEASE_LIST_ALL_SQL: &str = "SELECT id, project_id, version, release_date, released FROM project_releases ORDER BY project_id ASC, release_date IS NULL ASC, release_date ASC, id ASC";
const RELEASE_BY_ID_SQL: &str =
    "SELECT id, project_id, version, release_date, released FROM project_releases WHERE id = ?1";

/// Repository for managing `Project` records, members, and release milestones.
#[derive(Clone)]
pub struct ProjectRepository {
    db: Database,
}

impl ProjectRepository {
    /// Creates a new `ProjectRepository` backed by `db`.
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Lists all projects ordered by `sort_order ASC, id ASC`.
    pub fn list(&self) -> Result<Vec<Project>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(PROJECT_LIST_SQL)?;
            let rows = stmt.query_map([], map_project_row)?;
            let mut projects = Vec::new();
            for row in rows {
                projects.push(row?);
            }
            Ok(projects)
        })
    }

    /// Returns aggregated task counts (`total`, `done`, `open_p0`) per project.
    pub fn list_task_summaries(
        &self,
    ) -> Result<HashMap<ProjectId, ProjectTaskSummary>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT
                     project_id,
                     COUNT(*) AS total_tasks,
                     SUM(CASE WHEN status = 'done' THEN 1 ELSE 0 END) AS done_tasks,
                     SUM(CASE WHEN priority = 'P0' AND status != 'done' THEN 1 ELSE 0 END) AS open_p0
                 FROM gantt_tasks
                 GROUP BY project_id",
            )?;
            let rows = stmt.query_map([], |row| {
                let project_id = ProjectId(row.get(0)?);
                let total: i64 = row.get(1)?;
                let done: i64 = row.get(2)?;
                let open_p0: i64 = row.get(3)?;
                Ok((
                    project_id,
                    ProjectTaskSummary {
                        total_tasks: usize::try_from(total.max(0)).unwrap_or(0),
                        done_tasks: usize::try_from(done.max(0)).unwrap_or(0),
                        open_p0_tasks: usize::try_from(open_p0.max(0)).unwrap_or(0),
                    },
                ))
            })?;
            let mut summaries = HashMap::new();
            for row in rows {
                let (id, summary) = row?;
                summaries.insert(id, summary);
            }
            Ok(summaries)
        })
    }

    /// Creates a new project appended to the end of the list.
    pub fn create(&self, input: &NewProject) -> Result<Project, StorageError> {
        let name = input.name.trim();
        let description = &input.description;
        let color_hex = i64::from(input.color_hex);
        let current_version = input.current_version.trim();

        self.db.with_transaction(|tx| {
            let next_order: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM projects",
                [],
                |row| row.get(0),
            )?;

            tx.execute(
                "INSERT INTO projects
                 (name, description, color_hex, current_version, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, description, color_hex, current_version, next_order],
            )?;

            let id = tx.last_insert_rowid();
            let project = tx.query_row(PROJECT_BY_ID_SQL, params![id], map_project_row)?;
            Ok(project)
        })
    }

    /// Updates an existing project's metadata (description is preserved verbatim).
    pub fn update(&self, id: ProjectId, input: &UpdateProject) -> Result<Project, StorageError> {
        let name = input.name.trim();
        let description = &input.description;
        let color_hex = i64::from(input.color_hex);
        let current_version = input.current_version.trim();
        let task_space_url = input.task_space_url.trim();
        if !task_space_url.is_empty()
            && let Err(err) = flux_core::validate_external_url(task_space_url)
        {
            return Err(StorageError::InvalidData(format!(
                "任务空间链接无效：{err}"
            )));
        }

        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE projects
                 SET name = ?1,
                     description = ?2,
                     color_hex = ?3,
                     current_version = ?4,
                     task_space_url = ?5,
                     updated_at = unixepoch()
                 WHERE id = ?6",
                params![
                    name,
                    description,
                    color_hex,
                    current_version,
                    task_space_url,
                    id.as_i64()
                ],
            )?;

            if affected == 0 {
                return Err(StorageError::NotFound(format!("project {}", id.as_i64())));
            }

            let project = tx.query_row(PROJECT_BY_ID_SQL, params![id.as_i64()], map_project_row)?;
            Ok(project)
        })
    }

    /// Deletes a project and cascades deletion to its tasks, members, and releases.
    pub fn delete(&self, id: ProjectId) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let affected =
                tx.execute("DELETE FROM projects WHERE id = ?1", params![id.as_i64()])?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!("project {}", id.as_i64())));
            }
            Ok(())
        })
    }

    /// Persists the exact display order of projects atomically.
    pub fn reorder(&self, ordered_ids: &[ProjectId]) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let mut seen: HashSet<ProjectId> = HashSet::with_capacity(ordered_ids.len());
            for id in ordered_ids {
                if !seen.insert(*id) {
                    return Err(StorageError::InvalidData(format!(
                        "duplicate project id {} in order",
                        id.as_i64()
                    )));
                }
                let exists: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM projects WHERE id = ?1",
                    params![id.as_i64()],
                    |row| row.get(0),
                )?;
                if exists == 0 {
                    return Err(StorageError::NotFound(format!("project {}", id.as_i64())));
                }
            }
            let existing: Vec<ProjectId> = tx
                .prepare_cached("SELECT id FROM projects ORDER BY sort_order ASC, id ASC")?
                .query_map([], |row| Ok(ProjectId(row.get(0)?)))?
                .collect::<Result<_, _>>()?;
            let mut stmt = tx.prepare_cached(
                "UPDATE projects
                 SET sort_order = ?1, updated_at = unixepoch()
                 WHERE id = ?2",
            )?;
            for (index, id) in ordered_ids
                .iter()
                .copied()
                .chain(existing.into_iter().filter(|id| !seen.contains(id)))
                .enumerate()
            {
                let order = i64::try_from(index).unwrap_or(i64::MAX);
                stmt.execute(params![order, id.as_i64()])?;
            }
            Ok(())
        })
    }

    /// Lists project members, active first, ordered by name case-insensitively.
    pub fn list_members(&self, project_id: ProjectId) -> Result<Vec<ProjectMember>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, project_id, name, status
                 FROM project_members
                 WHERE project_id = ?1
                 ORDER BY CASE status WHEN 'active' THEN 0 ELSE 1 END,
                          name COLLATE NOCASE ASC, id ASC",
            )?;
            let rows = stmt.query_map(params![project_id.as_i64()], map_member_row)?;
            let mut members = Vec::new();
            for row in rows {
                members.push(row?);
            }
            Ok(members)
        })
    }

    /// Adds a member or restores a departed one to active status.
    pub fn add_member(
        &self,
        project_id: ProjectId,
        name: &str,
    ) -> Result<ProjectMember, StorageError> {
        let name = normalized_member_name(name)?;
        self.db.with_transaction(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO project_members (project_id, name, status)
                 VALUES (?1, ?2, 'active')",
                params![project_id.as_i64(), name],
            )?;
            tx.execute(
                "UPDATE project_members
                 SET status = 'active', name = ?1, updated_at = unixepoch()
                 WHERE project_id = ?2 AND name = ?1 COLLATE NOCASE",
                params![name, project_id.as_i64()],
            )?;
            tx.query_row(
                "SELECT id, project_id, name, status
                 FROM project_members
                 WHERE project_id = ?1 AND name = ?2 COLLATE NOCASE",
                params![project_id.as_i64(), name],
                map_member_row,
            )
            .map_err(StorageError::from)
        })
    }

    /// Updates a member's lifecycle status.
    pub fn set_member_status(
        &self,
        project_id: ProjectId,
        member_id: i64,
        status: MemberStatus,
    ) -> Result<ProjectMember, StorageError> {
        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE project_members
                 SET status = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
                params![status.as_str(), member_id, project_id.as_i64()],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!("member {member_id}")));
            }
            tx.query_row(
                "SELECT id, project_id, name, status
                 FROM project_members WHERE id = ?1",
                params![member_id],
                map_member_row,
            )
            .map_err(StorageError::from)
        })
    }

    /// Renames a member and cascades the new name through task and stage assignees.
    pub fn rename_member(
        &self,
        project_id: ProjectId,
        member_id: i64,
        new_name: &str,
    ) -> Result<ProjectMember, StorageError> {
        let new_name = normalized_member_name(new_name)?;
        self.db.with_transaction(|tx| {
            let existing: Option<(String,)> = tx
                .query_row(
                    "SELECT name FROM project_members WHERE id = ?1 AND project_id = ?2",
                    params![member_id, project_id.as_i64()],
                    |row| Ok((row.get(0)?,)),
                )
                .optional()?;
            let Some((old_name,)) = existing else {
                return Err(StorageError::NotFound(format!("member {member_id}")));
            };
            let conflict: Option<i64> = tx
                .query_row(
                    "SELECT id FROM project_members
                     WHERE project_id = ?1 AND name = ?2 COLLATE NOCASE AND id <> ?3",
                    params![project_id.as_i64(), new_name, member_id],
                    |row| row.get(0),
                )
                .optional()?;
            if conflict.is_some() {
                return Err(StorageError::InvalidData(format!(
                    "成员「{new_name}」已存在"
                )));
            }
            tx.execute(
                "UPDATE project_members
                 SET name = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
                params![new_name, member_id, project_id.as_i64()],
            )?;
            if new_name != old_name {
                replace_assignee_name_in_project(tx, project_id, &old_name, &new_name)?;
            }
            tx.query_row(
                "SELECT id, project_id, name, status
                 FROM project_members WHERE id = ?1",
                params![member_id],
                map_member_row,
            )
            .map_err(StorageError::from)
        })
    }

    /// Lists release milestones for one project ordered by date (undated last).
    pub fn list_releases(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<ProjectRelease>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(RELEASE_LIST_BY_PROJECT_SQL)?;
            let rows = stmt.query_map(params![project_id.as_i64()], map_release_row)?;
            let mut releases = Vec::new();
            for row in rows {
                releases.push(row?);
            }
            Ok(releases)
        })
    }

    /// Lists release milestones for all projects grouped by project id.
    pub fn list_all_releases(
        &self,
    ) -> Result<HashMap<ProjectId, Vec<ProjectRelease>>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(RELEASE_LIST_ALL_SQL)?;
            let rows = stmt.query_map([], map_release_row)?;
            let mut map: HashMap<ProjectId, Vec<ProjectRelease>> = HashMap::new();
            for row in rows {
                let release = row?;
                map.entry(release.project_id).or_default().push(release);
            }
            Ok(map)
        })
    }

    /// Creates an unreleased version milestone.
    pub fn create_release(
        &self,
        project_id: ProjectId,
        version: &str,
        release_date: Option<CivilDate>,
    ) -> Result<ProjectRelease, StorageError> {
        let version = normalized_version(version)?;
        self.db.with_transaction(|tx| {
            let exists: i64 = tx.query_row(
                "SELECT COUNT(*) FROM projects WHERE id = ?1",
                params![project_id.as_i64()],
                |row| row.get(0),
            )?;
            if exists == 0 {
                return Err(StorageError::NotFound(format!(
                    "project {}",
                    project_id.as_i64()
                )));
            }
            ensure_release_date_available(tx, project_id, release_date, None)?;
            let conflict_version: Option<String> = tx
                .query_row(
                    "SELECT version FROM project_releases
                     WHERE project_id = ?1 AND version = ?2 COLLATE NOCASE",
                    params![project_id.as_i64(), version],
                    |row| row.get(0),
                )
                .optional()?;
            if conflict_version.is_some() {
                return Err(StorageError::InvalidData(format!(
                    "版本「{version}」已存在"
                )));
            }
            tx.execute(
                "INSERT INTO project_releases (project_id, version, release_date, released)
                 VALUES (?1, ?2, ?3, 0)",
                params![
                    project_id.as_i64(),
                    version,
                    release_date.map(CivilDate::format_iso),
                ],
            )?;
            let id = tx.last_insert_rowid();
            let mut stmt = tx.prepare_cached(RELEASE_BY_ID_SQL)?;
            stmt.query_row(params![id], map_release_row)
                .map_err(StorageError::from)
        })
    }

    /// Updates a release milestone and recomputes `projects.current_version` when released state changes.
    pub fn update_release(
        &self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        version: &str,
        release_date: Option<CivilDate>,
        released: bool,
    ) -> Result<ProjectRelease, StorageError> {
        let version = normalized_version(version)?;
        self.db.with_transaction(|tx| {
            let existing: Option<(i64,)> = tx
                .query_row(
                    "SELECT released FROM project_releases WHERE id = ?1 AND project_id = ?2",
                    params![release_id.as_i64(), project_id.as_i64()],
                    |row| Ok((row.get(0)?,)),
                )
                .optional()?;
            let Some((was_released,)) = existing else {
                return Err(StorageError::NotFound(format!(
                    "release {}",
                    release_id.as_i64()
                )));
            };
            ensure_release_date_available(tx, project_id, release_date, Some(release_id))?;
            let conflict: Option<String> = tx
                .query_row(
                    "SELECT version FROM project_releases
                     WHERE project_id = ?1 AND version = ?2 COLLATE NOCASE AND id <> ?3",
                    params![project_id.as_i64(), version, release_id.as_i64()],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(conflict) = conflict {
                return Err(StorageError::InvalidData(format!(
                    "版本「{conflict}」已存在"
                )));
            }
            tx.execute(
                "UPDATE project_releases
                 SET version = ?1, release_date = ?2, released = ?3, updated_at = unixepoch()
                 WHERE id = ?4 AND project_id = ?5",
                params![
                    version,
                    release_date.map(CivilDate::format_iso),
                    i64::from(released),
                    release_id.as_i64(),
                    project_id.as_i64(),
                ],
            )?;
            if was_released != 0 || released {
                recompute_current_version(tx, project_id)?;
            }
            let mut stmt = tx.prepare_cached(RELEASE_BY_ID_SQL)?;
            stmt.query_row(params![release_id.as_i64()], map_release_row)
                .map_err(StorageError::from)
        })
    }

    /// Deletes a release milestone and recomputes `current_version` if it was released.
    pub fn delete_release(
        &self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let existing: Option<(i64,)> = tx
                .query_row(
                    "SELECT released FROM project_releases WHERE id = ?1 AND project_id = ?2",
                    params![release_id.as_i64(), project_id.as_i64()],
                    |row| Ok((row.get(0)?,)),
                )
                .optional()?;
            let Some((was_released,)) = existing else {
                return Err(StorageError::NotFound(format!(
                    "release {}",
                    release_id.as_i64()
                )));
            };
            tx.execute(
                "DELETE FROM project_releases WHERE id = ?1 AND project_id = ?2",
                params![release_id.as_i64(), project_id.as_i64()],
            )?;
            if was_released != 0 {
                recompute_current_version(tx, project_id)?;
            }
            Ok(())
        })
    }
}

/// Inserts an active project member only when no existing row matches (preserves departed status).
pub(crate) fn upsert_member_active(
    conn: &Connection,
    project_id: ProjectId,
    name: &str,
) -> Result<(), StorageError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO project_members (project_id, name, status)
         VALUES (?1, ?2, 'active')",
        params![project_id.as_i64(), trimmed],
    )?;
    Ok(())
}

/// Upserts every name in `names` as an active project member without overwriting departed rows.
pub(crate) fn upsert_members_active(
    conn: &Connection,
    project_id: ProjectId,
    names: &[String],
) -> Result<(), StorageError> {
    for name in names {
        upsert_member_active(conn, project_id, name)?;
    }
    Ok(())
}

fn normalized_member_name(raw: &str) -> Result<String, StorageError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(StorageError::InvalidData("成员姓名不能为空".into()));
    }
    Ok(trimmed.to_string())
}

fn normalized_version(raw: &str) -> Result<String, StorageError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(StorageError::InvalidData("版本号不能为空".into()));
    }
    Ok(trimmed.to_string())
}

fn ensure_release_date_available(
    conn: &Connection,
    project_id: ProjectId,
    release_date: Option<CivilDate>,
    exclude: Option<ProjectReleaseId>,
) -> Result<(), StorageError> {
    let Some(date) = release_date else {
        return Ok(());
    };
    let exclude_raw = exclude.map_or(-1, ProjectReleaseId::as_i64);
    let existing: Option<String> = conn
        .query_row(
            "SELECT version FROM project_releases
             WHERE project_id = ?1 AND release_date = ?2 AND id <> ?3
             LIMIT 1",
            params![project_id.as_i64(), date.format_iso(), exclude_raw],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(version) = existing {
        return Err(StorageError::InvalidData(format!(
            "该日期已被版本「{version}」占用，同一项目不支持同日多版本"
        )));
    }
    Ok(())
}

fn recompute_current_version(conn: &Connection, project_id: ProjectId) -> Result<(), StorageError> {
    let latest: Option<String> = conn
        .query_row(
            "SELECT version FROM project_releases
             WHERE project_id = ?1 AND released = 1
             ORDER BY release_date IS NULL ASC, release_date DESC, id DESC
             LIMIT 1",
            params![project_id.as_i64()],
            |row| row.get(0),
        )
        .optional()?;
    let version = latest.unwrap_or_default();
    conn.execute(
        "UPDATE projects
         SET current_version = ?1, updated_at = unixepoch()
         WHERE id = ?2",
        params![version, project_id.as_i64()],
    )?;
    Ok(())
}

fn replace_assignee_name_in_project(
    conn: &Connection,
    project_id: ProjectId,
    old_name: &str,
    new_name: &str,
) -> Result<(), StorageError> {
    let tasks = {
        let mut stmt = conn.prepare_cached(
            "SELECT id, assignees_json FROM gantt_tasks WHERE project_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![project_id.as_i64()], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut update_task = conn.prepare_cached(
        "UPDATE gantt_tasks SET assignees_json = ?1, updated_at = unixepoch() WHERE id = ?2",
    )?;
    for (task_id, raw) in tasks {
        let (replaced, changed) = replace_assignee_json(&raw, old_name, new_name)?;
        if changed {
            update_task.execute(params![replaced, task_id])?;
        }
    }
    let stages = {
        let mut stmt = conn.prepare_cached(
            "SELECT s.id, s.assignees_json
             FROM task_stages s
             JOIN gantt_tasks t ON t.id = s.task_id
             WHERE t.project_id = ?1
             ORDER BY s.task_id ASC, s.id ASC",
        )?;
        let rows = stmt.query_map(params![project_id.as_i64()], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut update_stage =
        conn.prepare_cached("UPDATE task_stages SET assignees_json = ?1 WHERE id = ?2")?;
    for (stage_id, raw) in stages {
        let (replaced, changed) = replace_assignee_json(&raw, old_name, new_name)?;
        if changed {
            update_stage.execute(params![replaced, stage_id])?;
        }
    }
    Ok(())
}

fn replace_assignee_json(
    raw: &str,
    old_name: &str,
    new_name: &str,
) -> Result<(String, bool), StorageError> {
    let items: Vec<String> = serde_json::from_str(raw)
        .map_err(|err| StorageError::InvalidData(format!("invalid assignees_json: {err}")))?;
    let mut changed = false;
    let mut output: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let value = if item.eq_ignore_ascii_case(old_name) {
            changed = true;
            new_name.to_string()
        } else {
            item
        };
        if !output
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&value))
        {
            output.push(value);
        }
    }
    if !changed {
        return Ok((raw.to_string(), false));
    }
    let serialized = serde_json::to_string(&output)
        .map_err(|err| StorageError::InvalidData(format!("failed to encode assignees: {err}")))?;
    Ok((serialized, true))
}

fn map_project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    let color_raw: i64 = row.get(3)?;
    let color_hex = u32::try_from(color_raw).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Integer,
            Box::new(StorageError::InvalidData(format!(
                "invalid project color_hex `{color_raw}`"
            ))),
        )
    })?;
    Ok(Project {
        id: ProjectId(row.get(0)?),
        name: row.get(1)?,
        description: row.get(2)?,
        color_hex,
        current_version: row.get(4)?,
        task_space_url: row.get(5)?,
        sort_order: row.get(6)?,
    })
}

fn map_member_row(row: &Row<'_>) -> rusqlite::Result<ProjectMember> {
    let status_raw: String = row.get(3)?;
    let status = MemberStatus::parse(&status_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidData(format!(
                "invalid member status `{status_raw}`"
            ))),
        )
    })?;
    Ok(ProjectMember {
        id: row.get(0)?,
        project_id: ProjectId(row.get(1)?),
        name: row.get(2)?,
        status,
    })
}

fn map_release_row(row: &Row<'_>) -> rusqlite::Result<ProjectRelease> {
    let release_date_raw: Option<String> = row.get(3)?;
    let release_date = match release_date_raw.as_deref() {
        Some(raw) => Some(CivilDate::parse_iso(raw).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Text,
                Box::new(StorageError::InvalidData(format!(
                    "invalid release_date `{raw}`"
                ))),
            )
        })?),
        None => None,
    };
    let released_raw: i64 = row.get(4)?;
    Ok(ProjectRelease {
        id: ProjectReleaseId(row.get(0)?),
        project_id: ProjectId(row.get(1)?),
        version: row.get(2)?,
        release_date,
        released: released_raw != 0,
    })
}

#[cfg(test)]
mod tests {
    use flux_core::{CivilDate, MemberStatus, NewProject, PROJECT_COLORS, UpdateProject};

    use crate::{Database, ProjectRepository, StorageError};

    #[test]
    fn crud_and_reorder_projects() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = ProjectRepository::new(db);

        let a = repo.create(&NewProject {
            name: "Alpha".into(),
            description: "  First  ".into(),
            color_hex: PROJECT_COLORS[0],
            current_version: "v1.0.0".into(),
        })?;
        let b = repo.create(&NewProject {
            name: "Beta".into(),
            description: "Second".into(),
            color_hex: PROJECT_COLORS[1],
            current_version: String::new(),
        })?;
        let c = repo.create(&NewProject {
            name: "Gamma".into(),
            description: "Third".into(),
            color_hex: PROJECT_COLORS[2],
            current_version: String::new(),
        })?;

        let list = repo.list()?;
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, a.id);
        assert_eq!(list[0].current_version, "v1.0.0");
        // Markdown descriptions must not be trimmed.
        assert_eq!(list[0].description, "  First  ");
        assert_eq!(list[1].id, b.id);
        assert_eq!(list[2].id, c.id);

        let updated = repo.update(
            b.id,
            &UpdateProject {
                name: "Beta v2".into(),
                description: "Updated\n\n- item".into(),
                color_hex: PROJECT_COLORS[3],
                current_version: "v2.0.0".into(),
                task_space_url: "https://jira.example.com/browse".into(),
            },
        )?;
        assert_eq!(updated.name, "Beta v2");
        assert_eq!(updated.color_hex, PROJECT_COLORS[3]);
        assert_eq!(updated.description, "Updated\n\n- item");
        assert_eq!(updated.task_space_url, "https://jira.example.com/browse");
        let reloaded = repo
            .list()?
            .into_iter()
            .find(|item| item.id == b.id)
            .ok_or("reloaded project")?;
        assert_eq!(reloaded.task_space_url, "https://jira.example.com/browse");
        let cleared = repo.update(
            b.id,
            &UpdateProject {
                name: "Beta v2".into(),
                description: "Updated\n\n- item".into(),
                color_hex: PROJECT_COLORS[3],
                current_version: "v2.0.0".into(),
                task_space_url: String::new(),
            },
        )?;
        assert_eq!(cleared.task_space_url, "");
        let invalid_space = repo.update(
            b.id,
            &UpdateProject {
                name: "Beta v2".into(),
                description: "Updated\n\n- item".into(),
                color_hex: PROJECT_COLORS[3],
                current_version: "v2.0.0".into(),
                task_space_url: "not a url".into(),
            },
        );
        assert!(matches!(invalid_space, Err(StorageError::InvalidData(_))));

        repo.reorder(&[c.id, a.id, b.id])?;
        let reordered = repo.list()?;
        assert_eq!(reordered[0].id, c.id);
        assert_eq!(reordered[1].id, a.id);
        assert_eq!(reordered[2].id, b.id);

        repo.delete(a.id)?;
        assert_eq!(repo.list()?.len(), 2);
        Ok(())
    }

    #[test]
    fn members_support_archiving_and_rename_cascade() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = ProjectRepository::new(db.clone());
        let task_repo = crate::TaskRepository::new(db);
        let project = repo.create(&NewProject {
            name: "Members".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
        })?;
        let task = task_repo.create(&flux_core::NewTask {
            project_id: project.id,
            title: "T".into(),
            priority: flux_core::TaskPriority::P1,
            assignees: vec!["Alice".into(), "Bob".into()],
            expected_launch_date: None,
            start_date: flux_core::CivilDate::from_epoch_days(20_000),
            end_date: flux_core::CivilDate::from_epoch_days(20_002),
            status: flux_core::TaskStatus::Pending,
        })?;
        let members = repo.list_members(project.id)?;
        assert_eq!(members.len(), 2);
        let alice = members
            .iter()
            .find(|member| member.name == "Alice")
            .ok_or("alice")?
            .clone();
        // Case-insensitive uniqueness: adding "alice" restores the same row.
        let restored = repo.add_member(project.id, "alice")?;
        assert_eq!(restored.id, alice.id);
        assert_eq!(repo.list_members(project.id)?.len(), 2);

        let renamed = repo.rename_member(project.id, alice.id, "Alicia")?;
        assert_eq!(renamed.name, "Alicia");
        let reloaded = task_repo
            .list_by_project(project.id)?
            .into_iter()
            .find(|item| item.id == task.id)
            .ok_or("task")?;
        assert_eq!(reloaded.assignees, vec!["Alicia", "Bob"]);

        let archived = repo.set_member_status(project.id, alice.id, MemberStatus::Departed)?;
        assert_eq!(archived.status, MemberStatus::Departed);
        // Renaming onto an existing member fails.
        let bob = repo
            .list_members(project.id)?
            .into_iter()
            .find(|member| member.name == "Bob")
            .ok_or("bob")?;
        assert!(matches!(
            repo.rename_member(project.id, bob.id, "Alicia"),
            Err(StorageError::InvalidData(_))
        ));
        Ok(())
    }

    #[test]
    fn releases_enforce_unique_date_and_sync_current_version()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = ProjectRepository::new(db);
        let project = repo.create(&NewProject {
            name: "Releases".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
        })?;
        let day_a = CivilDate::parse_iso("2026-12-20").ok_or("date")?;
        let day_b = CivilDate::parse_iso("2026-12-25").ok_or("date")?;
        let r1 = repo.create_release(project.id, "1.0.0", Some(day_a))?;
        let r2 = repo.create_release(project.id, "1.1.0", Some(day_b))?;
        assert!(
            repo.create_release(project.id, "1.2.0", Some(day_a))
                .is_err()
        );
        // Undated drafts do not collide.
        let draft_a = repo.create_release(project.id, "2.0.0-rc1", None)?;
        let draft_b = repo.create_release(project.id, "2.0.0-rc2", None)?;
        assert_ne!(draft_a.id, draft_b.id);

        let r1 = repo.update_release(project.id, r1.id, "1.0.0", Some(day_a), true)?;
        assert!(r1.released);
        let project_row = repo
            .list()?
            .into_iter()
            .find(|item| item.id == project.id)
            .ok_or("project")?;
        assert_eq!(project_row.current_version, "1.0.0");

        let _ = repo.update_release(project.id, r2.id, "1.1.0", Some(day_b), true)?;
        let project_row = repo
            .list()?
            .into_iter()
            .find(|item| item.id == project.id)
            .ok_or("project")?;
        assert_eq!(project_row.current_version, "1.1.0");

        repo.delete_release(project.id, r2.id)?;
        let project_row = repo
            .list()?
            .into_iter()
            .find(|item| item.id == project.id)
            .ok_or("project")?;
        assert_eq!(project_row.current_version, "1.0.0");
        Ok(())
    }
}
