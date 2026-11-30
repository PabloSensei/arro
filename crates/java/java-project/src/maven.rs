use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base::{Cancel, Result};
use proc_sup::ProcessSpec;
use project_model::{
    BuildGroup, BuildModule, BuildSelection, BuildSystem, BuildTask, Exclusion, FileEdit,
    MAIN_UNIT, Module, ModuleDependencies, PathEntry, PathKind, ProjectModel, RecordedTask,
    TEST_UNIT, TaskOptions, ToolHome, ToolProgress, ToolSetup, Unit, cache_file,
};
use serde::Deserialize;

use crate::BuildEnv;
use crate::dependencies::{ReportTrees, exclude_in_pom};
use crate::env::{run_tool, sync_directory};
use crate::fingerprint::{BuildStamp, has_classes};
use crate::maven_download;
use crate::pom::scan_poms;
use crate::tool_download;
use crate::tool_home::{self, Tool};

pub use crate::tool_home::{
    MissingTool as MissingMaven, ToolLocation as MavenHome, ToolOrigin as MavenOrigin,
};

const EXTENSION: &str = "maven-ext.jar";
/// The earliest phase with no plugin bound to it: the extension does its work before any
/// plugin runs, and the phase must not touch the project (G0 decision).
const MODEL_PHASE: &str = "pre-clean";
/// Classes and resources are in place at this phase, nothing gets packaged or tested.
const ASSEMBLE_PHASE: &str = "process-classes";
/// The lifecycle phases people run by hand.
const PHASES: &[&str] = &[
    "clean", "validate", "compile", "test", "package", "verify", "install",
];

/// The user properties that leave the code checks a project binds to its lifecycle out
/// of the build. The IDE starts these builds for itself, so a style, license or static
/// analysis failure must not stop a run, a test or a build. The tasks and goals the user
/// types are not changed: they run as written.
const SKIP_CODE_CHECKS: &[&str] = &[
    "-Dcheckstyle.skip=true",
    "-Dspring-javaformat.skip=true",
    "-Dpmd.skip=true",
    "-Dcpd.skip=true",
    "-Dspotbugs.skip=true",
    "-Dspotless.check.skip=true",
    "-Dlicense.skip=true",
    "-Drat.skip=true",
    "-Dmaven.javadoc.skip=true",
    "-Denforcer.skip=true",
    "-Djapicmp.skip=true",
    "-Dformatter.skip=true",
    "-Dsortpom.skip=true",
];

/// The folder of the downloaded copies under the data folder of the IDE.
const MAVEN: &str = "maven";

#[cfg(windows)]
const WRAPPERS: &[&str] = &["mvnw.cmd", "mvnw.bat"];
#[cfg(not(windows))]
const WRAPPERS: &[&str] = &["mvnw"];
#[cfg(windows)]
const PROGRAMS: &[&str] = &["mvn.cmd", "mvn.bat"];
#[cfg(not(windows))]
const PROGRAMS: &[&str] = &["mvn"];

/// The names of the scripts and the folder of the downloaded copies of Maven.
const TOOL: Tool = Tool {
    folder: MAVEN,
    label: "Maven",
    wrappers: WRAPPERS,
    programs: PROGRAMS,
};

/// `mvnw` of the project first: it pins the version the project was written for. The
/// homes the settings name, the bundled copy and `PATH` are tried after it.
pub fn find_maven(root: &Path) -> Option<PathBuf> {
    TOOL.wrappers
        .iter()
        .map(|name| root.join(name))
        .find(|wrapper| wrapper.is_file())
        .or_else(|| {
            tool_home::on_path(env::var_os("PATH").as_deref(), &TOOL).map(|found| found.program)
        })
}

/// The order of the automatic search: the wrapper of the project, the home of the
/// settings, the copy the IDE downloaded, and then `PATH`. The other kinds name one
/// source only. `path` is the search path; `None` means the machine has no `PATH`.
pub fn find_maven_home(
    root: &Path,
    configured: Option<&Path>,
    data_dir: &Path,
    path: Option<&OsStr>,
    kind: ToolHome,
) -> std::result::Result<MavenHome, MissingMaven> {
    tool_home::find(&TOOL, root, configured, data_dir, path, kind)
}

/// The newest copy of Maven the IDE downloaded, `<data>/tools/maven/<version>`, when it
/// carries the program.
pub fn bundled_home(data_dir: &Path) -> Option<PathBuf> {
    tool_download::newest_home(data_dir, MAVEN, PROGRAMS)
}

/// What Maven itself prints, the plugins that echo a child process included, reaches the
/// console as UTF-8: without these a JVM whose output is a pipe writes in the code page of
/// Windows, and Cyrillic and symbols turn into `?`. The `sun.*` pair is what JDK 8 and 17
/// read, the other pair later versions.
const OUTPUT_ENCODING: &str = "-Dsun.stdout.encoding=UTF-8 -Dsun.stderr.encoding=UTF-8                                -Dstdout.encoding=UTF-8 -Dstderr.encoding=UTF-8";

/// `MAVEN_OPTS` for a command: the options of the user, then the output encoding unless
/// the user chose one.
fn maven_opts(user: Option<&str>) -> String {
    let encoding = OUTPUT_ENCODING
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match user.map(str::trim).filter(|user| !user.is_empty()) {
        Some(user) if user.contains("stdout.encoding") => user.to_owned(),
        Some(user) => format!("{user} {encoding}"),
        None => encoding,
    }
}

pub struct Maven {
    pub(crate) env: BuildEnv,
    /// The inputs of a build that started and has not reported success yet.
    stamp: BuildStamp,
    /// The home the user chose in this session, which wins over the settings file.
    chosen: Mutex<Option<PathBuf>>,
}

impl Maven {
    pub fn new(env: BuildEnv) -> Self {
        Self {
            env,
            stamp: BuildStamp::new(),
            chosen: Mutex::new(None),
        }
    }

