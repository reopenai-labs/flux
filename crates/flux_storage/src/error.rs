use thiserror::Error;

/// Errors originating from the SQLite storage layer.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Underlying SQLite error.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Schema migration error.
    #[error("database migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),

    /// Failed to acquire the serialized database connection lock.
    #[error("database connection lock poisoned")]
    LockPoisoned,

    /// Filesystem error while preparing a database backup.
    #[error("database backup I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Requested record was not found.
    #[error("record not found: {0}")]
    NotFound(String),

    /// Corrupted or invalid value stored in a database column.
    #[error("invalid stored data: {0}")]
    InvalidData(String),

    /// Optimistic concurrency conflict while applying a write.
    #[error("write conflict: {0}")]
    Conflict(String),
}
