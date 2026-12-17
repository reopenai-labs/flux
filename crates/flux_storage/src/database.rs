use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use tracing::debug;

use crate::{StorageError, migrations};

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
        let mut conn = Connection::open(path)?;
        initialize_connection(&mut conn)?;
        debug!(path = %path.display(), "opened sqlite database");
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Opens an ephemeral in-memory database with the full migration chain applied.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let mut conn = Connection::open_in_memory()?;
        initialize_connection(&mut conn)?;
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

fn initialize_connection(conn: &mut Connection) -> Result<(), StorageError> {
    configure_connection(conn)?;
    migrations::migrations().to_latest(conn)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    crate::task_repo::backfill_stage_invariants(&tx)?;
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
}
