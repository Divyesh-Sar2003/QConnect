//! The settings lock (`docs/09` §2.1): Network Settings, Network Devices and the
//! network diagnostics open only inside an *administrator session*.
//!
//! A session starts when the administrator's settings password is entered and
//! verified against the Argon2id hash in the signed policy. It lives in memory only,
//! ends after the policy's number of minutes without a guarded action, and ends with
//! the application. A device that is not enrolled has no policy and is not locked
//! (owner decision D4).
//!
//! The lock is enforced here and in the command layer of the desktop shell, not in
//! the page: without a session the guarded commands refuse, and what the remaining
//! commands and events carry is cut down by the functions at the end of this file.

use crate::api::identity::{ConnectedPeer, EmployeeStatus};
use crate::api::network::{ListenPorts, NetworkStatus};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use crate::config::AppConfig;
use qtonz_identity::settings_password;
use qtonz_store::repo::{audit, settings};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};
use ts_rs::TS;

/// Wrong passwords allowed before a wait is imposed.
pub const FREE_ATTEMPTS: u32 = 5;
const FIRST_WAIT_SECS: u64 = 30;
const MAX_WAIT_SECS: u64 = 15 * 60;

const KEY_FAILURES: &str = "settings_lock_failures";
const KEY_RETRY_AT: &str = "settings_lock_retry_at_ms";

pub const LOCKED_MESSAGE: &str =
    "Locked: enter the administrator password to open the network settings.";

/// Seconds to wait after `failures` wrong passwords in a row (0 while attempts are free).
pub fn wait_after(failures: u32) -> u64 {
    if failures < FREE_ATTEMPTS {
        return 0;
    }
    let doublings = (failures - FREE_ATTEMPTS).min(10);
    (FIRST_WAIT_SECS << doublings).min(MAX_WAIT_SECS)
}

#[derive(Default)]
struct Session {
    until: Option<Instant>,
}

#[derive(Default)]
pub struct SettingsLock {
    session: StdMutex<Session>,
    /// One password check at a time, so that parallel attempts cannot outrun the
    /// failure counter.
    attempt: tokio::sync::Mutex<()>,
}

/// What the page needs to draw the lock; it carries nothing secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SettingsLockStatus {
    /// `false` on a device that is not enrolled: nothing is locked there.
    pub required: bool,
    /// An administrator has set a settings password.
    pub password_set: bool,
    /// An administrator session is open right now.
    pub unlocked: bool,
    #[ts(type = "number")]
    pub seconds_left: u64,
    pub lock_minutes: u32,
    pub failed_attempts: u32,
    /// Seconds until another password may be tried (0 = now).
    #[ts(type = "number")]
    pub retry_after_secs: u64,
    /// This device holds the organization key and can set the password.
    pub is_admin_device: bool,
}

impl SettingsLockStatus {
    /// The guarded screens may be shown.
    pub fn open(&self) -> bool {
        !self.required || self.unlocked
    }
}

impl AppCore {
    /// The lock applies: this device belongs to an organization.
    pub fn settings_lock_required(&self) -> bool {
        self.trust.local().org_pubkey.is_some()
    }

    fn session_left(&self) -> Option<Duration> {
        let s = self.lock.session.lock().unwrap();
        s.until
            .and_then(|u| u.checked_duration_since(Instant::now()))
            .filter(|d| !d.is_zero())
    }

    /// Guarded data may leave the core right now. Does not count as activity.
    pub fn settings_open(&self) -> bool {
        !self.settings_lock_required() || self.session_left().is_some()
    }

    async fn lock_failures(&self) -> (u32, i64) {
        self.store
            .run(|c| {
                Ok((
                    settings::get::<u32>(c, KEY_FAILURES)?.unwrap_or(0),
                    settings::get::<i64>(c, KEY_RETRY_AT)?.unwrap_or(0),
                ))
            })
            .await
            .unwrap_or((0, 0))
    }

    async fn set_lock_failures(&self, failures: u32, retry_at_ms: i64) {
        let now = qtonz_store::now_ms();
        if let Err(e) = self
            .store
            .run(move |c| {
                settings::set(c, KEY_FAILURES, &failures, "local", now)?;
                settings::set(c, KEY_RETRY_AT, &retry_at_ms, "local", now)
            })
            .await
        {
            warn!("could not record the failed unlock attempts: {e}");
        }
    }

