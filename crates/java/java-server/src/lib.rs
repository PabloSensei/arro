//! The adapter of the Arro Java language server (arro-jls): its configuration,
//! settings, log and build import failures.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

mod arro_jls;
mod code_style;
mod import;
mod log;

pub use arro_jls::{ArroJls, ArroJlsConfig};
pub use import::{BuildTool, ImportFailure, is_build_file};

/// How many debug sessions run now. A breakpoint session turns compilation on save off
/// in the server, so the classes of the build tool are the ones the debuggee runs.
#[derive(Clone, Debug, Default)]
pub struct Autobuild {
    sessions: Arc<AtomicUsize>,
}

impl Autobuild {
    /// Starts one debug session; true when it was the first, so the server has to be told.
    pub fn begin(&self) -> bool {
        self.sessions.fetch_add(1, Ordering::SeqCst) == 0
    }

    /// Ends one debug session; true when it was the last, so the server has to be told.
    pub fn end(&self) -> bool {
        self.sessions.fetch_sub(1, Ordering::SeqCst) == 1
    }

    pub fn enabled(&self) -> bool {
        self.sessions.load(Ordering::SeqCst) == 0
    }

    pub fn active(&self) -> bool {
        !self.enabled()
    }
}

/// Which parameter names the server puts before arguments, as `inlayHintsSettings` names them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlayParameterNames {
    None,
    /// Only before a literal or another argument whose meaning the name explains.
    #[default]
    Literals,
    All,
}

impl InlayParameterNames {
    fn as_setting(self) -> &'static str {
        match self {
            InlayParameterNames::None => "none",
            InlayParameterNames::Literals => "literals",
            InlayParameterNames::All => "all",
        }
    }
}

/// What the server shows in the text. The editor asks for it on every settings change,
/// so the server applies it without a restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct InlayHints {
    parameters: InlayParameterNames,
    types: bool,
}

/// The labels the server puts above declarations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CodeVision {
    usages: bool,
    implementations: bool,
}

impl Default for CodeVision {
    fn default() -> Self {
        Self {
            usages: true,
            implementations: true,
        }
    }
}

/// A JDK for compiling projects, as the server settings name it.
#[derive(Clone, Debug)]
pub struct Runtime {
    /// `JavaSE-17`, `JavaSE-1.8`.
    pub name: String,
    pub home: PathBuf,
    pub default: bool,
}

/// The Gradle build files that make a folder a Gradle project on its own.
const GRADLE_BUILD_FILES: &[&str] = &[
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
];
const GRADLE_WRAPPER_PROPERTIES: &str = "gradle/wrapper/gradle-wrapper.properties";

/// How far below the project root the search for a nested build goes.
const NESTED_BUILD_DEPTH: usize = 6;

/// Folders a project walk never enters.
const SKIPPED_FOLDERS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".gradle",
    ".arro",
    ".idea",
    "target",
    "build",
    "node_modules",
    "out",
];

/// Whether the project holds a Gradle build, in the root or in a folder below it.
pub fn is_gradle_project(root: &Path) -> bool {
    let mut found = false;
    walk_builds(root, NESTED_BUILD_DEPTH, &mut |folder| {
        found = has_gradle_build(folder);
        found
    });
    found
}

fn has_gradle_build(folder: &Path) -> bool {
    GRADLE_BUILD_FILES
        .iter()
        .any(|name| folder.join(name).is_file())
        || folder.join(GRADLE_WRAPPER_PROPERTIES).is_file()
}

fn walk_builds(folder: &Path, depth: usize, visit: &mut impl FnMut(&Path) -> bool) {
    if depth == 0 || visit(folder) {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !is_skipped_folder(path))
        .collect();
    folders.sort();
    for folder in folders {
        walk_builds(&folder, depth - 1, visit);
    }
}

fn is_skipped_folder(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SKIPPED_FOLDERS.contains(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gradle_build_in_the_root_or_a_nested_folder_is_found() {
        let root = test_support::scratch("java-server-gradle");
        fs::create_dir_all(root.join("mobile/android/app")).unwrap();
        assert!(!is_gradle_project(&root));
        fs::write(root.join("mobile/android/app/build.gradle"), "").unwrap();
        assert!(is_gradle_project(&root));
        fs::remove_dir_all(root.join("mobile")).unwrap();
        fs::write(root.join("build.gradle.kts"), "").unwrap();
        assert!(is_gradle_project(&root));
    }
}
