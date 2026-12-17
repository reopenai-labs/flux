use rusqlite_migration::{M, Migrations};

/// Returns the immutable, ordered list of SQLite schema migrations.
///
/// Never edit a published migration; always append a new `M::up(...)` entry.
pub fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("migrations/001_init.sql")),
        M::up(include_str!("migrations/002_projects_and_tasks.sql")),
        M::up(include_str!("migrations/003_task_fields.sql")),
        M::up(include_str!("migrations/004_task_dependencies.sql")),
        M::up(include_str!("migrations/005_project_versions.sql")),
        M::up(include_str!("migrations/006_task_test_submit_date.sql")),
        M::up(include_str!("migrations/007_delivery_pipeline.sql")),
        M::up(include_str!("migrations/008_stage_wait_anchor_sync.sql")),
        M::up(include_str!("migrations/009_simplify_wait_reason.sql")),
        M::up(include_str!(
            "migrations/010_stage_assignees_and_task_groups.sql"
        )),
        M::up(include_str!("migrations/011_calendar.sql")),
        M::up(include_str!("migrations/012_indexes_and_integrity.sql")),
        M::up(include_str!("migrations/013_rename_columns.sql")),
        M::up(include_str!(
            "migrations/014_drop_unused_calendar_index.sql"
        )),
        M::up(include_str!("migrations/015_app_meta.sql")),
    ])
}

#[cfg(test)]
mod tests {
    use rusqlite_migration::{M, Migrations};

    use super::migrations;

    #[test]
    fn migrations_are_valid() -> Result<(), Box<dyn std::error::Error>> {
        migrations().validate()?;
        Ok(())
    }

    #[test]
    fn wait_anchor_migration_resyncs_ready_at_with_previous_completion()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = rusqlite::Connection::open_in_memory()?;
        let pre_008 = Migrations::new(vec![
            M::up(include_str!("migrations/001_init.sql")),
            M::up(include_str!("migrations/002_projects_and_tasks.sql")),
            M::up(include_str!("migrations/003_task_fields.sql")),
            M::up(include_str!("migrations/004_task_dependencies.sql")),
            M::up(include_str!("migrations/005_project_versions.sql")),
            M::up(include_str!("migrations/006_task_test_submit_date.sql")),
            M::up(include_str!("migrations/007_delivery_pipeline.sql")),
        ]);
        pre_008.to_version(&mut conn, 7)?;
        conn.execute_batch(
            "INSERT INTO projects (id, name, sort_order) VALUES (1, 'P', 0);
             INSERT INTO gantt_tasks
                (id, project_id, title, start_date, end_date, sort_order)
             VALUES
                (1, 1, 'T', '2026-01-01', '2026-01-05', 0);
             INSERT INTO task_stages
                (task_id, stage_key, sort_order, completed_at, ready_at, skipped)
             VALUES
                (1, 'design', 0, 100, NULL, 0),
                (1, 'dev', 1, 200, NULL, 0),
                (1, 'integration', 2, NULL, 150, 0),
                (1, 'test', 3, NULL, NULL, 0);",
        )?;

        migrations().to_version(&mut conn, 8)?;
        let integration_ready: Option<i64> = conn.query_row(
            "SELECT ready_at FROM task_stages WHERE stage_key = 'integration'",
            [],
            |row| row.get(0),
        )?;
        let test_ready: Option<i64> = conn.query_row(
            "SELECT ready_at FROM task_stages WHERE stage_key = 'test'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(integration_ready, Some(200));
        assert_eq!(test_ready, None);
        Ok(())
    }

    #[test]
    fn simplify_wait_reason_migration_converts_and_drops_legacy_columns()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = rusqlite::Connection::open_in_memory()?;
        let pre_009 = Migrations::new(vec![
            M::up(include_str!("migrations/001_init.sql")),
            M::up(include_str!("migrations/002_projects_and_tasks.sql")),
            M::up(include_str!("migrations/003_task_fields.sql")),
            M::up(include_str!("migrations/004_task_dependencies.sql")),
            M::up(include_str!("migrations/005_project_versions.sql")),
            M::up(include_str!("migrations/006_task_test_submit_date.sql")),
            M::up(include_str!("migrations/007_delivery_pipeline.sql")),
            M::up(include_str!("migrations/008_stage_wait_anchor_sync.sql")),
        ]);
        pre_009.to_version(&mut conn, 8)?;
        conn.execute_batch(
            "INSERT INTO projects (id, name, sort_order) VALUES (1, 'P', 0);
             INSERT INTO gantt_tasks
                (id, project_id, title, start_date, end_date, sort_order)
             VALUES
                (1, 1, 'T', '2026-01-01', '2026-01-05', 0);
             INSERT INTO task_stages
                (task_id, stage_key, sort_order, wait_reason, wait_counterparty)
             VALUES
                (1, 'design', 0, 'partner_not_ready', '风控组'),
                (1, 'dev', 1, 'environment', NULL),
                (1, 'integration', 2, NULL, '业务方'),
                (1, 'test', 3, NULL, NULL);",
        )?;

