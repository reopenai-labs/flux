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
    ])
}

#[cfg(test)]
mod tests {
    use super::migrations;

    #[test]
    fn migrations_are_valid() -> Result<(), Box<dyn std::error::Error>> {
        migrations().validate()?;
        Ok(())
    }
}
