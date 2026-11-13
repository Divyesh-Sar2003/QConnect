//! Per-OS storage locations (`docs/01-system-architecture.md` §5).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub config_path: PathBuf,
    pub db_path: PathBuf,
    pub backups_dir: PathBuf,
    pub attachments_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub identity_dir: PathBuf,
}

impl AppPaths {
    /// Default location for this OS:
    /// * Windows: `%APPDATA%\Qtonz\Connect`
    /// * macOS:   `~/Library/Application Support/com.qtonz.connect`
    /// * Linux:   `~/.local/share/qtonz-connect`
    pub fn default_dirs() -> anyhow::Result<Self> {
        let base =
            dirs::data_dir().ok_or_else(|| anyhow::anyhow!("no data directory for this OS"))?;
        let data_dir = if cfg!(target_os = "windows") {
            base.join("Qtonz").join("Connect")
        } else if cfg!(target_os = "macos") {
            base.join("com.qtonz.connect")
        } else {
            base.join("qtonz-connect")
        };
        Ok(Self::from_data_dir(data_dir))
    }

    /// Use an explicit data directory (CLI `--data-dir`, tests, multiple instances on one PC).
    pub fn from_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        let data_dir: PathBuf = data_dir.into();
        Self {
            config_path: data_dir.join("config.json"),
            db_path: data_dir.join("data").join("qtonz.db"),
            backups_dir: data_dir.join("backups"),
            attachments_dir: data_dir.join("attachments"),
            logs_dir: data_dir.join("logs"),
            identity_dir: data_dir.join("identity"),
            data_dir,
        }
    }

    /// Create every directory.
    pub fn ensure(&self) -> std::io::Result<()> {
        for d in [
            &self.data_dir,
            self.db_path.parent().unwrap_or(Path::new(".")),
            &self.backups_dir,
            &self.attachments_dir,
            &self.logs_dir,
            &self.identity_dir,
        ] {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }
}
