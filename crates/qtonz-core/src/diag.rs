//! Administrator diagnostics: reading another device's security log over the
//! authenticated connection (`DIAG_AUDIT_PULL`), and a local report that collects
//! everything support needs to see about one device in a single file.
//!
//! There is no server that gathers logs. An administrator asks a device, and the
//! device answers only if the asking device's authorization, signed by the
//! organization key, carries the administrator role. Every such read is itself
//! recorded in the log of the device that was read.

use crate::app::AppCore;
use anyhow::{anyhow, bail};
use qtonz_proto::diag::{DiagAuditPull, DiagAuditResult};
use qtonz_proto::{DeviceId, Frame, FrameType};
use qtonz_store::repo::audit::{self, AuditRow};
use qtonz_store::repo::peers as peers_repo;
use serde::Serialize;
use std::time::Duration;
use tokio::sync::oneshot;
use tracing::{debug, warn};
use uuid::Uuid;

/// Most rows returned to one request.
pub const AUDIT_PULL_MAX: u32 = 500;
const AUDIT_PULL_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Serialize)]
struct StorageInfo {
    database_bytes: u64,
    attachments_bytes: u64,
    attachment_files: u64,
    backups: usize,
}

fn dir_size(path: &std::path::Path) -> (u64, u64) {
    let mut bytes = 0;
    let mut files = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => stack.push(e.path()),
                Ok(m) => {
                    bytes += m.len();
                    files += 1;
                }
                Err(_) => {}
            }
        }
    }
    (bytes, files)
}

impl AppCore {
    /* --------------------------------------------------------- audit pull */

    /// Read the newest security-log rows of a connected device. Only works from an
    /// administrator's device; the other device checks that itself.
    pub async fn admin_pull_audit(
        &self,
        device_id_hex: &str,
        since_ms: u64,
        max_rows: u32,
    ) -> anyhow::Result<Vec<AuditRow>> {
        let device = DeviceId::from_hex(device_id_hex)?;
        if !self.trust.local().is_admin {
            bail!("only an administrator can read another device's log");
        }
        if !self.peers.is_connected(&device).await {
            bail!("that device is not connected right now");
        }
        let request_id = Uuid::now_v7();
        let (tx, rx) = oneshot::channel();
        self.audit_waiters.lock().unwrap().insert(request_id, tx);
        let frame = Frame::new(
            FrameType::DiagAuditPull,
            &DiagAuditPull {
                request_id,
                since_ms,
                max_rows: max_rows.clamp(1, AUDIT_PULL_MAX),
            },
        )?;
        self.peers.send(&device, frame).await;
        let answer = tokio::time::timeout(AUDIT_PULL_TIMEOUT, rx).await;
        self.audit_waiters.lock().unwrap().remove(&request_id);
        let json = match answer {
            Ok(Ok(json)) => json,
            _ => bail!("the device did not answer (it may run an older version)"),
        };
        match serde_json::from_str::<Vec<AuditRow>>(&json) {
            Ok(rows) => Ok(rows),
            // Anything that is not a list of rows is a refusal with its reason.
            Err(_) => Err(anyhow!(
                "the device refused: {}",
                serde_json::from_str::<serde_json::Value>(&json)
                    .ok()
                    .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
                    .unwrap_or_else(|| "unreadable answer".into())
            )),
        }
    }

