//! Test runs through the build tool, with the IDE listener on the test classpath. The tool
//! compiles what changed and keeps the project's own test setup: its `argLine`, agents
//! like JaCoCo, forks and system properties.

use std::fs;
use std::path::{Path, PathBuf};

use base::Result;
use proc_sup::ProcessSpec;
use project_model::{Module, ProjectModel, TEST_UNIT, cache_file};

use crate::env::fresh_directory;
use crate::{BuildEnv, Gradle, LocalRepositories, Maven};

pub const TEST_LISTENER: &str = "ide-test-listener.jar";
/// The Maven plugin that appends the coverage agent to the `argLine` the project set.
const JACOCO_PLUGIN: &str = "jacoco-maven-plugin";
/// What the console says when the project's `argLine` is replaced by the agent.
pub const ARGLINE_REPLACED: &str =
    "the argLine of the project is replaced by the coverage agent for this run";
const INIT_SCRIPT: &str = include_str!("../../../../helpers/gradle-init/ide-test.init.gradle");

/// What to run, in the terms of the model and of Java.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestSelection {
    /// A module id of the model.
    pub module: Option<String>,
    /// A binary class name, `demo.Outer$Inner`.
    pub class: Option<String>,
    pub method: Option<String>,
    /// Every test of this package, when no class is named.
    pub package: Option<String>,
    /// `(class, method)` pairs, run instead of `class` and `method` when not empty.
    pub cases: Vec<(String, String)>,
}

/// Where the listener reports to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestHook {
    pub port: u16,
    pub token: String,
}

impl BuildEnv {
    pub fn test_listener(&self) -> Result<PathBuf> {
        let listener = self.helpers_dir()?.join(TEST_LISTENER);
        if !listener.is_file() {
            return Err(format!("no helper at {}", listener.display()).into());
        }
        Ok(listener)
    }
}

impl Maven {
    /// `test` with Surefire's additional classpath. The port goes both in the environment
    /// and as a user property, which Surefire hands to its forks as a system property.
    pub fn test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
    ) -> Result<ProcessSpec> {
        self.test_spec(root, selection, hook, None, &[])
            .map(|(spec, _)| spec)
    }

    /// The same run with Surefire's debug option: the agent is appended to the `argLine`
    /// the project already set, so JaCoCo and the like keep working.
    pub fn debug_test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        agent: &str,
    ) -> Result<ProcessSpec> {
        self.test_spec(root, selection, hook, Some(agent), &[])
            .map(|(spec, _)| spec)
    }

    /// The same run with the recording flag in every test JVM. The flag goes after the
    /// `argLine` the project set, so JaCoCo and the like keep working; when the project
    /// has none, the flag is the whole `argLine`.
    pub fn profile_test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        recording: &Path,
    ) -> Result<ProcessSpec> {
        let flag = crate::profile::recording_flag(recording);
        let extra = [profile_argline(&flag, has_argline(root))];
        self.test_spec(root, selection, hook, None, &extra)
            .map(|(spec, _)| spec)
    }

    /// The same run with the coverage agent in every test JVM. The JaCoCo plugin appends
    /// the agent to the `argLine` of the project, so the flags there stay; a project
    /// that cannot load the plugin gets the agent as `argLine` itself, and its own flags
    /// are replaced for this run.
    pub fn coverage_test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        agent: &str,
        agent_version: Option<&str>,
        exec: &Path,
    ) -> Result<(ProcessSpec, Option<String>)> {
        let version = agent_version.filter(|_| self.coverage_plugin_available(agent_version));
        let (extra, note) = maven_coverage_arguments(version, agent, exec);
        self.test_spec(root, selection, hook, None, &extra)
            .map(|(spec, _)| (spec, note))
    }

    /// Whether Maven can run the coverage plugin without downloading it: online it can
    /// download it, offline only when the local repository already has it.
    fn coverage_plugin_available(&self, version: Option<&str>) -> bool {
        let Some(version) = version else {
            return false;
        };
        if !self.env.build_tools.first.offline {
            return true;
        }
        let jar = format!("{JACOCO_PLUGIN}-{version}.jar");
        LocalRepositories::detect(None, None)
            .maven
            .iter()
            .any(|repository| {
                repository
                    .join("org")
                    .join("jacoco")
                    .join(JACOCO_PLUGIN)
                    .join(version)
                    .join(&jar)
                    .is_file()
            })
    }

    fn test_spec(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        debug_agent: Option<&str>,
        extra: &[String],
    ) -> Result<(ProcessSpec, Option<String>)> {
        let listener = self.env.test_listener()?;
        let mut spec = self
            .skipping_checks(self.command(root)?)
            .env("IDE_TEST_PORT", hook.port.to_string())
            .env("IDE_TEST_TOKEN", &hook.token)
            .arg(format!(
                "-Dmaven.test.additionalClasspath={}",
                listener.display()
            ))
            .arg(format!("-Dide.test.port={}", hook.port))
            .arg(format!("-Dide.test.token={}", hook.token));
        if let Some(agent) = debug_agent {
            spec = spec.arg(format!("-Dmaven.surefire.debug={agent}"));
        }
        for argument in extra {
            spec = spec.arg(argument);
        }
        if let Some(module) = &selection.module {
            // `-am` builds what the module needs, the filter keeps their tests out.
            spec = spec.arg("-pl").arg(maven_selector(module)).arg("-am");
        }
        if let Some(pattern) = surefire_pattern(selection) {
            spec = spec
                .arg(format!("-Dtest={pattern}"))
                .arg("-Dsurefire.failIfNoSpecifiedTests=false");
        }
        Ok((spec.arg("test"), None))
    }
}