    /// The home of the Maven of this project, in the order the settings name.
    pub fn resolve(&self, root: &Path) -> std::result::Result<MavenHome, MissingMaven> {
        let settings = &self.env.build_tools.first;
        let chosen = self
            .chosen
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let (kind, configured) = match &chosen {
            Some(home) => (ToolHome::Custom, Some(home.as_path())),
            None => (
                settings.chosen_home_kind(),
                settings.home_path().map(Path::new),
            ),
        };
        find_maven_home(
            root,
            configured,
            &self.env.data_dir(),
            env::var_os("PATH").as_deref(),
            kind,
        )
    }

    pub(crate) fn command(&self, root: &Path) -> Result<ProcessSpec> {
        let settings = &self.env.build_tools.first;
        let maven = self.resolve(root)?.program;
        // A wrapper that came without the execute bit, from an archive made on Windows or
        // from a copy, is made runnable here and the output of the build says so.
        let note = crate::wrapper::prepare(&maven)?;
        let jdk = self.env.project_jdk(root)?;
        let selection = crate::build_selection::load_selection(root);
        let mut spec = ProcessSpec::new(maven)
            .cwd(root)
            .args(["-B", "-ntp"])
            .label("Build tool");
        if let Some(note) = note {
            spec = spec.note(note);
        }
        if settings.offline {
            spec = spec.arg("-o");
        }
        if settings.update_snapshots {
            spec = spec.arg("-U");
        }
        if let Some(file) = settings.settings_path() {
            spec = spec.arg("-s").arg(file);
        }
        let options = project_model::BuildToolSettings::path(&settings.vm_options)
            .map(str::to_owned)
            .or_else(|| std::env::var("MAVEN_OPTS").ok());
        spec = spec.env("MAVEN_OPTS", maven_opts(options.as_deref()));
        // Every command of every window and provider goes through here, so the chosen
        // profiles reach a build, a task, the tests and the import alike.
        Ok(self
            .env
            .apply(spec, &jdk)
            .args(&self.env.maven_args)
            .args(crate::build_selection::profile_args(&selection)))
    }

    /// Where the fingerprint of the last successful build waits.
    fn stamp_file(&self, root: &Path) -> PathBuf {
        cache_file(&self.env.cache_root(), root).with_file_name("build-stamp")
    }

    /// The flags that leave the code checks of the project out of this command, when the
    /// switch of the Build Tools page is on. Every command the IDE starts for itself goes
    /// through here: a build before a launch, a test, Build Project, Recompile.
    pub(crate) fn skipping_checks(&self, spec: ProcessSpec) -> ProcessSpec {
        if self.env.build_tools.skip_code_checks {
            spec.args(SKIP_CODE_CHECKS)
        } else {
            spec
        }
    }
}

