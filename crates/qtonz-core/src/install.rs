//! What Profile shows about this installation and this device (`docs/09` §2.6, §2.7).
//!
//! Everything here is read, never guessed: a value that cannot be determined on the
//! running system is `None` and the page says "not available".

use crate::app::AppCore;
use qtonz_identity::authorization::AuthorizationSummary;
use qtonz_identity::keystore::Protection;
use qtonz_identity::DeviceAuthorization;
use qtonz_store::repo::identity as identity_repo;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use ts_rs::TS;

pub const APP_NAME: &str = "QTONZ CONNECT";

/// Git commit of the build (with `+changes` when the tree was not clean), or empty.
pub fn build_commit() -> String {
    let c = env!("QTONZ_BUILD_COMMIT");
    if c.is_empty() {
        String::new()
    } else if env!("QTONZ_BUILD_DIRTY").is_empty() {
        c.to_string()
    } else {
        format!("{c}+changes")
    }
}

/// When this build was compiled, in milliseconds since the Unix epoch.
pub fn build_ms() -> Option<u64> {
    env!("QTONZ_BUILD_EPOCH")
        .parse::<u64>()
        .ok()
        .filter(|s| *s > 0)
        .map(|s| s * 1000)
}

/// How the running program got onto this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InstallKind {
    /// Windows setup program (NSIS).
    WindowsSetup,
    /// Windows Installer package (MSI).
    WindowsMsi,
    MacosBundle,
    LinuxDeb,
    LinuxRpm,
    LinuxAppImage,
    /// Started from a build folder.
    Development,
    /// A copy that no installer put in place.
    Portable,
}

impl InstallKind {
    pub fn label(self) -> &'static str {
        match self {
            InstallKind::WindowsSetup => "Installed with the setup program (NSIS)",
            InstallKind::WindowsMsi => "Installed from the Windows Installer package (MSI)",
            InstallKind::MacosBundle => "Application bundle",
            InstallKind::LinuxDeb => "Debian package (.deb)",
            InstallKind::LinuxRpm => "RPM package",
            InstallKind::LinuxAppImage => "AppImage",
            InstallKind::Development => "Development build (not installed)",
            InstallKind::Portable => "Not installed (a copy of the program)",
        }
    }
}