/// The user property of Surefire that carries the recording flag. A project that set its
/// own `argLine` keeps it through `@{argLine}`, which Surefire replaces with that value.
pub(crate) fn profile_argline(flag: &str, keep_project_argline: bool) -> String {
    match keep_project_argline {
        true => format!("-DargLine=@{{argLine}} {flag}"),
        false => format!("-DargLine={flag}"),
    }
}

/// Whether a `pom.xml` of the project sets the `argLine` of Surefire or the property of
/// the same name, which the recording flag then follows.
pub(crate) fn has_argline(root: &Path) -> bool {
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.is_dir() {
                if !matches!(
                    name.as_ref(),
                    "target" | "build" | ".gradle" | "node_modules"
                ) {
                    pending.push(path);
                }
            } else if name == "pom.xml" {
                let text = fs::read_to_string(&path).unwrap_or_default();
                if text.contains("argLine") {
                    return true;
                }
            }
        }
    }
    false
}

/// The arguments that put the coverage agent into the test JVMs of Maven. With the
/// plugin the agent follows the `argLine` of the project; without it the agent is the
/// `argLine`, and the note tells the user what that replaced.
fn maven_coverage_arguments(
    version: Option<&str>,
    agent: &str,
    exec: &Path,
) -> (Vec<String>, Option<String>) {
    match version {
        Some(version) => (
            vec![
                format!("org.jacoco:{JACOCO_PLUGIN}:{version}:prepare-agent"),
                format!("-Djacoco.destFile={}", exec.display()),
                "-Djacoco.append=false".to_owned(),
            ],
            None,
        ),
        None => (
            vec![format!("-DargLine={agent}")],
            Some(ARGLINE_REPLACED.to_owned()),
        ),
    }
}

/// `group:artifact:version` of the model to the `group:artifact` that `-pl` takes.
fn maven_selector(module: &str) -> &str {
    match module.rsplit_once(':') {
        Some((selector, _)) if selector.contains(':') => selector,
        _ => module,
    }
}

/// The module that runs the tests of a selection which names none, in a project with several
/// modules; `None` runs the selection as it is, in every module. A file or a folder of the
/// request picks the innermost module that holds it, so the root of the project never takes
/// a file of a submodule. Without a path, each class must lie in the test roots of one module,
/// or the package must, and all of them in the same module.
pub fn module_of_tests(
    model: &ProjectModel,
    selection: &TestSelection,
    path: Option<&Path>,
) -> Option<String> {
    if model.modules.len() < 2 {
        return None;
    }
    // The ids of a model read from the POM files alone come from their text, and may not be
    // the ids the reactor knows. Until the tool resolves the model, the run keeps the whole
    // reactor, as it did before.
    if model.tool == "maven" && !model.resolved {
        return None;
    }
    if let Some(module) = path.and_then(|path| innermost_module(model, path)) {
        return Some(module.id.clone());
    }
    if selection.cases.is_empty() && selection.class.is_none() {
        let folder = selection.package.as_deref()?.replace('.', "/");
        return test_owner(model, Path::new(&folder)).map(|module| module.id.clone());
    }
    let classes: Vec<&str> = match selection.cases.is_empty() {
        true => selection.class.iter().map(String::as_str).collect(),
        false => selection
            .cases
            .iter()
            .map(|(class, _)| class.as_str())
            .collect(),
    };
    let owners = classes
        .into_iter()
        .map(|class| test_owner(model, &class_file(class)))
        .collect::<Option<Vec<_>>>()?;
    let first = owners.first()?;
    owners
        .iter()
        .all(|owner| owner.id == first.id)
        .then(|| first.id.clone())
}