impl BuildSystem for Maven {
    fn task_icon(&self) -> &'static str {
        "run/maven"
    }

    fn tool_name(&self) -> &'static str {
        "Maven"
    }

    fn detect(&self, root: &Path) -> bool {
        root.join("pom.xml").is_file()
    }

    fn scan(&self, root: &Path) -> Result<ProjectModel> {
        scan_poms(root)
    }

    fn sync(&self, root: &Path, cancel: &Cancel) -> Result<ProjectModel> {
        let extension = self.env.helpers_dir()?.join(EXTENSION);
        if !extension.is_file() {
            return Err(format!("no helper at {}", extension.display()).into());
        }
        let directory = cache_file(&self.env.cache_root(), root).with_file_name("sync");
        let directory = sync_directory(&directory)?;
        let report = directory.join("maven.json");
        let spec = self
            .command(root)?
            .arg(format!("-Dmaven.ext.class.path={}", extension.display()))
            .arg(format!("-Dide.model.out={}", report.display()))
            .arg(MODEL_PHASE);
        let read = run_tool(&spec, cancel).and_then(|_| Ok(fs::read(&report)?));
        fs::remove_dir_all(&directory).ok();
        let mut model = parse_report(&read?, root)?;
        model.profiles = crate::pom::module_profiles(&model.modules);
        Ok(model)
    }

    fn missing_tool(&self, root: &Path) -> Option<ToolSetup> {
        let missing = self.resolve(root).err()?;
        Some(ToolSetup {
            name: "Maven".into(),
            title: "Maven not found".into(),
            text: format!(
                "{missing}. Download Apache Maven from Maven Central or choose a Maven home folder."
            ),
            download: Some("Download Maven".into()),
            choose: Some("Choose Maven home\u{2026}".into()),
            create_wrapper: None,
            use_downloaded: None,
            settings: Some(("Build Tools \u{2192} Maven".into(), "build_tool_first_home")),
        })
    }

    fn install_tool(&self, progress: &ToolProgress, cancel: &Cancel) -> Result<Option<PathBuf>> {
        let home = maven_download::download(
            maven_download::REPOSITORY,
            &self.env.data_dir(),
            None,
            progress,
            cancel,
        )?;
        Ok(Some(home))
    }

    fn use_home(&self, home: &Path) {
        *self
            .chosen
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(home.to_path_buf());
    }

    fn tool_bin(&self) -> Option<PathBuf> {
        bundled_home(&self.env.data_dir()).map(|home| home.join("bin"))
    }

    fn terminal_path(&self) -> bool {
        self.env.build_tools.first.terminal_path
    }

    fn assemble(&self, root: &Path) -> Result<ProcessSpec> {
        Ok(self
            .skipping_checks(self.command(root)?)
            .arg(ASSEMBLE_PHASE))
    }

    fn assemble_if_needed(&self, root: &Path) -> Result<Option<ProcessSpec>> {
        // The same phase as a full assemble: plugins bound to process-classes (bytecode
        // enhancers) must run too. Online, so a new dependency in the POM still resolves.
        self.stamp
            .needed(root, &self.stamp_file(root), has_classes(root), || {
                self.assemble(root)
            })
    }

    fn built(&self, root: &Path) {
        self.stamp.built(root, &self.stamp_file(root));
    }

    fn build(&self, root: &Path, tests: bool) -> Result<ProcessSpec> {
        let spec = self.skipping_checks(self.command(root)?).arg("compile");
        Ok(if tests {
            spec.arg("test-compile")
        } else {
            spec
        })
    }

    fn compile(&self, root: &Path, module: Option<&Module>) -> Result<ProcessSpec> {
        let spec = self.skipping_checks(self.command(root)?);
        let directory = module
            .map(|module| module.dir.strip_prefix(root).unwrap_or(&module.dir))
            .filter(|directory| !directory.as_os_str().is_empty());
        Ok(match directory {
            // `-am` builds the modules it depends on too, as the reactor would.
            Some(directory) => spec.arg("-pl").arg(directory).arg("-am").arg("compile"),
            None => spec.arg("compile"),
        })
    }

    fn rebuild(&self, root: &Path, tests: bool) -> Result<ProcessSpec> {
        let spec = self
            .skipping_checks(self.command(root)?)
            .arg("clean")
            .arg("compile");
        Ok(if tests {
            spec.arg("test-compile")
        } else {
            spec
        })
    }

    fn generates_sources(&self) -> bool {
        true
    }

    fn generate_sources(&self, root: &Path) -> Result<Option<ProcessSpec>> {
        Ok(Some(
            self.skipping_checks(self.command(root)?)
                .arg("generate-sources"),
        ))
    }

    fn tasks(&self, _model: &ProjectModel) -> Vec<String> {
        PHASES.iter().map(|phase| (*phase).to_owned()).collect()
    }
    fn task_tree(&self, model: &ProjectModel) -> Vec<BuildModule> {
        let mut modules: Vec<&Module> = model.modules.iter().collect();
        // The root module comes first; the rest keep the order of the files.
        modules.sort_by_key(|module| module.dir != model.root);
        modules
            .into_iter()
            .map(|module| {
                let lifecycle = PHASES
                    .iter()
                    .map(|phase| BuildTask {
                        name: (*phase).to_owned(),
                        program: false,
                    })
                    .collect();
                let mut groups = vec![BuildGroup {
                    name: "Lifecycle".into(),
                    tasks: lifecycle,
                }];
                if has_spring_boot(module) {
                    groups.push(BuildGroup {
                        name: "Plugins".into(),
                        tasks: vec![BuildTask {
                            name: "spring-boot:run".into(),
                            program: true,
                        }],
                    });
                }
                if has_quarkus(module) {
                    groups.push(BuildGroup {
                        name: "Quarkus".into(),
                        tasks: vec![BuildTask {
                            name: "quarkus:dev".into(),
                            program: true,
                        }],
                    });
                }
                BuildModule {
                    id: module.id.clone(),
                    name: module.name.clone(),
                    groups,
                }
            })
            .collect()
    }

    fn task(&self, root: &Path, task: &str) -> Result<ProcessSpec> {
        Ok(self.command(root)?.arg(task))
    }

    fn task_in(
        &self,
        root: &Path,
        module: Option<&Module>,
        task: &str,
        options: TaskOptions,
    ) -> Result<ProcessSpec> {
        let spec = self
            .command(root)?
            .args(run_args(root, module, task, options));
        // The application the plugin starts may read its input, as a console program does.
        Ok(
            match task.ends_with("spring-boot:run") || task.ends_with("quarkus:dev") {
                true => spec.input(),
                false => spec,
            },
        )
    }

    fn goal(&self, root: &Path, line: &str, options: TaskOptions) -> Result<ProcessSpec> {
        let mut spec = self.command(root)?;
        let mut runs_program = false;
        for word in line.split_whitespace() {
            runs_program |= word.ends_with("spring-boot:run") || word.ends_with("quarkus:dev");
            spec = spec.arg(word);
        }
        if options.skip_tests {
            spec = spec.arg("-DskipTests");
        }
        Ok(match runs_program {
            true => spec.input(),
            false => spec,
        })
    }

    fn debug_task_in(
        &self,
        root: &Path,
        module: Option<&Module>,
        task: &str,
        options: TaskOptions,
    ) -> Result<ProcessSpec> {
        let spec = self.task_in(root, module, task, options)?;
        if task.ends_with("spring-boot:run") {
            // The application starts inside Maven: the debug agent belongs on that JVM.
            return Ok(spec.arg(
                "-Dspring-boot.run.jvmArguments=-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=*:0",
            ));
        }
        Ok(spec)
    }

    fn supports_skip_tests(&self) -> bool {
        true
    }

    fn selection(&self, root: &Path) -> BuildSelection {
        crate::build_selection::load_selection(root)
    }

    fn choose(&self, root: &Path, selection: &BuildSelection) -> Result {
        crate::build_selection::save_selection(root, selection)
    }

    fn supports_profiler(&self) -> bool {
        true
    }

    /// The run goal gets the flag through `spring-boot.run.jvmArguments`, the tests
    /// through the `argLine` of Surefire.
    fn profile_task_in(
        &self,
        root: &Path,
        module: Option<&Module>,
        task: &str,
        options: TaskOptions,
    ) -> Result<Option<RecordedTask>> {
        let recording = crate::profile::recording_file(&self.env.cache_root(), &task_slug(task))?;
        let flag = crate::profile::recording_flag(&recording);
        let spec = self
            .command(root)?
            .args(run_args(root, module, task, options));
        let Some(argument) = profile_argument(task, &flag, crate::test_runs::has_argline(root))
        else {
            return Ok(None);
        };
        let spec = match task.ends_with("spring-boot:run") {
            true => spec.input(),
            false => spec,
        }
        .arg(argument);
        Ok(Some(RecordedTask {
            program: spec,
            recording,
        }))
    }

    fn profile_report(
        &self,
        recording: &Path,
        model: &ProjectModel,
    ) -> Result<lang_api::ProfileReport> {
        crate::profile::report_of(&self.env, recording, model)
    }

    fn profile_recordings(&self, _model: &ProjectModel) -> Result<Vec<lang_api::ProfileRecording>> {
        Ok(crate::profile::recordings(&self.env.cache_root()))
    }

    fn profile_run_recordings(&self, recording: &Path) -> Vec<PathBuf> {
        crate::profile::run_recordings(recording)
    }

    fn exclude(
        &self,
        _root: &Path,
        _module: &Module,
        build_file: &Path,
        request: &Exclusion,
        text: &str,
    ) -> Result<Option<FileEdit>> {
        Ok(exclude_in_pom(text, request, build_file))
    }

    fn failure_reason(&self, output: &str) -> Option<String> {
        crate::failure::reason(output)
    }
}

