//! Embeds the build number: the git commit the build was made from and when.
//! Both are best effort: a source archive without git still builds.

use std::process::Command;

fn main() {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let commit = git(&["rev-parse", "--short=10", "HEAD"]).unwrap_or_default();
    // Uncommitted changes make the commit a poor name for the build: say so.
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"])
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    println!("cargo:rustc-env=QTONZ_BUILD_COMMIT={commit}");
    println!(
        "cargo:rustc-env=QTONZ_BUILD_DIRTY={}",
        if dirty { "1" } else { "" }
    );
    println!("cargo:rustc-env=QTONZ_BUILD_EPOCH={epoch}");
    // Rebuilt when the commit changes; not on every source edit.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/index");
}
