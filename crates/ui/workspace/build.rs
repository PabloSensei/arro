//! The commit of the build, the way `xtask dist` writes it into the distribution README.

use std::path::PathBuf;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Asks cargo to run this script again when the file changes. Only a file that exists
/// is named: cargo takes a missing one for changed and runs the script, and so builds
/// this crate and every crate above it, on every call. A fresh clone has no packed refs.
fn watch(path: PathBuf) {
    if path.exists() {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// Asks cargo to run this script again when the commit changes: the HEAD of this
/// checkout (a worktree has its own), the branch it points to and the packed refs.
fn watch_head() {
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        watch(PathBuf::from(dir).join("HEAD"));
    }
    if let Some(common) = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]) {
        let common = PathBuf::from(common);
        watch(common.join("packed-refs"));
        if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
            watch(common.join(branch));
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    watch_head();
    let version = git(&["rev-parse", "--short", "HEAD"])
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    let date = git(&["log", "-1", "--format=%cs"]).unwrap_or_default();
    println!("cargo:rustc-env=IDE_BUILD_VERSION={version}");
    println!("cargo:rustc-env=IDE_BUILD_DATE={date}");
}