/// The reactor arguments for one module: `-pl` from the root, which works with a wrapper
/// there. A module outside the root, which a POM may still name, is read by its own file.
fn module_args(root: &Path, module: Option<&Module>) -> Vec<String> {
    let Some(module) = module else {
        return Vec::new();
    };
    let directory = module.dir.strip_prefix(root).unwrap_or(&module.dir);
    if directory.as_os_str().is_empty() {
        return Vec::new();
    }
    if module.dir.starts_with(root) {
        return vec!["-pl".into(), directory.display().to_string()];
    }
    vec![
        "-f".into(),
        module.dir.join("pom.xml").display().to_string(),
    ]
}

/// The arguments of a task of a module, with the flag that leaves the tests out.
fn run_args(root: &Path, module: Option<&Module>, task: &str, options: TaskOptions) -> Vec<String> {
    let mut args = module_args(root, module);
    args.push(task.to_owned());
    if options.skip_tests {
        args.push("-DskipTests".into());
    }
    args
}

/// The argument that puts the recording flag into the JVM of a task. The run goal starts
/// its JVMs through `spring-boot.run.jvmArguments`, the tests through Surefire's
/// `argLine`, which keeps the flags of the project through `@{argLine}`.
fn profile_argument(task: &str, flag: &str, keep_argline: bool) -> Option<String> {
    if task.ends_with("spring-boot:run") {
        return Some(format!("-Dspring-boot.run.jvmArguments={flag}"));
    }
    if task == "test" {
        return Some(crate::test_runs::profile_argline(flag, keep_argline));
    }
    None
}

/// The name of a recording: the task without the punctuation a file name cannot keep.
fn task_slug(task: &str) -> String {
    task.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect()
}

/// Whether the module applies the Spring Boot plugin, so that its run goal exists.
fn has_spring_boot(module: &Module) -> bool {
    let Ok(text) = fs::read_to_string(module.dir.join("pom.xml")) else {
        return false;
    };
    text.contains("spring-boot-maven-plugin")
}

/// Whether the module applies a Quarkus plugin, so that its dev goal exists.
fn has_quarkus(module: &Module) -> bool {
    let Ok(text) = fs::read_to_string(module.dir.join("pom.xml")) else {
        return false;
    };
    text.contains("io.quarkus")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    tool_version: Option<String>,
    projects: Vec<ReportProject>,
}

/// The dependency trees of one module, one per scope.
///
/// The parser lives in [`crate::dependencies`], shared with the other tool.
/// The report of a `pom.xml` names the file it came from.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportProject {
    id: String,
    base_dir: PathBuf,
    #[serde(default)]
    build_file: Option<PathBuf>,
    source_roots: Vec<PathBuf>,
    test_source_roots: Vec<PathBuf>,
    #[serde(default)]
    resource_roots: Vec<PathBuf>,
    #[serde(default)]
    test_resource_roots: Vec<PathBuf>,
    output_dir: PathBuf,
    test_output_dir: PathBuf,
    compile_classpath: Vec<ReportEntry>,
    runtime_classpath: Vec<ReportEntry>,
    test_classpath: Vec<ReportEntry>,
    #[serde(default)]
    dependencies: ReportTrees,
    problems: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum ReportEntry {
    Module {
        module: String,
        path: PathBuf,
        built: bool,
    },
    Library {
        coordinates: String,
        path: Option<PathBuf>,
    },
}

impl ReportEntry {
    /// A library that did not resolve has no file, the report lists it among the problems.
    fn into_path(self) -> Option<PathEntry> {
        match self {
            Self::Module {
                module,
                path,
                built,
            } => Some(PathEntry {
                path,
                kind: PathKind::Module { id: module, built },
            }),
            Self::Library { coordinates, path } => Some(PathEntry {
                path: path?,
                kind: PathKind::Library { coordinates },
            }),
        }
    }
}

fn paths(entries: Vec<ReportEntry>) -> Vec<PathEntry> {
    entries
        .into_iter()
        .filter_map(ReportEntry::into_path)
        .collect()
}

