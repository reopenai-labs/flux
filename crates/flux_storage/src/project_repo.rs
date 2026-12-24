use std::collections::{HashMap, HashSet};

use flux_core::{
    CivilDate, MAX_RELEASE_NOTES_CHARS, MemberStatus, NewProject, Project, ProjectId,
    ProjectMember, ProjectRelease, ProjectReleaseId, ProjectTaskSummary, TaskId, UpdateProject,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Database, StorageError};

const PROJECT_LIST_SQL: &str = "SELECT id, name, description, color_hex, current_version, task_space_url, sort_order FROM projects ORDER BY sort_order ASC, id ASC";
const PROJECT_BY_ID_SQL: &str = "SELECT id, name, description, color_hex, current_version, task_space_url, sort_order FROM projects WHERE id = ?1";
const RELEASE_LIST_BY_PROJECT_SQL: &str = "SELECT id, project_id, version, release_date, released, notes, links_json FROM project_releases WHERE project_id = ?1 ORDER BY release_date IS NULL ASC, release_date ASC, id ASC";
const RELEASE_LIST_ALL_SQL: &str = "SELECT id, project_id, version, release_date, released, notes, links_json FROM project_releases ORDER BY project_id ASC, release_date IS NULL ASC, release_date ASC, id ASC";
const RELEASE_BY_ID_SQL: &str = "SELECT id, project_id, version, release_date, released, notes, links_json FROM project_releases WHERE id = ?1";

/// How unfinished (`status != 'done'`) tasks bound to a release are handled when publishing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnfinishedReleasePolicy {
    /// Keep all tasks bound (used when there are no unfinished tasks).
    KeepBound,
    /// Move unfinished tasks to an existing unreleased version in the same project.
    MoveToExisting(ProjectReleaseId),
    /// Create a new unreleased version and move unfinished tasks to it atomically.
    MoveToNew {
        version: String,
        release_date: Option<CivilDate>,
    },
    /// Unbind unfinished tasks (`release_id = NULL`) so they stay in active backlog.
    Unbind,
}

