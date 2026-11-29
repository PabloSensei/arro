//! The tree of the Run window: a class and the engine above it take the verdict of their
//! tests, a double click on a test opens its method, and a frame of the project opens its
//! line. The listener is scripted and reports the engine and the class with their own
//! outcome, as a real listener does, so the verdict comes from the tree.
//!
//! `cargo test -p panels window_tests_test_tree_status`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use proc_sup::ProcessSpec;
use project_model::ProjectModel;
use runner::{RunPlan, TestListen, TestProvider, TestRequest, TestSite};
use ui_kit::gpui;
use ui_kit::gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext,
    WindowHandle,
};
use workspace::{RUN_TOOL, Workspace};

use crate::run::RunPanel;
use crate::window_tests::{
    active_path, bounds_of, click, draw, editor_of, sample_project, wait_for_file_index,
};
use crate::window_tests_run::{open_with, run_panel, setup, wait_for};

/// The requests the test provider received, one per run.
type Requests = Arc<Mutex<Vec<TestRequest>>>;

/// The class `demo.Probe`: its method `works` on line two, and the check it makes on line
/// three, where a failure points.
const SOURCE: &str = "class Probe {\n    void works() {\n        check();\n    }\n}\n";

/// The site of the method `works`, one-based, as the sites of the provider are.
fn find_tests(text: &str, _: &Path) -> Vec<TestSite> {
    text.lines()
        .position(|line| line.contains("void works"))
        .map(|index| {
            vec![TestSite {
                suite: "demo.Probe".into(),
                case: Some("works".into()),
                line: index as u32 + 1,
            }]
        })
        .unwrap_or_default()
}

/// A test provider whose listener sends the events of one script for every run, and keeps
/// every request it was asked to run.
struct Scripted {
    requests: Requests,
    events: Vec<String>,
}

