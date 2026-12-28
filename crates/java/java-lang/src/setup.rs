//! Finding the arro-jls executable and a JDK for the project without fixed paths.
//!
//! The variables of the environment win; then `tools` next to `arro.exe` (or in the
//! resources of a macOS bundle), then the usual install folders of a JDK. The editor
//! works without any JDK; a project needs one to build, run and debug.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use base::program::executable;
use java_project::{Family, Places, feature_of, homes_under, roots_for};

use crate::session::ARRO_JLS;

/// The paths the Java side needs: the project JDK, when one is found, and the arro-jls
/// executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
    /// The project JDK; empty when the machine has none. The editor still works.
    pub java_home: PathBuf,
    pub arro_jls: PathBuf,
}

/// What the search did not find.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The arro-jls executable.
    ArroJls,
}

impl Missing {
    /// The short line of the status bar.
    pub fn status_line(self) -> String {
        match self {
            Missing::ArroJls => "Java: arro-jls not found".to_owned(),
        }
    }

    /// What to install and where, for the balloon that a click on the status line
    /// opens. The last sentence points at the README of the distribution.
    pub fn details(self) -> String {
        self.details_for(Family::current())
    }

    fn details_for(self, family: Family) -> String {
        let (exe, arro_jls_tool) = match family {
            Family::Windows => ("arro.exe", r"tools\arro-jls.exe"),
            Family::MacOs => ("arro", "tools/arro-jls"),
            Family::Unix => ("arro", "tools/arro-jls"),
        };
        let readme =
            format!("See README.txt next to {exe} or https://github.com/PabloSensei/arro.");
        match self {
            Missing::ArroJls => format!(
                "arro-jls is the pure-Rust Java language server of Arro; it needs no JVM.\n\
                 Put it at {arro_jls_tool} next to {exe}, or set {ARRO_JLS} to the \
                 executable.\n{readme}"
            ),
        }
    }
}

/// Where the search looks. The application fills it from the environment, a test
/// from a table, so the same code runs without a machine that has the tools.
#[derive(Clone, Debug, Default)]
pub struct Search {
    /// The folder of `arro.exe`: `tools` next to it comes first.
    pub exe_dir: Option<PathBuf>,
    /// `IDE_JAVA_HOME`, taken as it is.
    pub java_home: Option<PathBuf>,
    /// `IDE_ARRO_JLS`, the arro-jls executable, taken as it is.
    pub arro_jls: Option<PathBuf>,
    /// The folders whose `jdk*` subfolders are JDK installs.
    pub jdk_roots: Vec<PathBuf>,
    /// `JAVA_HOME`, the last place a JDK is looked for.
    pub project_java_home: Option<PathBuf>,
}

impl Search {
    /// The search of this machine: the variables first, then the usual install
    /// folders. `exe_dir` is the folder of `arro.exe`.
    pub fn from_env(exe_dir: Option<&Path>) -> Self {
        let var = |name| env::var_os(name).map(PathBuf::from);
        // The same folders the project SDK search reads, so a JDK found there starts the
        // server too. `IDE_PROGRAM_FILES` names the install folder of a portable setup.
        let mut places = Places::from_env();
        if let Some(base) = var("IDE_PROGRAM_FILES") {
            places.program_files = vec![base];
        }
        Self {
            exe_dir: exe_dir.map(Path::to_path_buf),
            java_home: var("IDE_JAVA_HOME"),
            arro_jls: var(ARRO_JLS),
            jdk_roots: roots_for(Family::current(), &places),
            project_java_home: var("JAVA_HOME"),
        }
    }
}