/// Result of atomically publishing a project release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishReleaseOutcome {
    pub published: ProjectRelease,
    pub created_next: Option<ProjectRelease>,
}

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
    ///
    /// `current_version` is derived exclusively from `project_releases` and is always
    /// initialized to an empty string on project creation.
    pub fn create(&self, input: &NewProject) -> Result<Project, StorageError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(StorageError::InvalidData("项目名称不能为空".into()));
        }
        let description = &input.description;
        let color_hex = i64::from(input.color_hex);
        let current_version = "";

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
    ///
    /// `current_version` is derived exclusively from `project_releases` and is not
    /// modified here.
    pub fn update(&self, id: ProjectId, input: &UpdateProject) -> Result<Project, StorageError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(StorageError::InvalidData("项目名称不能为空".into()));
        }
        let description = &input.description;
        let color_hex = i64::from(input.color_hex);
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
                     task_space_url = ?4,
                     updated_at = unixepoch()
                 WHERE id = ?5",
                params![name, description, color_hex, task_space_url, id.as_i64()],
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
            let existing: Vec<ProjectId> = tx
                .prepare_cached("SELECT id FROM projects ORDER BY sort_order ASC, id ASC")?
                .query_map([], |row| Ok(ProjectId(row.get(0)?)))?
                .collect::<Result<_, _>>()?;
            let existing_set: HashSet<ProjectId> = existing.iter().copied().collect();
            let mut seen: HashSet<ProjectId> = HashSet::with_capacity(ordered_ids.len());
            for id in ordered_ids {
                if !seen.insert(*id) {
                    return Err(StorageError::InvalidData(format!(
                        "duplicate project id {} in order",
                        id.as_i64()
                    )));
                }
                if !existing_set.contains(id) {
                    return Err(StorageError::NotFound(format!("project {}", id.as_i64())));
                }
            }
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
            let project_exists: Option<i64> = tx
                .query_row(
                    "SELECT id FROM projects WHERE id = ?1",
                    params![project_id.as_i64()],
                    |row| row.get(0),
                )
                .optional()?;
            if project_exists.is_none() {
                return Err(StorageError::NotFound(format!(
                    "project {}",
                    project_id.as_i64()
                )));
            }
            let existing: Option<ProjectMember> = {
                let mut stmt = tx.prepare_cached(
                    "SELECT id, project_id, name, status
                     FROM project_members
                     WHERE project_id = ?1",
                )?;
                let rows = stmt
                    .query_map(params![project_id.as_i64()], map_member_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter()
                    .find(|m| flux_core::member_name_eq(&m.name, &name))
            };
            if let Some(prev) = existing {
                tx.execute(
                    "UPDATE project_members
                     SET status = 'active', name = ?1, updated_at = unixepoch()
                     WHERE id = ?2 AND project_id = ?3",
                    params![name, prev.id, project_id.as_i64()],
                )?;
                if prev.name != name {
                    replace_assignee_name_in_project(tx, project_id, &prev.name, &name)?;
                }
                tx.query_row(
                    "SELECT id, project_id, name, status
                     FROM project_members
                     WHERE id = ?1",
                    params![prev.id],
                    map_member_row,
                )
                .map_err(StorageError::from)
            } else {
                tx.execute(
                    "INSERT INTO project_members (project_id, name, status)
                     VALUES (?1, ?2, 'active')",
                    params![project_id.as_i64(), name],
                )?;
                let id = tx.last_insert_rowid();
                tx.query_row(
                    "SELECT id, project_id, name, status
                     FROM project_members
                     WHERE id = ?1",
                    params![id],
                    map_member_row,
                )
                .map_err(StorageError::from)
            }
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
        notes: &str,
    ) -> Result<ProjectRelease, StorageError> {
        let version = normalized_version(version)?;
        let notes = normalized_release_notes(notes)?;
        self.db.with_transaction(|tx| {
            insert_release_in_tx(tx, project_id, &version, release_date, &notes)
        })
    }

    /// Atomically creates an unreleased version milestone and binds `task_id` to it.
    pub fn create_release_and_bind_task(
        &self,
        project_id: ProjectId,
        task_id: TaskId,
        version: &str,
        release_date: Option<CivilDate>,
        notes: &str,
    ) -> Result<ProjectRelease, StorageError> {
        let version = normalized_version(version)?;
        let notes = normalized_release_notes(notes)?;
        self.db.with_transaction(|tx| {
            let task_owner: Option<i64> = tx
                .query_row(
                    "SELECT project_id FROM gantt_tasks WHERE id = ?1",
                    params![task_id.as_i64()],
                    |row| row.get(0),
                )
                .optional()?;
            if task_owner != Some(project_id.as_i64()) {
                return Err(StorageError::NotFound(format!("task {}", task_id.as_i64())));
            }
            let release = insert_release_in_tx(tx, project_id, &version, release_date, &notes)?;
            let today = CivilDate::today();
            let earliest_started: Option<CivilDate> = tx
                .query_row(
                    "SELECT MIN(started_at) FROM task_stages
                     WHERE task_id = ?1 AND skipped = 0 AND started_at IS NOT NULL",
                    params![task_id.as_i64()],
                    |row| row.get::<_, Option<i64>>(0),
                )?
                .map(|ts| flux_core::date::local_date_time_from_unix(ts).0);
            let default_start = earliest_started.map_or(today, |d| d.min(today));
            let default_end = release
                .release_date
                .filter(|&d| d >= default_start)
                .unwrap_or_else(|| today.add_days(4).max(default_start));
            tx.execute(
                "UPDATE gantt_tasks
                 SET release_id = ?1,
                     start_date = COALESCE(start_date, ?2),
                     end_date = COALESCE(end_date, ?3),
                     updated_at = unixepoch()
                 WHERE id = ?4",
                params![
                    release.id.as_i64(),
                    default_start.format_iso(),
                    default_end.format_iso(),
                    task_id.as_i64()
                ],
            )?;
            Ok(release)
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
        notes: &str,
    ) -> Result<ProjectRelease, StorageError> {
        let version = normalized_version(version)?;
        let notes = normalized_release_notes(notes)?;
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
            if was_released == 0 && released {
                return Err(StorageError::InvalidData(
                    "请通过里程碑上线流程标记为已上线".into(),
                ));
            }
            if was_released != 0 && !released {
                let shipped_task_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM gantt_tasks
                     WHERE project_id = ?1 AND release_id = ?2 AND status = 'done'",
                    params![project_id.as_i64(), release_id.as_i64()],
                    |row| row.get(0),
                )?;
                if shipped_task_count > 0 {
                    return Err(StorageError::InvalidData(
                        "该里程碑已包含已上线任务，无法取消上线".into(),
                    ));
                }
            }
            if released
                && let Some(date) = release_date
                && date > CivilDate::today()
            {
                return Err(StorageError::InvalidData(
                    "已上线里程碑的日期不能晚于今天".into(),
                ));
            }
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
                    "里程碑「{conflict}」已存在"
                )));
            }
            tx.execute(
                "UPDATE project_releases
                 SET version = ?1, release_date = ?2, released = ?3, notes = ?4, updated_at = unixepoch()
                 WHERE id = ?5 AND project_id = ?6",
                params![
                    version,
                    release_date.map(CivilDate::format_iso),
                    i64::from(released),
                    notes,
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

    /// Updates the structured external links attached to a release milestone.
    pub fn update_release_links(
        &self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        links: &[flux_core::TaskLink],
    ) -> Result<ProjectRelease, StorageError> {
        let mut normalized = Vec::with_capacity(links.len());
        for link in links {
            let trimmed_url = link.url.trim();
            if let Err(err) = flux_core::validate_external_url(trimmed_url) {
                return Err(StorageError::InvalidData(err.to_string()));
            }
            normalized.push(flux_core::TaskLink {
                title: link.title.trim().to_string(),
                url: trimmed_url.to_string(),
            });
        }
        let encoded = serde_json::to_string(&normalized).map_err(|err| {
            StorageError::InvalidData(format!("failed to encode release links: {err}"))
        })?;
        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE project_releases
                 SET links_json = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
                params![encoded, release_id.as_i64(), project_id.as_i64()],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!(
                    "release {}",
                    release_id.as_i64()
                )));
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
            if was_released != 0 {
                let shipped_task_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM gantt_tasks
                     WHERE project_id = ?1 AND release_id = ?2 AND status = 'done'",
                    params![project_id.as_i64(), release_id.as_i64()],
                    |row| row.get(0),
                )?;
                if shipped_task_count > 0 {
                    return Err(StorageError::InvalidData(
                        "该里程碑已包含已上线任务，无法删除".into(),
                    ));
                }
            }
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

    /// Atomically publishes a release, applying `policy` to any truly unfinished
    /// tasks (still having incomplete pre-release stages), marking all remaining
    /// bound tasks (ready-to-release / done) as shipped ("已上线"), and syncing
    /// `projects.current_version`.
    pub fn publish_release(
        &self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
        policy: &UnfinishedReleasePolicy,
    ) -> Result<PublishReleaseOutcome, StorageError> {
        self.db.with_transaction(|tx| {
            let release_meta: Option<(i64, Option<String>)> = tx
                .query_row(
                    "SELECT released, release_date FROM project_releases WHERE id = ?1 AND project_id = ?2",
                    params![release_id.as_i64(), project_id.as_i64()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            match release_meta {
                None => {
                    return Err(StorageError::NotFound(format!(
                        "release {}",
                        release_id.as_i64()
                    )));
                }
                Some((flag, _)) if flag != 0 => {
                    return Err(StorageError::InvalidData("该里程碑已上线".into()));
                }
                Some((_, Some(raw_date)))
                    if CivilDate::parse_iso(&raw_date)
                        .is_some_and(|date| date > CivilDate::today()) =>
                {
                    return Err(StorageError::InvalidData(
                        "里程碑计划上线日期在未来，请先调整上线日期后再标记上线".into(),
                    ));
                }
                Some(_) => {}
            }

            let created_next = apply_unfinished_release_policy(tx, project_id, release_id, policy)?;
            mark_release_tasks_shipped(tx, project_id, release_id)?;

            tx.execute(
                "UPDATE project_releases
                 SET released = 1, updated_at = unixepoch()
                 WHERE id = ?1 AND project_id = ?2",
                params![release_id.as_i64(), project_id.as_i64()],
            )?;
            recompute_current_version(tx, project_id)?;

            let mut stmt = tx.prepare_cached(RELEASE_BY_ID_SQL)?;
            let published = stmt.query_row(params![release_id.as_i64()], map_release_row)?;
            Ok(PublishReleaseOutcome {
                published,
                created_next,
            })
        })
    }

    /// Reverts a published release back to unreleased without altering task statuses.
    ///
    /// Idempotent: if the release is already unreleased, returns it unchanged
    /// without touching `updated_at`.
    pub fn unpublish_release(
        &self,
        project_id: ProjectId,
        release_id: ProjectReleaseId,
    ) -> Result<ProjectRelease, StorageError> {
        self.db.with_transaction(|tx| {
            let current = {
                let mut stmt = tx.prepare_cached(RELEASE_BY_ID_SQL)?;
                stmt.query_row(params![release_id.as_i64()], map_release_row)
                    .optional()?
            };
            let Some(current) = current.filter(|release| release.project_id == project_id) else {
                return Err(StorageError::NotFound(format!(
                    "release {}",
                    release_id.as_i64()
                )));
            };
            if !current.released {
                return Ok(current);
            }
            let shipped_task_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM gantt_tasks
                 WHERE project_id = ?1 AND release_id = ?2 AND status = 'done'",
                params![project_id.as_i64(), release_id.as_i64()],
                |row| row.get(0),
            )?;
            if shipped_task_count > 0 {
                return Err(StorageError::InvalidData(
                    "该里程碑已包含已上线任务，无法取消上线".into(),
                ));
            }
            tx.execute(
                "UPDATE project_releases
                 SET released = 0, updated_at = unixepoch()
                 WHERE id = ?1 AND project_id = ?2",
                params![release_id.as_i64(), project_id.as_i64()],
            )?;
            recompute_current_version(tx, project_id)?;
            let mut stmt = tx.prepare_cached(RELEASE_BY_ID_SQL)?;
            stmt.query_row(params![release_id.as_i64()], map_release_row)
                .map_err(StorageError::from)
        })
    }
}

