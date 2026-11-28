//! The sync of the project in the window: a failed sync offers Reload Project, the status
//! line names a sync that runs and goes away after it, a run before the sync says that the
//! project is not synced with the same button, the Build menu offers the command, and a
//! reload asked for during a sync waits for it.
//!
//! The build tool is a stand-in: its sync answers what the test lets it answer.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base::Cancel;
use proc_sup::ProcessSpec;
use project_model::{BuildSystem, Module, ProjectModel};
use runner::{RunConfig, RunConfigProvider, RunPlan};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::run::{ProjectSetup, RunPanel};
use crate::script::ActiveRunPanel;
use crate::window_tests::{
    click, draw, open_window_with, press, project_setup, sample_project, scratch, wait_for_signal,
};

/// A build tool whose sync answers what the test lets it answer: the first sync fails when
/// `fail_first` is set, and every sync waits for a token of `gate` when there is a gate.
struct FakeSync {
    model: ProjectModel,
    fail_first: bool,
    gate: Option<Mutex<Receiver<()>>>,
    /// The syncs that started so far.
    started: AtomicUsize,
    /// The syncs that run at this moment.
    running: AtomicUsize,
    /// The most syncs that ever ran at the same moment.
    most_running: AtomicUsize,
}

impl FakeSync {
    fn new(root: &Path, resolved: bool, fail_first: bool, gate: Option<Receiver<()>>) -> Self {
        Self {
            model: ProjectModel {
                root: root.to_path_buf(),
                tool: "fixture".into(),
                resolved,
                modules: vec![Module {
                    id: "root".into(),
                    name: "demo".into(),
                    dir: root.to_path_buf(),
                    ..Module::default()
                }],
                ..ProjectModel::default()
            },
            fail_first,
            gate: gate.map(Mutex::new),
            started: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            most_running: AtomicUsize::new(0),
        }
    }

    fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }

    fn most_running(&self) -> usize {
        self.most_running.load(Ordering::SeqCst)
    }
}

impl BuildSystem for FakeSync {
    fn detect(&self, _: &Path) -> bool {
        true
    }

    fn scan(&self, _: &Path) -> base::Result<ProjectModel> {
        Ok(self.model.clone())
    }

    fn sync(&self, _: &Path, _: &Cancel) -> base::Result<ProjectModel> {
        let call = self.started.fetch_add(1, Ordering::SeqCst);
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_running.fetch_max(now, Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            // One token ends one sync; a closed channel ends it too.
            gate.lock().unwrap().recv().ok();
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        if self.fail_first && call == 0 {
            return Err("exit 1\nthe build failed".into());
        }
        Ok(self.model.clone())
    }

    fn assemble(&self, _: &Path) -> base::Result<ProcessSpec> {
        Ok(ProcessSpec::new("cmd").args(["/d", "/c", "exit", "0"]))
    }

    fn tool_name(&self) -> &'static str {
        "Fixture"
    }
}

/// A run configuration that cannot start before the project is read, the way a language
/// provider answers it.
struct NotSynced;

impl RunConfigProvider for NotSynced {
    fn id(&self) -> &'static str {
        "fixture"
    }

    fn discover(&self, _: &ProjectModel) -> base::Result<Vec<RunConfig>> {
        Ok(vec![RunConfig {
            name: "Echo".into(),
            provider: "fixture".into(),
            assemble_first: false,
            settings: Default::default(),
            ..RunConfig::default()
        }])
    }

    fn plan(&self, _: &RunConfig, model: &ProjectModel) -> base::Result<RunPlan> {
        if !model.resolved {
            return Err("The project is not synced yet".into());
        }
        Ok(RunPlan {
            before: None,
            program: ProcessSpec::new("cmd").args(["/d", "/c", "echo", "ran"]),
            grace: Duration::from_secs(1),
        })
    }
}

fn setup(
    name: &str,
    tool: Arc<FakeSync>,
    providers: Vec<Arc<dyn RunConfigProvider>>,
) -> ProjectSetup {
    let mut setup = project_setup(scratch(&format!("{name}-cache")));
    setup.tool = Some(tool);
    setup.providers = providers;
    setup
}

fn run_panel(cx: &TestAppContext) -> gpui::Entity<RunPanel> {
    cx.read(|cx| cx.global::<ActiveRunPanel>().0.clone())
}

