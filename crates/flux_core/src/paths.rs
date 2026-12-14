use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::CoreError;

const CONFIG_DIR_ENV: &str = "FLUX_CONFIG_DIR";

/// Centralized path resolver for all Flux persistent data under `~/.config/flux`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    root: PathBuf,
}

impl AppPaths {
    /// Resolves the Flux data directory.
    ///
    /// Uses `FLUX_CONFIG_DIR` when set (useful for development and tests),
    /// otherwise defaults to `$HOME/.config/flux`.
    pub fn resolve() -> Result<Self, CoreError> {
        if let Some(override_dir) = env::var_os(CONFIG_DIR_ENV)
            && !override_dir.is_empty()
        {
            return Ok(Self::from_root(PathBuf::from(override_dir)));
        }

        let home = env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .ok_or(CoreError::HomeDirNotFound)?;

        Ok(Self::from_root(
            PathBuf::from(home).join(".config").join("flux"),
        ))
    }

    /// Creates an `AppPaths` instance rooted at a custom directory.
    pub fn from_root(root: PathBuf) -> Self {
        Self { root }
    }

    /// Ensures the full `~/.config/flux` directory hierarchy exists with `0o700` permissions on Unix.
    pub fn ensure_dirs(&self) -> Result<(), CoreError> {
        let dirs = [
            self.root.clone(),
            self.data_dir(),
            self.blobs_dir(),
            self.backups_dir(),
            self.logs_dir(),
            self.cache_dir(),
        ];

        for dir in &dirs {
            create_private_dir(dir)?;
        }

        Ok(())
    }

    /// Root directory (`~/.config/flux`).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// User configuration file (`~/.config/flux/config.toml`).
    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    /// Non-critical UI state file (`~/.config/flux/state.json`).
    pub fn state_file(&self) -> PathBuf {
        self.root.join("state.json")
    }

    /// Primary data directory (`~/.config/flux/data`).
    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    /// Primary SQLite database file (`~/.config/flux/data/flux.db`).
    pub fn database_file(&self) -> PathBuf {
        self.data_dir().join("flux.db")
    }

    /// Content-addressed binary blobs directory (`~/.config/flux/data/blobs`).
    pub fn blobs_dir(&self) -> PathBuf {
        self.data_dir().join("blobs")
    }

    /// Automated and manual SQLite backup directory (`~/.config/flux/backups`).
    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    /// Daily rolling log directory (`~/.config/flux/logs`).
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Disposable cache directory (`~/.config/flux/cache`).
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }
}

fn create_private_dir(path: &Path) -> Result<(), CoreError> {
    fs::create_dir_all(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let permissions = fs::Permissions::from_mode(0o700);
        fs::set_permissions(path, permissions).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::AppPaths;

    #[test]
    fn ensure_dirs_creates_full_hierarchy() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let paths = AppPaths::from_root(temp.path().join("flux"));

        paths.ensure_dirs()?;

        assert!(paths.root().is_dir());
        assert!(paths.data_dir().is_dir());
        assert!(paths.blobs_dir().is_dir());
        assert!(paths.backups_dir().is_dir());
        assert!(paths.logs_dir().is_dir());
        assert!(paths.cache_dir().is_dir());
        assert_eq!(paths.config_file(), paths.root().join("config.toml"));
        assert_eq!(paths.state_file(), paths.root().join("state.json"));
        assert_eq!(paths.database_file(), paths.root().join("data/flux.db"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let mode = std::fs::metadata(paths.root())?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        Ok(())
    }
}