const UNFINISHED_PRE_RELEASE_FILTER: &str = "project_id = ?1
    AND release_id = ?2
    AND status <> 'done'
    AND (
        NOT EXISTS (SELECT 1 FROM task_stages s WHERE s.task_id = gantt_tasks.id)
        OR EXISTS (
            SELECT 1 FROM task_stages s
            WHERE s.task_id = gantt_tasks.id
              AND s.stage_key <> 'release'
              AND s.skipped = 0
              AND s.completed_at IS NULL
        )
    )";

fn apply_unfinished_release_policy(
    tx: &Connection,
    project_id: ProjectId,
    release_id: ProjectReleaseId,
    policy: &UnfinishedReleasePolicy,
) -> Result<Option<ProjectRelease>, StorageError> {
    match policy {
        UnfinishedReleasePolicy::KeepBound => {
            let sql =
                format!("SELECT COUNT(*) FROM gantt_tasks WHERE {UNFINISHED_PRE_RELEASE_FILTER}");
            let unfinished_count: i64 = tx.query_row(
                &sql,
                params![project_id.as_i64(), release_id.as_i64()],
                |row| row.get(0),
            )?;
            if unfinished_count > 0 {
                return Err(StorageError::InvalidData(
                    "该版本仍有未完成前置阶段的任务，请先选择顺延或取消版本绑定".into(),
                ));
            }
            Ok(None)
        }
        UnfinishedReleasePolicy::MoveToExisting(target_id) => {
            if *target_id == release_id {
                return Err(StorageError::InvalidData(
                    "不能将未完成任务顺延到正在上线的同一里程碑".into(),
                ));
            }
            let target_ok: Option<i64> = tx
                .query_row(
                    "SELECT released FROM project_releases WHERE id = ?1 AND project_id = ?2",
                    params![target_id.as_i64(), project_id.as_i64()],
                    |row| row.get(0),
                )
                .optional()?;
            match target_ok {
                Some(0) => {}
                Some(_) => {
                    return Err(StorageError::InvalidData(
                        "目标顺延里程碑已上线，请选择未上线里程碑".into(),
                    ));
                }
                None => {
                    return Err(StorageError::NotFound(format!(
                        "release {}",
                        target_id.as_i64()
                    )));
                }
            }
            let sql = format!(
                "UPDATE gantt_tasks
                 SET release_id = ?3, updated_at = unixepoch()
                 WHERE {UNFINISHED_PRE_RELEASE_FILTER}"
            );
            tx.execute(
                &sql,
                params![project_id.as_i64(), release_id.as_i64(), target_id.as_i64()],
            )?;
            Ok(None)
        }
        UnfinishedReleasePolicy::MoveToNew {
            version,
            release_date,
        } => {
            let normalized = normalized_version(version)?;
            let next = insert_release_in_tx(tx, project_id, &normalized, *release_date, "")?;
            let sql = format!(
                "UPDATE gantt_tasks
                 SET release_id = ?3, updated_at = unixepoch()
                 WHERE {UNFINISHED_PRE_RELEASE_FILTER}"
            );
            tx.execute(
                &sql,
                params![project_id.as_i64(), release_id.as_i64(), next.id.as_i64()],
            )?;
            Ok(Some(next))
        }
        UnfinishedReleasePolicy::Unbind => {
            let sql = format!(
                "UPDATE gantt_tasks
                 SET release_id = NULL, updated_at = unixepoch()
                 WHERE {UNFINISHED_PRE_RELEASE_FILTER}"
            );
            tx.execute(&sql, params![project_id.as_i64(), release_id.as_i64()])?;
            Ok(None)
        }
    }
}

