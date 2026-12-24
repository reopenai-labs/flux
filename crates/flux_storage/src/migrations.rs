use flux_core::{CivilDate, parse_assignees};
use rusqlite::Transaction;
use rusqlite_migration::{HookError, HookResult, M, Migrations};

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
        M::up_with_hook(
            include_str!("migrations/016_inspector_and_metadata.sql"),
            backfill_inspector_metadata,
        ),
        M::up(include_str!("migrations/017_project_task_space.sql")),
        M::up_with_hook(
            include_str!("migrations/018_release_driven_model.sql"),
            backfill_release_driven_model,
        ),
        M::up(include_str!("migrations/019_release_id_index.sql")),
        M::up(include_str!(
            "migrations/020_workday_overrides_project_integrity.sql"
        )),
        M::up(include_str!("migrations/021_task_backlog_schedule.sql")),
        M::up(include_str!(
            "migrations/022_task_constraints_and_triggers.sql"
        )),
        M::up(include_str!(
            "migrations/023_fix_task_triggers_and_backfill.sql"
        )),
        M::up(include_str!("migrations/024_release_links.sql")),
        M::up(include_str!("migrations/025_stage_blocked.sql")),
    ])
}

/// Migrates legacy per-task `expected_launch_date` values into matching existing
/// `project_releases` (never creating new releases) and backfills `completed_at`
/// for already-done tasks.
fn backfill_release_driven_model(tx: &Transaction<'_>) -> HookResult {
    let legacy_tasks = {
        let mut stmt = tx.prepare(
            "SELECT id, project_id, expected_launch_date
             FROM gantt_tasks
             WHERE expected_launch_date IS NOT NULL
               AND length(trim(expected_launch_date)) > 0
             ORDER BY project_id ASC, expected_launch_date ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let mut collected = Vec::new();
        for row in rows {
            collected.push(row?);
        }
        collected
    };

    if !legacy_tasks.is_empty() {
        // Preload dated releases grouped by project_id in canonical order
        // (release_date ASC, released ASC, id ASC) so each task matches via
        // binary search without N+1 SQL queries.
        let mut releases_by_project: std::collections::HashMap<i64, Vec<(String, i64)>> =
            std::collections::HashMap::new();
        {
            let mut stmt = tx.prepare(
                "SELECT project_id, release_date, id
                 FROM project_releases
                 WHERE release_date IS NOT NULL
                 ORDER BY project_id ASC, release_date ASC, released ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (project_id, release_date, release_id) = row?;
                releases_by_project
                    .entry(project_id)
                    .or_default()
                    .push((release_date, release_id));
            }
        }

        let mut bind_task = tx.prepare("UPDATE gantt_tasks SET release_id = ?1 WHERE id = ?2")?;
        for (task_id, project_id, raw_date) in legacy_tasks {
            let Some(date) = CivilDate::parse_iso(raw_date.trim()) else {
                continue;
            };
            let Some(project_releases) = releases_by_project.get(&project_id) else {
                continue;
            };
            let date_iso = date.format_iso();
            let pos = project_releases
                .partition_point(|(release_date, _)| release_date.as_str() < date_iso.as_str());
            if let Some((_, release_id)) = project_releases.get(pos) {
                bind_task.execute(rusqlite::params![release_id, task_id])?;
            } else {
                tracing::warn!(
                    task_id,
                    project_id,
                    expected_launch_date = %date_iso,
                    "migration 018: no matching project release found on or after legacy expected_launch_date"
                );
            }
        }
    }

    tx.execute(
        "UPDATE gantt_tasks
         SET completed_at = end_date
         WHERE status = 'done'
           AND completed_at IS NULL
           AND length(end_date) = 10
           AND date(end_date) IS NOT NULL",
        [],
    )?;
    Ok(())
}

/// Backfills project releases, project members and task descriptions from legacy columns.
fn backfill_inspector_metadata(tx: &Transaction<'_>) -> HookResult {
    backfill_releases(tx)?;
    backfill_members(tx)?;
    backfill_descriptions(tx)?;
    Ok(())
}

fn backfill_releases(tx: &Transaction<'_>) -> HookResult {
    let mut stmt =
        tx.prepare("SELECT id, next_version, next_release_date FROM projects ORDER BY id ASC")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    let mut pending = Vec::new();
    for row in rows {
        let (project_id, next_version, next_release_date) = row?;
        let version = next_version.trim();
        let date = next_release_date
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .and_then(CivilDate::parse_iso);
        if version.is_empty() && date.is_none() {
            continue;
        }
        let version = if version.is_empty() {
            "待发布"
        } else {
            version
        };
        pending.push((
            project_id,
            version.to_string(),
            date.map(CivilDate::format_iso),
        ));
    }
    let mut insert = tx.prepare(
        "INSERT OR IGNORE INTO project_releases
            (project_id, version, release_date, released)
         VALUES (?1, ?2, ?3, 0)",
    )?;
    for (project_id, version, date) in pending {
        insert.execute(rusqlite::params![project_id, version, date])?;
    }
    Ok(())
}

fn backfill_members(tx: &Transaction<'_>) -> HookResult {
    let project_by_task = {
        let mut stmt = tx.prepare("SELECT id, project_id FROM gantt_tasks ORDER BY id ASC")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (task_id, project_id) = row?;
            map.insert(task_id, project_id);
        }
        map
    };
    let mut insert_member = tx.prepare(
        "INSERT OR IGNORE INTO project_members (project_id, name, status)
         VALUES (?1, ?2, 'active')",
    )?;
    let mut collect = |project_id: i64, raw: &str| -> Result<(), HookError> {
        let Ok(items) = serde_json::from_str::<Vec<String>>(raw) else {
            return Ok(());
        };
        for item in items {
            for name in parse_assignees(&item) {
                insert_member.execute(rusqlite::params![project_id, name])?;
            }
        }
        Ok(())
    };
    {
        let mut stmt =
            tx.prepare("SELECT project_id, assignees_json FROM gantt_tasks ORDER BY id ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (project_id, raw) = row?;
            collect(project_id, &raw)?;
        }
    }
    {
        let mut stmt = tx.prepare(
            "SELECT task_id, assignees_json FROM task_stages ORDER BY task_id ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (task_id, raw) = row?;
            if let Some(project_id) = project_by_task.get(&task_id) {
                collect(*project_id, &raw)?;
            }
        }
    }
    Ok(())
}