    pub async fn settings_lock_status(&self) -> SettingsLockStatus {
        let policy = self.current_policy().await;
        let required = self.settings_lock_required();
        let left = self.session_left();
        let (failures, retry_at) = self.lock_failures().await;
        let now = qtonz_store::now_ms();
        SettingsLockStatus {
            required,
            password_set: policy.settings_password_hash.is_some(),
            unlocked: required && left.is_some(),
            seconds_left: if required {
                left.map(|d| d.as_secs()).unwrap_or(0)
            } else {
                0
            },
            lock_minutes: policy.lock_minutes(),
            failed_attempts: failures,
            retry_after_secs: ((retry_at - now).max(0) as u64).div_ceil(1000),
            is_admin_device: self.has_org_key(),
        }
    }

    async fn emit_lock_status(&self) {
        self.bus
            .emit(CoreEvent::SettingsLock(self.settings_lock_status().await));
    }

    async fn audit_lock(&self, action: &str, detail: Option<String>, severity: &'static str) {
        let now = qtonz_store::now_ms();
        let me = self.key.device_id();
        let emp = self.trust.local().employee_id.map(|e| e.to_string());
        let action = action.to_string();
        let _ = self
            .store
            .run(move |c| {
                audit::log(
                    c,
                    now,
                    "security",
                    &action,
                    Some(&me),
                    emp.as_deref(),
                    Some("network settings"),
                    detail.as_deref(),
                    severity,
                )
            })
            .await;
    }

    /// The gate of every guarded command. Inside a session it also counts as
    /// activity and pushes the expiry out again.
    pub async fn require_settings_session(&self) -> Result<(), String> {
        if !self.settings_lock_required() {
            return Ok(());
        }
        if self.session_left().is_none() {
            return Err(LOCKED_MESSAGE.into());
        }
        let minutes = self.current_policy().await.lock_minutes();
        let mut s = self.lock.session.lock().unwrap();
        // Checked again under the lock: it may have ended while the policy was read.
        match s.until {
            Some(u) if u > Instant::now() => {
                s.until = Some(Instant::now() + Duration::from_secs(minutes as u64 * 60));
                Ok(())
            }
            _ => Err(LOCKED_MESSAGE.into()),
        }
    }

    /// Activity on a guarded screen (mouse, keyboard): renews an open session, never
    /// opens one.
    pub async fn settings_lock_touch(&self) -> SettingsLockStatus {
        let _ = self.require_settings_session().await;
        self.settings_lock_status().await
    }

    /// Verify the password and open a session. Every outcome is audited.
    pub async fn settings_unlock(&self, password: &str) -> Result<SettingsLockStatus, String> {
        if !self.settings_lock_required() {
            return Ok(self.settings_lock_status().await);
        }
        let _one_at_a_time = self.lock.attempt.lock().await;
        let policy = self.current_policy().await;
        let Some(hash) = policy.settings_password_hash.clone() else {
            return Err(if self.has_org_key() {
                "No administrator password has been set yet. Set one under Administration, Policy."
                    .into()
            } else {
                "No administrator password has been set for this organization yet. Ask your administrator.".into()
            });
        };
        let (failures, retry_at) = self.lock_failures().await;
        let now = qtonz_store::now_ms();
        if retry_at > now {
            let secs = ((retry_at - now) as u64).div_ceil(1000);
            return Err(format!(
                "Too many wrong passwords. Try again in {secs} seconds."
            ));
        }
        let candidate = zeroize::Zeroizing::new(password.to_string());
        let ok = tokio::task::spawn_blocking(move || settings_password::verify(&candidate, &hash))
            .await
            .unwrap_or(false);
        if !ok {
            let failures = failures.saturating_add(1);
            let wait = wait_after(failures);
            self.set_lock_failures(failures, now + (wait as i64) * 1000)
                .await;
            self.audit_lock(
                "settings_unlock_failed",
                Some(format!("wrong password, attempt {failures}")),
                "warn",
            )
            .await;
            warn!(
                failures,
                "wrong administrator password for the network settings"
            );
            self.emit_lock_status().await;
            return Err(if wait > 0 {
                format!("Wrong password. Try again in {wait} seconds.")
            } else {
                format!(
                    "Wrong password. {} more before a waiting time applies.",
                    FREE_ATTEMPTS - failures
                )
            });
        }
        if failures > 0 || retry_at > 0 {
            self.set_lock_failures(0, 0).await;
        }
        let minutes = policy.lock_minutes();
        self.lock.session.lock().unwrap().until =
            Some(Instant::now() + Duration::from_secs(minutes as u64 * 60));
        self.audit_lock("settings_unlocked", None, "info").await;
        info!(
            minutes,
            "administrator session opened for the network settings"
        );
        let status = self.settings_lock_status().await;
        self.bus.emit(CoreEvent::SettingsLock(status.clone()));
        Ok(status)
    }

