//! The small findings of the manual run of 0.1.33: a temporary configuration outlives the
//! window, the File menu starts with New and Open, a template leaves no line of spaces in
//! the saved class, and Rerun Failed runs the class that failed in its setup.
//!
//! `cargo test -p panels window_tests_manual_run`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use proc_sup::ProcessSpec;
use project_model::ProjectModel;
use runner::{RunConfig, RunConfigProvider, RunPlan, TestListen, TestProvider, TestRequest};
use templates::FileTemplateDefinition;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{PROJECT_TOOL, RUN_TOOL, Workspace};

use crate::project::ActiveProjectPanel;
use crate::run::ProjectSetup;
use crate::settings_templates::TemplatesSetup;
use crate::tree_ops::{Creates, FileTemplate};
use crate::window_tests::{
    click, draw, editor_of, open_sample_window, open_window_with, press, project_setup,
    sample_project, scratch, type_text, wait_for_signal, with_window,
};
use crate::window_tests_run::{open_with, run_panel, setup, wait_for};

fn temporary(name: &str) -> RunConfig {
    RunConfig {
        name: name.into(),
        provider: "fixture".into(),
        assemble_first: false,
        ..RunConfig::default()
    }
}

/// Starts a program at once, so a temporary configuration runs as one from a gutter mark
/// does.
struct EchoRun;

impl RunConfigProvider for EchoRun {
    fn id(&self) -> &'static str {
        "fixture"
    }

    fn discover(&self, _: &ProjectModel) -> base::Result<Vec<RunConfig>> {
        Ok(Vec::new())
    }

    fn plan(&self, _: &RunConfig, _: &ProjectModel) -> base::Result<RunPlan> {
        Ok(RunPlan {
            before: None,
            program: ProcessSpec::new("cmd").args(["/d", "/c", "exit", "0"]),
            grace: Duration::from_secs(1),
        })
    }
}

fn with_echo(root: &Path) -> ProjectSetup {
    let mut plan = setup(root);
    plan.providers = vec![Arc::new(EchoRun)];
    plan
}

