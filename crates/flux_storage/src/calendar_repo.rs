use std::collections::HashMap;

use flux_core::{
    CalendarEventRange, CalendarEventRole, CivilDate, OverrideEffect, ProjectId, TaskId,
    WorkdayOverride,
};
use rusqlite::{OptionalExtension, params};

use crate::{Database, StorageError};

/// Synchronization status persisted for one calendar subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarSyncState {
    pub subscription_id: String,
    pub last_synced_at: i64,
    pub last_error: String,
}

/// Repository for cached calendar subscription events, sync metadata, and
/// manual workday overrides.
#[derive(Clone)]
pub struct CalendarRepository {
    db: Database,
}

impl CalendarRepository {
    /// Creates a new `CalendarRepository` backed by `db`.
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Loads all cached subscription events as inclusive date ranges.
    pub fn load_events(&self) -> Result<Vec<CalendarEventRange>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT subscription_id, summary, start_date, end_date, role
                 FROM calendar_events
                 ORDER BY subscription_id ASC, start_date ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(RawEventRow {
                    subscription_id: row.get(0)?,
                    summary: row.get(1)?,
                    start: row.get(2)?,
                    end: row.get(3)?,
                    role: row.get(4)?,
                })
            })?;
            let mut events = Vec::new();
            for row in rows {
                events.push(parse_event_row(row?)?);
            }
            Ok(events)
        })
    }

    /// Replaces all cached events for `subscription_id` atomically.
    pub fn replace_subscription_events(
        &self,
        subscription_id: &str,
        events: &[CalendarEventRange],
    ) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            tx.execute(
                "DELETE FROM calendar_events WHERE subscription_id = ?1",
                params![subscription_id],
            )?;
            let mut stmt = tx.prepare_cached(
                "INSERT INTO calendar_events
                 (subscription_id, summary, start_date, end_date, role)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for event in events {
                let start = event.start.min(event.end);
                let end = event.end.max(event.start);
                stmt.execute(params![
                    subscription_id,
                    event.summary.trim(),
                    start.format_iso(),
                    end.format_iso(),
                    event.role.as_str(),
                ])?;
            }
            Ok(())
        })
    }

    /// Removes all cached events and sync metadata belonging to `subscription_id`.
    pub fn remove_subscription_events(&self, subscription_id: &str) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| {
            tx.execute(
                "DELETE FROM calendar_events WHERE subscription_id = ?1",
                params![subscription_id],
            )?;
            tx.execute(
                "DELETE FROM calendar_sync_states WHERE subscription_id = ?1",
                params![subscription_id],
            )?;
            Ok(())
        })
    }

    /// Loads persisted sync states keyed by subscription id.
    pub fn load_sync_states(&self) -> Result<HashMap<String, CalendarSyncState>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT subscription_id, last_synced_at, last_error
                 FROM calendar_sync_states",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(CalendarSyncState {
                    subscription_id: row.get(0)?,
                    last_synced_at: row.get(1)?,
                    last_error: row.get(2)?,
                })
            })?;
            let mut states = HashMap::new();
            for row in rows {
                let state = row?;
                states.insert(state.subscription_id.clone(), state);
            }
            Ok(states)
        })
    }

    /// Records a successful sync, clearing any previous error.
    pub fn record_sync_success(
        &self,
        subscription_id: &str,
        synced_at: i64,
    ) -> Result<(), StorageError> {
        self.db.with_connection(|conn| {
            conn.execute(
                "INSERT INTO calendar_sync_states (subscription_id, last_synced_at, last_error)
                 VALUES (?1, ?2, '')
                 ON CONFLICT(subscription_id) DO UPDATE SET
                     last_synced_at = excluded.last_synced_at,
                     last_error = ''",
                params![subscription_id, synced_at],
            )?;
            Ok(())
        })
    }

    /// Records a failed sync while keeping the previous successful timestamp.
    pub fn record_sync_error(
        &self,
        subscription_id: &str,
        message: &str,
    ) -> Result<(), StorageError> {
        self.db.with_connection(|conn| {
            conn.execute(
                "INSERT INTO calendar_sync_states (subscription_id, last_synced_at, last_error)
                 VALUES (?1, 0, ?2)
                 ON CONFLICT(subscription_id) DO UPDATE SET
                     last_error = excluded.last_error",
                params![subscription_id, message],
            )?;
            Ok(())
        })
    }

    /// Loads all manual workday overrides.
    pub fn load_overrides(&self) -> Result<Vec<WorkdayOverride>, StorageError> {
        self.db.with_connection(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, scope, project_id, task_id, start_date, end_date, effect, note
                 FROM workday_overrides
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(RawOverrideRow {
                    id: row.get(0)?,
                    scope: row.get(1)?,
                    project_id: row.get(2)?,
                    task_id: row.get(3)?,
                    start: row.get(4)?,
                    end: row.get(5)?,
                    effect: row.get(6)?,
                    note: row.get(7)?,
                })
            })?;
            let mut overrides = Vec::new();
            for row in rows {
                overrides.push(parse_override_row(row?)?);
            }
            Ok(overrides)
        })
    }

    /// Inserts a manual workday override and returns its id.
    pub fn add_override(
        &self,
        project_id: Option<ProjectId>,
        task_id: Option<TaskId>,
        start: CivilDate,
        end: CivilDate,
        effect: OverrideEffect,
        note: &str,
    ) -> Result<i64, StorageError> {
        let (scope, scope_id, stored_task_id) = override_scope_columns(project_id, task_id)?;
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        self.db.with_transaction(|tx| {
            if let (Some(pid), Some(tid)) = (project_id, task_id) {
                validate_override_task_owner(tx, pid, tid)?;
            }
            tx.execute(
                "INSERT INTO workday_overrides
                 (scope, project_id, task_id, start_date, end_date, effect, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    scope,
                    scope_id,
                    stored_task_id,
                    start.format_iso(),
                    end.format_iso(),
                    effect.as_str(),
                    note.trim(),
                ],
            )?;
            Ok(tx.last_insert_rowid())
        })
    }

    /// Restores a workday override by snapshot, preserving its original id.
    pub fn restore_override(&self, item: &WorkdayOverride) -> Result<(), StorageError> {
        self.db.with_transaction(|tx| write_override_row(tx, item))
    }

    /// Deletes a manual workday override by id.
    pub fn delete_override(&self, id: i64) -> Result<(), StorageError> {
        self.db.with_connection(|conn| {
            let changed =
                conn.execute("DELETE FROM workday_overrides WHERE id = ?1", params![id])?;
            if changed == 0 {
                return Err(StorageError::NotFound(format!("workday override {id}")));
            }
            Ok(())
        })
    }
}