impl TestProvider for Scripted {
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
        let events = self.events.clone();
        std::thread::spawn(move || {
            let Ok(mut stream) = TcpStream::connect(("127.0.0.1", listen.port)) else {
                return;
            };
            let _ = writeln!(stream, "{}", listen.token);
            for line in events {
                if writeln!(stream, "{line}").is_err() {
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

/// The events of a run of the class `demo.Probe` in the engine `Engine`, one test per
/// `(case, outcome)`, where the outcome is `passed`, `failed` or `skipped`. The class and
/// the engine end with their own outcome, which is passed, as the listener reports it.
pub(crate) fn class_run(cases: &[(&str, &str)]) -> Vec<String> {
    let mut events = vec![
        r#"{"event":"plan"}"#.to_owned(),
        r#"{"event":"started","id":"e","name":"Engine","kind":"suite"}"#.to_owned(),
        r#"{"event":"started","id":"e/c","parent":"e","name":"Probe","kind":"suite","suite":"demo.Probe"}"#.to_owned(),
    ];
    for &(case, outcome) in cases {
        events.extend(case_events(case, outcome));
    }
    events.push(r#"{"event":"finished","id":"e/c","outcome":"passed","durationMs":4}"#.to_owned());
    events.push(r#"{"event":"finished","id":"e","outcome":"passed","durationMs":5}"#.to_owned());
    events.push(r#"{"event":"planFinished"}"#.to_owned());
    events
}

/// The events of one test of the class: started and finished, or skipped.
fn case_events(case: &str, outcome: &str) -> Vec<String> {
    let id = format!("e/c/{case}");
    let node = format!(
        r#""id":"{id}","parent":"e/c","name":"{case}()","kind":"case","suite":"demo.Probe","case":"{case}""#
    );
    if outcome == "skipped" {
        return vec![format!(
            r#"{{"event":"skipped",{node},"reason":"disabled"}}"#
        )];
    }
    let end = if outcome == "failed" {
        format!(
            r#"{{"event":"finished","id":"{id}","outcome":"failed","message":"expected: <1> but was: <2>","trace":"AssertionFailedError: expected\n\tat demo.Probe.{case}(Probe.code:3)","durationMs":2}}"#
        )
    } else {
        format!(r#"{{"event":"finished","id":"{id}","outcome":"passed","durationMs":1}}"#)
    };
    vec![format!(r#"{{"event":"started",{node}}}"#), end]
}

/// A class that failed in its setup before any of its tests ran: it has no test to name.
fn class_failed_run() -> Vec<String> {
    vec![
        r#"{"event":"plan"}"#.to_owned(),
        r#"{"event":"started","id":"e","name":"Engine","kind":"suite"}"#.to_owned(),
        r#"{"event":"started","id":"e/c","parent":"e","name":"Probe","kind":"suite","suite":"demo.Probe"}"#.to_owned(),
        r#"{"event":"finished","id":"e/c","outcome":"failed","message":"setup failed","trace":"IllegalStateException: setup failed\n\tat demo.Probe.setup(Probe.code:1)","durationMs":1}"#.to_owned(),
        r#"{"event":"finished","id":"e","outcome":"passed","durationMs":2}"#.to_owned(),
        r#"{"event":"planFinished"}"#.to_owned(),
    ]
}

/// A project with the class in its package, a window open on the class and the provider
/// that plays `events` for every run.
pub(crate) struct Tree {
    source: PathBuf,
    requests: Requests,
    pub(crate) window: WindowHandle<Workspace>,
    pub(crate) panel: gpui::Entity<RunPanel>,
}

pub(crate) fn open_tree(cx: &mut TestAppContext, name: &str, events: Vec<String>) -> Tree {
    let root = sample_project(name);
    let source = root.join("src").join("demo").join("Probe.code");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, SOURCE).unwrap();
    let requests: Requests = Arc::new(Mutex::new(Vec::new()));
    let mut setup = setup(&root);
    setup.tests = Some(Arc::new(Scripted {
        requests: requests.clone(),
        events,
    }));
    setup.test_sites = find_tests;
    let window = open_with(cx, &root, setup);
    let panel = run_panel(cx);
    wait_for(cx, "the project to load", |cx| {
        panel.read_with(cx, |panel, _| panel.state().hint.is_none())
    });
    wait_for_file_index(cx);
    Tree {
        source,
        requests,
        window,
        panel,
    }
}

pub(crate) fn runs(tree: &Tree) -> Vec<TestRequest> {
    tree.requests
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// Runs the class, waits for the run to end and shows the tests tool window.
pub(crate) fn run_tree(cx: &mut TestAppContext, tree: &Tree) {
    let request = TestRequest {
        suite: Some("demo.Probe".into()),
        ..TestRequest::default()
    };
    tree.panel
        .update(cx, |panel, cx| panel.run_tests(request, cx));
    wait_for(cx, "the run of the tests", |cx| {
        runs(tree).len() == 1 && tree.panel.read_with(cx, |panel, _| panel.idle())
    });
    tree.window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(RUN_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, tree.window);
}

/// The rows of the tree as the report of the panel lists them: the state and the name.
fn rows_of(cx: &TestAppContext, tree: &Tree) -> Vec<(String, String)> {
    let report = tree.panel.read_with(cx, |panel, _| panel.test_report());
    report
        .iter()
        .filter_map(|line| {
            let rest = line.strip_prefix("test ")?.trim_start();
            let (state, name) = rest.split_once(' ')?;
            Some((state.to_owned(), name.to_owned()))
        })
        .collect()
}

/// The state the tree shows for the row with this name.
fn state_of(cx: &TestAppContext, tree: &Tree, name: &str) -> Option<String> {
    rows_of(cx, tree)
        .into_iter()
        .find(|(_, row)| row.as_str() == name)
        .map(|(state, _)| state)
}

fn row_names(cx: &TestAppContext, tree: &Tree) -> Vec<String> {
    rows_of(cx, tree)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

/// Two presses and releases, the second pair with the count of two, as a double click sends
/// them.
fn double_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for clicks in 1..=2 {
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: clicks,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: clicks,
        });
    }
    cx.run_until_parked();
    draw(cx, window);
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_failed_test_turns_its_class_and_the_engine_red(cx: &mut TestAppContext) {
    let tree = open_tree(
        cx,
        "tree-status-red",
        class_run(&[("a", "passed"), ("b", "failed"), ("c", "passed")]),
    );
    run_tree(cx, &tree);

    assert_eq!(
        state_of(cx, &tree, "Engine").as_deref(),
        Some("failed"),
        "the engine above a failed test is red"
    );
    assert_eq!(
        state_of(cx, &tree, "Probe").as_deref(),
        Some("failed"),
        "the class of a failed test is red"
    );
    assert_eq!(state_of(cx, &tree, "a()").as_deref(), Some("passed"));
    assert_eq!(state_of(cx, &tree, "b()").as_deref(), Some("failed"));
    assert_eq!(state_of(cx, &tree, "c()").as_deref(), Some("passed"));

    // Hiding the passed tests keeps the failed one and the rows that lead to it, as the
    // failed-only view of IDEA does.
    click(cx, tree.window, "tests-show-passed");
    assert_eq!(row_names(cx, &tree), ["Engine", "Probe", "b()"]);
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_run_that_passes_shows_every_row_passed(cx: &mut TestAppContext) {
    let tree = open_tree(
        cx,
        "tree-status-pass",
        class_run(&[("a", "passed"), ("b", "passed"), ("c", "passed")]),
    );
    run_tree(cx, &tree);

    for name in ["Engine", "Probe", "a()", "b()", "c()"] {
        assert_eq!(
            state_of(cx, &tree, name).as_deref(),
            Some("passed"),
            "{name} passed"
        );
    }
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_skipped_test_leaves_its_class_passed(cx: &mut TestAppContext) {
    let tree = open_tree(
        cx,
        "tree-status-skip",
        class_run(&[("a", "passed"), ("b", "skipped"), ("c", "passed")]),
    );
    run_tree(cx, &tree);

    assert_eq!(state_of(cx, &tree, "Probe").as_deref(), Some("passed"));
    assert_eq!(state_of(cx, &tree, "Engine").as_deref(), Some("passed"));
    assert_eq!(state_of(cx, &tree, "b()").as_deref(), Some("skipped"));
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn tests_that_are_all_skipped_make_their_class_skipped(cx: &mut TestAppContext) {
    let tree = open_tree(
        cx,
        "tree-status-skipped",
        class_run(&[("a", "skipped"), ("b", "skipped"), ("c", "skipped")]),
    );
    run_tree(cx, &tree);

    assert_eq!(state_of(cx, &tree, "Probe").as_deref(), Some("skipped"));
    assert_eq!(state_of(cx, &tree, "Engine").as_deref(), Some("skipped"));
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_double_click_on_a_failed_test_opens_its_method_not_the_failure(cx: &mut TestAppContext) {
    let tree = open_tree(cx, "tree-status-double", class_run(&[("works", "failed")]));
    run_tree(cx, &tree);

    double_click(cx, tree.window, "test-row-e/c/works");

    assert_eq!(active_path(cx, tree.window), Some(tree.source.clone()));
    let view = editor_of(cx, tree.window, &tree.source);
    assert_eq!(
        view.read_with(cx, |view, _| view.caret()),
        (1, 0),
        "the caret is on the line of the method, not on the line where the test failed"
    );
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_click_on_a_frame_of_the_project_opens_its_line(cx: &mut TestAppContext) {
    let tree = open_tree(cx, "tree-status-frame", class_run(&[("works", "failed")]));
    run_tree(cx, &tree);
    click(cx, tree.window, "test-row-e/c/works");
    draw(cx, tree.window);

    let frame = tree
        .panel
        .read_with(cx, |panel, _| panel.first_frame())
        .expect("the failure points into the project");
    let selector: &'static str = Box::leak(format!("test-frame-{frame}").into_boxed_str());
    click(cx, tree.window, selector);

    assert_eq!(active_path(cx, tree.window), Some(tree.source.clone()));
    let view = editor_of(cx, tree.window, &tree.source);
    assert_eq!(
        view.read_with(cx, |view, _| view.caret()),
        (2, 0),
        "the frame opens the line of the check"
    );
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn rerun_failed_runs_the_last_run_again_when_a_class_failed_before_its_tests(
    cx: &mut TestAppContext,
) {
    let tree = open_tree(cx, "tree-status-rerun", class_failed_run());
    run_tree(cx, &tree);
    assert_eq!(
        state_of(cx, &tree, "Probe").as_deref(),
        Some("failed"),
        "a class that failed before its tests ran is red"
    );

    click(cx, tree.window, "tests-rerun-failed");
    wait_for(cx, "the class to run again", |cx| {
        runs(&tree).len() == 2 && tree.panel.read_with(cx, |panel, _| panel.idle())
    });
    let requests = runs(&tree);
    assert_eq!(requests[1], requests[0], "the class runs again as it ran");
}