    async fn end_session(&self, why: &str) -> bool {
        let was_open = self.lock.session.lock().unwrap().until.take().is_some();
        if was_open {
            self.audit_lock("settings_locked", Some(why.to_string()), "info")
                .await;
            info!(why, "administrator session closed");
            self.emit_lock_status().await;
        }
        was_open
    }

    /// "Lock now".
    pub async fn settings_lock_now(&self) -> SettingsLockStatus {
        self.end_session("locked by the user").await;
        self.settings_lock_status().await
    }

    /// The password was replaced: a session opened with the old one ends.
    pub(crate) async fn settings_password_changed(&self) {
        if !self.end_session("the administrator password changed").await {
            self.emit_lock_status().await;
        }
    }

    /// Ends the session when its time is up, so that the page learns of it without
    /// asking and the event bridge stops forwarding guarded data.
    pub(crate) fn spawn_lock_watch(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let Some(core) = weak.upgrade() else { break };
                let expired = {
                    let s = core.lock.session.lock().unwrap();
                    matches!(s.until, Some(u) if u <= Instant::now())
                };
                if expired {
                    core.end_session("no activity").await;
                }
            }
        });
    }

    /// Set or replace the settings password (administrator devices only). The hash
    /// goes into a new signed policy version; the password is dropped here.
    pub async fn admin_set_settings_password(&self, password: &str) -> anyhow::Result<u64> {
        let _org = self.load_org_key()?;
        if let Some(p) = settings_password::problem(password) {
            anyhow::bail!("{p}");
        }
        let secret = zeroize::Zeroizing::new(password.to_string());
        let hash = tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            let h = settings_password::hash_with(&secret, 1024, 1);
            #[cfg(not(test))]
            let h = settings_password::hash(&secret);
            h
        })
        .await??;
        let mut policy = self.current_policy().await;
        let replaced = policy.settings_password_hash.is_some();
        policy.settings_password_hash = Some(hash);
        let v = self.publish_policy_signed(policy).await?;
        self.set_lock_failures(0, 0).await;
        self.audit_admin(
            if replaced {
                "settings_password_changed"
            } else {
                "settings_password_set"
            },
            Some(format!("policy v{v}")),
            None,
        )
        .await;
        Ok(v)
    }
}

/* ------------------------------------------------- what leaves without a session */

/// The configuration as an ordinary user may read it: personal preferences and the
/// device name, with the network part replaced by the built-in defaults.
pub fn redact_config(mut c: AppConfig) -> AppConfig {
    c.discovery = Default::default();
    c
}

/// "Connected or not" and the counts the status bar shows; no addresses, interface
/// names or ports.
pub fn redact_status(mut s: NetworkStatus) -> NetworkStatus {
    s.restricted = true;
    s.primary_ip = None;
    s.primary_interface = None;
    s.interfaces_total = 0;
    s.interfaces_eligible = 0;
    s.ports = ListenPorts {
        discovery: 0,
        messaging: 0,
        file: 0,
    };
    s.devices_online = 0;
    s.devices_known = 0;
    s
}

/// Who is connected and their presence, which the chat needs; not from where.
pub fn redact_peers(peers: Vec<ConnectedPeer>) -> Vec<ConnectedPeer> {
    peers
        .into_iter()
        .map(|mut p| {
            p.remote = String::new();
            p.rtt_ms = 0;
            p.info.device_name = String::new();
            p.info.app_version = String::new();
            p.info.listen_ports = qtonz_proto::hello::ListenPorts { msg: 0, file: 0 };
            p
        })
        .collect()
}

