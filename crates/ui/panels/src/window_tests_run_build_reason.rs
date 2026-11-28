//! The reason a before launch step failed, in the console and in the notification of the
//! Run window: a build tool that stops on a check of the project names the check, so the
//! user does not scroll the log to find it.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base::Cancel;
use proc_sup::ProcessSpec;
use project_model::{BuildSystem, ProjectModel};
use runner::{BeforeLaunchStep, RunConfig, RunConfigProvider, RunPlan};
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::run::RunPanel;
use crate::window_tests::{draw, press, sample_project};
use crate::window_tests_run::{open_with, run_panel, setup, wait_for};

/// The line of the failed build the console must show, as the tool writes it.
const REASON: &str = "[ERROR] Failed to execute goal org.example:style-check-plugin:1.0:check \
                      (default) on project demo: Formatting violations found";

/// A provider whose program prints one line, so the run reaches its program only when the
/// build step before it succeeds.
struct EchoProgram;

impl RunConfigProvider for EchoProgram {
    fn id(&self) -> &'static str {
        "fixture"
    }

    fn discover(&self, _: &ProjectModel) -> base::Result<Vec<RunConfig>> {
        Ok(Vec::new())
    }

    fn plan(&self, _: &RunConfig, _: &ProjectModel) -> base::Result<RunPlan> {
        Ok(RunPlan {
            before: None,
            program: ProcessSpec::new("cmd").args(["/d", "/c", "echo", "the program"]),
            grace: Duration::from_secs(1),
        })
    }
}

/// A build tool whose build for the IDE fails the way a build stopped by a style check
/// does, and that names the line of its own output like the real tool.
struct FailingBuild {
    model: ProjectModel,
}

impl BuildSystem for FailingBuild {
    fn detect(&self, _: &Path) -> bool {
        true
    }

    fn scan(&self, _: &Path) -> base::Result<ProjectModel> {
        Ok(self.model.clone())
    }

    fn sync(&self, _: &Path, _: &Cancel) -> base::Result<ProjectModel> {
        Ok(self.model.clone())
    }

    fn assemble(&self, _: &Path) -> base::Result<ProcessSpec> {
        Ok(ProcessSpec::new("cmd").args(["/d", "/c", "echo", "building"]))
    }

    fn assemble_if_needed(&self, _: &Path) -> base::Result<Option<ProcessSpec>> {
        let command = format!("echo {REASON} & echo [INFO] BUILD FAILURE & exit /b 1");
        Ok(Some(ProcessSpec::new("cmd").args(["/d", "/c", &command])))
    }

    fn failure_reason(&self, output: &str) -> Option<String> {
        output
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("[ERROR] Failed to execute goal"))
            .map(str::to_owned)
    }
}

fn config(name: &str) -> RunConfig {
    RunConfig {
        name: name.into(),
        provider: "fixture".into(),
        assemble_first: false,
        settings: Default::default(),
        ..RunConfig::default()
    }
}

fn store(root: &Path, configs: &[RunConfig]) {
    let file = runner::configs_file(root);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    runner::save_configs(&file, configs).unwrap();
}

fn text(cx: &TestAppContext, panel: &gpui::Entity<RunPanel>) -> Vec<String> {
    panel.read_with(cx, |panel, _| panel.text())
}

#[ui_kit::gpui::test]
fn a_failed_build_step_shows_the_reason_after_the_exit_code_and_in_the_notification(
    cx: &mut TestAppContext,
) {
    let root = sample_project("run-build-reason");
    let mut app = config("App");
    app.before_launch = Some(vec![BeforeLaunchStep::Build]);
    store(&root, &[app]);
    let mut setup = setup(&root);
    setup.tool = Some(Arc::new(FailingBuild {
        model: ProjectModel {
            root: root.clone(),
            tool: "fixture".into(),
            resolved: true,
            ..ProjectModel::default()
        },
    }));
    setup.providers = vec![Arc::new(EchoProgram)];
    let window = open_with(cx, &root, setup);
    let panel = run_panel(cx);
    wait_for(cx, "the configuration", |cx| {
        !panel.read_with(cx, |panel, _| panel.state().configs.is_empty())
    });

    press(cx, window, "shift-f10");
    wait_for(cx, "the failed build", |cx| {
        text(cx, &panel)
            .iter()
            .any(|line| line.contains("before launch step failed"))
    });

    let lines = text(cx, &panel);
    let failed = lines
        .iter()
        .position(|line| line == "Build failed: exit code 1")
        .unwrap_or_else(|| panic!("the build failure is in the console: {lines:?}"));
    let reason = lines
        .iter()
        .skip(failed + 1)
        .find(|line| !line.is_empty())
        .expect("a line follows the exit code");
    assert_eq!(
        reason.trim(),
        REASON,
        "the reason follows the exit code: {lines:?}"
    );
    assert!(
        lines.iter().all(|line| line != "the program"),
        "the program did not start: {lines:?}"
    );

    draw(cx, window);
    let (title, message) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("the failure has a notification");
    assert_eq!(title, "Cannot run");
    assert!(
        message.contains("Failed to execute goal"),
        "the reason is in the notification: {message}"
    );
}
