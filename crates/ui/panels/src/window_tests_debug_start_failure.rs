//! A start of tests whose build ends before the test JVM announces its debug port, and a
//! plain run whose build ran no test. The Debug console shows what the build printed and the
//! reason after it; the Tests window names the reason of an empty run.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::time::Duration;

use proc_sup::ProcessSpec;
use project_model::ProjectModel;
use runner::{RunPlan, StartFailure, TestDebug, TestListen, TestProvider, TestRequest};
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::sample_project;
use crate::window_tests_m11::ReloadProbe;
use crate::window_tests_run::{debug_panel, open_with, run_panel, setup, wait_for};

/// A build that ran no test of the request: it prints the line a build tool prints for that,
/// and ends.
struct NoTestsBuild;

impl TestProvider for NoTestsBuild {
    fn plan(&self, _: &ProjectModel, _: &TestRequest, _: &TestListen) -> base::Result<RunPlan> {
        Ok(RunPlan {
            before: None,
            program: ProcessSpec::new("cmd").args(["/d", "/c", "echo No tests were executed"]),
            grace: Duration::from_secs(1),
        })
    }

    fn debug_plan(
        &self,
        model: &ProjectModel,
        request: &TestRequest,
        listen: &TestListen,
        _: &TestDebug,
    ) -> base::Result<RunPlan> {
        self.plan(model, request, listen)
    }

    fn debug_ready(&self) -> Option<&'static str> {
        Some("Listening for transport dt_socket at address:")
    }

    fn start_failure(&self, output: &str) -> Option<StartFailure> {
        output
            .contains("No tests were executed")
            .then_some(StartFailure::NoTests)
    }
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_debug_start_without_a_port_shows_the_build_output_in_the_debug_console(
    cx: &mut TestAppContext,
) {
    let root = sample_project("debug-start-failure");
    let mut setup = setup(&root);
    setup.tests = Some(Arc::new(NoTestsBuild));
    setup.debug = Some(ReloadProbe::new());
    let window = open_with(cx, &root, setup);
    let panel = run_panel(cx);
    wait_for(cx, "the project to load", |cx| {
        panel.read_with(cx, |panel, _| panel.state().hint.is_none())
    });

    let request = TestRequest {
        suite: Some("OwnerNamesTest".to_owned()),
        case: Some("namesAreCollected".to_owned()),
        ..TestRequest::default()
    };
    window
        .update(cx, |_, window, cx| {
            panel.update(cx, |panel, cx| panel.debug_tests(request, window, cx))
        })
        .unwrap();

    wait_for(cx, "the build output in the Debug console", |cx| {
        debug_panel(cx).read_with(cx, |panel, _| {
            panel
                .console_lines()
                .iter()
                .any(|line| line.contains("No tests were executed"))
        })
    });
    let lines = debug_panel(cx).read_with(cx, |panel, _| panel.console_lines());
    assert_eq!(
        lines.last().map(String::as_str),
        Some("No tests found for namesAreCollected"),
        "the reason comes after the build output: {lines:?}"
    );
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_plain_run_whose_build_ran_no_test_names_the_reason(cx: &mut TestAppContext) {
    let root = sample_project("plain-run-no-tests");
    let mut setup = setup(&root);
    setup.tests = Some(Arc::new(NoTestsBuild));
    let _window = open_with(cx, &root, setup);
    let panel = run_panel(cx);
    wait_for(cx, "the project to load", |cx| {
        panel.read_with(cx, |panel, _| panel.state().hint.is_none())
    });

    let request = TestRequest {
        suite: Some("OwnerNamesTest".to_owned()),
        case: Some("namesAreCollected".to_owned()),
        ..TestRequest::default()
    };
    panel.update(cx, |panel, cx| panel.run_tests(request, cx));

    wait_for(cx, "the reason of the empty run", |cx| {
        panel.read_with(cx, |panel, _| {
            panel.no_tests_reason().as_deref() == Some("No tests found for namesAreCollected")
        })
    });
}