fn mark_release_tasks_shipped(
    tx: &Connection,
    project_id: ProjectId,
    release_id: ProjectReleaseId,
) -> Result<(), StorageError> {
    let now = flux_core::now_unix_seconds();
    let today_iso = flux_core::date_from_unix(now).format_iso();
    let ready_task_ids: Vec<i64> = {
        let mut stmt = tx.prepare_cached(
            "SELECT id FROM gantt_tasks
             WHERE project_id = ?1
               AND release_id = ?2
               AND status <> 'done'
               AND start_date IS NOT NULL
               AND end_date IS NOT NULL
               AND EXISTS (
                   SELECT 1 FROM task_stages s
                   WHERE s.task_id = gantt_tasks.id
                     AND s.stage_key = 'release'
                     AND s.skipped = 0
               )
               AND NOT EXISTS (
                   SELECT 1 FROM task_stages s
                   WHERE s.task_id = gantt_tasks.id
                     AND s.stage_key <> 'release'
                     AND s.skipped = 0
                     AND s.completed_at IS NULL
               )",
        )?;
        stmt.query_map(params![project_id.as_i64(), release_id.as_i64()], |row| {
            row.get(0)
        })?
        .collect::<Result<_, _>>()?
    };
    if ready_task_ids.is_empty() {
        return Ok(());
    }

    let mut query_prev_completed = tx.prepare_cached(
        "SELECT MAX(completed_at) FROM task_stages
         WHERE task_id = ?1 AND stage_key <> 'release' AND skipped = 0",
    )?;
    let mut update_stage = tx.prepare_cached(
        "UPDATE task_stages
         SET started_at = MAX(COALESCE(started_at, ?1), ?1),
             completed_at = MAX(COALESCE(started_at, ?1), ?1)
         WHERE task_id = ?2 AND stage_key = 'release' AND skipped = 0 AND completed_at IS NULL",
    )?;
    let mut query_stage_completed = tx.prepare_cached(
        "SELECT completed_at FROM task_stages
         WHERE task_id = ?1 AND stage_key = 'release' AND skipped = 0",
    )?;
    let mut upsert_milestone = tx.prepare_cached(
        "INSERT INTO task_milestones (task_id, key, planned_date, actual_at)
         VALUES (?1, 'release', NULL, ?2)
         ON CONFLICT(task_id, key) DO UPDATE
         SET actual_at = excluded.actual_at",
    )?;
    let mut update_task = tx.prepare_cached(
        "UPDATE gantt_tasks
         SET status = 'done',
             completed_at = ?1,
             start_date = CASE WHEN start_date IS NULL THEN NULL ELSE MIN(start_date, ?1) END,
             updated_at = ?2
         WHERE id = ?3",
    )?;

    for task_id in ready_task_ids {
        let prev_max_completed: Option<i64> = query_prev_completed
            .query_row(params![task_id], |row| row.get::<_, Option<i64>>(0))
            .optional()?
            .flatten();
        let effective_ts = prev_max_completed.map_or(now, |prev| prev.max(now));
        update_stage.execute(params![effective_ts, task_id])?;
        let release_stage_completed: Option<i64> = query_stage_completed
            .query_row(params![task_id], |row| row.get::<_, Option<i64>>(0))
            .optional()?
            .flatten();
        let actual_at = release_stage_completed.unwrap_or(effective_ts);
        let completed_iso = if release_stage_completed.is_some() || effective_ts != now {
            flux_core::date_from_unix(actual_at).format_iso()
        } else {
            today_iso.clone()
        };
        upsert_milestone.execute(params![task_id, actual_at])?;
        update_task.execute(params![completed_iso, now, task_id])?;
    }
    Ok(())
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

fn normalized_release_notes(raw: &str) -> Result<String, StorageError> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > MAX_RELEASE_NOTES_CHARS {
        return Err(StorageError::InvalidData(format!(
            "版本说明不能超过 {MAX_RELEASE_NOTES_CHARS} 个字符"
        )));
    }
    Ok(trimmed.to_string())
}