/// Decide from where the program file lies and what lies beside it. `exists` answers
/// "is there such a file"; `appimage` is the `APPIMAGE` environment variable.
pub fn install_kind(
    exe: &Path,
    os: &str,
    appimage: bool,
    exists: &dyn Fn(&Path) -> bool,
) -> InstallKind {
    let text = exe.to_string_lossy().replace('\\', "/").to_lowercase();
    if text.contains("/target/debug/") || text.contains("/target/release/") {
        return InstallKind::Development;
    }
    match os {
        "windows" => {
            // Built from the text, not with `Path::join`: the answer for a Windows
            // path must not depend on the system this code runs on (the tests run
            // on every platform, and `\` separates folders only on Windows).
            let raw = exe.to_string_lossy();
            let folder = raw.rfind(['\\', '/']).map(|i| &raw[..i]).unwrap_or("");
            if exists(Path::new(&format!("{folder}\\uninstall.exe"))) {
                InstallKind::WindowsSetup
            } else if text.contains("/program files") {
                InstallKind::WindowsMsi
            } else {
                InstallKind::Portable
            }
        }
        "macos" => {
            if text.contains(".app/contents/macos/") {
                InstallKind::MacosBundle
            } else {
                InstallKind::Portable
            }
        }
        _ => {
            if appimage {
                InstallKind::LinuxAppImage
            } else if text.starts_with("/usr/") || text.starts_with("/opt/") {
                // The package of the employee application or of the Admin application.
                if exists(Path::new("/var/lib/dpkg/info/qtonz-connect.list"))
                    || exists(Path::new("/var/lib/dpkg/info/qtonz-connect-admin.list"))
                {
                    InstallKind::LinuxDeb
                } else {
                    InstallKind::LinuxRpm
                }
            } else {
                InstallKind::Portable
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct InstallationInfo {
    pub app_name: String,
    pub app_version: String,
    /// Git commit of the build; empty when it was built without git.
    pub build_commit: String,
    #[ts(type = "number | null")]
    pub build_ms: Option<u64>,
    pub protocol_version: u16,
    /// For example "Windows 11 Pro" or "Ubuntu".
    pub os_name: String,
    /// For example "10.0.26100" or "24.04".
    pub os_version: String,
    pub arch: String,
    pub install_kind: InstallKind,
    pub install_kind_label: String,
    /// Folder of the program file.
    pub install_dir: String,
    /// When the installation folder was created: the first installation. `None`
    /// where the file system does not record it, and for anything not installed.
    #[ts(type = "number | null")]
    pub installed_ms: Option<i64>,
    /// When the application first ran on this computer (its identity was created).
    #[ts(type = "number | null")]
    pub first_run_ms: Option<i64>,
    /// When the version now running first started here, if an earlier version ran
    /// here before it. `None`: no update since the first run.
    #[ts(type = "number | null")]
    pub last_update_ms: Option<i64>,
    /// The version that ran here before the current one.
    pub previous_version: Option<String>,
    pub data_dir: String,
    pub logs_dir: String,
    /// `none` | `pending` | `enrolled`
    pub enrollment_state: String,
    /// The connection listener is running.
    pub engine_running: bool,
    pub connected_devices: u32,
    #[ts(type = "number")]
    pub uptime_secs: u64,
}

/// Profile ▸ Device identity. Read-only: approval and revocation are in Administration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeviceIdentityInfo {
    /// SHA-256 of this device's public key, in hex.
    pub device_id: String,
    pub fingerprint: String,
    pub device_name: String,
    pub os_name: String,
    /// `none` | `pending` | `enrolled`
    pub registration: String,
    /// `none` | `active` | `expired` | `revoked`
    pub authorization_status: String,
    pub authorization: Option<AuthorizationSummary>,
    /// Where the private key of the identity is kept.
    pub key_protection: Protection,
    /// When the identity was created on this computer.
    #[ts(type = "number | null")]
    pub created_ms: Option<i64>,
    pub connected_devices: u32,
}

fn os_description() -> (String, String) {
    let info = os_info::get();
    let name = match info.edition() {
        Some(edition) => edition.to_string(),
        None => info.os_type().to_string(),
    };
    (name, info.version().to_string())
}

fn folder_created_ms(dir: &Path) -> Option<i64> {
    let t = std::fs::metadata(dir).ok()?.created().ok()?;
    let ms = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some(ms as i64)
}

impl AppCore {
    /// Note that this version has started on this computer. The first start of a
    /// version after another one ran here is what Profile shows as "last update".
    pub(crate) async fn note_version_started(&self) {
        let now = qtonz_store::now_ms();
        let version = crate::APP_VERSION.to_string();
        let build = build_commit();
        if let Err(e) = self
            .store
            .run(move |c| identity_repo::note_version(c, &version, &build, now))
            .await
        {
            tracing::warn!("could not record the running version: {e}");
        }
    }

    pub async fn installation_info(&self) -> InstallationInfo {
        let exe: PathBuf = std::env::current_exe().unwrap_or_default();
        let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        let kind = install_kind(
            &exe,
            crate::platform::os_name(),
            std::env::var_os("APPIMAGE").is_some(),
            &|p| p.exists(),
        );
        let installed = !matches!(kind, InstallKind::Development | InstallKind::Portable);
        let (os_name, os_version) = os_description();
        let version = crate::APP_VERSION.to_string();
        let v2 = version.clone();
        let (first_run_ms, history) = self
            .store
            .run(move |c| {
                Ok((
                    identity_repo::get(c)?.map(|r| r.created_ms),
                    identity_repo::version_history(c)?,
                ))
            })
            .await
            .unwrap_or((None, vec![]));
        // Oldest first. An update happened if a different version ran before this one.
        let mine = history.iter().position(|(v, _)| *v == v2);
        let (last_update_ms, previous_version) = match mine {
            Some(i) if i > 0 => (Some(history[i].1), Some(history[i - 1].0.clone())),
            _ => (None, None),
        };
        InstallationInfo {
            app_name: APP_NAME.into(),
            app_version: version,
            build_commit: build_commit(),
            build_ms: build_ms(),
            protocol_version: qtonz_proto::PROTOCOL_VERSION,
            os_name,
            os_version,
            arch: crate::platform::arch().into(),
            install_kind: kind,
            install_kind_label: kind.label().into(),
            install_dir: dir.display().to_string(),
            installed_ms: if installed {
                folder_created_ms(&dir)
            } else {
                None
            },
            first_run_ms,
            last_update_ms,
            previous_version,
            data_dir: self.paths.data_dir.display().to_string(),
            logs_dir: self.paths.logs_dir.display().to_string(),
            enrollment_state: self.identity_state().await,
            engine_running: self.peers.bound_port().is_some(),
            connected_devices: self.peers.connected().await.len() as u32,
            uptime_secs: self.uptime_secs(),
        }
    }

    pub async fn device_identity(&self) -> DeviceIdentityInfo {
        let status = self.identity_status().await;
        let local = self.trust.local();
        let cert = DeviceAuthorization::decode(&local.auth_cert).ok();
        let now = crate::now_ms();
        let authorization_status = match &cert {
            None => "none",
            Some(c) => {
                let revoked = self
                    .current_revocations()
                    .await
                    .entries
                    .iter()
                    .any(|e| e.serial == c.serial);
                if revoked {
                    "revoked"
                } else if c.expires_ms.is_some_and(|e| e <= now) {
                    "expired"
                } else {
                    "active"
                }
            }
        };
        let created_ms = self
            .store
            .run(identity_repo::get)
            .await
            .ok()
            .flatten()
            .map(|r| r.created_ms);
        DeviceIdentityInfo {
            device_id: status.device_id,
            fingerprint: status.fingerprint,
            device_name: self.config.read().await.device_name.clone(),
            os_name: os_description().0,
            registration: status.state,
            authorization_status: authorization_status.into(),
            authorization: cert.map(|c| c.summary()),
            key_protection: status.key_protection,
            created_ms,
            connected_devices: self.peers.connected().await.len() as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(exe: &str, os: &str, appimage: bool, beside: &[&str]) -> InstallKind {
        let beside: Vec<PathBuf> = beside.iter().map(PathBuf::from).collect();
        install_kind(Path::new(exe), os, appimage, &|p| {
            beside.iter().any(|b| b == p)
        })
    }

    #[test]
    fn the_kind_of_installation_is_read_from_where_the_program_lies() {
        assert_eq!(
            kind(
                r"C:\Program Files\QTONZ CONNECT\qtonz-connect.exe",
                "windows",
                false,
                &[r"C:\Program Files\QTONZ CONNECT\uninstall.exe"]
            ),
            InstallKind::WindowsSetup
        );
        assert_eq!(
            kind(
                r"C:\Users\a\AppData\Local\QTONZ CONNECT\qtonz-connect.exe",
                "windows",
                false,
                &[r"C:\Users\a\AppData\Local\QTONZ CONNECT\uninstall.exe"]
            ),
            InstallKind::WindowsSetup
        );
        assert_eq!(
            kind(
                r"C:\Program Files\QTONZ CONNECT\qtonz-connect.exe",
                "windows",
                false,
                &[]
            ),
            InstallKind::WindowsMsi
        );
        assert_eq!(
            kind(r"D:\tools\qtonz-connect.exe", "windows", false, &[]),
            InstallKind::Portable
        );
        assert_eq!(
            kind(
                r"I:\Lan Messenger\target\debug\qtonz-connect.exe",
                "windows",
                false,
                &[]
            ),
            InstallKind::Development
        );
        assert_eq!(
            kind(
                "/Applications/QTONZ CONNECT.app/Contents/MacOS/qtonz-connect",
                "macos",
                false,
                &[]
            ),
            InstallKind::MacosBundle
        );
        assert_eq!(
            kind(
                "/usr/bin/qtonz-connect",
                "linux",
                false,
                &["/var/lib/dpkg/info/qtonz-connect.list"]
            ),
            InstallKind::LinuxDeb
        );
        assert_eq!(
            kind("/usr/bin/qtonz-connect", "linux", false, &[]),
            InstallKind::LinuxRpm
        );
        assert_eq!(
            kind(
                "/tmp/.mount_qtonzAbC/usr/bin/qtonz-connect",
                "linux",
                true,
                &[]
            ),
            InstallKind::LinuxAppImage
        );
        assert_eq!(
            kind("/home/a/qtonz-connect", "linux", false, &[]),
            InstallKind::Portable
        );
    }

    #[test]
    fn the_build_number_is_embedded() {
        // Built from this repository: a commit and a time are there.
        assert!(build_ms().is_some());
        let c = build_commit();
        assert!(c.is_empty() || c.len() >= 7, "{c}");
    }
}
