use flux_core::{
    GanttTask, NewTask, ProjectId, SimpleDate, TaskId, TaskPriority, TaskStatus, UpdateTask,
};
use rusqlite::{Row, params};

use crate::{Database, StorageError};

const TASK_SELECT_COLUMNS: &str = "id, project_id, title, priority, assignees_json,
     dependencies_json, expected_launch_date, start_date, test_submit_date, end_date, status, sort_order";

/// Repository for managing `GanttTask` records belonging to a project.
#[derive(Clone)]
pub struct TaskRepository {
    db: Database,
}

impl TaskRepository {
    /// Creates a new `TaskRepository` backed by `db`.
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Lists all tasks for `project_id`, ordered by `sort_order ASC, id ASC`.
    pub fn list_by_project(&self, project_id: ProjectId) -> Result<Vec<GanttTask>, StorageError> {
        self.db.with_connection(|conn| {
            let sql = format!(
                "SELECT {TASK_SELECT_COLUMNS}
                 FROM gantt_tasks
                 WHERE project_id = ?1
                 ORDER BY sort_order ASC, id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![project_id.as_i64()], map_task_row)?;
            let mut tasks = Vec::new();
            for row in rows {
                tasks.push(row?);
            }
            Ok(tasks)
        })
    }

    /// Creates a new task at the end of a project's Gantt chart.
    pub fn create(&self, input: &NewTask) -> Result<GanttTask, StorageError> {
        let title = input.title.trim();
        let start = input.start_date;
        let end = input.end_date.max(start);
        let assignees_json = serialize_string_list(&input.assignees, "assignees")?;
        let dependencies_json = serialize_string_list(&input.dependencies, "dependencies")?;
        let expected_launch = input.expected_launch_date.map(SimpleDate::format_iso);
        let test_submit = input.test_submit_date.map(SimpleDate::format_iso);
        let progress = i64::from(input.status.progress_percent());

        self.db.with_transaction(|tx| {
            let next_order: i64 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order) + 1, 0)
                 FROM gantt_tasks WHERE project_id = ?1",
                params![input.project_id.as_i64()],
                |row| row.get(0),
            )?;

            tx.execute(
                "INSERT INTO gantt_tasks
                 (project_id, title, priority, assignees_json, dependencies_json,
                  expected_launch_date, start_date, test_submit_date, end_date, status, progress, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    input.project_id.as_i64(),
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    dependencies_json,
                    expected_launch,
                    start.format_iso(),
                    test_submit,
                    end.format_iso(),
                    input.status.as_str(),
                    progress,
                    next_order,
                ],
            )?;

            let id = tx.last_insert_rowid();
            let select_sql = format!("SELECT {TASK_SELECT_COLUMNS} FROM gantt_tasks WHERE id = ?1");
            let task = tx.query_row(&select_sql, params![id], map_task_row)?;
            Ok(task)
        })
    }

    /// Updates an existing task's metadata, assignees, dependencies, schedule, and status.
    pub fn update(&self, id: TaskId, input: &UpdateTask) -> Result<GanttTask, StorageError> {
        let title = input.title.trim();
        let start = input.start_date;
        let end = input.end_date.max(start);
        let assignees_json = serialize_string_list(&input.assignees, "assignees")?;
        let dependencies_json = serialize_string_list(&input.dependencies, "dependencies")?;
        let expected_launch = input.expected_launch_date.map(SimpleDate::format_iso);
        let test_submit = input.test_submit_date.map(SimpleDate::format_iso);
        let progress = i64::from(input.status.progress_percent());

        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "UPDATE gantt_tasks
                 SET title = ?1,
                     priority = ?2,
                     assignees_json = ?3,
                     dependencies_json = ?4,
                     expected_launch_date = ?5,
                     start_date = ?6,
                     test_submit_date = ?7,
                     end_date = ?8,
                     status = ?9,
                     progress = ?10,
                     updated_at = unixepoch()
                 WHERE id = ?11",
                params![
                    title,
                    input.priority.as_str(),
                    assignees_json,
                    dependencies_json,
                    expected_launch,
                    start.format_iso(),
                    test_submit,
                    end.format_iso(),
                    input.status.as_str(),
                    progress,
                    id.as_i64(),
                ],
            )?;

            if affected == 0 {
                return Err(StorageError::NotFound(format!("task {}", id.as_i64())));
            }

            let select_sql = format!("SELECT {TASK_SELECT_COLUMNS} FROM gantt_tasks WHERE id = ?1");
            let task = tx.query_row(&select_sql, params![id.as_i64()], map_task_row)?;
            Ok(task)
        })
    }

    /// Deletes a task by ID.
    pub fn delete(&self, id: TaskId) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let affected = tx.execute(
                "DELETE FROM gantt_tasks WHERE id = ?1",
                params![id.as_i64()],
            )?;
            if affected == 0 {
                return Err(StorageError::NotFound(format!("task {}", id.as_i64())));
            }
            Ok(())
        })
    }

    /// Persists the exact display order of tasks within a project atomically.
    pub fn reorder(
        &self,
        project_id: ProjectId,
        ordered_ids: &[TaskId],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            let mut stmt = tx.prepare(
                "UPDATE gantt_tasks
                 SET sort_order = ?1, updated_at = unixepoch()
                 WHERE id = ?2 AND project_id = ?3",
            )?;
            for (index, id) in ordered_ids.iter().enumerate() {
                let order = i64::try_from(index).unwrap_or(i64::MAX);
                stmt.execute(params![order, id.as_i64(), project_id.as_i64()])?;
            }
            Ok(())
        })
    }
}

