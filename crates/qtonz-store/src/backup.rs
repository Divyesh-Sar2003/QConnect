//! Rolling local backups (`docs/04` §6): `backups/qtonz-YYYYMMDD-HHMMSS.db`, newest
//! `keep` retained. The device key is never part of a backup.

use crate::error::StoreError;
use crate::Store;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use ts_rs::TS;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BackupInfo {
    pub path: String,
    pub file_name: String,
    #[ts(type = "number")]
    pub size_bytes: u64,
    #[ts(type = "number")]
    pub modified_ms: u64,
}

pub fn list(dir: &Path) -> Vec<BackupInfo> {
    let mut out: Vec<BackupInfo> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_string_lossy().to_string();
            if !(name.starts_with("qtonz-") && name.ends_with(".db")) {
                return None;
            }
            let md = e.metadata().ok()?;
            let modified = md
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_millis() as u64;
            Some(BackupInfo {
                path: p.display().to_string(),
                file_name: name,
                size_bytes: md.len(),
                modified_ms: modified,
            })
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.modified_ms));
    out
}

/// Create a backup named with `stamp` (e.g. `20261113-183000`) and prune old ones.
pub fn create(store: &Store, dir: &Path, stamp: &str, keep: usize) -> Result<PathBuf, StoreError> {
    std::fs::create_dir_all(dir)?;
    let dest = dir.join(format!("qtonz-{stamp}.db"));
    if dest.exists() {
        std::fs::remove_file(&dest)?;
    }
    store.backup_to(&dest)?;
    for old in list(dir).into_iter().skip(keep.max(1)) {
        let _ = std::fs::remove_file(&old.path);
    }
    Ok(dest)
}

/// The device a database file belongs to (`None` if it is not one of our databases).
pub fn device_of(path: &Path) -> Result<Option<qtonz_proto::DeviceId>, StoreError> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    match crate::repo::identity::get(&conn) {
        Ok(row) => Ok(row.map(|r| r.device_id)),
        Err(_) => Ok(None),
    }
}

/// True when the newest backup is older than `max_age_ms` (or none exists).
pub fn is_due(dir: &Path, now_ms: u64, max_age_ms: u64) -> bool {
    match list(dir).first() {
        Some(b) => now_ms.saturating_sub(b.modified_ms) > max_age_ms,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::settings;

    #[test]
    fn create_prune_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("live.db")).unwrap();
        s.with_conn(|c| settings::set(c, "k", &1u32, "local", 1))
            .unwrap();
        let bdir = dir.path().join("backups");
        assert!(is_due(&bdir, 0, 1000));
        for i in 0..4 {
            create(&s, &bdir, &format!("2026010{i}-000000"), 2).unwrap();
        }
        assert_eq!(list(&bdir).len(), 2, "only the newest two are kept");
        let first = create(&s, &bdir, "snapshot", 5).unwrap();
        // Change the live data, then restore the snapshot.
        s.with_conn(|c| settings::set(c, "k", &2u32, "local", 2))
            .unwrap();
        assert_eq!(
            s.with_conn(|c| settings::get::<u32>(c, "k")).unwrap(),
            Some(2)
        );
        s.restore_from(&first).unwrap();
        assert_eq!(
            s.with_conn(|c| settings::get::<u32>(c, "k")).unwrap(),
            Some(1)
        );
        assert_eq!(s.user_version().unwrap(), crate::migrate::LATEST_VERSION);
    }
}
