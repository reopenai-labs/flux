use std::path::PathBuf;

use thiserror::Error;

/// Domain-level errors shared across Flux crates.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Failed to determine the user's home directory.
    #[error("unable to determine home directory from environment")]
    HomeDirNotFound,

    /// Filesystem I/O failure associated with a specific path.
    #[error("filesystem error at `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}
