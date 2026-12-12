//! Received Files (`docs/11` §6): the user's own copy of a file that was downloaded
//! and verified, placed in a folder they can find.
//!
//! Layout: `<root>/<conversation>/<file name>`, nothing deeper. The root is
//! `Received Files` in the operating system's Documents folder unless the user chose
//! another one. Both the folder name and the file name are made safe by
//! [`qtonz_files::safe::sanitize_name`], so whatever a sender calls a file, and
//! whatever a group is called, the result is one plain name inside the root.
//!
//! The copy is a real copy, never a hard link: the application's own
//! content-addressed store is what other members download from, and a link would let
//! an edit of the user's copy change those bytes. The price is the file's size on
//! disk a second time.
//!
//! On Windows each copy is marked as having come from another computer
//! ([`mark_received_from_elsewhere`]), as a browser marks a download.
//!
//! Nothing here can fail a transfer: the caller records the reason and the file
//! stays available from the application's store.

use qtonz_files::safe::sanitize_name;
use qtonz_files::BlobStore;
use qtonz_proto::ContentHash;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Copies of the same name tried before giving up (`name (2)` … `name (999)`).
const MAX_SAME_NAME: u32 = 999;
/// Folder for a conversation whose name leaves nothing usable.
const FALLBACK_FOLDER: &str = "Conversation";

/// The folder name for a conversation title: one safe path component.
pub fn folder_name(title: &str) -> String {
    // A title is one name, whatever is in it: a slash does not start a folder.
    let name = sanitize_name(&title.replace(['/', '\\'], "_"));
    // `sanitize_name` answers "file" for a name with nothing usable in it.
    if name == "file" && title.trim() != "file" {
        FALLBACK_FOLDER.to_string()
    } else {
        name
    }
}

/// `report.pdf` → `report (2).pdf`; a name without an extension gets the number at
/// its end.
fn numbered(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 16 => {
            format!("{} ({n}){}", &name[..i], &name[i..])
        }
        _ => format!("{name} ({n})"),
    }
}

