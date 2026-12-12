//! `config.json` — local, user-editable settings. Policy-locked values are layered on
//! top at runtime in later phases; this file always holds the local values.

use qtonz_net::config::{ConfigIssue, DiscoveryConfig};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tracing::{info, warn};
use ts_rs::TS;

/// 2: the default office broadcast networks were introduced; a settings file from
/// version 1 gets them added once (see `AppConfig::load_or_create`).
pub const CONFIG_SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct UiConfig {
    pub theme: Theme,
    pub start_minimized: bool,
    pub launch_at_login: bool,
    pub notifications_enabled: bool,
    /// A short sound when a reaction notification arrives.
    pub notification_sound: bool,
    /// Tell this employee when somebody reacts to one of their messages: the bell
    /// count and a desktop notification. Off: the history still lists the reactions.
    pub reaction_notifications: bool,
    /// Popups for direct messages.
    pub notify_direct: bool,
    /// Popups for messages in groups.
    pub notify_groups: bool,
    /// Popups for messages in department channels.
    pub notify_channels: bool,
    /// Popups for broadcasts (company, department, chosen people).
    pub notify_broadcasts: bool,
    /// Popups for files: one that arrives, a download that finished or failed.
    pub notify_files: bool,
    /// Accept pictures without asking, up to the size the organization allows
    /// (`auto_download_mb`) and never a program. Off unless the user switches it
    /// on: nothing is transferred before Accept (`docs/11` §6).
    pub auto_accept_images: bool,
    /// Folder the user chose for received files. Empty: `Received Files` in the
    /// operating system's Documents folder. Applies to files received from then on.
    pub download_dir: String,
    /// Remove a broadcast from this computer once it has been here for more than
    /// twelve hours and has been read (`docs/11` §10). Off unless the user switches
    /// it on: an existing installation keeps every broadcast.
    pub broadcast_auto_clear: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            // A messenger that is not running receives nothing, so installed builds
            // start at sign-in and, when started that way, stay in the tray.
            start_minimized: true,
            launch_at_login: true,
            notifications_enabled: true,
            notification_sound: true,
            reaction_notifications: true,
            notify_direct: true,
            notify_groups: true,
            notify_channels: true,
            notify_broadcasts: true,
            notify_files: true,
            auto_accept_images: false,
            download_dir: String::new(),
            broadcast_auto_clear: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct LoggingConfig {
    /// `tracing` filter directive, e.g. `info`, `qtonz_net=debug,info`.
    pub level: String,
    pub keep_days: u32,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".into(),
            keep_days: 14,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct AdminConfig {
    /// Administrator devices accept enrollment connections from unknown devices.
    pub accept_enrollment: bool,
    /// Register a new employee as soon as their request arrives, without an
    /// administrator confirming it (`docs/10` §4). Off: every request waits under
    /// Administration, as before round G.
    pub auto_register: bool,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            accept_enrollment: true,
            auto_register: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct AppConfig {
    pub schema_version: u32,
    /// Shown to peers; defaults to the OS hostname.
    pub device_name: String,
    pub ui: UiConfig,
    pub discovery: DiscoveryConfig,
    pub logging: LoggingConfig,
    pub admin: AdminConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            device_name: default_device_name(),
            ui: UiConfig::default(),
            discovery: DiscoveryConfig::default(),
            logging: LoggingConfig::default(),
            admin: AdminConfig::default(),
        }
    }
}

/// Longest device name the configuration accepts, in characters.
pub const DEVICE_NAME_MAX: usize = 48;

pub fn default_device_name() -> String {
    device_name_from_host(
        hostname::get()
            .ok()
            .and_then(|h| h.into_string().ok())
            .as_deref(),
    )
}

/// The device name proposed for a host name. A host name may be longer than a
/// device name may be (macOS and Linux allow far more than 48 characters); a default
/// that the configuration then refuses would stop every later change of settings.
fn device_name_from_host(host: Option<&str>) -> String {
    let name: String = host
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(DEVICE_NAME_MAX)
        .collect();
    let name = name.trim().to_string();
    if name.is_empty() {
        "qtonz-device".to_string()
    } else {
        name
    }
}

impl AppConfig {
    /// Load from disk. Missing file → defaults are written. Corrupt file → it is moved
    /// aside as `config.json.bad` and defaults are used (never silently overwritten).
    pub fn load_or_create(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            // Editors such as Notepad may prepend a UTF-8 BOM; serde_json rejects it.
            Ok(text) => {
                match serde_json::from_str::<AppConfig>(text.trim_start_matches('\u{feff}')) {
                    Ok(mut cfg) => {
                        if cfg.device_name.trim().is_empty() {
                            cfg.device_name = default_device_name();
                        }
                        if cfg.schema_version < 2 {
                            // Settings saved before the default office networks
                            // existed: add the ones not already listed, once. After
                            // this the user's list is theirs; removals stay removed.
                            for t in qtonz_net::config::default_broadcast_targets() {
                                if !cfg
                                    .discovery
                                    .broadcast_targets
                                    .iter()
                                    .any(|x| x.broadcast == t.broadcast)
                                {
                                    cfg.discovery.broadcast_targets.push(t);
                                }
                            }
                            cfg.schema_version = CONFIG_SCHEMA_VERSION;
                            cfg.save(path)?;
                        }
                        Ok(cfg)
                    }
                    Err(e) => {
                        let bad = path.with_extension("json.bad");
                        warn!(error = %e, bad = %bad.display(), "config.json is invalid; moving aside and using defaults");
                        let _ = std::fs::rename(path, &bad);
                        let cfg = AppConfig::default();
                        cfg.save(path)?;
                        Ok(cfg)
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                info!(path = %path.display(), "creating default config.json");
                let cfg = AppConfig::default();
                cfg.save(path)?;
                Ok(cfg)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Atomic save (write temp file, then rename over the target).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(&tmp, text)?;
        // On Windows, rename fails if the target exists; remove first.
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn validate(&self) -> Vec<ConfigIssue> {
        let mut issues = self.discovery.validate();
        if self.device_name.trim().is_empty() {
            issues.push(ConfigIssue {
                field: "device_name".into(),
                message: "device name is empty".into(),
            });
        } else if self.device_name.chars().count() > DEVICE_NAME_MAX {
            issues.push(ConfigIssue {
                field: "device_name".into(),
                message: "device name is longer than 48 characters".into(),
            });
        }
        let dir = self.ui.download_dir.trim();
        if !dir.is_empty() && !Path::new(dir).is_absolute() {
            issues.push(ConfigIssue {
                field: "ui.download_dir".into(),
                message: "the folder for received files must be a full path".into(),
            });
        }
        issues
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_host_name_gives_a_device_name_the_configuration_accepts() {
        let long = format!("{}.local", "build-machine-".repeat(8));
        let name = device_name_from_host(Some(&long));
        assert_eq!(name.chars().count(), DEVICE_NAME_MAX);
        let cfg = AppConfig {
            device_name: name,
            ..AppConfig::default()
        };
        assert!(cfg.validate().iter().all(|i| i.field != "device_name"));
        assert_eq!(
            device_name_from_host(Some("  RECEPTION-PC ")),
            "RECEPTION-PC"
        );
        assert_eq!(device_name_from_host(Some("   ")), "qtonz-device");
        assert_eq!(device_name_from_host(None), "qtonz-device");
    }

    #[test]
    fn load_creates_default_then_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let cfg = AppConfig::load_or_create(&path).unwrap();
        assert!(path.exists());
        assert_eq!(cfg.discovery.discovery_port, 37020);
        let mut edited = cfg.clone();
        edited.discovery.discovery_port = 47020;
        edited.save(&path).unwrap();
        let again = AppConfig::load_or_create(&path).unwrap();
        assert_eq!(again, edited);
        assert!(!dir.path().join("config.json.tmp").exists());
    }

    #[test]
    fn utf8_bom_is_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, "\u{feff}{\"device_name\": \"bom-pc\"}").unwrap();
        let cfg = AppConfig::load_or_create(&path).unwrap();
        assert_eq!(cfg.device_name, "bom-pc");
        assert!(!dir.path().join("config.json.bad").exists());
    }

    #[test]
    fn version_1_settings_gain_the_default_networks_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        // An older file: one network of the user's own, which is also a default.
        std::fs::write(
            &path,
            r#"{"schema_version": 1, "device_name": "old-pc", "discovery": {"broadcast_targets": [
                {"label": "Mine", "network": "192.168.40.0/24", "broadcast": "192.168.40.255", "enabled": false}
            ]}}"#,
        )
        .unwrap();
        let cfg = AppConfig::load_or_create(&path).unwrap();
        assert_eq!(cfg.schema_version, CONFIG_SCHEMA_VERSION);
        let t = &cfg.discovery.broadcast_targets;
        assert_eq!(t.len(), 7, "six added, the user's own entry kept");
        assert_eq!(t[0].label, "Mine");
        assert!(!t[0].enabled, "the user's choice is not overridden");

        // Removing one afterwards sticks: the addition happens only once.
        let mut edited = cfg.clone();
        edited.discovery.broadcast_targets.truncate(1);
        edited.save(&path).unwrap();
        let again = AppConfig::load_or_create(&path).unwrap();
        assert_eq!(again.discovery.broadcast_targets.len(), 1);
    }

    #[test]
    fn corrupt_config_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, "{ this is not json").unwrap();
        let cfg = AppConfig::load_or_create(&path).unwrap();
        assert_eq!(cfg.schema_version, CONFIG_SCHEMA_VERSION);
        assert!(dir.path().join("config.json.bad").exists());
    }
}
