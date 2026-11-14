//! Content-addressed attachment storage.
//!
//! Layout: `<root>/<hh>/<hash>/<safe name>` for a complete file and
//! `<root>/<hh>/<hash>/.part` for one being downloaded (`hh` = first two hex digits).
//! A file is complete only after its SHA-256 equals `<hash>`; the rename from
//! `.part` is the last step, so a crash never leaves a half file that looks whole.

use crate::error::FilesError;
use crate::safe::sanitize_name;
use qtonz_proto::ContentHash;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const PART: &str = ".part";
const BUF: usize = 256 * 1024;

#[derive(Clone, Debug)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Directory that holds everything about one attachment.
    pub fn dir(&self, id: &ContentHash) -> PathBuf {
        let hex = id.to_hex();
        self.root.join(&hex[..2]).join(hex)
    }

    pub fn part_path(&self, id: &ContentHash) -> PathBuf {
        self.dir(id).join(PART)
    }

    /// Bytes already downloaded for `id` (0 if none).
    pub fn part_len(&self, id: &ContentHash) -> u64 {
        std::fs::metadata(self.part_path(id))
            .map(|m| m.len())
            .unwrap_or(0)
    }

    /// The complete file for `id`, if this device has it.
    pub fn find(&self, id: &ContentHash) -> Option<PathBuf> {
        std::fs::read_dir(self.dir(id))
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.is_file()
                    && p.file_name()
                        .map(|n| !n.to_string_lossy().starts_with('.'))
                        .unwrap_or(false)
            })
    }

    /// Copy a local file into the store, hashing it on the way. Returns its id, size
    /// and stored path. Importing the same content again returns the existing copy.
    pub fn import(
        &self,
        src: &Path,
        name: &str,
    ) -> Result<(ContentHash, u64, PathBuf), FilesError> {
        std::fs::create_dir_all(&self.root)?;
        let tmp = self
            .root
            .join(format!(".import-{:016x}", rand::random::<u64>()));
        let result = (|| {
            let mut input = std::fs::File::open(src)?;
            let mut out = std::fs::File::create(&tmp)?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; BUF];
            let mut size = 0u64;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])?;
                size += n as u64;
            }
            out.sync_all()?;
            let digest: [u8; 32] = hasher.finalize().into();
            Ok::<_, FilesError>((ContentHash::from_bytes(digest), size))
        })();
        let (id, size) = match result {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        };
        if let Some(existing) = self.find(&id) {
            let _ = std::fs::remove_file(&tmp);
            return Ok((id, size, existing));
        }
        let dir = self.dir(&id);
        std::fs::create_dir_all(&dir)?;
        let dest = dir.join(sanitize_name(name));
        std::fs::rename(&tmp, &dest)?;
        Ok((id, size, dest))
    }

    /// SHA-256 of a file on disk.
    pub fn hash_file(path: &Path) -> Result<(ContentHash, u64), FilesError> {
        let mut input = std::fs::File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; BUF];
        let mut size = 0u64;
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            size += n as u64;
        }
        let digest: [u8; 32] = hasher.finalize().into();
        Ok((ContentHash::from_bytes(digest), size))
    }

    /// Turn a fully downloaded `.part` into the stored file, after checking that it
    /// is what was asked for. On a mismatch the partial file is deleted.
    pub fn finish(&self, id: &ContentHash, name: &str) -> Result<PathBuf, FilesError> {
        let part = self.part_path(id);
        let (got, _) = Self::hash_file(&part)?;
        if got != *id {
            let _ = std::fs::remove_file(&part);
            return Err(FilesError::Mismatch);
        }
        let dest = self.dir(id).join(sanitize_name(name));
        if dest.exists() {
            std::fs::remove_file(&dest)?;
        }
        std::fs::rename(&part, &dest)?;
        Ok(dest)
    }

    /// Check a stored file against its id (detects corruption on disk).
    pub fn verify(&self, id: &ContentHash) -> Result<bool, FilesError> {
        match self.find(id) {
            Some(p) => Ok(Self::hash_file(&p)?.0 == *id),
            None => Ok(false),
        }
    }

    /// Forget a partial download.
    pub fn discard_part(&self, id: &ContentHash) {
        let _ = std::fs::remove_file(self.part_path(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_is_content_addressed_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let store = BlobStore::new(dir.path().join("attachments"));
        let src = dir.path().join("Quarterly report (final).txt");
        std::fs::write(&src, b"hello world").unwrap();
        let (id, size, path) = store.import(&src, "Quarterly report (final).txt").unwrap();
        assert_eq!(size, 11);
        // SHA-256("hello world")
        assert_eq!(
            id.to_hex(),
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            "Quarterly report _final_.txt"
        );
        assert_eq!(store.find(&id).as_deref(), Some(path.as_path()));
        assert!(store.verify(&id).unwrap());
        // Same bytes under another name: one copy.
        let other = dir.path().join("copy.bin");
        std::fs::write(&other, b"hello world").unwrap();
        let (id2, _, path2) = store.import(&other, "copy.bin").unwrap();
        assert_eq!((id2, &path2), (id, &path));
        // No stray temporary files.
        let stray: Vec<_> = std::fs::read_dir(store.root())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".import"))
            .collect();
        assert!(stray.is_empty());
        // Corruption on disk is detected.
        std::fs::write(&path, b"hello w0rld").unwrap();
        assert!(!store.verify(&id).unwrap());
    }

    #[test]
    fn finish_checks_the_hash() {
        let dir = tempfile::tempdir().unwrap();
        let store = BlobStore::new(dir.path());
        let good = ContentHash::digest(b"abc");
        std::fs::create_dir_all(store.dir(&good)).unwrap();
        assert_eq!(store.part_len(&good), 0);
        std::fs::write(store.part_path(&good), b"ab").unwrap();
        assert_eq!(store.part_len(&good), 2);
        assert!(store.find(&good).is_none(), "a partial file is not a file");
        assert!(matches!(
            store.finish(&good, "x.txt"),
            Err(FilesError::Mismatch)
        ));
        assert_eq!(store.part_len(&good), 0, "a wrong partial file is deleted");
        std::fs::write(store.part_path(&good), b"abc").unwrap();
        let p = store.finish(&good, "x.txt").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"abc");
        assert_eq!(store.find(&good), Some(p));
    }
}
