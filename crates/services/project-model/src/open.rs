use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use base::{Cancel, Result, Snapshot};
use proc_sup::ProcessSpec;
use workspace_core::{EventBus, Subscription};

use crate::{BuildModule, BuildSelection, Exclusion, FileEdit, Module, ProjectModel, cache};

const EVENT_QUEUE: usize = 16;

/// One tool that knows how to read and build a project.
pub trait BuildSystem: Send + Sync {
    /// Whether this tool builds the project in `root`.
    fn detect(&self, root: &Path) -> bool;

    /// Reads project files without running anything, to have something to show at once.
    fn scan(&self, root: &Path) -> Result<ProjectModel>;

    /// Asks the tool for the full model. May take a long time and blocks.
    fn sync(&self, root: &Path, cancel: &Cancel) -> Result<ProjectModel>;

    /// What the window offers when [`BuildSystem::sync`] failed because the tool of the
    /// project is not installed. `None` when the tool is there, so the failure has
    /// another reason.
    fn missing_tool(&self, root: &Path) -> Option<crate::ToolSetup> {
        let _ = root;
        None
    }

    /// Downloads and installs the missing tool of the project. Blocks; `progress` follows
    /// the bytes, `cancel` stops the work. Returns the home of the installed tool, or
    /// `None` when the tool itself reads the folder it was given.
    fn install_tool(
        &self,
        _progress: &crate::ToolProgress,
        _cancel: &Cancel,
    ) -> Result<Option<PathBuf>> {
        Err("this tool cannot be installed".into())
    }

    /// Uses `home` as the folder of the tool from now on, for this session.
    fn use_home(&self, _home: &Path) {}

    /// Writes the wrapper of the project with the tool the IDE found or downloaded.
    /// Blocks; the progress follows a download of the tool, `cancel` stops the work.
    /// `None` when the wrapper is the result and no home changes.
    fn create_wrapper(
        &self,
        _progress: &crate::ToolProgress,
        _cancel: &Cancel,
    ) -> Result<Option<PathBuf>> {
        Err("this tool cannot write a wrapper".into())
    }

    /// Uses the downloaded copy of the tool without writing a wrapper. Blocks; the
    /// progress follows a download of the tool, `cancel` stops the work.
    fn use_downloaded(
        &self,
        _progress: &crate::ToolProgress,
        _cancel: &Cancel,
    ) -> Result<Option<PathBuf>> {
        Err("this tool cannot be downloaded".into())
    }

    /// The bytes of a distribution the wrapper needs while the sync downloads it.
    fn wrapper_progress(&self) -> Option<Arc<crate::ToolProgress>> {
        None
    }

    /// The folder of the programs of a tool the IDE downloaded, when it has one.
    fn tool_bin(&self) -> Option<PathBuf> {
        None
    }

    /// Whether the folder of the downloaded copy goes to the `PATH` of the terminals of
    /// the window, as the settings page of this tool asks.
    fn terminal_path(&self) -> bool {
        false
    }

