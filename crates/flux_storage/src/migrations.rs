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
}
