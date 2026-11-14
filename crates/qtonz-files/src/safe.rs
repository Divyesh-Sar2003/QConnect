//! Safe handling of what other people send (`docs/05` §9).
//!
//! The name shown in the chat is the sender's. The name on disk is sanitized here.
//! The type is taken from the content, never from the name or from what the sender
//! declared.

use std::path::Path;

/// Longest on-disk file name.
pub const MAX_NAME_CHARS: usize = 120;

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Extensions that run code when opened. Such files are never downloaded
/// automatically and never opened directly; the user is shown the folder instead.
const EXECUTABLE: &[&str] = &[
    "exe", "msi", "bat", "cmd", "ps1", "sh", "app", "dmg", "deb", "rpm", "scr", "com", "js", "vbs",
    "jar", "apk", "pif", "lnk", "reg", "hta", "wsf", "msc", "cpl", "dll", "command", "pkg",
    "appimage", "run", "desktop",
];

/// A file name that is valid and harmless on Windows, macOS and Linux: only
/// `A-Z a-z 0-9 . _ - space`, no path, no leading dot, no trailing dot or space, not a
/// reserved device name, at most [`MAX_NAME_CHARS`] characters with the extension kept.
pub fn sanitize_name(name: &str) -> String {
    // Whatever the sender calls a path, only the last component is a name.
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    out = out
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .to_string();
    if out.is_empty() {
        out = "file".to_string();
    }
    if out.chars().count() > MAX_NAME_CHARS {
        let (stem, ext) = match out.rfind('.') {
            Some(i) if out.len() - i <= 16 => (out[..i].to_string(), out[i..].to_string()),
            _ => (out.clone(), String::new()),
        };
        let keep = MAX_NAME_CHARS.saturating_sub(ext.chars().count());
        out = stem.chars().take(keep).collect::<String>() + &ext;
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    out
}

/// Lower-case extension of a name, without the dot.
pub fn extension(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (_, ext) = last.rsplit_once('.')?;
    (!ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// True if opening a file with this name would run it. Judged on the *original*
/// name: the last extension decides (`report.pdf.exe` is an executable).
pub fn is_executable_name(name: &str) -> bool {
    extension(name).is_some_and(|e| EXECUTABLE.contains(&e.as_str()))
}

/// The file type according to its first bytes, as a MIME type. `None` for content
/// without a recognizable signature (plain text, for example).
pub fn sniff_mime(path: &Path) -> Option<String> {
    infer::get_from_path(path)
        .ok()
        .flatten()
        .map(|t| t.mime_type().to_string())
}

/// True if the content itself is a program, whatever it is called.
pub fn is_executable_content(mime: &str) -> bool {
    matches!(
        mime,
        "application/vnd.microsoft.portable-executable"
            | "application/x-executable"
            | "application/x-mach-binary"
            | "application/x-msdownload"
            | "application/x-msi"
            | "application/vnd.android.package-archive"
            | "application/java-archive"
            | "application/x-sh"
            | "application/x-shellscript"
    )
}

/// MIME type to declare for a name when the content has no signature.
pub fn mime_from_name(name: &str) -> &'static str {
    match extension(name).as_deref() {
        Some("txt" | "log" | "md" | "csv") => "text/plain",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/html",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(sanitize_name("Report Q3.pdf"), "Report Q3.pdf");
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\Users\\x\\evil.exe"), "evil.exe");
        assert_eq!(sanitize_name(".bashrc"), "bashrc");
        assert_eq!(sanitize_name("a<b>c:d|e?.txt"), "a_b_c_d_e_.txt");
        assert_eq!(sanitize_name("रिपोर्ट.pdf"), "_______.pdf");
        assert_eq!(sanitize_name("trailing. . "), "trailing");
        assert_eq!(sanitize_name(""), "file");
        assert_eq!(sanitize_name("..."), "file");
        assert_eq!(sanitize_name("CON"), "_CON");
        assert_eq!(sanitize_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_name("console.txt"), "console.txt");
        let long = format!("{}.docx", "x".repeat(300));
        let s = sanitize_name(&long);
        assert_eq!(s.chars().count(), MAX_NAME_CHARS);
        assert!(s.ends_with(".docx"));
        // Sanitizing is stable.
        assert_eq!(sanitize_name(&s), s);
    }

    #[test]
    fn executables_are_recognized_by_their_last_extension() {
        for n in [
            "setup.EXE",
            "run.sh",
            "invoice.pdf.exe",
            "a.b.ps1",
            "x.lnk",
            "tool.AppImage",
        ] {
            assert!(is_executable_name(n), "{n}");
        }
        for n in [
            "report.pdf",
            "photo.jpg",
            "exe",
            "notes.exe.txt",
            "archive.zip",
            "noext",
        ] {
            assert!(!is_executable_name(n), "{n}");
        }
    }

    #[test]
    fn type_comes_from_the_content() {
        let dir = tempfile::tempdir().unwrap();
        // A PNG signature in a file called .txt is still a PNG.
        let p = dir.path().join("holiday.txt");
        std::fs::write(
            &p,
            [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0],
        )
        .unwrap();
        assert_eq!(sniff_mime(&p).as_deref(), Some("image/png"));
        // A Windows program called .jpg is still a program.
        let p = dir.path().join("photo.jpg");
        let mut exe = vec![b'M', b'Z'];
        exe.resize(256, 0);
        std::fs::write(&p, exe).unwrap();
        let mime = sniff_mime(&p).unwrap();
        assert!(is_executable_content(&mime), "{mime}");
        // Plain text has no signature.
        let p = dir.path().join("notes.txt");
        std::fs::write(&p, "hello").unwrap();
        assert_eq!(sniff_mime(&p), None);
        assert_eq!(mime_from_name("notes.txt"), "text/plain");
        assert_eq!(mime_from_name("blob"), "application/octet-stream");
    }
}
