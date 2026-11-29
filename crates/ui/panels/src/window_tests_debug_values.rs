//! The Debugger tab of the window without a window: the result of a debug of tests once the
//! session has ended, with a link to the Test Results of the run, and the scope headers of a
//! frame with one scope and with two.

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use dap_client::{DebugState, Frame, Scope, Snapshot, Variable};
use ui_kit::gpui;
use ui_kit::gpui::{Entity, TestAppContext};

use crate::debug::DebugPanel;
use crate::window_tests_debug_actions::{Setup, debug_panel, run_panel, setup, shown};

/// Shows a stop of one frame with these scopes and variables in the Debugger tab.
fn show_stop(
    cx: &mut TestAppContext,
    setup: &Setup,
    debug: &Entity<DebugPanel>,
    scopes: Vec<Scope>,
    variables: Vec<(i64, Vec<Variable>)>,
) {
    let mut snapshot = Snapshot {
        state: DebugState::Stopped {
            reason: "breakpoint".to_owned(),
        },
        frames: vec![Frame {
            id: 1,
            name: "run".to_owned(),
            ..Frame::default()
        }],
        selected_frame: Some(1),
        scopes,
        ..Snapshot::default()
    };
    for (reference, list) in variables {
        snapshot.variables.insert(reference, list);
    }
    debug.update(cx, |panel, cx| panel.show_snapshot_for_test(snapshot, cx));
    setup
        .window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(workspace::DEBUG_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn scope(name: &str, reference: i64, hint: &str) -> Scope {
    Scope {
        name: name.to_owned(),
        reference,
        expensive: false,
        hint: hint.to_owned(),
    }
}

fn variable(name: &str, value: &str, type_name: &str) -> Variable {
    Variable {
        name: name.to_owned(),
        value: value.to_owned(),
        type_name: type_name.to_owned(),
        ..Variable::default()
    }
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_finished_debug_of_tests_shows_the_result_of_the_run_with_a_link_to_it(
    cx: &mut TestAppContext,
) {
    let setup = setup(cx, "debug-values-tests-result");
    let runs = run_panel(cx);
    runs.update(cx, |panel, _| panel.seed_test_passed("parses"));
    let debug = debug_panel(cx);
    debug.update(cx, |panel, cx| {
        panel.show_snapshot_for_test(
            Snapshot {
                state: DebugState::Terminated,
                ..Snapshot::default()
            },
            cx,
        )
    });
    debug.update(cx, |panel, cx| panel.follow_tests(runs.clone(), cx));
    setup
        .window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(workspace::DEBUG_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let summary = debug.read_with(cx, |panel, cx| panel.tests_summary_for_test(cx));
    assert!(
        summary
            .as_deref()
            .is_some_and(|text| text.starts_with("Tests passed: 1")),
        "the result of the run: {summary:?}"
    );
    assert!(shown(cx, setup.window, "debug-tests-summary"));
    assert!(shown(cx, setup.window, "debug-tests-results"));
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn one_scope_of_a_frame_lists_its_variables_without_a_header(cx: &mut TestAppContext) {
    let setup = setup(cx, "debug-values-one-scope");
    let debug = debug_panel(cx);
    show_stop(
        cx,
        &setup,
        &debug,
        vec![scope("Local", 1000, "locals")],
        vec![(1000, vec![variable("count", "3", "int")])],
    );
    assert!(!shown(cx, setup.window, "scope-1000"));
    assert!(shown(cx, setup.window, "var-count"));
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn two_scopes_of_a_frame_keep_both_headers(cx: &mut TestAppContext) {
    let setup = setup(cx, "debug-values-two-scopes");
    let debug = debug_panel(cx);
    show_stop(
        cx,
        &setup,
        &debug,
        vec![scope("Local", 1000, "locals"), scope("Static", 2000, "")],
        vec![(1000, vec![variable("count", "3", "int")])],
    );
    assert!(shown(cx, setup.window, "scope-1000"));
    assert!(shown(cx, setup.window, "scope-2000"));
}
