//! OS-specific helpers. Phase 2: identification and firewall guidance text. Later
//! phases add firewall rule checks, keychain access and idle detection.

use qtonz_net::config::DiscoveryConfig;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FirewallGuidance {
    pub os: String,
    pub summary: String,
    /// Commands the user (or an installer) can run; shown copyable in the UI.
    pub commands: Vec<String>,
    pub needs_elevation: bool,
    /// OS-level permission prompts to expect (macOS Local Network, etc.).
    pub notes: Vec<String>,
}

pub fn os_name() -> &'static str {
    std::env::consts::OS
}

pub fn arch() -> &'static str {
    std::env::consts::ARCH
}

/// Open a file with the operating system's default application for its type.
/// Callers must not pass programs or scripts (see `AppCore::open_attachment`).
pub fn open_path(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        // explorer.exe hands the path to the shell as one argument: no command line
        // is built from the file name.
        let mut c = std::process::Command::new("explorer.exe");
        c.arg(path);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn().map(|_| ())
}

/// Show a file in the file manager (selected where the OS supports it).
pub fn reveal_path(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer.exe");
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        c.arg(arg);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut cmd = {
        // No portable "select this file": open the folder that contains it.
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    cmd.spawn().map(|_| ())
}

/// Firewall / permission guidance for the configured ports.
pub fn firewall_guidance(cfg: &DiscoveryConfig) -> FirewallGuidance {
    #[cfg(target_os = "windows")]
    {
        windows::guidance(cfg)
    }
    #[cfg(target_os = "macos")]
    {
        macos::guidance(cfg)
    }
    #[cfg(target_os = "linux")]
    {
        linux::guidance(cfg)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        FirewallGuidance {
            os: os_name().into(),
            summary: format!(
                "Allow inbound UDP {} and TCP {}/{} for QTONZ CONNECT.",
                cfg.discovery_port, cfg.messaging_port, cfg.file_port
            ),
            commands: vec![],
            needs_elevation: true,
            notes: vec![],
        }
    }
}