    pub(crate) async fn on_audit_pull(&self, from: DeviceId, req: DiagAuditPull) {
        // The role comes from the asker's authorization as verified at the handshake
        // and kept in the trust table, never from anything it says in this frame.
        let asker = self.trust.get(&from);
        let allowed = asker.as_ref().is_some_and(|e| e.is_admin);
        let now = qtonz_store::now_ms();
        let who = asker.map(|e| e.employee_id.to_string());
        let rows_json = if allowed {
            let limit = req.max_rows.clamp(1, AUDIT_PULL_MAX);
            let since = req.since_ms as i64;
            let rows = self
                .store
                .run(move |c| {
                    let rows: Vec<AuditRow> = audit::recent(c, None, limit)?
                        .into_iter()
                        .filter(|r| r.ts_ms >= since)
                        .collect();
                    // Reading the log is itself an event in the log.
                    audit::log(
                        c,
                        now,
                        "admin",
                        "audit_read_by_admin",
                        Some(&from),
                        who.as_deref(),
                        Some(&format!("{} row(s)", rows.len())),
                        None,
                        "info",
                    )?;
                    Ok(rows)
                })
                .await
                .unwrap_or_default();
            serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into())
        } else {
            warn!(from = %from.short(), "security log requested by a device that is not an administrator's");
            let _ = self
                .store
                .run(move |c| {
                    audit::log(
                        c,
                        now,
                        "security",
                        "audit_read_refused",
                        Some(&from),
                        who.as_deref(),
                        None,
                        Some("the requesting device is not an administrator's"),
                        "warn",
                    )
                })
                .await;
            r#"{"error":"only an administrator may read this log"}"#.to_string()
        };
        if let Ok(f) = Frame::new(
            FrameType::DiagAuditResult,
            &DiagAuditResult {
                request_id: req.request_id,
                rows_json,
            },
        ) {
            self.peers.send(&from, f).await;
        }
    }

    pub(crate) fn on_audit_result(&self, from: DeviceId, res: DiagAuditResult) {
        match self.audit_waiters.lock().unwrap().remove(&res.request_id) {
            Some(tx) => {
                let _ = tx.send(res.rows_json);
            }
            None => debug!(from = %from.short(), "audit result nobody is waiting for"),
        }
    }

    /* ----------------------------------------------------------- report */

    /// Everything about this device that helps diagnose a problem, as one JSON
    /// document. No message text, no keys, no file contents.
    pub async fn diagnostics_report(&self) -> serde_json::Value {
        let attachments_dir = self.paths.attachments_dir.clone();
        let db_path = self.paths.db_path.clone();
        let (attachments_bytes, attachment_files, database_bytes) =
            tokio::task::spawn_blocking(move || {
                let (b, f) = dir_size(&attachments_dir);
                // The write-ahead log is part of the database on disk.
                let db = ["", "-wal", "-shm"]
                    .iter()
                    .filter_map(|s| std::fs::metadata(format!("{}{s}", db_path.display())).ok())
                    .map(|m| m.len())
                    .sum();
                (b, f, db)
            })
            .await
            .unwrap_or((0, 0, 0));
        let failures = self
            .store
            .run(|c| {
                Ok(peers_repo::recent_connections(c, 300)?
                    .into_iter()
                    .filter(|r| r.outcome != "ok")
                    .take(50)
                    .collect::<Vec<_>>())
            })
            .await
            .unwrap_or_default();
        let security = self.audit_recent(Some("security".into()), 100).await;
        let policy = self.current_policy().await;
        let config = self.config().await;
        serde_json::json!({
            "generated_ms": crate::now_ms(),
            "app": self.app_info().await,
            "identity": self.identity_status().await,
            "network": self.network_status().await,
            "interfaces": self.interfaces().await,
            "discovery": {
                "stats": self.discovery_stats(),
                "configured": config.discovery,
                "effective": self.effective_discovery().await,
            },
            "devices_seen": self.devices().await,
            "connected_peers": self.connected_peers().await,
            "port_self_test": self.port_self_test().await,
            "recent_connection_failures": failures,
            "sync": self.sync_status().await,
            "transfers": self.transfers(),
            "storage": StorageInfo {
                database_bytes,
                attachments_bytes,
                attachment_files,
                backups: self.backups().len(),
            },
            "policy": policy,
            "propagation": if self.has_org_key() {
                serde_json::to_value(self.propagation_view().await).unwrap_or_default()
            } else {
                serde_json::Value::Null
            },
            "security_log": security,
            "logging": config.logging,
        })
    }

    /// Write the report next to the other exports and return its path.
    pub async fn diagnostics_export(&self) -> anyhow::Result<String> {
        let report = self.diagnostics_report().await;
        let dir = self.paths.data_dir.join("exports");
        let name = format!(
            "qtonz-diagnostics-{}.json",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = dir.join(name);
        let text = serde_json::to_string_pretty(&report)?;
        let out = path.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(&out, text)
        })
        .await??;
        Ok(path.display().to_string())
    }
}
