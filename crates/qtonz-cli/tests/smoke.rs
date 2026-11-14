//! The built binary starts and answers. Guards against failures that only show when
//! the real executable runs (for example a stack overflow in the command dispatcher,
//! which unit tests of the libraries cannot see).
//!
//! Only commands that do not open network sockets are used here.

use std::process::Command;

fn cli(data_dir: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_qtonz-cli"))
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .env("QTONZ_NO_KEYCHAIN", "1")
        .output()
        .expect("the CLI binary runs");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn starts_and_handles_configuration_commands() {
    let dir = tempfile::tempdir().unwrap();
    let (ok, stdout, stderr) = cli(dir.path(), &["config", "path"]);
    assert!(ok, "config path failed: {stderr}");
    assert!(stdout.trim().ends_with("config.json"), "{stdout}");

    let (ok, _, stderr) = cli(
        dir.path(),
        &[
            "config",
            "set-ports",
            "--discovery",
            "47020",
            "--messaging",
            "47021",
            "--file",
            "47022",
        ],
    );
    assert!(ok, "set-ports failed: {stderr}");
    let (ok, stdout, stderr) = cli(dir.path(), &["config", "show"]);
    assert!(ok, "config show failed: {stderr}");
    assert!(
        stdout.contains("47021") && stdout.contains("47022"),
        "{stdout}"
    );

    // An invalid value is refused with a message, not a crash.
    let (ok, _, stderr) = cli(dir.path(), &["config", "set-ports", "--discovery", "80"]);
    assert!(!ok);
    assert!(!stderr.contains("overflowed"), "{stderr}");
}

#[test]
fn help_lists_every_command_group() {
    let dir = tempfile::tempdir().unwrap();
    let (ok, stdout, _) = cli(dir.path(), &["--help"]);
    assert!(ok);
    for word in [
        "send",
        "group",
        "send-file",
        "admin",
        "diag",
        "backup",
        "enroll",
    ] {
        assert!(stdout.contains(word), "help does not mention {word}");
    }
}