fn serialize_string_list(items: &[String], field: &str) -> Result<String, StorageError> {
    serde_json::to_string(items)
        .map_err(|err| StorageError::InvalidData(format!("failed to encode {field}: {err}")))
}

fn map_task_row(row: &Row<'_>) -> rusqlite::Result<GanttTask> {
    let priority_raw: String = row.get(3)?;
    let priority = TaskPriority::parse(&priority_raw).unwrap_or_default();

    let assignees_raw: String = row.get(4)?;
    let assignees: Vec<String> = serde_json::from_str(&assignees_raw).unwrap_or_default();

    let dependencies_raw: String = row.get(5)?;
    let dependencies: Vec<String> = serde_json::from_str(&dependencies_raw).unwrap_or_default();

    let expected_launch_raw: Option<String> = row.get(6)?;
    let expected_launch_date = expected_launch_raw
        .as_deref()
        .and_then(SimpleDate::parse_iso);

    let start_str: String = row.get(7)?;
    let test_submit_raw: Option<String> = row.get(8)?;
    let test_submit_date = test_submit_raw.as_deref().and_then(SimpleDate::parse_iso);
    let end_str: String = row.get(9)?;
    let start_date = SimpleDate::parse_iso(&start_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            7,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidData(format!(
                "invalid start_date `{start_str}`"
            ))),
        )
    })?;
    let end_date = SimpleDate::parse_iso(&end_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            9,
            rusqlite::types::Type::Text,
            Box::new(StorageError::InvalidData(format!(
                "invalid end_date `{end_str}`"
            ))),
        )
    })?;

    let status_raw: String = row.get(10)?;
    let status = TaskStatus::parse(&status_raw).unwrap_or_default();

    Ok(GanttTask {
        id: TaskId(row.get(0)?),
        project_id: ProjectId(row.get(1)?),
        title: row.get(2)?,
        priority,
        assignees,
        dependencies,
        expected_launch_date,
        start_date,
        test_submit_date,
        end_date,
        status,
        sort_order: row.get(11)?,
    })
}

#[cfg(test)]
mod tests {
    use flux_core::{
        NewProject, NewTask, PROJECT_COLORS, SimpleDate, TaskPriority, TaskStatus, UpdateTask,
    };

    use crate::{Database, ProjectRepository, TaskRepository};

    #[test]
    fn crud_tasks_with_full_fields_and_cascade_delete() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db);

        let project = project_repo.create(&NewProject {
            name: "Roadmap".into(),
            description: "Q1".into(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
            next_version: String::new(),
            next_release_date: None,
        })?;

        let start = SimpleDate::parse_iso("2026-12-14").ok_or("valid date")?;
        let test_submit = start.add_days(3);
        let launch = start.add_days(6);
        let task = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Design Gantt".into(),
            priority: TaskPriority::P0,
            assignees: vec!["张三".into(), "李四".into()],
            dependencies: vec!["支付网关".into(), "安全评审".into()],
            expected_launch_date: Some(launch),
            start_date: start,
            test_submit_date: Some(test_submit),
            end_date: start.add_days(4),
            status: TaskStatus::InProgress,
        })?;
        assert_eq!(task.priority, TaskPriority::P0);
        assert_eq!(task.assignees, vec!["张三", "李四"]);
        assert_eq!(task.dependencies, vec!["支付网关", "安全评审"]);
        assert_eq!(task.expected_launch_date, Some(launch));
        assert_eq!(task.test_submit_date, Some(test_submit));
        assert_eq!(task.status, TaskStatus::InProgress);
        assert_eq!(task.duration_days(), 5);
        assert!(!task.is_launch_at_risk());

        let updated = task_repo.update(
            task.id,
            &UpdateTask {
                title: "Implement Gantt".into(),
                priority: TaskPriority::P2,
                assignees: vec!["王五".into()],
                dependencies: vec!["第三方SDK".into()],
                expected_launch_date: Some(start.add_days(5)),
                start_date: start.add_days(1),
                test_submit_date: Some(start.add_days(4)),
                end_date: start.add_days(7),
                status: TaskStatus::Uat,
            },
        )?;
        assert_eq!(updated.title, "Implement Gantt");
        assert_eq!(updated.priority, TaskPriority::P2);
        assert_eq!(updated.assignees, vec!["王五"]);
        assert_eq!(updated.dependencies, vec!["第三方SDK"]);
        assert_eq!(updated.test_submit_date, Some(start.add_days(4)));
        assert_eq!(updated.status, TaskStatus::Uat);
        assert!(updated.is_launch_at_risk());
        assert_eq!(task_repo.list_by_project(project.id)?.len(), 1);

        let second = task_repo.create(&NewTask {
            project_id: project.id,
            title: "Second Task".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            dependencies: Vec::new(),
            expected_launch_date: None,
            start_date: start,
            test_submit_date: None,
            end_date: start.add_days(2),
            status: TaskStatus::Pending,
        })?;
        task_repo.reorder(project.id, &[second.id, task.id])?;
        let reordered = task_repo.list_by_project(project.id)?;
        assert_eq!(reordered[0].id, second.id);
        assert_eq!(reordered[1].id, task.id);

        project_repo.delete(project.id)?;
        assert_eq!(task_repo.list_by_project(project.id)?.len(), 0);
        Ok(())
    }
}