/// Presence and last seen stay; the devices lose their names, platforms and
/// fingerprints and are only numbered.
pub fn redact_employees(list: Vec<EmployeeStatus>) -> Vec<EmployeeStatus> {
    list.into_iter()
        .map(|mut e| {
            for (i, d) in e.devices.iter_mut().enumerate() {
                d.device_id = format!("device-{}", i + 1);
                d.fingerprint = String::new();
                d.device_name = String::new();
                d.platform = None;
            }
            e
        })
        .collect()
}

/// An event as the WebView may receive it. `None`: not forwarded at all.
pub fn event_for_webview(ev: CoreEvent, open: bool) -> Option<CoreEvent> {
    if open {
        return Some(ev);
    }
    match ev {
        CoreEvent::InterfacesChanged(_)
        | CoreEvent::DevicesChanged(_)
        | CoreEvent::DiscoveryStats(_)
        | CoreEvent::ConnectionLogged(_) => None,
        CoreEvent::NetworkStatus(s) => Some(CoreEvent::NetworkStatus(redact_status(s))),
        CoreEvent::ConfigChanged(c) => Some(CoreEvent::ConfigChanged(redact_config(c))),
        CoreEvent::PeersChanged(p) => Some(CoreEvent::PeersChanged(redact_peers(p))),
        other => Some(other),
    }
}

/// The configuration to save when the page sends `incoming` without a session: the
/// personal preferences from `incoming`, everything else as stored. `None` when
/// `incoming` tries to change anything else (it can only have read the cut-down
/// configuration, so an honest page sends that back unchanged).
pub fn merge_unprivileged(stored: &AppConfig, incoming: &AppConfig) -> Option<AppConfig> {
    let mut merged = stored.clone();
    merged.ui = incoming.ui.clone();
    let mut probe = incoming.clone();
    probe.ui = stored.ui.clone();
    probe.schema_version = stored.schema_version;
    if probe == *stored || probe == redact_config(stored.clone()) {
        Some(merged)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_time_starts_after_five_and_doubles_to_a_ceiling() {
        assert_eq!(wait_after(0), 0);
        assert_eq!(wait_after(4), 0);
        assert_eq!(wait_after(5), 30);
        assert_eq!(wait_after(6), 60);
        assert_eq!(wait_after(7), 120);
        assert_eq!(wait_after(9), 480);
        assert_eq!(wait_after(10), 900);
        assert_eq!(wait_after(500), 900);
    }

    #[test]
    fn a_locked_page_can_save_preferences_and_nothing_else() {
        let mut stored = AppConfig::default();
        stored.discovery.messaging_port = 47021;
        stored.device_name = "desk-7".into();
        // What the page was given, with one preference changed.
        let mut page = redact_config(stored.clone());
        page.ui.notifications_enabled = !page.ui.notifications_enabled;
        let merged = merge_unprivileged(&stored, &page).expect("preferences are free");
        assert_eq!(merged.discovery.messaging_port, 47021, "network part kept");
        assert_eq!(merged.ui, page.ui);
        // A port change is refused, whatever it is based on.
        let mut bad = page.clone();
        bad.discovery.messaging_port = 1234;
        assert!(merge_unprivileged(&stored, &bad).is_none());
        let mut bad = stored.clone();
        bad.discovery.manual_peers.push(Default::default());
        assert!(merge_unprivileged(&stored, &bad).is_none());
        // So is the device name.
        let mut bad = page;
        bad.device_name = "other".into();
        assert!(merge_unprivileged(&stored, &bad).is_none());
    }

    #[test]
    fn events_are_cut_down_without_a_session() {
        let mut cfg = AppConfig::default();
        cfg.discovery.messaging_port = 47021;
        match event_for_webview(CoreEvent::ConfigChanged(cfg.clone()), false) {
            Some(CoreEvent::ConfigChanged(c)) => {
                assert_ne!(c.discovery.messaging_port, 47021);
                assert_eq!(c.ui, cfg.ui);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(event_for_webview(CoreEvent::DevicesChanged(vec![]), false).is_none());
        assert!(event_for_webview(CoreEvent::DevicesChanged(vec![]), true).is_some());
        assert!(event_for_webview(CoreEvent::DirectoryChanged, false).is_some());
        match event_for_webview(CoreEvent::ConfigChanged(cfg), true) {
            Some(CoreEvent::ConfigChanged(c)) => assert_eq!(c.discovery.messaging_port, 47021),
            other => panic!("unexpected {other:?}"),
        }
    }
}
