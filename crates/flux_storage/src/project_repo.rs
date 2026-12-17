use std::collections::{HashMap, HashSet};

use flux_core::{CivilDate, NewProject, Project, ProjectId, ProjectTaskSummary, UpdateProject};
use rusqlite::{Row, params};

use crate::{Database, StorageError};

const PROJECT_LIST_SQL: &str = "SELECT id, name, description, color_hex, current_version, next_version, next_release_date, sort_order FROM projects ORDER BY sort_order ASC, id ASC";
const PROJECT_BY_ID_SQL: &str = "SELECT id, name, description, color_hex, current_version, next_version, next_release_date, sort_order FROM projects WHERE id = ?1";

/// Repository for managing `Project` records and their display order.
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
        let description = input.description.trim();
        let color_hex = i64::from(input.color_hex);
        let current_version = input.current_version.trim();
        let next_version = input.next_version.trim();
        let next_release = input.next_release_date.map(CivilDate::format_iso);

        self.db.with_transaction(|tx| {
            let next_order: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM projects",
                [],
                |row| row.get(0),
            )?;

            tx.execute(
                "INSERT INTO projects
                 (name, description, color_hex, current_version, next_version, next_release_date, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    name,
                    description,
                    color_hex,
                    current_version,
                    next_version,
                    next_release,
                    next_order,
                ],
            )?;

            let id = tx.last_insert_rowid();
            let project = tx.query_row(PROJECT_BY_ID_SQL, params![id], map_project_row)?;
            Ok(project)
        })
    }

    /// Updates an existing project's metadata and release version info.
    pub fn update(&self, id: ProjectId, input: &UpdateProject) -> Result<Project, StorageError> {
        let name = input.name.trim();
        let description = input.description.trim();
        let color_hex = i64::from(input.color_hex);
        let current_version = input.current_version.trim();
        let next_version = input.next_version.trim();
        let next_release = input.next_release_date.map(CivilDate::format_iso);

        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE projects
                 SET name = ?1,
                     description = ?2,
                     color_hex = ?3,
                     current_version = ?4,
                     next_version = ?5,
                     next_release_date = ?6,
                     updated_at = unixepoch()
                 WHERE id = ?7",
                params![
                    name,
                    description,
                    color_hex,
                    current_version,
                    next_version,
                    next_release,
                    id.as_i64(),
                ],
            )?;

            if affected == 0 {
                return Err(StorageError::NotFound(format!("project {}", id.as_i64())));
            }

            let project = tx.query_row(PROJECT_BY_ID_SQL, params![id.as_i64()], map_project_row)?;
            Ok(project)
        })
    }

    /// Deletes a project and cascades deletion to its Gantt tasks.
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
    let next_release_raw: Option<String> = row.get(6)?;
    let next_release_date = match next_release_raw.as_deref() {
        Some(raw) => Some(CivilDate::parse_iso(raw).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Text,
                Box::new(StorageError::InvalidData(format!(
                    "invalid next_release_date `{raw}`"
                ))),
            )
        })?),
        None => None,
    };

    Ok(Project {
        id: ProjectId(row.get(0)?),
        name: row.get(1)?,
        description: row.get(2)?,
        color_hex,
        current_version: row.get(4)?,
        next_version: row.get(5)?,
        next_release_date,
        sort_order: row.get(7)?,
    })
}

#[cfg(test)]
mod tests {
    use flux_core::{CivilDate, NewProject, PROJECT_COLORS, UpdateProject};

    use crate::{Database, ProjectRepository};

    #[test]
    fn crud_and_reorder_projects() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = ProjectRepository::new(db);
        let release = CivilDate::parse_iso("2026-12-30").ok_or("valid release date")?;

        let a = repo.create(&NewProject {
            name: "Alpha".into(),
            description: "First".into(),
            color_hex: PROJECT_COLORS[0],
            current_version: "v1.0.0".into(),
            next_version: "v1.1.0".into(),
            next_release_date: Some(release),
        })?;
        let b = repo.create(&NewProject {
            name: "Beta".into(),
            description: "Second".into(),
            color_hex: PROJECT_COLORS[1],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;
        let c = repo.create(&NewProject {
            name: "Gamma".into(),
            description: "Third".into(),
            color_hex: PROJECT_COLORS[2],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;

        let list = repo.list()?;
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, a.id);
        assert_eq!(list[0].current_version, "v1.0.0");
        assert_eq!(list[0].next_version, "v1.1.0");
        assert_eq!(list[0].next_release_date, Some(release));
        assert_eq!(list[1].id, b.id);
        assert_eq!(list[2].id, c.id);

        let updated = repo.update(
            b.id,
            &UpdateProject {
                name: "Beta v2".into(),
                description: "Updated".into(),
                color_hex: PROJECT_COLORS[3],
                current_version: "v2.0.0".into(),
                next_version: "v2.1.0".into(),
                next_release_date: Some(release),
            },
        )?;
        assert_eq!(updated.name, "Beta v2");
        assert_eq!(updated.color_hex, PROJECT_COLORS[3]);
        assert_eq!(updated.next_version, "v2.1.0");

        repo.reorder(&[c.id, a.id, b.id])?;
        let reordered = repo.list()?;
        assert_eq!(reordered[0].id, c.id);
        assert_eq!(reordered[1].id, a.id);
        assert_eq!(reordered[2].id, b.id);

        repo.delete(a.id)?;
        assert_eq!(repo.list()?.len(), 2);
        Ok(())
    }
}