fn parse_report(bytes: &[u8], root: &Path) -> Result<ProjectModel> {
    let report: Report = serde_json::from_slice(bytes)?;
    let mut problems = Vec::new();
    let modules = report.projects.into_iter().map(|project| {
        problems.extend(project.problems);
        let name = project
            .id
            .split(':')
            .nth(1)
            .unwrap_or(&project.id)
            .to_owned();
        let main_output = PathEntry {
            path: project.output_dir.clone(),
            kind: PathKind::File,
        };
        let mut test_paths = vec![main_output];
        test_paths.extend(paths(project.test_classpath));
        // The build folder holds what the compiler writes, generated sources included.
        let build_dir = project.output_dir.parent().map(Path::to_path_buf);
        let mut generated_roots: Vec<PathBuf> = project
            .source_roots
            .iter()
            .chain(project.test_source_roots.iter())
            .filter(|source| {
                build_dir
                    .as_ref()
                    .is_some_and(|dir| source.starts_with(dir))
            })
            .cloned()
            .collect();
        generated_roots.dedup();
        let excluded_roots: Vec<PathBuf> = build_dir.into_iter().collect();
        let build_file = project.build_file.clone();
        let main = Unit {
            name: MAIN_UNIT.into(),
            source_roots: project.source_roots,
            resource_roots: project.resource_roots,
            output_dirs: vec![project.output_dir],
            compile_paths: paths(project.compile_classpath),
            runtime_paths: paths(project.runtime_classpath),
        };
        let test = Unit {
            name: TEST_UNIT.into(),
            source_roots: project.test_source_roots,
            resource_roots: project.test_resource_roots,
            output_dirs: vec![project.test_output_dir],
            compile_paths: test_paths.clone(),
            runtime_paths: test_paths,
        };
        let dependencies = ModuleDependencies {
            module: project.id.clone(),
            build_file: project.build_file,
            scopes: project.dependencies.into_scopes(),
        };
        (
            Module {
                id: project.id,
                name,
                dir: project.base_dir,
                build_file,
                generated_roots,
                excluded_roots,
                units: vec![main, test],
            },
            dependencies,
        )
    });
    let pairs: Vec<(Module, ModuleDependencies)> = modules.collect();
    let (modules, dependencies): (Vec<Module>, Vec<ModuleDependencies>) = pairs.into_iter().unzip();
    Ok(ProjectModel {
        root: root.to_owned(),
        tool: "maven".into(),
        tool_version: report.tool_version,
        modules,
        dependencies,
        profiles: Vec::new(),
        resolved: true,
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::{fingerprint, read_stamp};
    use base::program::cmd_script;

    const REPORT: &str = r#"{
      "schema": 1, "tool": "maven", "toolVersion": "3.9.16", "javaVersion": "17",
      "projects": [{
        "id": "demo:app:1.0", "packaging": "jar", "baseDir": "C:/p/app",
        "buildFile": "C:/p/app/pom.xml",
        "sourceRoots": ["C:/p/app/src/main/java"],
        "testSourceRoots": ["C:/p/app/src/test/java"],
        "resourceRoots": ["C:/p/app/src/main/resources"],
        "outputDir": "C:/p/app/target/classes",
        "testOutputDir": "C:/p/app/target/test-classes",
        "compileClasspath": [
          {"kind": "module", "module": "demo:core:1.0", "path": "C:/p/core/target/classes",
           "built": false}
        ],
        "runtimeClasspath": [
          {"kind": "library", "coordinates": "g:a:jar:1", "path": "C:/r/a.jar"},
          {"kind": "library", "coordinates": "g:gone:jar:1", "path": null}
        ],
        "testClasspath": [
          {"kind": "library", "coordinates": "g:t:jar:1", "path": "C:/r/t.jar"}
        ],
        "dependencies": {
          "compile": [{
            "coordinates": "org.springframework.boot:spring-boot-starter-web:3.5.0",
            "scope": "compile", "path": "C:/r/starter.jar",
            "children": [
              {"coordinates": "org.springframework:spring-web:6.2.0", "scope": "compile",
               "requested": "org.springframework:spring-web:6.1.0", "path": "C:/r/web.jar"},
              {"coordinates": "com.fasterxml.jackson.core:jackson-databind:2.15.0",
               "scope": "compile", "winner": "com.fasterxml.jackson.core:jackson-databind:2.17.0",
               "path": "C:/r/old-databind.jar"}
            ]
          }],
          "runtime": [{
            "coordinates": "org.springframework.boot:spring-boot-starter-web:3.5.0",
            "scope": "compile",
            "children": [
              {"coordinates": "org.springframework:spring-web:6.2.0", "scope": "compile"}
            ]
          }],
          "test": [{
            "coordinates": "org.junit.jupiter:junit-jupiter:5.11.0", "scope": "test",
            "path": "C:/r/junit.jar"
          }]
        },
        "problems": ["not resolved: g:gone:jar:1"]
      }]
    }"#;

    #[test]
    fn an_unchanged_project_after_a_successful_build_needs_no_maven() {
        let root = test_support::scratch("maven-fast");
        fs::create_dir_all(root.join("src/main/java/demo")).unwrap();
        fs::write(root.join("pom.xml"), "<project/>").unwrap();
        fs::write(root.join("src/main/java/demo/App.java"), "class App {}").unwrap();
        fs::create_dir_all(root.join("target/classes/demo")).unwrap();
        fs::write(root.join("target/classes/demo/App.class"), b"class").unwrap();
        let tool = Maven::new(BuildEnv {
            cache_root: Some(root.join("cache")),
            ..BuildEnv::default()
        });

        tool.built(&root);

        assert!(
            tool.assemble_if_needed(&root).unwrap().is_none(),
            "the classes and the stamp make the build unnecessary"
        );
        fs::write(
            root.join("src/main/java/demo/App.java"),
            "class App { int value; }",
        )
        .unwrap();
        assert_ne!(
            fingerprint(&root).unwrap(),
            read_stamp(&tool.stamp_file(&root)).unwrap(),
            "a changed source makes the stamp old"
        );
    }

    #[test]
    fn a_report_becomes_a_model() {
        let model = parse_report(REPORT.as_bytes(), Path::new("C:/p")).unwrap();

        assert!(model.resolved);
        assert_eq!(model.tool_version.as_deref(), Some("3.9.16"));
        assert_eq!(model.problems, ["not resolved: g:gone:jar:1"]);
        let module = model.module("demo:app:1.0").unwrap();
        assert_eq!(module.name, "app");
        let main = module.unit(MAIN_UNIT).unwrap();
        let neighbour = PathKind::Module {
            id: "demo:core:1.0".into(),
            built: false,
        };
        assert_eq!(main.compile_paths[0].kind, neighbour);
        // The entry without a file is left out, not passed along as an empty path.
        assert_eq!(main.runtime_paths.len(), 1);
    }

    #[test]
    fn tests_see_the_main_output_first() {
        let model = parse_report(REPORT.as_bytes(), Path::new("C:/p")).unwrap();

        let paths = model.runtime_paths("demo:app:1.0", TEST_UNIT);

        let expected = [
            "C:/p/app/target/test-classes",
            "C:/p/app/target/classes",
            "C:/r/t.jar",
        ];
        assert_eq!(paths, expected.map(PathBuf::from));
    }

    #[test]
    fn a_broken_report_is_an_error() {
        assert!(parse_report(b"{}", Path::new("C:/p")).is_err());
    }

    #[test]
    fn the_report_keeps_the_dependency_tree_of_every_scope() {
        let model = parse_report(REPORT.as_bytes(), Path::new("C:/p")).unwrap();

        let module = model.module("demo:app:1.0").unwrap();
        assert_eq!(module.name, "app");
        let found = model.dependencies_of("demo:app:1.0").unwrap();
        assert_eq!(
            found.build_file.as_deref(),
            Some(Path::new("C:/p/app/pom.xml"))
        );
        let scopes: Vec<_> = found
            .scopes
            .iter()
            .map(|scope| scope.name.as_str())
            .collect();
        assert_eq!(scopes, ["compile", "runtime", "test"]);
        let compile = found.scope("compile").unwrap();
        let root = &compile.roots[0];
        assert_eq!(
            root.coordinates,
            "org.springframework.boot:spring-boot-starter-web:3.5.0"
        );
        assert_eq!(root.children.len(), 2);
        assert_eq!(
            root.children[0].requested.as_deref(),
            Some("org.springframework:spring-web:6.1.0"),
            "the version the build asks for stays next to the chosen one"
        );
        assert_eq!(
            root.children[1].winner.as_deref(),
            Some("com.fasterxml.jackson.core:jackson-databind:2.17.0"),
            "the edge that lost a conflict names the winner"
        );
        assert_eq!(
            root.children[1].requested_version(),
            None,
            "an edge without a requested version asks for nothing else"
        );
        assert_eq!(found.scope("test").unwrap().roots[0].scope, "test");
    }

    fn multi_module(name: &str, core_plugin: &str) -> PathBuf {
        let root = test_support::scratch(&format!("project-maven-tree-{name}"));
        fs::create_dir_all(root.join("core")).unwrap();
        fs::create_dir_all(root.join("app")).unwrap();
        fs::write(
            root.join("pom.xml"),
            "<project><groupId>demo</groupId><artifactId>parent</artifactId>\
             <version>1.0</version><modules><module>core</module>\
             <module>app/pom.xml</module></modules></project>",
        )
        .unwrap();
        fs::write(
            root.join("core/pom.xml"),
            format!(
                "<project><parent><groupId>demo</groupId><version>1.0</version></parent>\
                 <artifactId>core</artifactId>{core_plugin}</project>"
            ),
        )
        .unwrap();
        fs::write(
            root.join("app/pom.xml"),
            "<project><parent><groupId>demo</groupId><version>1.0</version></parent>\
             <artifactId>app</artifactId></project>",
        )
        .unwrap();
        root
    }

    #[test]
    fn the_tree_lists_the_root_module_first_and_its_lifecycle() {
        let root = multi_module("plain", "");
        let model = scan_poms(&root).unwrap();

        let tree = Maven::new(BuildEnv::default()).task_tree(&model);

        let names: Vec<_> = tree.iter().map(|module| module.name.as_str()).collect();
        assert_eq!(names, ["parent", "core", "app"]);
        assert_eq!(tree[0].groups[0].name, "Lifecycle");
        let phases: Vec<_> = tree[0].groups[0]
            .tasks
            .iter()
            .map(|task| task.name.as_str())
            .collect();
        assert_eq!(phases, PHASES);
        assert!(
            !tree[1].groups.iter().any(|group| group.name == "Plugins"),
            "no plugin means no run goal"
        );
    }

    #[test]
    fn a_spring_boot_module_gets_its_run_goal_only() {
        let plugin = "<build><plugins><plugin>\
                      <groupId>org.springframework.boot</groupId>\
                      <artifactId>spring-boot-maven-plugin</artifactId>\
                      </plugin></plugins></build>";
        let root = multi_module("boot", plugin);
        let model = scan_poms(&root).unwrap();

        let tree = Maven::new(BuildEnv::default()).task_tree(&model);

        let core = tree.iter().find(|module| module.name == "core").unwrap();
        let plugins = core
            .groups
            .iter()
            .find(|group| group.name == "Plugins")
            .expect("the plugin group is there");
        assert_eq!(plugins.tasks.len(), 1);
        assert_eq!(plugins.tasks[0].name, "spring-boot:run");
        assert!(plugins.tasks[0].program);
        let app = tree.iter().find(|module| module.name == "app").unwrap();
        assert!(!app.groups.iter().any(|group| group.name == "Plugins"));
    }

    #[test]
    fn a_quarkus_module_gets_its_dev_goal() {
        let plugin = "<build><plugins><plugin>\
                      <groupId>io.quarkus</groupId>\
                      <artifactId>quarkus-maven-plugin</artifactId>\
                      </plugin></plugins></build>";
        let root = multi_module("quarkus", plugin);
        let model = scan_poms(&root).unwrap();

        let tree = Maven::new(BuildEnv::default()).task_tree(&model);

        let core = tree.iter().find(|module| module.name == "core").unwrap();
        let quarkus = core
            .groups
            .iter()
            .find(|group| group.name == "Quarkus")
            .expect("the Quarkus group is there");
        assert_eq!(quarkus.tasks.len(), 1);
        assert_eq!(quarkus.tasks[0].name, "quarkus:dev");
        assert!(quarkus.tasks[0].program);
        let app = tree.iter().find(|module| module.name == "app").unwrap();
        assert!(!app.groups.iter().any(|group| group.name == "Quarkus"));
    }

    #[test]
    fn a_module_runs_from_the_reactor_root() {
        let root = Path::new("C:/p");
        let module = Module {
            id: "demo:core:1.0".into(),
            name: "core".into(),
            dir: PathBuf::from("C:/p/core"),
            ..Module::default()
        };

        assert_eq!(
            module_args(Path::new("C:/p/core"), Some(&module)),
            Vec::<String>::new(),
            "the root module needs no selector"
        );
        assert_eq!(
            module_args(root, Some(&module)),
            ["-pl".to_owned(), "core".to_owned()]
        );
        let outside = Module {
            dir: PathBuf::from("C:/other"),
            ..Module::default()
        };
        let args = module_args(root, Some(&outside));
        assert_eq!(args[0], "-f");
        assert_eq!(
            Path::new(&args[1]),
            PathBuf::from("C:/other").join("pom.xml"),
            "a module outside the root is read by its own file"
        );
    }

    #[test]
    fn the_skip_flag_joins_a_task_and_not_a_root_run() {
        let root = Path::new("C:/p");
        let module = Module {
            dir: PathBuf::from("C:/p/core"),
            ..Module::default()
        };
        let skip = TaskOptions { skip_tests: true };

        assert_eq!(
            run_args(root, Some(&module), "test", skip),
            [
                "-pl".to_owned(),
                "core".to_owned(),
                "test".to_owned(),
                "-DskipTests".to_owned()
            ]
        );
        assert_eq!(
            run_args(root, None, "compile", TaskOptions::default()),
            ["compile".to_owned()]
        );
    }

    #[test]
    fn a_recorded_task_takes_the_flag_of_its_kind() {
        let flag = "-XX:StartFlightRecording=filename=\"C:/cache/profiler/test-1.jfr\"";

        assert_eq!(
            profile_argument("spring-boot:run", flag, false).as_deref(),
            Some(format!("-Dspring-boot.run.jvmArguments={flag}").as_str())
        );
        assert_eq!(
            profile_argument("test", flag, false).as_deref(),
            Some(format!("-DargLine={flag}").as_str())
        );
        assert_eq!(
            profile_argument("test", flag, true).as_deref(),
            Some(format!("-DargLine=@{{argLine}} {flag}").as_str())
        );
        assert_eq!(profile_argument("compile", flag, false), None);
    }

    fn write_program(home: &Path) {
        let bin = home.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join(cmd_script("mvn")), b"@echo off\n").unwrap();
    }

    /// A program on `PATH`: a folder whose own file the search finds.
    fn write_program_file(directory: &Path) {
        fs::create_dir_all(directory).unwrap();
        fs::write(directory.join(cmd_script("mvn")), b"@echo off\n").unwrap();
    }

    fn search_path(directory: &Path) -> std::ffi::OsString {
        env::join_paths([directory]).unwrap()
    }

    #[test]
    fn the_wrapper_of_the_project_comes_before_every_other_home() {
        let root = test_support::TempDir::new("maven-order-wrapper");
        let data = test_support::TempDir::new("maven-order-data");
        let path = test_support::TempDir::new("maven-order-path");
        fs::write(root.path().join(cmd_script("mvnw")), b"@echo off\n").unwrap();
        let configured = root.path().join("configured");
        write_program(&configured);
        write_program(&data.path().join("tools/maven/3.9.9"));
        write_program_file(path.path());

        let found = find_maven_home(
            root.path(),
            Some(&configured),
            data.path(),
            Some(&search_path(path.path())),
            ToolHome::Auto,
        )
        .expect("a wrapper is there");

        assert_eq!(found.origin, MavenOrigin::Wrapper);
        assert_eq!(found.program, root.path().join(cmd_script("mvnw")));
    }

    /// The wrapper of a project that came without the execute bit is made runnable before
    /// the build starts, and the build output carries the line about it.
    #[cfg(unix)]
    #[test]
    fn a_wrapper_without_the_execute_bit_is_made_runnable() {
        let root = test_support::TempDir::new("maven-wrapper-bit");
        let script = root.path().join(cmd_script("mvnw"));
        fs::write(&script, "#!/bin/sh\n").unwrap();
        platform::set_mode(&script, 0o644).unwrap();
        let home = root.path().join("jdk");
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(home.join("bin").join("javac"), "").unwrap();
        fs::write(home.join("bin").join("java"), "").unwrap();
        fs::write(home.join("release"), "JAVA_VERSION=\"21.0.2\"\n").unwrap();
        let jdk = crate::Jdk::at(&home).unwrap();
        let data = test_support::TempDir::new("maven-wrapper-bit-data");
        let tool = Maven::new(BuildEnv {
            jdk: Some(jdk),
            data_dir: Some(data.path().to_path_buf()),
            ..BuildEnv::default()
        });

        let spec = tool.command(root.path()).unwrap();

        assert!(
            spec.notes().iter().any(|note| note.contains("mvnw")),
            "{:?}",
            spec.notes()
        );
        let mode = platform::mode(&script).unwrap();
        assert_eq!(mode & 0o111, 0o111);
    }

    /// A Maven of a project at a scratch root, with a program of this test binary and a
    /// JDK record, so a command can be planned without the machine's tools.
    fn checks_tool(name: &str, skip: bool) -> (PathBuf, Maven) {
        let root = test_support::scratch(&format!("maven-checks-{name}"));
        let home = root.join("maven");
        write_program(&home);
        let mut env = BuildEnv {
            jdk: Some(crate::Jdk {
                home: root.join("jdk"),
                version: "21.0.2".to_owned(),
                feature: 21,
            }),
            build_tools: project_model::BuildTools {
                skip_code_checks: skip,
                ..project_model::BuildTools::default()
            },
            ..BuildEnv::default()
        };
        env.build_tools.first.home_kind = ToolHome::Custom;
        env.build_tools.first.home = home.display().to_string();
        (root, Maven::new(env))
    }

    fn arguments(spec: &ProcessSpec) -> Vec<String> {
        spec.arguments()
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_builds_of_the_ide_skip_the_code_checks_of_the_project() {
        let (root, tool) = checks_tool("skip", true);

        let specs = [
            tool.assemble_if_needed(&root)
                .unwrap()
                .expect("the classes are not there"),
            tool.build(&root, true).unwrap(),
            tool.compile(&root, None).unwrap(),
            tool.rebuild(&root, false).unwrap(),
            tool.generate_sources(&root).unwrap().unwrap(),
        ];
        for spec in specs {
            let args = arguments(&spec);
            for flag in [
                "-Dcheckstyle.skip=true",
                "-Dspring-javaformat.skip=true",
                "-Dspotbugs.skip=true",
                "-Dlicense.skip=true",
            ] {
                assert!(args.iter().any(|arg| arg == flag), "{flag} in {args:?}");
            }
        }
    }

    #[test]
    fn a_task_or_a_goal_of_the_user_runs_as_written() {
        let (root, tool) = checks_tool("explicit", true);

        let task = tool
            .task_in(&root, None, "verify", project_model::TaskOptions::default())
            .unwrap();
        let goal = tool
            .goal(&root, "clean verify", project_model::TaskOptions::default())
            .unwrap();

        for spec in [task, goal] {
            assert!(
                arguments(&spec)
                    .iter()
                    .all(|argument| !argument.starts_with("-D") || !argument.contains("skip")),
                "the flags of the IDE are not in {:?}",
                arguments(&spec)
            );
        }
    }

    #[test]
    fn the_switch_off_keeps_the_flags_of_the_builds_out() {
        let (root, tool) = checks_tool("off", false);

        let args = arguments(&tool.build(&root, false).unwrap());

        assert!(
            args.iter()
                .all(|arg| !arg.starts_with("-Dcheckstyle")
                    && !arg.starts_with("-Dspring-javaformat")),
            "{args:?}"
        );
    }

    #[test]
    fn a_failed_maven_build_names_the_goal_that_broke() {
        let (_, tool) = checks_tool("reason", true);
        let output = "\
[INFO] BUILD FAILURE
[ERROR] Failed to execute goal io.spring.javaformat:spring-javaformat-maven-plugin:0.0.47:validate \
(default) on project petclinic: Formatting violations found
[ERROR] Re-run Maven using the -X switch
";

        assert_eq!(
            BuildSystem::failure_reason(&tool, output).as_deref(),
            Some(
                "[ERROR] Failed to execute goal io.spring.javaformat:\
                 spring-javaformat-maven-plugin:0.0.47:validate (default) on project petclinic: \
                 Formatting violations found"
            )
        );
    }

    #[test]
    fn the_configured_home_comes_next_then_the_bundled_copy_then_path() {
        let root = test_support::TempDir::new("maven-order-configured");
        let data = test_support::TempDir::new("maven-order-bundled");
        let path = test_support::TempDir::new("maven-order-path-only");
        let configured = root.path().join("configured");
        let bundled = data.path().join("tools/maven/3.9.10");
        write_program(&configured);
        write_program(&bundled);
        write_program_file(path.path());
        let search = search_path(path.path());

        let found = find_maven_home(
            root.path(),
            Some(&configured),
            data.path(),
            Some(&search),
            ToolHome::Auto,
        )
        .unwrap();
        assert_eq!(found.origin, MavenOrigin::Configured);
        assert_eq!(found.home, configured);

        fs::remove_dir_all(&configured).unwrap();
        let found = find_maven_home(
            root.path(),
            Some(&configured),
            data.path(),
            Some(&search),
            ToolHome::Auto,
        )
        .unwrap();
        assert_eq!(found.origin, MavenOrigin::Bundled);
        assert_eq!(found.home, bundled, "the newest downloaded version wins");

        fs::remove_dir_all(data.path().join("tools")).unwrap();
        let found = find_maven_home(
            root.path(),
            Some(&configured),
            data.path(),
            Some(&search),
            ToolHome::Auto,
        )
        .unwrap();
        assert_eq!(found.origin, MavenOrigin::Path);
        assert_eq!(found.program, path.path().join(cmd_script("mvn")));
    }

    #[test]
    fn a_missing_maven_offers_a_download_and_the_settings() {
        let root = test_support::TempDir::new("maven-missing");
        let data = test_support::TempDir::new("maven-missing-data");
        let mut env = BuildEnv {
            data_dir: Some(data.path().to_path_buf()),
            ..BuildEnv::default()
        };
        env.build_tools.first.home_kind = ToolHome::Custom;
        let tool = Maven::new(env);

        let setup = tool
            .missing_tool(root.path())
            .expect("no home is chosen, so Maven is missing");

        assert_eq!(setup.name, "Maven");
        assert_eq!(setup.title, "Maven not found");
        assert_eq!(setup.download.as_deref(), Some("Download Maven"));
        assert_eq!(setup.choose.as_deref(), Some("Choose Maven home\u{2026}"));
        assert_eq!(
            setup.settings.as_ref().map(|(_, id)| *id),
            Some("build_tool_first_home")
        );
        assert!(
            setup.text.contains("no Maven home is chosen"),
            "{}",
            setup.text
        );
    }

    #[test]
    fn an_explicit_kind_ignores_the_other_homes() {
        let root = test_support::TempDir::new("maven-kind");
        let data = test_support::TempDir::new("maven-kind-data");
        let path = test_support::TempDir::new("maven-kind-path");
        let configured = root.path().join("configured");
        write_program(&configured);
        write_program(&data.path().join("tools/maven/3.9.9"));
        write_program_file(path.path());
        let search = search_path(path.path());

        let bundled = find_maven_home(
            root.path(),
            Some(&configured),
            data.path(),
            Some(&search),
            ToolHome::Bundled,
        )
        .unwrap();
        assert_eq!(bundled.origin, MavenOrigin::Bundled);
        assert_eq!(bundled.home, data.path().join("tools/maven/3.9.9"));

        let on_path = find_maven_home(
            root.path(),
            Some(&configured),
            data.path(),
            Some(&search),
            ToolHome::Path,
        )
        .unwrap();
        assert_eq!(on_path.origin, MavenOrigin::Path);
        assert_eq!(on_path.program, path.path().join(cmd_script("mvn")));

        let missing = find_maven_home(
            root.path(),
            Some(&root.path().join("nowhere")),
            data.path(),
            Some(&search),
            ToolHome::Custom,
        )
        .expect_err("the chosen folder has no program");
        assert!(
            missing.to_string().contains(&cmd_script("mvn")),
            "{missing}"
        );
    }

    #[test]
    fn maven_prints_its_output_as_utf8_after_the_options_of_the_user() {
        let plain = super::maven_opts(None);
        assert!(plain.contains("-Dstdout.encoding=UTF-8"));
        assert!(plain.contains("-Dsun.stdout.encoding=UTF-8"));
        assert!(!plain.contains("  "));
        let with_user = super::maven_opts(Some("-Xmx2g"));
        assert!(with_user.starts_with("-Xmx2g -Dsun.stdout.encoding=UTF-8"));
        let chosen = super::maven_opts(Some("-Dstdout.encoding=Cp1251"));
        assert_eq!(chosen, "-Dstdout.encoding=Cp1251");
    }
}