fn validate_override_task_owner(
    conn: &rusqlite::Connection,
    project_id: ProjectId,
    task_id: TaskId,
) -> Result<(), StorageError> {
    let owner: Option<i64> = conn
        .query_row(
            "SELECT project_id FROM gantt_tasks WHERE id = ?1",
            params![task_id.as_i64()],
            |row| row.get(0),
        )
        .optional()?;
    if owner != Some(project_id.as_i64()) {
        return Err(StorageError::InvalidData(format!(
            "task {} does not belong to project {}",
            task_id.as_i64(),
            project_id.as_i64()
        )));
    }
    Ok(())
}

fn override_scope_columns(
    project_id: Option<ProjectId>,
    task_id: Option<TaskId>,
) -> Result<(&'static str, Option<i64>, Option<i64>), StorageError> {
    match (project_id, task_id) {
        (Some(project), Some(task)) => Ok(("task", Some(project.as_i64()), Some(task.as_i64()))),
        (Some(project), None) => Ok(("project", Some(project.as_i64()), None)),
        (None, Some(_)) => Err(StorageError::InvalidData(
            "task-level override requires a project".into(),
        )),
        (None, None) => Ok(("global", None, None)),
    }
}

pub(crate) fn write_override_row(
    conn: &rusqlite::Connection,
    item: &WorkdayOverride,
) -> Result<(), StorageError> {
    let (scope, project_id, task_id) = override_scope_columns(item.project_id, item.task_id)?;
    if let (Some(pid), Some(tid)) = (item.project_id, item.task_id) {
        validate_override_task_owner(conn, pid, tid)?;
    }
    let (start, end) = if item.start <= item.end {
        (item.start, item.end)
    } else {
        (item.end, item.start)
    };
    conn.execute(
        "INSERT INTO workday_overrides
            (id, scope, project_id, task_id, start_date, end_date, effect, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
             scope = excluded.scope,
             project_id = excluded.project_id,
             task_id = excluded.task_id,
             start_date = excluded.start_date,
             end_date = excluded.end_date,
             effect = excluded.effect,
             note = excluded.note",
        params![
            item.id,
            scope,
            project_id,
            task_id,
            start.format_iso(),
            end.format_iso(),
            item.effect.as_str(),
            item.note.trim(),
        ],
    )?;
    Ok(())
}

struct RawEventRow {
    subscription_id: String,
    summary: String,
    start: String,
    end: String,
    role: String,
}

struct RawOverrideRow {
    id: i64,
    scope: String,
    project_id: Option<i64>,
    task_id: Option<i64>,
    start: String,
    end: String,
    effect: String,
    note: String,
}

fn parse_event_row(row: RawEventRow) -> Result<CalendarEventRange, StorageError> {
    let start = CivilDate::parse_iso(&row.start).ok_or_else(|| {
        StorageError::InvalidData(format!("invalid calendar start date: {}", row.start))
    })?;
    let end = CivilDate::parse_iso(&row.end).ok_or_else(|| {
        StorageError::InvalidData(format!("invalid calendar end date: {}", row.end))
    })?;
    let role = CalendarEventRole::parse(&row.role).ok_or_else(|| {
        StorageError::InvalidData(format!("invalid calendar event role: {}", row.role))
    })?;
    Ok(CalendarEventRange {
        subscription_id: row.subscription_id,
        summary: row.summary,
        start: start.min(end),
        end: end.max(start),
        role,
    })
}

fn parse_override_row(row: RawOverrideRow) -> Result<WorkdayOverride, StorageError> {
    let start = CivilDate::parse_iso(&row.start).ok_or_else(|| {
        StorageError::InvalidData(format!("invalid override start date: {}", row.start))
    })?;
    let end = CivilDate::parse_iso(&row.end).ok_or_else(|| {
        StorageError::InvalidData(format!("invalid override end date: {}", row.end))
    })?;
    let effect = OverrideEffect::parse(&row.effect).ok_or_else(|| {
        StorageError::InvalidData(format!("invalid override effect: {}", row.effect))
    })?;
    let (project_id, task_id) = match row.scope.as_str() {
        "global" => (None, None),
        "project" => {
            let pid = row.project_id.ok_or_else(|| {
                StorageError::InvalidData(format!(
                    "override {} with scope 'project' is missing project_id",
                    row.id
                ))
            })?;
            (Some(ProjectId(pid)), None)
        }
        "task" => {
            let pid = row.project_id.ok_or_else(|| {
                StorageError::InvalidData(format!(
                    "override {} with scope 'task' is missing project_id",
                    row.id
                ))
            })?;
            let tid = row.task_id.ok_or_else(|| {
                StorageError::InvalidData(format!(
                    "override {} with scope 'task' is missing task_id",
                    row.id
                ))
            })?;
            (Some(ProjectId(pid)), Some(TaskId(tid)))
        }
        _ => {
            return Err(StorageError::InvalidData(format!(
                "invalid override scope: {}",
                row.scope
            )));
        }
    };
    Ok(WorkdayOverride {
        id: row.id,
        project_id,
        task_id,
        start: start.min(end),
        end: end.max(start),
        effect,
        note: row.note,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use flux_core::{
        CalendarEventRange, CalendarEventRole, CivilDate, OverrideEffect, ProjectId, TaskId,
    };

    use super::CalendarRepository;
    use crate::Database;

    fn day(iso: &str) -> CivilDate {
        CivilDate::parse_iso(iso).expect("valid date")
    }

    #[test]
    fn events_replace_load_and_sync_state_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = CalendarRepository::new(db);
        let events = vec![CalendarEventRange {
            subscription_id: "cn".into(),
            summary: "国庆节".into(),
            start: day("2026-10-01"),
            end: day("2026-10-07"),
            role: CalendarEventRole::Rest,
        }];
        repo.replace_subscription_events("cn", &events)?;
        let loaded = repo.load_events()?;
        assert_eq!(loaded, events);

        // Replacing the same subscription clears its previous cache.
        let replacement = vec![CalendarEventRange {
            subscription_id: "cn".into(),
            summary: "元旦".into(),
            start: day("2027-01-01"),
            end: day("2027-01-01"),
            role: CalendarEventRole::Rest,
        }];
        repo.replace_subscription_events("cn", &replacement)?;
        assert_eq!(repo.load_events()?, replacement);

        assert!(repo.load_sync_states()?.is_empty());
        repo.record_sync_error("cn", "timeout")?;
        let state = repo
            .load_sync_states()?
            .remove("cn")
            .expect("sync state exists");
        assert_eq!(state.last_synced_at, 0);
        assert_eq!(state.last_error, "timeout");
        repo.record_sync_success("cn", 1_700_000_000)?;
        let state = repo
            .load_sync_states()?
            .remove("cn")
            .expect("sync state exists");
        assert_eq!(state.last_synced_at, 1_700_000_000);
        assert_eq!(state.last_error, "");

        repo.remove_subscription_events("cn")?;
        assert_eq!(repo.load_events()?.len(), 0);
        assert!(repo.load_sync_states()?.is_empty());
        Ok(())
    }

    #[test]
    fn overrides_round_trip_and_delete() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        db.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO projects (id, name, sort_order) VALUES (1, 'P', 0)",
                [],
            )?;
            tx.execute(
                "INSERT INTO gantt_tasks
                    (id, project_id, title, start_date, end_date, sort_order)
                 VALUES (5, 1, 'T', '2026-01-01', '2026-01-05', 0)",
                [],
            )?;
            Ok(())
        })?;
        let repo = CalendarRepository::new(db);
        let project_id = repo.add_override(
            Some(ProjectId(1)),
            None,
            day("2026-12-19"),
            day("2026-12-20"),
            OverrideEffect::Work,
            "周末加班",
        )?;
        let global_id = repo.add_override(
            None,
            None,
            day("2027-01-01"),
            day("2027-01-01"),
            OverrideEffect::Work,
            "",
        )?;
        let task_id = repo.add_override(
            Some(ProjectId(1)),
            Some(TaskId(5)),
            day("2026-12-26"),
            day("2026-12-26"),
            OverrideEffect::Rest,
            "调休",
        )?;
        assert!(project_id > 0 && global_id > 0 && task_id > 0);

        let loaded = repo.load_overrides()?;
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].project_id, Some(ProjectId(1)));
        assert_eq!(loaded[0].task_id, None);
        assert_eq!(loaded[0].start, day("2026-12-19"));
        assert_eq!(loaded[0].end, day("2026-12-20"));
        assert_eq!(loaded[0].effect, OverrideEffect::Work);
        assert_eq!(loaded[0].note, "周末加班");
        assert_eq!(loaded[1].project_id, None);
        assert_eq!(loaded[1].task_id, None);
        assert_eq!(loaded[2].task_id, Some(TaskId(5)));

        repo.delete_override(project_id)?;
        assert_eq!(repo.load_overrides()?.len(), 2);
        assert!(repo.delete_override(project_id).is_err());
        Ok(())
    }
    #[test]
    fn add_override_normalizes_reversed_date_range() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = CalendarRepository::new(db);
        let id = repo.add_override(
            None,
            None,
            day("2026-05-10"),
            day("2026-05-01"),
            OverrideEffect::Rest,
            "倒序范围",
        )?;
        let loaded = repo.load_overrides()?;
        let saved = loaded
            .iter()
            .find(|item| item.id == id)
            .ok_or("saved override")?;
        assert_eq!(saved.start, day("2026-05-01"));
        assert_eq!(saved.end, day("2026-05-10"));
        Ok(())
    }

    #[test]
    fn restore_override_preserves_original_id() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;
        let repo = CalendarRepository::new(db);
        let id = repo.add_override(
            None,
            None,
            day("2026-05-01"),
            day("2026-05-02"),
            OverrideEffect::Work,
            "加班",
        )?;
        let original = repo
            .load_overrides()?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or("saved override")?;
        repo.delete_override(id)?;
        assert_eq!(
            repo.load_overrides()?,
            Vec::<flux_core::WorkdayOverride>::new()
        );
        repo.restore_override(&original)?;
        assert_eq!(repo.load_overrides()?, vec![original]);
        Ok(())
    }

    #[test]
    fn task_override_rejects_cross_project_task_in_repo_and_trigger()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::{ProjectRepository, StorageError, TaskRepository};
        use flux_core::{NewProject, NewTask, PROJECT_COLORS, TaskPriority, TaskStatus};
        use rusqlite::params;

        let db = Database::open_in_memory()?;
        let project_repo = ProjectRepository::new(db.clone());
        let task_repo = TaskRepository::new(db.clone());
        let calendar_repo = CalendarRepository::new(db.clone());

        let p1 = project_repo.create(&NewProject {
            name: "P1".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[0],
            current_version: String::new(),
        })?;
        let p2 = project_repo.create(&NewProject {
            name: "P2".into(),
            description: String::new(),
            color_hex: PROJECT_COLORS[1],
            current_version: String::new(),
        })?;
        let t1 = task_repo.create(&NewTask {
            project_id: p1.id,
            title: "T1".into(),
            priority: TaskPriority::P1,
            assignees: Vec::new(),
            release_id: None,
            start_date: day("2026-05-01"),
            end_date: day("2026-05-05"),
            status: TaskStatus::default(),
        })?;

        // Application-level validation rejects mismatched project_id/task_id.
        let err = calendar_repo.add_override(
            Some(p2.id),
            Some(t1.id),
            day("2026-05-02"),
            day("2026-05-02"),
            OverrideEffect::Work,
            "cross-project",
        );
        assert!(matches!(err, Err(StorageError::InvalidData(_))));

        // Direct SQL INSERT is also rejected by migration 020 trigger.
        let trigger_res = db.with_connection(|conn| {
            conn.execute(
                "INSERT INTO workday_overrides
                 (scope, project_id, task_id, start_date, end_date, effect, note)
                 VALUES ('task', ?1, ?2, '2026-05-02', '2026-05-02', 'work', 'raw')",
                params![p2.id.as_i64(), t1.id.as_i64()],
            )?;
            Ok(())
        });
        assert!(trigger_res.is_err());
        Ok(())
    }
}