/// The module that holds `path`: the innermost one whose folder contains it. The root of the
/// project counts only for a path that one of its test roots holds, so a file that no module
/// covers names none.
fn innermost_module<'a>(model: &'a ProjectModel, path: &Path) -> Option<&'a Module> {
    model
        .modules
        .iter()
        .filter(|module| !module.dir.as_os_str().is_empty() && path.starts_with(&module.dir))
        .filter(|module| {
            module.dir != model.root || test_roots(module).any(|root| path.starts_with(root))
        })
        .max_by_key(|module| module.dir.components().count())
}

/// The one module whose test roots hold `relative`, a file or a folder. `None` when no module
/// holds it or when several do.
fn test_owner<'a>(model: &'a ProjectModel, relative: &Path) -> Option<&'a Module> {
    let mut owners = model
        .modules
        .iter()
        .filter(|module| test_roots(module).any(|root| root.join(relative).exists()));
    let owner = owners.next()?;
    owners.next().is_none().then_some(owner)
}

/// The source roots of the test unit of a module.
fn test_roots(module: &Module) -> impl Iterator<Item = &PathBuf> {
    module
        .units
        .iter()
        .filter(|unit| unit.name == TEST_UNIT)
        .flat_map(|unit| unit.source_roots.iter())
}

/// The source file of a class: `a/b/C.java` for `a.b.C` and for its inner class `a.b.C$Inner`.
fn class_file(class: &str) -> PathBuf {
    let top = class.split('$').next().unwrap_or(class);
    PathBuf::from(format!("{}.java", top.replace('.', "/")))
}

/// The `--tests` filter of Gradle for a package. Its `*` matches any part of the name, dots
/// included, so the classes of the subpackages run with the package.
fn gradle_package_pattern(package: &str) -> String {
    format!("{package}.*")
}