    /// The icon of a task of this tool in the Run/Debug Configurations window, a name of the
    /// icon set of the window.
    fn task_icon(&self) -> &'static str {
        "run/run"
    }

    /// The name of the tool, shown as a group of the tree of Run/Debug Configurations.
    fn tool_name(&self) -> &'static str {
        "Build tool"
    }

    /// The command that makes the outputs of the project current.
    fn assemble(&self, root: &Path) -> Result<ProcessSpec>;

    /// The command for a run, or `None` when the outputs are already current. A tool
    /// that writes a stamp after a successful build may skip an unchanged project.
    fn assemble_if_needed(&self, root: &Path) -> Result<Option<ProcessSpec>> {
        self.assemble(root).map(Some)
    }

    /// A build step of this tool finished with success, so the outputs are current.
    fn built(&self, root: &Path) {
        let _ = root;
    }

    /// The command of Build Project. Test classes compile too when `tests` is set.
    fn build(&self, root: &Path, tests: bool) -> Result<ProcessSpec> {
        let _ = tests;
        self.assemble(root)
    }

    /// The command of Compile: the module named, or the whole project when `module` is
    /// `None`. The outputs of the module are current when it ends.
    fn compile(&self, root: &Path, module: Option<&Module>) -> Result<ProcessSpec> {
        let _ = module;
        self.build(root, false)
    }

    /// The command of Rebuild Project: the outputs of the whole project are made again
    /// from scratch.
    fn rebuild(&self, root: &Path, tests: bool) -> Result<ProcessSpec> {
        self.build(root, tests)
    }

    /// Whether the tool can generate the sources of the project.
    fn generates_sources(&self) -> bool {
        false
    }

    /// The command of Generate Sources and Update Folders, or `None` when the tool has no
    /// such task.
    fn generate_sources(&self, root: &Path) -> Result<Option<ProcessSpec>> {
        let _ = root;
        Ok(None)
    }

    /// The tasks of the root project as plain names, for scripts.
    fn tasks(&self, _model: &ProjectModel) -> Vec<String> {
        Vec::new()
    }

    /// The modules and their groups of tasks, in the order to show. The root module
    /// comes first.
    fn task_tree(&self, _model: &ProjectModel) -> Vec<BuildModule> {
        Vec::new()
    }

    /// The command that runs one of [`BuildSystem::tasks`] in `root`.
    fn task(&self, _root: &Path, task: &str) -> Result<ProcessSpec> {
        Err(format!("no task {task}").into())
    }

    /// The command that runs `task` of `module` in `root`; `None` is the root project.
    fn task_in(
        &self,
        root: &Path,
        _module: Option<&Module>,
        task: &str,
        _options: TaskOptions,
    ) -> Result<ProcessSpec> {
        self.task(root, task)
    }

    /// The command for a line typed by the user, such as `clean install`.
    fn goal(&self, _root: &Path, line: &str, _options: TaskOptions) -> Result<ProcessSpec> {
        Err(format!("no goal {line}").into())
    }

    /// The command that runs a task that starts a program under a debugger.
    fn debug_task_in(
        &self,
        root: &Path,
        module: Option<&Module>,
        task: &str,
        options: TaskOptions,
    ) -> Result<ProcessSpec> {
        self.task_in(root, module, task, options)
    }

    /// Whether a task run can have its samples recorded.
    fn supports_profiler(&self) -> bool {
        false
    }

    /// The command of `task` with the JVMs it starts recording, and the file the runtime
    /// writes. A task whose JVMs the tool cannot reach records nothing, and the window
    /// says so.
    fn profile_task_in(
        &self,
        _root: &Path,
        _module: Option<&Module>,
        _task: &str,
        _options: TaskOptions,
    ) -> Result<Option<RecordedTask>> {
        Ok(None)
    }

    /// Reads a recording of [`BuildSystem::profile_task_in`] into the model of the window.
    fn profile_report(
        &self,
        _recording: &Path,
        _model: &ProjectModel,
    ) -> Result<lang_api::ProfileReport> {
        Err("this build tool cannot read a recording".into())
    }

    /// The recordings of this tool still on disk, the newest first.
    fn profile_recordings(&self, _model: &ProjectModel) -> Result<Vec<lang_api::ProfileRecording>> {
        Ok(Vec::new())
    }

    /// Every file one profile run left: a recording is per JVM, so a run may have several.
    fn profile_run_recordings(&self, recording: &Path) -> Vec<PathBuf> {
        vec![recording.to_owned()]
    }

    /// Whether [`TaskOptions::skip_tests`] changes what the tool runs.
    fn supports_skip_tests(&self) -> bool {
        false
    }

    /// Whether the tool takes named values on its command line, so the window offers to
    /// edit them beside the named settings.
    fn takes_properties(&self) -> bool {
        false
    }

    /// What the user chose for the build of `root`, as the tool keeps it. A tool that
    /// keeps no choices answers with the defaults.
    fn selection(&self, root: &Path) -> BuildSelection {
        let _ = root;
        BuildSelection::default()
    }

    /// Keeps the choices for `root`, so that every command built from now on carries them,
    /// whichever window or process asks for it.
    fn choose(&self, root: &Path, selection: &BuildSelection) -> Result<()> {
        let _ = (root, selection);
        Ok(())
    }

    /// The change to the build file that leaves the dependency `request.exclude` out of
    /// the first-level dependency `request.declared` of `module`, as offsets in `text`.
    /// `None` when the file does not declare that dependency in a form an edit can
    /// change. The window makes the edit in its editor and saves it as a user edit.
    fn exclude(
        &self,
        _root: &Path,
        _module: &Module,
        _build_file: &Path,
        _request: &Exclusion,
        _text: &str,
    ) -> Result<Option<FileEdit>> {
        Ok(None)
    }

    /// The line of `output` that names why the build failed, for the console that shows
    /// it right after the exit code. `None` when the tool writes no such line, or when
    /// this tool knows none: the console keeps the raw output alone.
    fn failure_reason(&self, _output: &str) -> Option<String> {
        None
    }
}