fn backfill_descriptions(tx: &Transaction<'_>) -> HookResult {
    let mut stmt =
        tx.prepare("SELECT id, remarks_json, description FROM gantt_tasks ORDER BY id ASC")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut pending = Vec::new();
    for row in rows {
        let (task_id, raw, description) = row?;
        if !description.trim().is_empty() {
            continue;
        }
        let Ok(items) = serde_json::from_str::<Vec<String>>(&raw) else {
            continue;
        };
        let lines: Vec<String> = items
            .iter()
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
            .map(|item| format!("- {}", escape_markdown_line(item)))
            .collect();
        if !lines.is_empty() {
            pending.push((task_id, lines.join("\n")));
        }
    }
    let mut update = tx.prepare(
        "UPDATE gantt_tasks SET description = ?1
         WHERE id = ?2 AND description = ''",
    )?;
    for (task_id, description) in pending {
        update.execute(rusqlite::params![description, task_id])?;
    }
    Ok(())
}

fn escape_markdown_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 1);
    let mut chars = text.chars();
    if let Some(first) = chars.next() {
        if matches!(first, '#' | '>' | '-' | '+' | '*' | '\\') {
            out.push('\\');
        }
        out.push(first);
        out.extend(chars);
    }
    out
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

    #[test]
    fn inspector_migration_backfills_metadata_and_task_space_column()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = rusqlite::Connection::open_in_memory()?;
        migrations().to_version(&mut conn, 15)?;
        conn.execute_batch(
            r##"INSERT INTO projects (id, name, sort_order, next_version, next_release_date)
             VALUES (1, 'P1', 0, '2.0.0', '2026-05-01'),
                    (2, 'P2', 1, '', NULL),
                    (3, 'P3', 2, '', '2026-06-01');
             INSERT INTO gantt_tasks
                (id, project_id, title, start_date, end_date, sort_order, assignees_json, remarks_json)
             VALUES
                (1, 1, 'T1', '2026-01-01', '2026-01-02', 0,
                 '["Alice", "Bob, alice"]', '["# heading", "note"]'),
                (2, 1, 'T2', '2026-01-01', '2026-01-02', 1, '[]', '[]');
             INSERT INTO task_stages (task_id, stage_key, sort_order, assignees_json)
             VALUES (1, 'design', 0, '["Carol", "alice"]');"##,
        )?;

        migrations().to_latest(&mut conn)?;

        let project_columns: Vec<String> = conn
            .prepare("PRAGMA table_info(projects)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        assert!(project_columns.iter().any(|name| name == "task_space_url"));
        let task_space: String = conn.query_row(
            "SELECT task_space_url FROM projects WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(task_space, "");

        let releases: Vec<(i64, String, Option<String>)> = conn
            .prepare(
                "SELECT project_id, version, release_date
                 FROM project_releases ORDER BY project_id ASC",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        assert_eq!(
            releases,
            vec![
                (1, "2.0.0".to_string(), Some("2026-05-01".to_string())),
                (3, "待发布".to_string(), Some("2026-06-01".to_string())),
            ]
        );
        // Migration 018 allows multiple releases on the same date, while keeping
        // case-insensitive version uniqueness per project.
        conn.execute(
            "INSERT INTO project_releases (project_id, version, release_date)
             VALUES (1, '2.1.0', '2026-05-01')",
            [],
        )?;
        let duplicate_version = conn.execute(
            "INSERT INTO project_releases (project_id, version, release_date)
             VALUES (1, '2.1.0', '2026-05-02')",
            [],
        );
        assert!(duplicate_version.is_err());

        let members: Vec<String> = conn
            .prepare(
                "SELECT name FROM project_members
                 WHERE project_id = 1 AND status = 'active' ORDER BY name COLLATE NOCASE",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(members, vec!["Alice", "Bob", "Carol"]);

        let description: String = conn.query_row(
            "SELECT description FROM gantt_tasks WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(description, "- \\# heading\n- note");
        let empty_description: String = conn.query_row(
            "SELECT description FROM gantt_tasks WHERE id = 2",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(empty_description, "");
        let links: String = conn.query_row(
            "SELECT links_json FROM gantt_tasks WHERE id = 1",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(links, "[]");
        Ok(())
    }

    #[test]
    fn migration_018_backfills_expected_launch_date_and_completed_at()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = rusqlite::Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrations().to_version(&mut conn, 17)?;

        conn.execute(
            "INSERT INTO projects (id, name, color_hex, sort_order) VALUES (1, 'Alpha', 2451179, 0)",
            [],
        )?;
        conn.execute(
            "INSERT INTO project_releases (id, project_id, version, release_date, released)
             VALUES (10, 1, 'v2.0', '2027-04-18', 0)",
            [],
        )?;
        conn.execute(
            "INSERT INTO project_releases (id, project_id, version, release_date, released)
             VALUES (11, 1, 'v1.0', '2024-03-15', 1)",
            [],
        )?;
        // Task 1 matches existing v2.0 by exact expected_launch_date.
        conn.execute(
            "INSERT INTO gantt_tasks
                (id, project_id, title, priority, assignees_json, expected_launch_date, start_date, end_date, status, sort_order)
             VALUES (1, 1, 'Match exact', 'P1', '[]', '2027-04-18', '2027-04-10', '2027-04-18', 'in_progress', 0)",
            [],
        )?;
        // Task 2 falls before v1.0 (2024-03-15) -> assigned to covering release v1.0, no new release created.
        conn.execute(
            "INSERT INTO gantt_tasks
                (id, project_id, title, priority, assignees_json, expected_launch_date, start_date, end_date, status, sort_order)
             VALUES (2, 1, 'Old done', 'P1', '[]', '2024-03-10', '2024-03-01', '2024-03-09', 'done', 1)",
            [],
        )?;
        // Task 3 is after all existing releases -> stays unassigned (NULL), no new release created.
        conn.execute(
            "INSERT INTO gantt_tasks
                (id, project_id, title, priority, assignees_json, expected_launch_date, start_date, end_date, status, sort_order)
             VALUES (3, 1, 'Future beyond all', 'P1', '[]', '2027-05-20', '2027-05-10', '2027-05-19', 'pending', 2)",
            [],
        )?;

        migrations().to_latest(&mut conn)?;

        let release_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM project_releases", [], |r| r.get(0))?;
        assert_eq!(release_count, 2);

        let r1: Option<i64> =
            conn.query_row("SELECT release_id FROM gantt_tasks WHERE id = 1", [], |r| {
                r.get(0)
            })?;
        assert_eq!(r1, Some(10));

        let (r2_id, completed_at): (Option<i64>, Option<String>) = conn.query_row(
            "SELECT release_id, completed_at FROM gantt_tasks WHERE id = 2",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(r2_id, Some(11));
        assert_eq!(completed_at.as_deref(), Some("2024-03-09"));

        let r3_id: Option<i64> =
            conn.query_row("SELECT release_id FROM gantt_tasks WHERE id = 3", [], |r| {
                r.get(0)
            })?;
        assert_eq!(r3_id, None);
        Ok(())
    }

    #[test]
    fn migration_023_backfills_legacy_p3_and_blocks_new_p3()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = rusqlite::Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        migrations().to_version(&mut conn, 22)?;
        conn.execute(
            "INSERT INTO projects (id, name, description, color_hex, sort_order)
             VALUES (1, 'Legacy', '', 255, 0)",
            [],
        )?;
        // Migration 022 allowed 'P3' in its trigger.
        conn.execute(
            "INSERT INTO gantt_tasks (id, project_id, title, priority, start_date, end_date, status, sort_order)
             VALUES (1, 1, 'Legacy P3', 'P3', '2026-05-01', '2026-05-05', 'pending', 0)",
            [],
        )?;

        migrations().to_latest(&mut conn)?;

        let priority: String =
            conn.query_row("SELECT priority FROM gantt_tasks WHERE id = 1", [], |r| {
                r.get(0)
            })?;
        assert_eq!(priority, "P2");

        // Subsequent updates on the migrated row succeed and new 'P3' inserts are rejected.
        conn.execute(
            "UPDATE gantt_tasks SET title = 'Updated Legacy' WHERE id = 1",
            [],
        )?;
        let insert_p3 = conn.execute(
            "INSERT INTO gantt_tasks (id, project_id, title, priority, start_date, end_date, status, sort_order)
             VALUES (2, 1, 'Rejected P3', 'P3', '2026-05-01', '2026-05-05', 'pending', 1)",
            [],
        );
        assert!(insert_p3.is_err());
        Ok(())
    }
}