fn surefire_pattern(selection: &TestSelection) -> Option<String> {
    if !selection.cases.is_empty() {
        let cases = selection.cases.iter();
        return Some(
            cases
                .map(|(class, method)| format!("{class}#{method}"))
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if let Some(package) = &selection.package {
        // Surefire 3 matches a path of classes: `pkg.*` with dots matches no class, while
        // `pkg/**/*` takes the classes of the package and of its subpackages.
        return Some(format!("{}/**/*", package.replace('.', "/")));
    }
    let class = selection.class.as_ref()?;
    Some(match &selection.method {
        Some(method) => format!("{class}#{method}"),
        None => class.clone(),
    })
}

impl Gradle {
    /// The `test` task of the module with the init script that adds the listener. The init
    /// script also makes the task run when Gradle thinks it is up to date.
    pub fn test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
    ) -> Result<ProcessSpec> {
        self.test_spec(root, selection, hook, None, None, None)
            .map(|(spec, _)| spec)
    }

    /// The same run with a debug agent in the test JVM. The init script adds it to the
    /// `jvmArgs` of every `Test` task.
    pub fn debug_test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        agent: &str,
    ) -> Result<ProcessSpec> {
        self.test_spec(root, selection, hook, Some(agent), None, None)
            .map(|(spec, _)| spec)
    }

    /// The same run with the coverage agent in every test JVM, which the init script
    /// adds to the `jvmArgs` of the `Test` tasks too.
    pub fn coverage_test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        agent: &str,
    ) -> Result<(ProcessSpec, Option<String>)> {
        self.test_spec(root, selection, hook, None, Some(agent), None)
    }

    /// The same run with the recording flag in every test JVM, which the init script adds
    /// to the `jvmArgs` of the `Test` tasks too.
    pub fn profile_test_command(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        recording: &Path,
    ) -> Result<ProcessSpec> {
        let flag = crate::profile::recording_flag(recording);
        self.test_spec(root, selection, hook, None, None, Some(&flag))
            .map(|(spec, _)| spec)
    }

    fn test_spec(
        &self,
        root: &Path,
        selection: &TestSelection,
        hook: &TestHook,
        debug_agent: Option<&str>,
        coverage_agent: Option<&str>,
        profile_flag: Option<&str>,
    ) -> Result<(ProcessSpec, Option<String>)> {
        let listener = self.env.test_listener()?;
        let directory = cache_file(&self.env.cache_root(), root).with_file_name("tests");
        let directory = fresh_directory(&directory)?;
        let script = directory.join("ide-test.init.gradle");
        fs::write(&script, INIT_SCRIPT)?;
        let task = match selection.module.as_deref() {
            Some(":") => ":test".to_owned(),
            Some(path) => format!("{path}:test"),
            None => "test".to_owned(),
        };
        let mut spec = self
            .command(root)?
            .arg("--init-script")
            .arg(&script)
            .arg(format!("-Pide.test.listener={}", listener.display()))
            .arg(format!("-Pide.test.port={}", hook.port))
            .arg(format!("-Pide.test.token={}", hook.token));
        if let Some(agent) = debug_agent {
            spec = spec.arg(format!("-Pide.debug.agent={agent}"));
        }
        if let Some(agent) = coverage_agent {
            spec = spec.arg(format!("-Pide.coverage.agent={agent}"));
        }
        if let Some(flag) = profile_flag {
            spec = spec.arg(format!("-Pide.profile.flag={flag}"));
        }
        let mut spec = spec.arg(task);
        for (class, method) in &selection.cases {
            spec = spec.arg("--tests").arg(format!("{class}.{method}"));
        }
        if let (Some(class), true) = (&selection.class, selection.cases.is_empty()) {
            let pattern = match &selection.method {
                Some(method) => format!("{class}.{method}"),
                None => class.clone(),
            };
            spec = spec.arg("--tests").arg(pattern);
        }
        if let (Some(package), true, true) = (
            &selection.package,
            selection.cases.is_empty(),
            selection.class.is_none(),
        ) {
            spec = spec.arg("--tests").arg(gradle_package_pattern(package));
        }
        Ok((spec, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base::program::cmd_script;
    use project_model::{BuildSystem, ToolHome, Unit};

    /// A Maven of a scratch project with a program, a listener and a JDK record, so a
    /// test command is planned without the machine's tools.
    fn maven_tool(name: &str, skip: bool) -> (PathBuf, Maven) {
        let root = test_support::scratch(&format!("test-checks-{name}"));
        let home = root.join("maven");
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(home.join("bin").join(cmd_script("mvn")), b"@echo off\n").unwrap();
        let helpers = root.join("helpers");
        fs::create_dir_all(&helpers).unwrap();
        fs::write(helpers.join(TEST_LISTENER), b"jar").unwrap();
        let mut env = BuildEnv {
            jdk: Some(crate::Jdk {
                home: root.join("jdk"),
                version: "21.0.2".to_owned(),
                feature: 21,
            }),
            helpers: Some(helpers),
            ..BuildEnv::default()
        };
        env.build_tools.first.home_kind = ToolHome::Custom;
        env.build_tools.first.home = home.display().to_string();
        env.build_tools.skip_code_checks = skip;
        (root, Maven::new(env))
    }

    fn arguments(spec: &ProcessSpec) -> Vec<String> {
        spec.arguments()
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }

    fn has_skip_flags(args: &[String]) -> bool {
        ["-Dcheckstyle.skip=true", "-Dspring-javaformat.skip=true"]
            .iter()
            .all(|flag| args.iter().any(|arg| arg == flag))
    }

    #[test]
    fn a_test_run_and_the_build_before_it_skip_the_code_checks() {
        let (root, tool) = maven_tool("skip", true);
        let selection = TestSelection {
            class: Some("demo.VetTests".into()),
            ..TestSelection::default()
        };
        let hook = TestHook {
            port: 1,
            token: "token".into(),
        };

        let test = tool.test_command(&root, &selection, &hook).unwrap();
        let step = tool
            .assemble_if_needed(&root)
            .unwrap()
            .expect("the classes are not there");

        assert!(has_skip_flags(&arguments(&test)), "{:?}", arguments(&test));
        assert!(has_skip_flags(&arguments(&step)), "{:?}", arguments(&step));
    }

    #[test]
    fn the_switch_off_keeps_the_skip_flags_out_of_a_test_run() {
        let (root, tool) = maven_tool("off", false);
        let selection = TestSelection {
            class: Some("demo.VetTests".into()),
            ..TestSelection::default()
        };
        let hook = TestHook {
            port: 1,
            token: "token".into(),
        };

        let args = arguments(&tool.test_command(&root, &selection, &hook).unwrap());

        assert!(!has_skip_flags(&args), "{args:?}");
    }

    #[test]
    fn a_maven_module_is_selected_without_its_version() {
        assert_eq!(
            maven_selector("org.demo:core:1.0-SNAPSHOT"),
            "org.demo:core"
        );
        assert_eq!(maven_selector("org.demo:core"), "org.demo:core");
        assert_eq!(maven_selector("core"), "core");
    }

    #[test]
    fn the_coverage_plugin_keeps_the_argline_of_the_project() {
        let agent = "-javaagent:C:/tools/agent.jar=destfile=C:/cache/run.exec,append=false";

        let (extra, note) =
            maven_coverage_arguments(Some("0.8.15"), agent, Path::new("C:/cache/run.exec"));

        assert_eq!(
            extra[0],
            "org.jacoco:jacoco-maven-plugin:0.8.15:prepare-agent"
        );
        assert_eq!(extra[1], "-Djacoco.destFile=C:/cache/run.exec");
        assert_eq!(extra[2], "-Djacoco.append=false");
        assert!(note.is_none());
    }

    #[test]
    fn without_the_plugin_the_agent_replaces_the_argline_and_says_so() {
        let agent = "-javaagent:C:/tools/agent.jar=destfile=C:/cache/run.exec,append=false";

        let (extra, note) = maven_coverage_arguments(None, agent, Path::new("C:/cache/run.exec"));

        assert_eq!(extra, vec![format!("-DargLine={agent}")]);
        assert_eq!(note.as_deref(), Some(ARGLINE_REPLACED));
    }

    #[test]
    fn the_gradle_init_script_takes_the_coverage_agent_of_the_run() {
        assert!(INIT_SCRIPT.contains("ide.coverage.agent"));
        assert!(INIT_SCRIPT.contains("test.jvmArgs coverageAgent"));
    }

    /// Android modules apply no `java` plugin: the listener follows the Android plugin
    /// and, when no standard test runtime configuration exists, the Test task classpath.
    #[test]
    fn the_gradle_init_script_adds_the_listener_to_android_modules() {
        assert!(INIT_SCRIPT.contains("addListener('com.android.application')"));
        assert!(INIT_SCRIPT.contains("addListener('com.android.library')"));
        assert!(INIT_SCRIPT.contains("project.dependencies.add(testConfig, files(listener))"));
        assert!(INIT_SCRIPT.contains("gradle.taskGraph.whenReady"));
        assert!(
            INIT_SCRIPT.contains("task.classpath = task.classpath + task.project.files(listener)")
        );
    }

    #[test]
    fn the_gradle_init_script_takes_the_recording_flag_of_the_run() {
        assert!(INIT_SCRIPT.contains("ide.profile.flag"));
        assert!(INIT_SCRIPT.contains("test.jvmArgs profileFlag"));
    }

    /// The init script runs under the Gradle 3.3 of the user's project too: the listener
    /// goes to the configuration that exists there, and the tasks are configured with the
    /// form the running version has.
    #[test]
    fn the_gradle_init_script_keeps_the_old_names_of_an_old_gradle() {
        assert!(
            INIT_SCRIPT.contains("GradleVersion.version('4.9')"),
            "the form of the task container follows the version"
        );
        assert!(INIT_SCRIPT.contains("tests.configureEach(configureTest)"));
        assert!(INIT_SCRIPT.contains("tests.all(configureTest)"));
        assert!(
            INIT_SCRIPT.contains(
                "configurations.findByName('testRuntimeOnly') != null ? 'testRuntimeOnly' \
                 : 'testRuntime'"
            ),
            "the listener takes testRuntime before Gradle 3.4"
        );
        assert!(INIT_SCRIPT.contains("dependencies.add(testConfig, files(listener))"));
        assert!(
            !INIT_SCRIPT.contains("dependencies { testRuntimeOnly files(listener) }"),
            "no bare testRuntimeOnly, which Gradle 3.3 does not have"
        );
        assert!(
            INIT_SCRIPT.contains("respondsTo('cacheIf')"),
            "cacheIf is asked for before it is used"
        );
    }

    /// A Gradle of a scratch project whose wrapper pins `version`, with a listener, a JDK
    /// and a cache folder, so a test command is planned without the machine's tools.
    fn gradle_tool(name: &str, version: &str) -> (test_support::TempDir, Gradle) {
        let root = test_support::TempDir::new(name);
        let wrapper = root.path().join("gradle/wrapper");
        fs::create_dir_all(&wrapper).unwrap();
        fs::write(
            wrapper.join("gradle-wrapper.properties"),
            format!(
                "distributionUrl=https\\://services.gradle.org/distributions/\
                 gradle-{version}-all.zip\n"
            ),
        )
        .unwrap();
        fs::write(wrapper.join("gradle-wrapper.jar"), b"jar").unwrap();
        let script = match cfg!(windows) {
            true => "gradlew.bat",
            false => "gradlew",
        };
        fs::write(root.path().join(script), b"#!/bin/sh\n").unwrap();
        let helpers = root.path().join("helpers");
        fs::create_dir_all(&helpers).unwrap();
        fs::write(helpers.join(TEST_LISTENER), b"jar").unwrap();
        let mut env = BuildEnv {
            jdk: Some(crate::Jdk {
                home: root.path().join("jdk"),
                version: "1.8.0_492".to_owned(),
                feature: 8,
            }),
            helpers: Some(helpers),
            cache_root: Some(root.path().join("cache")),
            ..BuildEnv::default()
        };
        env.build_tools.second.home_kind = ToolHome::Wrapper;
        (root, Gradle::new(env))
    }

    /// Gradle 3.3 fails on an option it does not know, so a test run of a wrapper that pins
    /// it takes no `--no-scan` and no `--no-configuration-cache`; a modern wrapper gets both.
    #[test]
    fn a_test_run_takes_the_flags_of_the_gradle_that_runs_it() {
        let hook = TestHook {
            port: 1,
            token: "token".into(),
        };
        let selection = of_class("demo.VetTests");

        let (root, old) = gradle_tool("test-run-gradle-3-3", "3.3");
        let old_args = arguments(&old.test_command(root.path(), &selection, &hook).unwrap());
        assert!(old_args.iter().any(|arg| arg == "test"), "{old_args:?}");
        assert!(
            !old_args.iter().any(|arg| arg == "--no-scan"),
            "Gradle 3.3 has no --no-scan: {old_args:?}"
        );
        assert!(
            !old_args.iter().any(|arg| arg == "--no-configuration-cache"),
            "Gradle 3.3 has no --no-configuration-cache: {old_args:?}"
        );

        let (root, modern) = gradle_tool("test-run-gradle-8-5", "8.5");
        let modern_args = arguments(&modern.test_command(root.path(), &selection, &hook).unwrap());
        assert!(
            modern_args.iter().any(|arg| arg == "--no-scan"),
            "a scan is never wanted: {modern_args:?}"
        );
        assert!(
            modern_args
                .iter()
                .any(|arg| arg == "--no-configuration-cache"),
            "Gradle 8.5 takes --no-configuration-cache: {modern_args:?}"
        );
    }

    #[test]
    fn the_recording_flag_follows_the_argline_the_project_set() {
        let flag = "-XX:StartFlightRecording=filename=\"C:/cache/profiler/Tests-1.jfr\"";

        assert_eq!(profile_argline(flag, false), format!("-DargLine={flag}"));
        assert_eq!(
            profile_argline(flag, true),
            format!("-DargLine=@{{argLine}} {flag}"),
            "the flags of the project stay in front of the recording"
        );
    }

    #[test]
    fn an_argline_is_found_in_a_pom_of_the_project() {
        let root = test_support::scratch("profile-argline");
        let plain = root.join("plain/src");
        fs::create_dir_all(&plain).unwrap();
        fs::write(plain.join("pom.xml"), "<project/>").unwrap();

        assert!(!has_argline(&root));

        let covered = root.join("covered");
        fs::create_dir_all(&covered).unwrap();
        fs::write(
            covered.join("pom.xml"),
            "<argLine>-javaagent:jacoco.jar</argLine>",
        )
        .unwrap();

        assert!(has_argline(&root));
    }

    #[test]
    fn a_method_joins_its_class() {
        let selection = TestSelection {
            class: Some("demo.VetTests".into()),
            method: Some("serialization".into()),
            ..TestSelection::default()
        };

        assert_eq!(
            surefire_pattern(&selection).as_deref(),
            Some("demo.VetTests#serialization")
        );
        assert_eq!(surefire_pattern(&TestSelection::default()), None);
    }

    #[test]
    fn failed_tests_of_several_classes_join_in_one_pattern() {
        let selection = TestSelection {
            cases: vec![
                ("demo.A".into(), "x".into()),
                ("demo.B$Inner".into(), "y".into()),
            ],
            ..TestSelection::default()
        };

        assert_eq!(
            surefire_pattern(&selection).as_deref(),
            Some("demo.A#x,demo.B$Inner#y")
        );
    }

    #[test]
    fn a_package_selects_every_class_in_it() {
        let selection = TestSelection {
            package: Some("demo.vet".into()),
            ..TestSelection::default()
        };

        assert_eq!(
            surefire_pattern(&selection).as_deref(),
            Some("demo/vet/**/*"),
            "the package goes to the tool as a path pattern, subpackages included"
        );
    }

    #[test]
    fn a_gradle_package_filter_takes_the_subpackages_too() {
        assert_eq!(gradle_package_pattern("demo.vet"), "demo.vet.*");
    }

    #[test]
    fn a_nested_package_goes_to_surefire_as_a_path() {
        let selection = TestSelection {
            package: Some("org.springframework.samples.petclinic.owner".into()),
            ..TestSelection::default()
        };

        assert_eq!(
            surefire_pattern(&selection).as_deref(),
            Some("org/springframework/samples/petclinic/owner/**/*")
        );
    }

    /// The root pom and two modules, `core` and `test`. The ids are the coordinates of the
    /// poms, and the folder `core` is not the artifact `jenkins-core`, as in a real project.
    fn three_modules(root: &Path) -> ProjectModel {
        let module = |id: &str, folder: &str| Module {
            id: id.into(),
            name: folder.into(),
            dir: root.join(folder),
            units: vec![Unit {
                name: TEST_UNIT.into(),
                source_roots: vec![root.join(folder).join("src/test/java")],
                ..Unit::default()
            }],
            ..Module::default()
        };
        ProjectModel {
            root: root.to_path_buf(),
            tool: "maven".into(),
            resolved: true,
            modules: vec![
                Module {
                    id: "org.jenkins:parent:1.0".into(),
                    name: "parent".into(),
                    dir: root.to_path_buf(),
                    units: vec![Unit {
                        name: TEST_UNIT.into(),
                        source_roots: vec![root.join("src/test/java")],
                        ..Unit::default()
                    }],
                    ..Module::default()
                },
                module("org.jenkins:jenkins-core:1.0", "core"),
                module("org.jenkins:jenkins-test:1.0", "test"),
            ],
            ..ProjectModel::default()
        }
    }

    fn write_source(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    fn of_class(class: &str) -> TestSelection {
        TestSelection {
            class: Some(class.into()),
            ..TestSelection::default()
        }
    }

    #[test]
    fn a_class_runs_in_the_module_whose_test_root_holds_its_file() {
        let root = test_support::scratch("module-of-class");
        let model = three_modules(&root);
        write_source(&root.join("core/src/test/java/hudson/UtilTest.java"));

        assert_eq!(
            module_of_tests(&model, &of_class("hudson.UtilTest"), None).as_deref(),
            Some("org.jenkins:jenkins-core:1.0")
        );
        assert_eq!(
            module_of_tests(&model, &of_class("hudson.UtilTest$Inner"), None).as_deref(),
            Some("org.jenkins:jenkins-core:1.0"),
            "an inner class lies in the file of its outer class"
        );
    }

    #[test]
    fn a_package_folder_runs_in_the_module_that_holds_the_folder() {
        let root = test_support::scratch("module-of-package");
        let model = three_modules(&root);
        let folder = root.join("test/src/test/java/x");
        fs::create_dir_all(&folder).unwrap();
        let package = TestSelection {
            package: Some("x".into()),
            ..TestSelection::default()
        };

        assert_eq!(
            module_of_tests(&model, &package, Some(folder.as_path())).as_deref(),
            Some("org.jenkins:jenkins-test:1.0")
        );
        assert_eq!(
            module_of_tests(&model, &package, None).as_deref(),
            Some("org.jenkins:jenkins-test:1.0"),
            "without a path, the one module whose test roots hold the folder"
        );
    }

    #[test]
    fn a_file_outside_the_modules_names_no_module() {
        let root = test_support::scratch("module-of-project");
        let model = three_modules(&root);
        let outside = test_support::scratch("module-of-elsewhere");
        let file = outside.join("Outside.java");
        write_source(&file);

        assert_eq!(
            module_of_tests(&model, &of_class("Outside"), Some(file.as_path())),
            None
        );
    }

    #[test]
    fn a_class_in_the_test_roots_of_two_modules_names_no_module() {
        let root = test_support::scratch("module-of-both");
        let model = three_modules(&root);
        write_source(&root.join("core/src/test/java/hudson/Shared.java"));
        write_source(&root.join("test/src/test/java/hudson/Shared.java"));

        assert_eq!(
            module_of_tests(&model, &of_class("hudson.Shared"), None),
            None
        );
    }

    #[test]
    fn a_project_of_one_module_names_no_module() {
        let root = test_support::scratch("module-of-single");
        let mut model = three_modules(&root);
        model
            .modules
            .retain(|module| module.id.ends_with("jenkins-core:1.0"));
        write_source(&root.join("core/src/test/java/hudson/UtilTest.java"));

        assert_eq!(
            module_of_tests(&model, &of_class("hudson.UtilTest"), None),
            None
        );
    }

    #[test]
    fn a_test_of_a_class_runs_maven_in_its_module_with_pl_and_am() {
        let (root, tool) = maven_tool("module-of-class", false);
        let model = three_modules(&root);
        write_source(&root.join("core/src/test/java/hudson/UtilTest.java"));
        let mut selection = of_class("hudson.UtilTest");
        selection.module = module_of_tests(&model, &selection, None);
        let hook = TestHook {
            port: 1,
            token: "token".into(),
        };

        let args = arguments(&tool.test_command(&root, &selection, &hook).unwrap());

        let pl = args
            .iter()
            .position(|arg| arg == "-pl")
            .expect("a -pl selector");
        assert_eq!(args[pl + 1], "org.jenkins:jenkins-core");
        assert!(args.iter().any(|arg| arg == "-am"), "{args:?}");
        assert!(
            args.iter().any(|arg| arg == "-Dtest=hudson.UtilTest"),
            "{args:?}"
        );
    }

    #[test]
    fn a_file_of_the_root_names_the_root_only_in_its_test_roots() {
        let root = test_support::scratch("module-of-root");
        let model = three_modules(&root);
        let test = root.join("src/test/java/RootTest.java");
        write_source(&test);
        let loose = root.join("scratch/Loose.java");

        assert_eq!(
            module_of_tests(&model, &of_class("RootTest"), Some(test.as_path())).as_deref(),
            Some("org.jenkins:parent:1.0")
        );
        assert_eq!(
            module_of_tests(&model, &of_class("Loose"), Some(loose.as_path())),
            None,
            "a file of the root outside its test roots is covered by no module"
        );
    }

    #[test]
    fn a_model_the_tool_has_not_resolved_names_no_module_for_maven() {
        let root = test_support::scratch("module-of-unresolved");
        let mut model = three_modules(&root);
        model.resolved = false;
        write_source(&root.join("core/src/test/java/hudson/UtilTest.java"));

        assert_eq!(
            module_of_tests(&model, &of_class("hudson.UtilTest"), None),
            None,
            "the ids of the POM files alone may not be the ones the reactor knows"
        );
    }
}
