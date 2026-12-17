use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use tracing::{debug, info};

use crate::{StorageError, migrations};

/// Marker stored in `app_meta` once the stage invariant backfill has completed.
const STAGE_BACKFILL_MARKER: &str = "stage_invariants_backfill_v1";

/// Thread-safe handle to the Flux SQLite database.
///
/// All calls are synchronous and MUST be dispatched onto a background thread
/// (e.g. GPUI `cx.background_executor().spawn(...)`), never the UI thread.
#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    /// Opens (or creates) the SQLite database at `path`, applies recommended PRAGMAs,
    /// and runs any pending schema migrations.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        Self::open_with_backup_dir(path, None)
    }

    /// Opens the database like [`Database::open`], backing up an existing database
    /// into `backup_dir` before applying pending schema migrations.
    pub fn open_with_backup_dir(
        path: &Path,
        backup_dir: Option<&Path>,
    ) -> Result<Self, StorageError> {
        let mut conn = Connection::open(path)?;
        initialize_connection(&mut conn, path, backup_dir)?;
        debug!(path = %path.display(), "opened sqlite database");
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Opens an ephemeral in-memory database with the full migration chain applied.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let mut conn = Connection::open_in_memory()?;
        initialize_connection(&mut conn, Path::new(":memory:"), None)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Executes a read or single-statement operation against the underlying connection.
    pub fn with_connection<T, F>(&self, op: F) -> Result<T, StorageError>
    where
        F: FnOnce(&Connection) -> Result<T, StorageError>,
    {
        let guard = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        op(&guard)
    }

    /// Executes a multi-step write inside an `IMMEDIATE` SQLite transaction.
    pub fn with_transaction<T, F>(&self, op: F) -> Result<T, StorageError>
    where
        F: FnOnce(&Transaction<'_>) -> Result<T, StorageError>,
    {
        let mut guard = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = op(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Executes a multi-statement read inside a consistent `DEFERRED` snapshot.
    pub fn with_read_transaction<T, F>(&self, op: F) -> Result<T, StorageError>
    where
        F: FnOnce(&Transaction<'_>) -> Result<T, StorageError>,
    {
        let mut guard = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        let tx = guard.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let result = op(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Runs `PRAGMA optimize;` prior to graceful application shutdown.
    pub fn optimize(&self) -> Result<(), StorageError> {
        self.with_connection(|conn| {
            conn.execute_batch("PRAGMA optimize;")?;
            Ok(())
        })
    }
}

fn initialize_connection(
    conn: &mut Connection,
    db_path: &Path,
    backup_dir: Option<&Path>,
) -> Result<(), StorageError> {
    configure_connection(conn)?;
    backup_before_migrations(conn, db_path, backup_dir)?;
    migrations::migrations().to_latest(conn)?;
    backfill_stage_invariants_once(conn)?;
    Ok(())
}

fn backup_before_migrations(
    conn: &Connection,
    db_path: &Path,
    backup_dir: Option<&Path>,
) -> Result<(), StorageError> {
    let Some(backup_dir) = backup_dir else {
        return Ok(());
    };
    let pending = migrations::migrations().pending_migrations(conn)?;
    if pending <= 0 {
        return Ok(());
    }
    let old_version: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    let table_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get(0),
    )?;
    if old_version == 0 && table_count == 0 {
        return Ok(());
    }
    std::fs::create_dir_all(backup_dir)?;
    let file_name = db_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("flux.db");
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let backup_path = backup_dir.join(format!("{file_name}.bak.v{old_version}.{timestamp}"));
    conn.execute(
        "VACUUM INTO ?1",
        params![backup_path.to_string_lossy().as_ref()],
    )?;
    info!(
        backup = %backup_path.display(),
        old_version,
        pending,
        "backed up sqlite database before schema migration"
    );
    Ok(())
}

fn backfill_stage_invariants_once(conn: &mut Connection) -> Result<(), StorageError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let completed: Option<String> = tx
        .query_row(
            "SELECT value FROM app_meta WHERE key = ?1",
            params![STAGE_BACKFILL_MARKER],
            |row| row.get(0),
        )
        .optional()?;
    if completed.as_deref() != Some("1") {
        crate::task_repo::backfill_stage_invariants(&tx)?;
        tx.execute(
            "INSERT INTO app_meta (key, value) VALUES (?1, '1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![STAGE_BACKFILL_MARKER],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn configure_connection(conn: &Connection) -> Result<(), StorageError> {
    conn.execute_batch(
        "
        PRAGMA busy_timeout = 5000;
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA temp_store = MEMORY;
        PRAGMA cache_size = -16000;
        ",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::params;

    use super::Database;

    #[test]
    fn in_memory_database_runs_migrations_and_transactions()
    -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::open_in_memory()?;

        db.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO projects (name, sort_order) VALUES (?1, ?2)",
                params!["schema_owner", 0],
            )?;
            Ok(())
        })?;

        let value: String = db.with_connection(|conn| {
            let v = conn.query_row(
                "SELECT name FROM projects WHERE sort_order = ?1",
                params![0],
                |row| row.get(0),
            )?;
            Ok(v)
        })?;

        assert_eq!(value, "schema_owner");
        db.optimize()?;
        Ok(())
    }

    #[test]
    fn file_backed_database_enables_wal_and_foreign_keys() -> Result<(), Box<dyn std::error::Error>>
    {
        let temp = tempfile::tempdir()?;
        let db_path = temp.path().join("flux.db");
        let db = Database::open(&db_path)?;

        let (journal_mode, foreign_keys): (String, i64) = db.with_connection(|conn| {
            let jm: String = conn.query_row("PRAGMA journal_mode;", [], |row| row.get(0))?;
            let fk: i64 = conn.query_row("PRAGMA foreign_keys;", [], |row| row.get(0))?;
            Ok((jm, fk))
        })?;

        assert_eq!(journal_mode.to_lowercase(), "wal");
        assert_eq!(foreign_keys, 1);
        Ok(())
    }
    #[test]
    fn backs_up_database_before_pending_migrations() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let db_path = temp.path().join("flux.db");
        drop(Database::open(&db_path)?);
        {
            let conn = rusqlite::Connection::open(&db_path)?;
            conn.execute_batch("PRAGMA user_version = 14;")?;
        }
        let backups = temp.path().join("backups");
        let db = Database::open_with_backup_dir(&db_path, Some(&backups))?;
        drop(db);
        let entries = std::fs::read_dir(&backups)?.collect::<Result<Vec<_>, _>>()?;
        assert_eq!(entries.len(), 1);
        let name = entries[0].file_name().to_string_lossy().into_owned();
        assert!(name.starts_with("flux.db.bak.v14."));
        Ok(())
    }
}