        migrations().to_version(&mut conn, 9)?;
        let reasons: Vec<Option<String>> = conn
            .prepare("SELECT wait_reason FROM task_stages ORDER BY sort_order")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(
            reasons,
            vec![
                Some("等待对方就绪 · 风控组".to_string()),
                Some("等待环境就绪".to_string()),
                Some("业务方".to_string()),
                None,
            ]
        );

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(task_stages)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        assert!(!columns.iter().any(|name| name == "wait_counterparty"));
        assert!(!columns.iter().any(|name| name == "wait_expected_at"));
        assert!(!columns.iter().any(|name| name == "wait_note"));
        Ok(())
    }

    #[test]
    fn cleanup_migration_preserves_relations_and_enforces_constraints()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = rusqlite::Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let up_to_011 = Migrations::new(vec![
            M::up(include_str!("migrations/001_init.sql")),
            M::up(include_str!("migrations/002_projects_and_tasks.sql")),
            M::up(include_str!("migrations/003_task_fields.sql")),
            M::up(include_str!("migrations/004_task_dependencies.sql")),
            M::up(include_str!("migrations/005_project_versions.sql")),
            M::up(include_str!("migrations/006_task_test_submit_date.sql")),
            M::up(include_str!("migrations/007_delivery_pipeline.sql")),
            M::up(include_str!("migrations/008_stage_wait_anchor_sync.sql")),
            M::up(include_str!("migrations/009_simplify_wait_reason.sql")),
            M::up(include_str!(
                "migrations/010_stage_assignees_and_task_groups.sql"
            )),
            M::up(include_str!("migrations/011_calendar.sql")),
        ]);
        up_to_011.to_version(&mut conn, 11)?;
        conn.execute_batch(
            "INSERT INTO projects (id, name, sort_order) VALUES (1, 'P', 0);
             INSERT INTO gantt_tasks (id, project_id, title, start_date, end_date, sort_order)
             VALUES (1, 1, 'T', '2026-01-01', '2026-01-05', 0);
             INSERT INTO task_stages
                (id, task_id, stage_key, sort_order, ready_at, started_at, completed_at, skipped)
             VALUES
                (1, 1, 'design', 0, NULL, NULL, 100, 0),
                (2, 1, 'dev', 1, 999, 50, 200, 1),
                (3, 1, 'integration', 2, 888, NULL, NULL, 0);
             INSERT INTO task_groups (id, project_id, name) VALUES (7, 1, 'G');
             UPDATE gantt_tasks SET group_id = 7 WHERE id = 1;
             INSERT INTO workday_overrides
                (scope, scope_id, task_id, start_date, end_date, effect)
             VALUES
                ('project', 1, NULL, '2026-01-01', '2026-01-01', 'work'),
                ('task', 1, 1, '2026-01-02', '2026-01-02', 'rest'),
                ('task', NULL, 1, '2026-01-03', '2026-01-03', 'work');",
        )?;

        migrations().to_version(&mut conn, 12)?;

        // The skipped predecessor is ignored in favor of the last non-skipped stage.
        let ready_at: Option<i64> =
            conn.query_row("SELECT ready_at FROM task_stages WHERE id = 3", [], |row| {
                row.get(0)
            })?;
        assert_eq!(ready_at, Some(100));
        let skipped_started: Option<i64> = conn.query_row(
            "SELECT started_at FROM task_stages WHERE id = 2",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(skipped_started, None);

        // Group membership survived the table rebuild.
        let group_id: Option<i64> =
            conn.query_row("SELECT group_id FROM gantt_tasks WHERE id = 1", [], |row| {
                row.get(0)
            })?;
        assert_eq!(group_id, Some(7));

        // task_groups is now STRICT.
        let groups_sql: String = conn.query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'task_groups'",
            [],
            |row| row.get(0),
        )?;
        assert!(groups_sql.contains("STRICT"));

        // Dead columns are gone.
        let task_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(gantt_tasks)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        assert!(!task_columns.iter().any(|name| name == "progress"));
        assert!(!task_columns.iter().any(|name| name == "color_hex"));
        assert!(!task_columns.iter().any(|name| name == "test_submit_date"));
        let stage_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(task_stages)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        assert!(!stage_columns.iter().any(|name| name == "round"));
        assert!(!stage_columns.iter().any(|name| name == "planned_start"));

        // Invalid unmatchable override rows were dropped; valid rows kept.
        let override_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM workday_overrides", [], |row| {
                row.get(0)
            })?;
        assert_eq!(override_count, 2);

        // Invalid scope combinations are rejected by the CHECK constraint.
        let invalid = conn.execute(
            "INSERT INTO workday_overrides
                (scope, scope_id, task_id, start_date, end_date, effect)
             VALUES ('task', NULL, 1, '2026-01-04', '2026-01-04', 'work')",
            [],
        );
        assert!(invalid.is_err());

        // Deleting a project cascades to its overrides.
        conn.execute("DELETE FROM projects WHERE id = 1", [])?;
        let remaining: i64 =
            conn.query_row("SELECT COUNT(*) FROM workday_overrides", [], |row| {
                row.get(0)
            })?;
        assert_eq!(remaining, 0);

        // Subscription index exists.
        let index_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'index' AND name = 'idx_calendar_events_subscription'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(index_count, 1);
        Ok(())
    }

    #[test]
    fn rename_migration_aligns_remarks_and_project_columns()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = rusqlite::Connection::open_in_memory()?;
        migrations().to_latest(&mut conn)?;
        let task_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(gantt_tasks)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        assert!(task_columns.iter().any(|name| name == "remarks_json"));
        assert!(!task_columns.iter().any(|name| name == "dependencies_json"));
        let override_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(workday_overrides)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        assert!(override_columns.iter().any(|name| name == "project_id"));
        assert!(!override_columns.iter().any(|name| name == "scope_id"));
        let stale_index: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'index' AND name = 'idx_calendar_events_range'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(stale_index, 0);
        Ok(())
    }
}