fn open_state(
    cx: &mut TestAppContext,
    root: &Path,
    plan: ProjectSetup,
    state: PathBuf,
) -> WindowHandle<Workspace> {
    let window = crate::window_tests::open_window_with_state(cx, root.to_path_buf(), plan, state);
    cx.run_until_parked();
    draw(cx, window);
    window
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_temporary_configuration_survives_the_next_open(cx: &mut TestAppContext) {
    let root = sample_project("manual-run-restart");
    let state = scratch("manual-run-restart-state");
    let first = open_state(cx, &root, with_echo(&root), state.clone());
    let panel = run_panel(cx);
    wait_for(cx, "the project to load", |cx| {
        panel.read_with(cx, |panel, _| panel.state().hint.is_none())
    });

    panel.update(cx, |panel, cx| {
        panel.choose_configuration(temporary("Main"), cx)
    });
    panel.update(cx, |panel, cx| panel.run(cx));
    wait_for(cx, "the end of the program", |cx| {
        panel.read_with(cx, |panel, _| panel.idle())
    });
    draw(cx, first);
    assert!(
        !root.join(".arro").exists(),
        "a run leaves nothing in the project folder"
    );

    let window = open_state(cx, &root, with_echo(&root), state);
    let panel = run_panel(cx);
    wait_for(cx, "the list of the second window", |cx| {
        panel.read_with(cx, |panel, _| {
            panel.state().hint.is_none()
                && panel.state().configs.iter().any(|config| config == "Main")
        })
    });

    let state = panel.read_with(cx, |panel, _| panel.state());
    let selected = state
        .selected
        .expect("the configuration of the last window is selected");
    assert_eq!(state.label().as_ref(), "Main");
    assert!(
        state.is_temporary(selected),
        "the configuration is still temporary"
    );
    assert!(
        !root.join(".arro").exists(),
        "the project folder of the second window stays untouched too"
    );
    draw(cx, window);
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_file_menu_starts_with_new_open_recent_and_close(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "manual-run-file-menu");
    let sections = window
        .update(cx, |workspace, _, cx| workspace.main_menu(cx))
        .unwrap();
    let file = sections
        .iter()
        .find(|section| section.label.as_ref() == "File")
        .expect("the main menu has File");
    let labels: Vec<String> = file
        .submenu
        .iter()
        .map(|entry| entry.label.to_string())
        .collect();

    assert_eq!(
        &labels[..4],
        ["New", "Open...", "Open Recent", "Close Project"],
        "the File menu starts as IDEA's: {labels:?}"
    );
    assert_eq!(labels[4], "", "a separator follows the first rows");
}

const CLASS_TEXT: &str = "public class ${NAME} {\n    \n}\n";

fn class_template() -> FileTemplate {
    FileTemplate {
        label: "Class",
        icon: "nodes/class",
        extension: "code",
        creates: Creates::File,
        content: |_, _, name| format!("public class {name} {{\n    \n}}\n"),
    }
}

fn class_definition() -> FileTemplateDefinition {
    FileTemplateDefinition::new("class", "Class", CLASS_TEXT, |_, _| String::new())
}

fn select(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    let panel = cx.update(|cx| cx.global::<ActiveProjectPanel>().0.clone());
    let path = path.to_path_buf();
    with_window(cx, window, |_, cx| {
        panel.update(cx, |panel, cx| panel.select_path(&path, cx))
    });
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(PROJECT_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_new_class_from_the_template_saves_without_a_line_of_spaces(cx: &mut TestAppContext) {
    let root = sample_project("manual-run-template");
    let src = root.join("src");
    let mut plan = project_setup(scratch("manual-run-template-cache"));
    plan.templates = vec![class_template()];
    let window = open_window_with(cx, root.clone(), plan);
    cx.update(|cx| {
        cx.set_global(
            TemplatesSetup {
                language: None,
                files: vec![class_definition()],
            }
            .initial(),
        );
    });
    cx.run_until_parked();
    draw(cx, window);

    select(cx, window, &src);
    press(cx, window, "alt-insert");
    draw(cx, window);
    click(cx, window, "menu-0");
    draw(cx, window);
    type_text(cx, window, "Payment");
    press(cx, window, "enter");
    draw(cx, window);

    let made = src.join("Payment.code");
    wait_for_signal(cx, "the new class", |_| made.is_file());
    let view = editor_of(cx, window, &made);
    wait_for(cx, "the text of the class", |cx| {
        view.read_with(cx, |view, _| view.snapshot_for_save().is_some())
    });
    let before = view
        .read_with(cx, |view, _| view.snapshot_for_save())
        .map(|(text, _, _)| text)
        .expect("the class is open");
    assert!(
        before.contains("\n    \n"),
        "the caret waits on an indented empty line: {before:?}"
    );

    view.update(cx, |view, cx| view.save(cx));
    wait_for(cx, "the saved class", |_| {
        std::fs::read_to_string(&made).is_ok_and(|text| {
            text.contains("class Payment")
                && !text
                    .lines()
                    .any(|line| !line.is_empty() && line.trim().is_empty())
        })
    });
}

type Requests = Arc<Mutex<Vec<TestRequest>>>;

/// A listener that reports a class failing before any of its tests ran.
struct ClassFailed {
    requests: Requests,
}

impl TestProvider for ClassFailed {
    fn plan(
        &self,
        _: &ProjectModel,
        request: &TestRequest,
        listen: &TestListen,
    ) -> base::Result<RunPlan> {
        self.requests
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(request.clone());
        let listen = listen.clone();
        std::thread::spawn(move || {
            let Ok(mut stream) = TcpStream::connect(("127.0.0.1", listen.port)) else {
                return;
            };
            let events = [
                r#"{"event":"plan"}"#,
                r#"{"event":"started","id":"e","name":"Engine","kind":"suite"}"#,
                r#"{"event":"started","id":"e/c","parent":"e","name":"Probe","kind":"suite","suite":"demo.Probe"}"#,
                r#"{"event":"finished","id":"e/c","outcome":"failed","message":"setup failed","trace":"IllegalStateException: setup failed","durationMs":1}"#,
                r#"{"event":"finished","id":"e","outcome":"passed","durationMs":2}"#,
                r#"{"event":"planFinished"}"#,
            ];
            let _ = writeln!(stream, "{}", listen.token);
            for event in events {
                if writeln!(stream, "{event}").is_err() {
                    return;
                }
            }
        });
        Ok(RunPlan {
            before: None,
            program: ProcessSpec::new("cmd").args(["/d", "/c", "exit", "0"]),
            grace: Duration::from_secs(1),
        })
    }
}

fn taken_requests(requests: &Requests) -> Vec<TestRequest> {
    requests
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn rerun_failed_runs_the_class_that_failed_before_its_tests(cx: &mut TestAppContext) {
    let root = sample_project("manual-run-rerun");
    let requests: Requests = Arc::new(Mutex::new(Vec::new()));
    let mut plan = setup(&root);
    plan.tests = Some(Arc::new(ClassFailed {
        requests: requests.clone(),
    }));
    let window = open_with(cx, &root, plan);
    let panel = run_panel(cx);
    wait_for(cx, "the project to load", |cx| {
        panel.read_with(cx, |panel, _| panel.state().hint.is_none())
    });

    let all = TestRequest {
        module: Some("demo".into()),
        ..TestRequest::default()
    };
    panel.update(cx, |panel, cx| panel.run_tests(all.clone(), cx));
    wait_for(cx, "the run of the module", |cx| {
        taken_requests(&requests).len() == 1 && panel.read_with(cx, |panel, _| panel.idle())
    });
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(RUN_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);

    click(cx, window, "tests-rerun-failed");
    wait_for(cx, "the run of the failed class", |cx| {
        taken_requests(&requests).len() == 2 && panel.read_with(cx, |panel, _| panel.idle())
    });
    let runs = taken_requests(&requests);
    assert_eq!(
        runs[1].suite.as_deref(),
        Some("demo.Probe"),
        "Rerun Failed names the class that failed, not the whole set"
    );
    assert!(
        runs[1].cases.is_empty(),
        "the class has no failed test to name"
    );
    assert_eq!(
        runs[1].module.as_deref(),
        Some("demo"),
        "the module of the last run stays"
    );
}