/// A task run whose JVMs record their samples: the command and the file the runtime
/// writes.
#[derive(Clone, Debug)]
pub struct RecordedTask {
    pub program: ProcessSpec,
    pub recording: PathBuf,
}

/// What a task run may change besides the task itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskOptions {
    /// Leaves the tests of the project out of this run.
    pub skip_tests: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncEvent {
    /// A model is available: an old one from the cache or a quick scan.
    Preliminary,
    Synced,
    /// The sync failed, the last model stays in place.
    Failed(String),
}

/// An open project. The model stays readable while a sync runs in the background.
pub struct ProjectSession {
    model: Arc<Snapshot<Option<Arc<ProjectModel>>>>,
    events: EventBus<SyncEvent>,
    cancel: Cancel,
}

impl ProjectSession {
    pub fn model(&self) -> Option<Arc<ProjectModel>> {
        (*self.model.get()).clone()
    }

    pub fn events(&self) -> Subscription<SyncEvent> {
        self.events.subscribe(EVENT_QUEUE)
    }

    /// Stops the sync that is reading the project. The model read so far stays.
    pub fn cancel_sync(&self) {
        self.cancel.cancel();
    }
}

impl Drop for ProjectSession {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Starts in the background and returns at once: the cached model first, then a scan if
/// there is none, then the real sync. An old model is better than a window that waits.
pub fn open_project(
    tool: Arc<dyn BuildSystem>,
    root: PathBuf,
    cache_root: &Path,
) -> (ProjectSession, Subscription<SyncEvent>) {
    let session = ProjectSession {
        model: Arc::new(Snapshot::new(None)),
        events: EventBus::new(),
        cancel: Cancel::new(),
    };
    // Subscribed before the thread starts, so that nothing can be missed.
    let events = session.events();
    let file = cache::cache_file(cache_root, &root);
    let (model, bus, cancel) = (
        session.model.clone(),
        session.events.clone(),
        session.cancel.clone(),
    );
    thread::spawn(move || {
        let publish = |found: ProjectModel| model.set(Some(Arc::new(found)));
        let quick = cache::load(&file).or_else(|| tool.scan(&root).ok());
        if let Some(quick) = quick {
            publish(quick);
            bus.publish(SyncEvent::Preliminary);
        }
        match tool.sync(&root, &cancel) {
            Ok(found) => {
                if let Err(error) = cache::store(&file, &found) {
                    bus.publish(SyncEvent::Failed(format!("cache: {error}")));
                }
                publish(found);
                bus.publish(SyncEvent::Synced);
            }
            Err(error) => bus.publish(SyncEvent::Failed(error.to_string())),
        }
    });
    (session, events)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::{Duration, Instant};

    use workspace_core::Delivery;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(10);

    /// A tool whose sync waits for the test to let it go.
    struct Fake {
        release: Mutex<Receiver<std::result::Result<ProjectModel, String>>>,
    }

    fn fake() -> (Arc<Fake>, Sender<std::result::Result<ProjectModel, String>>) {
        let (sender, release) = channel();
        let release = Mutex::new(release);
        (Arc::new(Fake { release }), sender)
    }

    impl BuildSystem for Fake {
        fn detect(&self, _root: &Path) -> bool {
            true
        }

        fn scan(&self, root: &Path) -> Result<ProjectModel> {
            Ok(named(root, "scanned"))
        }

        fn sync(&self, _root: &Path, _cancel: &Cancel) -> Result<ProjectModel> {
            Ok(self.release.lock().unwrap().recv()??)
        }

        fn assemble(&self, _root: &Path) -> Result<ProcessSpec> {
            Err("not used".into())
        }
    }

    fn named(root: &Path, tool: &str) -> ProjectModel {
        ProjectModel {
            root: root.to_owned(),
            tool: tool.into(),
            ..ProjectModel::default()
        }
    }

    fn next(events: &mut Subscription<SyncEvent>) -> SyncEvent {
        let start = Instant::now();
        loop {
            match events.try_next() {
                Some(Delivery::Event(event)) => return event,
                Some(lost) => panic!("{lost:?}"),
                None => assert!(start.elapsed() < PATIENCE, "no event in time"),
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        test_support::scratch(&format!("project-model-{name}"))
    }

    fn tool_of(session: &ProjectSession) -> String {
        session.model().unwrap().tool.clone()
    }

    #[test]
    fn a_scan_is_shown_while_the_sync_runs_and_the_sync_replaces_it() {
        let cache = temp_dir("scan");
        let (tool, release) = fake();
        let root = PathBuf::from("project");

        let (session, mut events) = open_project(tool, root.clone(), &cache);

        assert_eq!(next(&mut events), SyncEvent::Preliminary);
        assert_eq!(tool_of(&session), "scanned");
        release.send(Ok(named(&root, "synced"))).unwrap();
        assert_eq!(next(&mut events), SyncEvent::Synced);
        assert_eq!(tool_of(&session), "synced");
    }

    #[test]
    fn a_second_open_starts_from_the_cache() {
        let cache = temp_dir("reopen");
        let root = PathBuf::from("project");
        let (tool, release) = fake();
        let (session, mut events) = open_project(tool, root.clone(), &cache);
        release.send(Ok(named(&root, "synced"))).unwrap();
        assert_eq!(next(&mut events), SyncEvent::Preliminary);
        assert_eq!(next(&mut events), SyncEvent::Synced);
        drop(session);

        let (tool, _release) = fake();
        let (session, mut events) = open_project(tool, root, &cache);

        assert_eq!(next(&mut events), SyncEvent::Preliminary);
        assert_eq!(tool_of(&session), "synced");
    }

    #[test]
    fn a_failed_sync_keeps_the_last_model() {
        let cache = temp_dir("failed");
        let (tool, release) = fake();

        let (session, mut events) = open_project(tool, PathBuf::from("project"), &cache);
        release.send(Err("broken".into())).unwrap();

        assert_eq!(next(&mut events), SyncEvent::Preliminary);
        assert_eq!(next(&mut events), SyncEvent::Failed("broken".into()));
        assert_eq!(tool_of(&session), "scanned");
    }

    #[test]
    fn a_broken_cache_is_ignored() {
        let cache = temp_dir("broken");
        let root = PathBuf::from("project");
        let file = cache::cache_file(&cache, &root);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "not a model").unwrap();
        let (tool, _release) = fake();

        let (session, mut events) = open_project(tool, root, &cache);

        assert_eq!(next(&mut events), SyncEvent::Preliminary);
        assert_eq!(tool_of(&session), "scanned");
    }
}