fn insert_release_in_tx(
    conn: &Connection,
    project_id: ProjectId,
    version: &str,
    release_date: Option<CivilDate>,
    notes: &str,
) -> Result<ProjectRelease, StorageError> {
    let exists: i64 = conn.query_row(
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
    let conflict_version: Option<String> = conn
        .query_row(
            "SELECT version FROM project_releases
             WHERE project_id = ?1 AND version = ?2 COLLATE NOCASE",
            params![project_id.as_i64(), version],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(conflict) = conflict_version {
        return Err(StorageError::InvalidData(format!(
            "版本「{conflict}」已存在"
        )));
    }
    conn.execute(
        "INSERT INTO project_releases (project_id, version, release_date, released, notes)
         VALUES (?1, ?2, ?3, 0, ?4)",
        params![
            project_id.as_i64(),
            version,
            release_date.map(CivilDate::format_iso),
            notes,
        ],
    )?;
    let id = conn.last_insert_rowid();
    let mut stmt = conn.prepare_cached(RELEASE_BY_ID_SQL)?;
    stmt.query_row(params![id], map_release_row)
        .map_err(StorageError::from)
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
        .map_err(|err| StorageError::InvalidData(format!("assignees_json 损坏：{err}")))?;
    let mut changed = false;
    let mut output: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let value = if flux_core::member_name_eq(&item, old_name) {
            changed = true;
            new_name.to_string()
        } else {
            item
        };
        if !output
            .iter()
            .any(|existing| flux_core::member_name_eq(existing, &value))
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
    let links_raw: String = row.get(6)?;
    let id = ProjectReleaseId(row.get(0)?);
    let (links, links_raw_corrupted) =
        match serde_json::from_str::<Vec<flux_core::TaskLink>>(&links_raw) {
            Ok(links) => (links, None),
            Err(err) => {
                tracing::warn!(
                    release_id = id.as_i64(),
                    error = %err,
                    "failed to parse release links_json; preserving raw value"
                );
                (Vec::new(), Some(links_raw))
            }
        };
    Ok(ProjectRelease {
        id,
        project_id: ProjectId(row.get(1)?),
        version: row.get(2)?,
        release_date,
        released: released_raw != 0,
        notes: row.get(5)?,
        links,
        links_raw_corrupted,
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
        // current_version is derived exclusively from project_releases, never persisted raw on create.
        assert_eq!(list[0].current_version, "");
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
            release_id: None,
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
    #[allow(clippy::too_many_lines)]
    fn releases_allow_same_day_enforce_unique_version_and_sync_current_version()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = ProjectRepository::new(db.clone());
        let task_repo = crate::TaskRepository::new(db);
        let project = repo.create(&NewProject {
            name: "Releases".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
        })?;
        let day_a = CivilDate::parse_iso("2026-06-20").ok_or("date")?;
        let day_b = CivilDate::parse_iso("2026-06-25").ok_or("date")?;
        let future_day = CivilDate::today().add_days(30);
        let r_future = repo.create_release(project.id, "9.9.0", Some(future_day), "")?;
        assert!(
            repo.publish_release(
                project.id,
                r_future.id,
                &super::UnfinishedReleasePolicy::KeepBound
            )
            .is_err()
        );
        repo.delete_release(project.id, r_future.id)?;
        let r1 = repo.create_release(project.id, "1.0.0", Some(day_a), "主版本")?;
        assert_eq!(r1.notes, "主版本");
        let r2 = repo.create_release(project.id, "1.1.0", Some(day_b), "")?;
        // Same-day multi-release is allowed (e.g. main release + hotfix).
        let r1_hotfix = repo.create_release(project.id, "1.0.1", Some(day_a), "热修")?;
        assert_eq!(r1_hotfix.release_date, Some(day_a));
        // Case-insensitive duplicate version within the same project is rejected.
        assert!(
            repo.create_release(project.id, " 1.0.0 ", Some(day_b), "")
                .is_err()
        );
        // Undated drafts do not collide.
        let draft_a = repo.create_release(project.id, "2.0.0-rc1", None, "")?;
        let draft_b = repo.create_release(project.id, "2.0.0-rc2", None, "")?;
        assert_ne!(draft_a.id, draft_b.id);

        // Atomic create-and-bind task.
        let task = task_repo.create(&flux_core::NewTask {
            project_id: project.id,
            title: "Hotfix".into(),
            priority: flux_core::TaskPriority::P0,
            assignees: Vec::new(),
            release_id: None,
            start_date: day_a,
            end_date: day_a,
            status: flux_core::TaskStatus::Pending,
        })?;
        let bound = repo.create_release_and_bind_task(
            project.id,
            task.id,
            "1.0.2",
            Some(day_a),
            "紧急修复",
        )?;
        let reloaded_task = task_repo
            .list_by_project(project.id)?
            .into_iter()
            .find(|item| item.id == task.id)
            .ok_or("task")?;
        assert_eq!(reloaded_task.release_id, Some(bound.id));

        // Direct update_release cannot bypass publish_release to mark released=true.
        assert!(
            repo.update_release(project.id, r1.id, "1.0.0", Some(day_a), true, "已上线")
                .is_err()
        );
        let r1 = repo.update_release(project.id, r1.id, "1.0.0", Some(day_a), false, "已上线")?;
        assert_eq!(r1.notes, "已上线");
        let r1 = repo
            .publish_release(
                project.id,
                r1.id,
                &super::UnfinishedReleasePolicy::KeepBound,
            )?
            .published;
        assert!(r1.released);
        // Publishing an already-published release is rejected.
        assert!(
            repo.publish_release(
                project.id,
                r1.id,
                &super::UnfinishedReleasePolicy::KeepBound
            )
            .is_err()
        );
        let project_row = repo
            .list()?
            .into_iter()
            .find(|item| item.id == project.id)
            .ok_or("project")?;
        assert_eq!(project_row.current_version, "1.0.0");

        let _ = repo.publish_release(
            project.id,
            r2.id,
            &super::UnfinishedReleasePolicy::KeepBound,
        )?;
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

        // Deleting a bound release sets task.release_id to NULL.
        repo.delete_release(project.id, bound.id)?;
        let unbound_task = task_repo
            .list_by_project(project.id)?
            .into_iter()
            .find(|item| item.id == task.id)
            .ok_or("task")?;
        assert_eq!(unbound_task.release_id, None);
        Ok(())
    }

    #[test]
    fn publish_release_handles_unfinished_policies_and_unpublish_is_reversible()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = ProjectRepository::new(db.clone());
        let task_repo = crate::TaskRepository::new(db);
        let project = repo.create(&NewProject {
            name: "PublishFlow".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
        })?;
        let day_a = CivilDate::parse_iso("2026-04-18").ok_or("date")?;
        let day_b = CivilDate::parse_iso("2026-04-28").ok_or("date")?;
        let v1 = repo.create_release(project.id, "v2.4", Some(day_a), "")?;
        let ready = task_repo.create(&flux_core::NewTask {
            project_id: project.id,
            title: "Ready to ship".into(),
            priority: flux_core::TaskPriority::P1,
            assignees: Vec::new(),
            release_id: Some(v1.id),
            start_date: day_a.add_days(-5),
            end_date: day_a,
            status: flux_core::TaskStatus::Pending,
        })?;
        // Advance all pre-release stages so `ready` sits at Release ("待上线").
        for stage in &ready.stages {
            if stage.stage_key != flux_core::StageKey::Release {
                task_repo.apply_stage_action(
                    ready.id,
                    &flux_core::StageAction::Delete { stage_id: stage.id },
                    100,
                )?;
            }
        }
        let ready_before = task_repo
            .list_by_project(project.id)?
            .into_iter()
            .find(|t| t.id == ready.id)
            .ok_or("ready task")?;
        assert!(ready_before.is_ready_for_release());
        assert_eq!(ready_before.stage_display_label(), "待上线");

        let unfinished = task_repo.create(&flux_core::NewTask {
            project_id: project.id,
            title: "Still coding".into(),
            priority: flux_core::TaskPriority::P1,
            assignees: Vec::new(),
            release_id: Some(v1.id),
            start_date: day_a.add_days(-3),
            end_date: day_a,
            status: flux_core::TaskStatus::Pending,
        })?;

        // Publish with MoveToNew atomically creates v2.5, moves the unfinished task,
        // and automatically marks the ready-to-release task as 已上线 (Done).
        let outcome = repo.publish_release(
            project.id,
            v1.id,
            &super::UnfinishedReleasePolicy::MoveToNew {
                version: "v2.5".into(),
                release_date: Some(day_b),
            },
        )?;
        assert!(outcome.published.released);
        let v2 = outcome.created_next.ok_or("next release created")?;
        assert_eq!(v2.version, "v2.5");
        let shipped = task_repo
            .list_by_project(project.id)?
            .into_iter()
            .find(|t| t.id == ready.id)
            .ok_or("shipped task")?;
        assert_eq!(shipped.release_id, Some(v1.id));
        assert_eq!(shipped.status, flux_core::TaskStatus::Done);
        assert_eq!(shipped.stage_display_label(), "已上线");
        assert!(shipped.completed_at.is_some());

        let moved = task_repo
            .list_by_project(project.id)?
            .into_iter()
            .find(|t| t.id == unfinished.id)
            .ok_or("task")?;
        assert_eq!(moved.release_id, Some(v2.id));
        let proj = repo
            .list()?
            .into_iter()
            .find(|p| p.id == project.id)
            .ok_or("project")?;
        assert_eq!(proj.current_version, "v2.4");

        // PD-1B: unpublish is forbidden when the release contains shipped tasks.
        assert!(repo.unpublish_release(project.id, v1.id).is_err());

        // Publish v2.5 with Unbind clears release_id on unfinished tasks; an empty
        // published release (with no shipped tasks) may still be unpublished.
        let outcome2 =
            repo.publish_release(project.id, v2.id, &super::UnfinishedReleasePolicy::Unbind)?;
        assert!(outcome2.published.released);
        let unbound = task_repo
            .list_by_project(project.id)?
            .into_iter()
            .find(|t| t.id == unfinished.id)
            .ok_or("task")?;
        assert_eq!(unbound.release_id, None);
        let reverted_empty = repo.unpublish_release(project.id, v2.id)?;
        assert!(!reverted_empty.released);
        Ok(())
    }

    #[test]
    fn release_links_persist_and_reload() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = ProjectRepository::new(db);
        let project = repo.create(&NewProject {
            name: "Links".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
        })?;
        let rel = repo.create_release(project.id, "v2.5", None, "")?;
        let linked = repo.update_release_links(
            project.id,
            rel.id,
            &[flux_core::TaskLink {
                title: "发布说明".into(),
                url: "https://example.com/v2.5".into(),
            }],
        )?;
        assert_eq!(linked.links.len(), 1);
        assert_eq!(linked.links[0].title, "发布说明");
        let reloaded = repo
            .list_releases(project.id)?
            .into_iter()
            .find(|r| r.id == rel.id)
            .ok_or("reloaded rel")?;
        assert_eq!(reloaded.links.len(), 1);
        assert_eq!(reloaded.links[0].url, "https://example.com/v2.5");
        Ok(())
    }
}