/// The arro-jls executable: `IDE_ARRO_JLS`, or `tools/arro-jls` next to `arro.exe` (in
/// the resources of a macOS bundle for the bundle).
fn find_arro_jls(search: &Search) -> Option<PathBuf> {
    if let Some(exe) = &search.arro_jls {
        return exe.is_file().then(|| exe.clone());
    }
    let name = executable("arro-jls");
    let exe_dir = search.exe_dir.as_ref()?;
    let mut candidates = vec![exe_dir.join("tools").join(&name)];
    let resources = platform::resources_dir_of(exe_dir);
    if resources != *exe_dir {
        candidates.push(resources.join("tools").join(&name));
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// Finds arro-jls and a JDK of the project. A missing JDK is not an error: the editor
/// works without one, while building, running and debugging need a project JDK.
pub fn discover(search: &Search) -> Result<Toolchain, Missing> {
    let Some(arro_jls) = find_arro_jls(search) else {
        return Err(Missing::ArroJls);
    };
    let java_home = find_any_jdk(search).unwrap_or_default();
    Ok(Toolchain {
        java_home,
        arro_jls,
    })
}

/// The JDK the project reads: an explicit `IDE_JAVA_HOME`, then the newest installed
/// JDK, then `JAVA_HOME`.
fn find_any_jdk(search: &Search) -> Option<PathBuf> {
    if let Some(home) = &search.java_home
        && release_feature(home).is_some()
    {
        return Some(home.clone());
    }
    let family = Family::current();
    let mut best: Option<(u32, PathBuf)> = None;
    for root in &search.jdk_roots {
        for home in homes_under(family, root) {
            let Some(feature) = release_feature(&home) else {
                continue;
            };
            if best.as_ref().is_none_or(|(major, _)| feature > *major) {
                best = Some((feature, home));
            }
        }
    }
    best.map(|(_, home)| home).or_else(|| {
        let home = search.project_java_home.clone()?;
        release_feature(&home).map(|_| home)
    })
}

/// `JAVA_VERSION` of the `release` file: `1.8.0_492` is 8, `25.0.1` is 25.
fn release_feature(home: &Path) -> Option<u32> {
    let release = fs::read_to_string(home.join("release")).ok()?;
    let version = release
        .lines()
        .find_map(|line| line.strip_prefix("JAVA_VERSION="))?;
    feature_of(version.trim().trim_matches('"'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        test_support::scratch(&format!("lang-setup-{name}"))
    }

    fn release(home: &Path, version: &str) {
        fs::create_dir_all(home).unwrap();
        fs::write(
            home.join("release"),
            format!("IMPLEMENTOR=\"x\"\nJAVA_VERSION=\"{version}\"\n"),
        )
        .unwrap();
    }

    fn search(exe_dir: &Path) -> Search {
        Search {
            exe_dir: Some(exe_dir.to_path_buf()),
            ..Search::default()
        }
    }

    #[test]
    fn arro_jls_next_to_the_exe_wins_and_needs_only_a_jdk() {
        let exe = scratch("arro-jls-beside");
        let tools = exe.join("tools");
        fs::create_dir_all(&tools).unwrap();
        let server = tools.join(executable("arro-jls"));
        fs::write(&server, "").unwrap();
        let jdks = scratch("arro-jls-beside-jdks");
        let jdk17 = jdks.join("jdk-17");
        release(&jdk17, "17.0.9");
        let mut found = search(&exe);
        found.jdk_roots = vec![jdks];
        let toolchain = discover(&found).unwrap();
        assert_eq!(toolchain.arro_jls, server);
        assert_eq!(toolchain.java_home, jdk17);
    }

    #[test]
    fn the_tools_of_a_bundle_are_in_its_resources() {
        let app = scratch("bundle-tools");
        let exe_dir = app.join("Arro.app").join("Contents").join("MacOS");
        fs::create_dir_all(&exe_dir).unwrap();
        let tools = app
            .join("Arro.app")
            .join("Contents")
            .join("Resources")
            .join("tools");
        fs::create_dir_all(&tools).unwrap();
        let server = tools.join(executable("arro-jls"));
        fs::write(&server, "").unwrap();
        let chosen = scratch("bundle-tools-jdk");
        release(&chosen, "21.0.2");
        let mut found = search(&exe_dir);
        found.java_home = Some(chosen.clone());
        let toolchain = discover(&found).unwrap();
        assert_eq!(toolchain.arro_jls, server);
        assert_eq!(toolchain.java_home, chosen);
    }

    #[test]
    fn the_newest_jdk_of_the_install_roots_wins() {
        let exe = scratch("three-jdks");
        let jdks = scratch("three-jdks-roots");
        release(&jdks.join("jdk-21"), "21.0.2");
        release(&jdks.join("jdk-25"), "25.0.1");
        let newest = jdks.join("jdk-26");
        release(&newest, "26");
        let mut found = search(&exe);
        found.arro_jls = Some(top_server());
        found.jdk_roots = vec![jdks];
        let toolchain = discover(&found).unwrap();
        assert_eq!(toolchain.java_home, newest);
    }

    /// A file that stands for the arro-jls executable of the explicit variable.
    fn top_server() -> PathBuf {
        let path = scratch("explicit-server").join(executable("arro-jls"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "").unwrap();
        path
    }

    #[test]
    fn java_home_counts_only_when_it_reads_as_a_jdk() {
        let exe = scratch("java-home");
        let jdks = scratch("java-home-roots");
        release(&jdks.join("jdk-21"), "21.0.2");
        let project = jdks.join("project-jdk");
        release(&project, "1.8.0_492");
        let mut found = search(&exe);
        found.arro_jls = Some(top_server());
        found.jdk_roots = vec![jdks.clone()];
        found.project_java_home = Some(project.clone());
        let toolchain = discover(&found).unwrap();
        assert_eq!(toolchain.java_home, jdks.join("jdk-21"));
    }

    #[test]
    fn the_variables_win_over_the_search() {
        let exe = scratch("variables");
        let tools = exe.join("tools");
        fs::create_dir_all(&tools).unwrap();
        fs::write(tools.join(executable("arro-jls")), "").unwrap();
        let jdks = scratch("variables-jdks");
        release(&jdks.join("jdk-26"), "26");
        let chosen = exe.join("chosen");
        let mut found = search(&exe);
        found.java_home = Some(chosen.join("jdk"));
        found.arro_jls = Some(chosen.join("jdk").join(executable("arro-jls")));
        found.jdk_roots = vec![jdks];
        fs::create_dir_all(chosen.join("jdk")).unwrap();
        release(&chosen.join("jdk"), "21.0.2");
        fs::write(chosen.join("jdk").join(executable("arro-jls")), "").unwrap();
        let toolchain = discover(&found).unwrap();
        assert_eq!(
            toolchain.arro_jls,
            chosen.join("jdk").join(executable("arro-jls"))
        );
        assert_eq!(toolchain.java_home, chosen.join("jdk"));
    }

    #[test]
    fn the_missing_server_has_its_own_line_and_explanation() {
        let exe = scratch("messages");
        let found = search(&exe);
        let missing = discover(&found).unwrap_err();
        assert_eq!(missing, Missing::ArroJls);
        assert_eq!(missing.status_line(), "Java: arro-jls not found");
        let details = Missing::ArroJls.details_for(Family::Windows);
        assert!(details.contains(r"tools\arro-jls.exe"), "{details}");
        assert!(details.contains("IDE_ARRO_JLS"), "{details}");
        assert!(details.contains("README.txt"), "{details}");
        assert!(details.contains("github.com/PabloSensei/arro"), "{details}");
    }

    #[test]
    fn the_explanation_follows_the_system() {
        let windows = Missing::ArroJls.details_for(Family::Windows);
        assert!(windows.contains("arro.exe"), "{windows}");
        for family in [Family::Unix, Family::MacOs] {
            let text = Missing::ArroJls.details_for(family);
            assert!(!text.contains("arro.exe"), "{family:?}: {text}");
            assert!(!text.contains('\\'), "{family:?}: {text}");
        }
        let unix = Missing::ArroJls.details_for(Family::Unix);
        assert!(unix.contains("tools/arro-jls"), "{unix}");
    }

    #[test]
    fn arro_jls_starts_without_any_jdk() {
        let exe = scratch("arro-jls-no-jdk");
        let tools = exe.join("tools");
        fs::create_dir_all(&tools).unwrap();
        fs::write(tools.join(executable("arro-jls")), "").unwrap();
        let mut found = search(&exe);
        found.jdk_roots = Vec::new();
        let toolchain = discover(&found).unwrap();
        assert_eq!(toolchain.arro_jls, tools.join(executable("arro-jls")));
        assert!(toolchain.java_home.as_os_str().is_empty());
    }

    #[test]
    fn the_layout_of_the_distribution_is_found() {
        let exe = scratch("dist-layout");
        let tools = exe.join("tools");
        fs::create_dir_all(&tools).unwrap();
        let server = tools.join(executable("arro-jls"));
        fs::write(&server, "").unwrap();
        let jdks = scratch("dist-layout-jdks");
        let java_home = jdks.join("jdk-25");
        release(&java_home, "25.0.1");
        let mut found = search(&exe);
        found.jdk_roots = vec![jdks];
        let toolchain = discover(&found).unwrap();
        assert_eq!(toolchain.arro_jls, server);
        assert_eq!(toolchain.java_home, java_home);
    }

    #[test]
    fn an_explicit_server_that_is_missing_is_an_error() {
        let exe = scratch("explicit-missing");
        let mut found = search(&exe);
        found.arro_jls = Some(exe.join("missing-arro-jls.exe"));
        let missing = discover(&found).unwrap_err();
        assert_eq!(missing, Missing::ArroJls);
        assert_eq!(missing.status_line(), "Java: arro-jls not found");
    }
}