fn notification(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Option<(String, String)> {
    window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .map(|(title, text)| (title.to_string(), text.to_string()))
}

fn buttons(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
        .read_with(cx, |workspace, _| workspace.last_notification_buttons())
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// Whether the element with the selector is on screen after the last frame.
fn drawn(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

#[ui_kit::gpui::test]
fn a_failed_sync_offers_reload_and_reload_syncs_again(cx: &mut TestAppContext) {
    let root = sample_project("project-sync-failed");
    let tool = Arc::new(FakeSync::new(&root, true, true, None));
    let window = open_window_with(
        cx,
        root,
        setup("project-sync-failed", tool.clone(), Vec::new()),
    );
    let panel = run_panel(cx);

    wait_for_signal(cx, "the notification of the failed sync", |cx| {
        notification(cx, window).is_some_and(|(title, _)| title == "Project sync failed")
    });
    let (_, text) = notification(cx, window).expect("the failed sync is a notification");
    assert!(text.contains("the build failed"), "{text}");
    assert_eq!(buttons(cx, window), ["Reload Project"]);

    // The button runs the command again: the tool syncs a second time, and this one works.
    // It is the only button, so it has the selector of the first one.
    draw(cx, window);
    click(cx, window, "notification-action");
    wait_for_signal(cx, "the second sync to end", |cx| {
        tool.started() == 2 && !panel.read_with(cx, |panel, _| panel.is_loading())
    });
    assert_eq!(tool.started(), 2);
}

#[ui_kit::gpui::test]
fn during_a_sync_the_status_line_names_it_and_after_it_is_gone(cx: &mut TestAppContext) {
    let root = sample_project("project-sync-status");
    let (release, gate) = channel();
    let tool = Arc::new(FakeSync::new(&root, true, false, Some(gate)));
    let window = open_window_with(
        cx,
        root,
        setup("project-sync-status", tool.clone(), Vec::new()),
    );
    let panel = run_panel(cx);

    wait_for_signal(cx, "the first sync to start", |_| tool.running() == 1);
    draw(cx, window);
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.state().syncing)
            .as_deref(),
        Some("Syncing Fixture project…")
    );
    assert!(
        drawn(cx, window, "st-sync"),
        "the status bar draws the line of the sync"
    );

    release.send(()).unwrap();
    wait_for_signal(cx, "the end of the sync", |cx| {
        !panel.read_with(cx, |panel, _| panel.is_loading())
    });
    draw(cx, window);
    assert!(panel.read_with(cx, |panel, _| panel.state().syncing.is_none()));
    assert!(
        !drawn(cx, window, "st-sync"),
        "the line is gone after the sync"
    );
}

#[ui_kit::gpui::test]
fn a_run_before_the_sync_says_not_synced_and_offers_reload(cx: &mut TestAppContext) {
    let root = sample_project("project-sync-cannot-run");
    let tool = Arc::new(FakeSync::new(&root, false, true, None));
    let window = open_window_with(
        cx,
        root,
        setup("project-sync-cannot-run", tool, vec![Arc::new(NotSynced)]),
    );
    let panel = run_panel(cx);

    wait_for_signal(cx, "the notification of the failed sync", |cx| {
        notification(cx, window).is_some_and(|(title, _)| title == "Project sync failed")
    });
    wait_for_signal(cx, "the run configuration", |cx| {
        !panel.read_with(cx, |panel, _| panel.state().configs.is_empty())
    });
    press(cx, window, "shift-f10");
    wait_for_signal(cx, "the Cannot run notification", |cx| {
        notification(cx, window).is_some_and(|(title, _)| title == "Cannot run")
    });
    let (_, text) = notification(cx, window).expect("the run is a notification");
    assert_eq!(text, "The project is not synced yet");
    assert_eq!(buttons(cx, window), ["Reload Project"]);
}

#[ui_kit::gpui::test]
fn the_build_menu_offers_reload_project(cx: &mut TestAppContext) {
    let root = sample_project("project-sync-menu");
    let window = open_window_with(cx, root, project_setup(scratch("project-sync-menu-cache")));
    draw(cx, window);
    let rows: Vec<String> = window
        .update(cx, |workspace, _, cx| {
            workspace
                .main_menu(cx)
                .into_iter()
                .find(|entry| entry.label == "Build")
                .expect("the Build menu")
                .submenu
                .into_iter()
                .map(|entry| entry.label.to_string())
                .collect()
        })
        .unwrap();
    assert!(
        rows.iter().any(|row| row == "Reload Project"),
        "the Build menu has Reload Project: {rows:?}"
    );
}

#[ui_kit::gpui::test]
fn a_reload_during_a_sync_waits_for_it_and_runs_once(cx: &mut TestAppContext) {
    let root = sample_project("project-sync-queue");
    let (release, gate) = channel();
    let tool = Arc::new(FakeSync::new(&root, true, false, Some(gate)));
    let window = open_window_with(
        cx,
        root,
        setup("project-sync-queue", tool.clone(), Vec::new()),
    );
    let panel = run_panel(cx);

    wait_for_signal(cx, "the first sync to start", |_| tool.running() == 1);
    // Two requests while the first sync runs: one reload waits for it.
    for _ in 0..2 {
        window
            .update(cx, |workspace, win, cx| {
                workspace.run_command("language.reimport_project", win, cx)
            })
            .unwrap();
    }
    cx.run_until_parked();
    assert_eq!(
        tool.started(),
        1,
        "no second sync starts while the first one runs"
    );

    release.send(()).unwrap();
    wait_for_signal(cx, "the reload after the first sync", |_| {
        tool.started() == 2
    });
    release.send(()).unwrap();
    wait_for_signal(cx, "the end of the reload", |cx| {
        !panel.read_with(cx, |panel, _| panel.is_loading())
    });
    assert_eq!(tool.started(), 2, "the two requests make one reload");
    assert_eq!(tool.most_running(), 1, "the syncs never overlap");
}