/// Place a copy of the verified file `src` (whose SHA-256 is `id`) in
/// `<root>/<folder>/` under its sanitized `name`.
///
/// Never overwrites: if a different file has that name, `name (2)`, `name (3)` … is
/// used; a file there with the same content is taken as the copy and nothing is
/// written. Returns where the copy is. `Err` carries a reason fit to show to the
/// user (no folder, read-only, disk full, path too long).
pub fn place(
    root: &Path,
    folder: &str,
    name: &str,
    src: &Path,
    id: &ContentHash,
) -> Result<PathBuf, String> {
    if !root.is_absolute() {
        return Err("the folder for received files is not a full path".into());
    }
    let dir = root.join(folder_name(folder));
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // Whatever the names were, the folder is inside the root (links resolved).
    let real_root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let real_dir = std::fs::canonicalize(&dir).map_err(|e| e.to_string())?;
    if real_dir.parent() != Some(real_root.as_path()) {
        return Err("the conversation folder is not inside the folder for received files".into());
    }
    let size = std::fs::metadata(src)
        .map_err(|e| format!("cannot read the received file: {e}"))?
        .len();
    let safe = sanitize_name(name);
    for n in 1..=MAX_SAME_NAME {
        let candidate = if n == 1 {
            safe.clone()
        } else {
            numbered(&safe, n)
        };
        let dest = dir.join(&candidate);
        // One plain name: the destination's folder is the conversation folder.
        if dest.parent() != Some(dir.as_path()) {
            return Err("the file name is not usable".into());
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
        {
            Ok(out) => {
                return match copy_into(src, out) {
                    Ok(()) => {
                        mark_received_from_elsewhere(&dest);
                        Ok(dest)
                    }
                    Err(e) => {
                        // No half file is left under the user's name for it.
                        let _ = std::fs::remove_file(&dest);
                        Err(format!("cannot write {}: {e}", dest.display()))
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // The same file from an earlier download: that is the copy.
                let same = std::fs::metadata(&dest)
                    .map(|m| m.is_file() && m.len() == size)
                    .unwrap_or(false)
                    && BlobStore::hash_file(&dest)
                        .map(|(h, _)| h == *id)
                        .unwrap_or(false);
                if same {
                    return Ok(dest);
                }
            }
            Err(e) => return Err(format!("cannot write {}: {e}", dest.display())),
        }
    }
    Err(format!(
        "there are already {MAX_SAME_NAME} files called {safe} in {}",
        dir.display()
    ))
}

/// Tell Windows that the copy at `path` came from another computer: the
/// `Zone.Identifier` alternate data stream with zone 3 ("Internet", the cautious
/// one), which a browser writes for a download. Explorer then asks before running
/// such a program, SmartScreen checks it, and Office opens such a document in
/// Protected View. Nothing is written into the file itself, so its content and
/// SHA-256 are unchanged; the mark is lost on a file system without such streams
/// (FAT, most network shares) and can be removed by the user in the file's
/// Properties. Nothing to do on other systems. Failure is not an error: the copy
/// is there either way.
fn mark_received_from_elsewhere(path: &Path) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_os_string();
        stream.push(":Zone.Identifier");
        if let Err(e) = std::fs::write(&stream, b"[ZoneTransfer]\r\nZoneId=3\r\n") {
            tracing::debug!("no Zone.Identifier on {}: {e}", path.display());
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

fn copy_into(src: &Path, mut out: std::fs::File) -> std::io::Result<()> {
    let mut input = std::fs::File::open(src)?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
    }
    out.sync_all()
}

/// Is `path` the unchanged copy of the file `id`? (Decides whether a copy may be
/// removed with a message that was deleted for everyone: a file the user has
/// changed is theirs and is left alone.)
pub fn is_unchanged_copy(path: &Path, id: &ContentHash) -> bool {
    path.is_file()
        && BlobStore::hash_file(path)
            .map(|(h, _)| h == *id)
            .unwrap_or(false)
}

/// "812 B", "1.4 MB": a size as the interface writes it.
pub fn format_bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut v = n as f64 / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(dir: &Path, name: &str, bytes: &[u8]) -> (PathBuf, ContentHash) {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        let (id, _) = BlobStore::hash_file(&p).unwrap();
        (p, id)
    }

    /// On Windows a copy says where it came from: the `Zone.Identifier` stream
    /// that Explorer and SmartScreen read ("this file came from another
    /// computer"). The stored file the copy was made from has none, and the
    /// copy's content is the file's and nothing else.
    #[test]
    fn a_copy_is_marked_as_received_from_elsewhere() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Received Files");
        let (src, id) = stored(tmp.path(), "a.bin", b"setup");
        let copy = place(&root, "Asha Rao", "setup.exe", &src, &id).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"setup");
        assert!(is_unchanged_copy(&copy, &id));
        let stream = |p: &Path| std::fs::read_to_string(format!("{}:Zone.Identifier", p.display()));
        if cfg!(windows) {
            assert_eq!(stream(&copy).unwrap(), "[ZoneTransfer]\r\nZoneId=3\r\n");
            assert!(stream(&src).is_err(), "the stored file is left as it was");
            // Finding the same copy again leaves it, and its mark, as they are.
            assert_eq!(
                place(&root, "Asha Rao", "setup.exe", &src, &id).unwrap(),
                copy
            );
            assert_eq!(stream(&copy).unwrap(), "[ZoneTransfer]\r\nZoneId=3\r\n");
        } else {
            assert_eq!(std::fs::read_dir(root.join("Asha Rao")).unwrap().count(), 1);
        }
        // A mark that cannot be written does not fail anything.
        mark_received_from_elsewhere(&tmp.path().join("no such folder").join("x.bin"));
    }

    #[test]
    fn a_copy_is_placed_by_conversation_and_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Documents").join("Received Files");
        let (src, id) = stored(tmp.path(), "a.bin", b"first report");
        let first = place(&root, "Asha Rao", "report.pdf", &src, &id).unwrap();
        assert_eq!(first, root.join("Asha Rao").join("report.pdf"));
        assert_eq!(std::fs::read(&first).unwrap(), b"first report");

        // The same file again: the copy that is there is the copy.
        assert_eq!(
            place(&root, "Asha Rao", "report.pdf", &src, &id).unwrap(),
            first
        );
        assert_eq!(std::fs::read_dir(root.join("Asha Rao")).unwrap().count(), 1);

        // Another file of the same name: numbered, the first one untouched.
        let (src2, id2) = stored(tmp.path(), "b.bin", b"second report");
        let second = place(&root, "Asha Rao", "report.pdf", &src2, &id2).unwrap();
        assert_eq!(second.file_name().unwrap(), "report (2).pdf");
        let (src3, id3) = stored(tmp.path(), "c.bin", b"third report!");
        let third = place(&root, "Asha Rao", "report.pdf", &src3, &id3).unwrap();
        assert_eq!(third.file_name().unwrap(), "report (3).pdf");
        assert_eq!(std::fs::read(&first).unwrap(), b"first report");
        assert_eq!(std::fs::read(&second).unwrap(), b"second report");
        // The second one again finds its numbered copy.
        assert_eq!(
            place(&root, "Asha Rao", "report.pdf", &src2, &id2).unwrap(),
            second
        );

        // A copy the user has edited is a different file: left as it is.
        std::fs::write(&first, b"edited by the user").unwrap();
        let again = place(&root, "Asha Rao", "report.pdf", &src, &id).unwrap();
        assert_eq!(again.file_name().unwrap(), "report (4).pdf");
        assert_eq!(std::fs::read(&first).unwrap(), b"edited by the user");
        assert!(!is_unchanged_copy(&first, &id));
        assert!(is_unchanged_copy(&again, &id));

        // Another conversation has its own folder; no extension is handled too.
        let other = place(&root, "Launch team", "README", &src, &id).unwrap();
        assert_eq!(other, root.join("Launch team").join("README"));
        let other2 = place(&root, "Launch team", "README", &src2, &id2).unwrap();
        assert_eq!(other2.file_name().unwrap(), "README (2)");

        // A real copy: changing it does not change the stored file.
        std::fs::write(&other, b"changed").unwrap();
        assert_eq!(std::fs::read(&src).unwrap(), b"first report");
    }

    #[test]
    fn names_cannot_leave_the_download_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Received Files");
        let (src, id) = stored(tmp.path(), "a.bin", b"payload");
        let outside = tmp.path().join("evil.txt");
        for (folder, name) in [
            ("..", "evil.txt"),
            ("../..", "../../evil.txt"),
            ("..\\..\\Windows", "..\\..\\evil.txt"),
            ("C:\\Windows\\System32", "C:\\Windows\\evil.txt"),
            ("/etc", "/etc/passwd"),
            ("a/b/c", "x/y/z.txt"),
            ("", ""),
            ("...", "..."),
            ("CON", "NUL"),
            ("रिपोर्ट", "रिपोर्ट.pdf"),
        ] {
            let placed = place(&root, folder, name, &src, &id).unwrap();
            let real = std::fs::canonicalize(&placed).unwrap();
            let real_root = std::fs::canonicalize(&root).unwrap();
            assert!(
                real.starts_with(&real_root),
                "{folder:?} {name:?} -> {real:?}"
            );
            // Exactly root / folder / file.
            assert_eq!(
                real.strip_prefix(&real_root).unwrap().components().count(),
                2,
                "{folder:?} {name:?} -> {real:?}"
            );
        }
        assert!(!outside.exists());
        assert_eq!(folder_name(".."), "Conversation");
        assert_eq!(folder_name(""), "Conversation");
        assert_eq!(folder_name("Notes to Self"), "Notes to Self");
        assert_eq!(folder_name("R&D / Plans"), "R_D _ Plans");
        assert_eq!(folder_name("../../Windows"), "_.._Windows");
    }

    #[test]
    fn a_folder_that_cannot_be_used_is_an_error_not_a_panic() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, id) = stored(tmp.path(), "a.bin", b"payload");
        // The "folder" is a file: nothing can be created inside it.
        let blocker = tmp.path().join("not-a-folder");
        std::fs::write(&blocker, b"x").unwrap();
        let err = place(&blocker.join("Received Files"), "Asha", "a.txt", &src, &id).unwrap_err();
        assert!(err.contains("cannot create"), "{err}");
        assert!(place(Path::new("relative/dir"), "Asha", "a.txt", &src, &id).is_err());
        // The stored file is gone: an error, and no empty file is left behind.
        let root = tmp.path().join("Received Files");
        let missing = tmp.path().join("missing.bin");
        assert!(place(&root, "Asha", "a.txt", &missing, &id).is_err());
        assert!(!root.join("Asha").join("a.txt").exists());
    }

    #[test]
    fn sizes_read_as_in_the_interface() {
        assert_eq!(format_bytes(812), "812 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1_500_000), "1.4 MB");
        assert_eq!(format_bytes(300 * 1024 * 1024), "300 MB");
    }
}
