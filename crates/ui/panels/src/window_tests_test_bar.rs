//! The buttons of the test window: each names itself in its tooltip and shows its own icon,
//! and the tests have no Dump Threads or memory snapshot, which belong to a program that
//! runs. The Run window of a program keeps both, each with its own icon.
//!
//! `cargo test -p panels window_tests_test_bar`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;
use ui_kit::metrics::ICON_BUTTON;
use ui_kit::px;
use workspace::RUN_TOOL;

use crate::window_tests::{bounds_of, draw};
use crate::window_tests_git::has_selector;
use crate::window_tests_icons::{IconButton, assert_icon_buttons};
use crate::window_tests_test_tree_status::{class_run, open_tree, run_tree};

/// The other controls that draw the icon of a pass: the test that passed.
const GREEN: &[&str] = &["e/c/a-icon"];

/// A run with a passed and a failed test, so the tree has rows and a failure to show.
fn one_failure() -> Vec<String> {
    class_run(&[("a", "passed"), ("b", "failed")])
}

/// Every button of the test window: its selector, its icon, the name its tooltip shows, the
/// key it shows if any, and the other controls that draw the same icon. The left stripe
/// follows the Run window of IDEA, and the bar over the tree shows and sorts its rows; the
/// pass is green on the test that passed.
#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_buttons_of_the_tests_name_themselves_and_show_their_icons(cx: &mut TestAppContext) {
    let tree = open_tree(cx, "test-bar-buttons", one_failure());
    run_tree(cx, &tree);
    let buttons: [IconButton<'static>; 14] = [
        ("run-rerun", "run/restart", "Rerun", Some("Ctrl+F5"), &[]),
        (
            "tests-rerun-failed",
            "general/rollback",
            "Rerun Failed Tests",
            None,
            &[],
        ),
        (
            "tests-auto",
            "general/refresh",
            "Toggle auto-test",
            None,
            &[],
        ),
        ("run-stop", "run/stop", "Stop", Some("Ctrl+F2"), &[]),
        ("tests-debug-selected", "run/debug", "Debug", None, &[]),
        (
            "tests-history",
            "general/history",
            "Test History",
            None,
            &[],
        ),
        (
            "tests-show-passed",
            "status/success",
            "Show Passed",
            None,
            GREEN,
        ),
        (
            "tests-show-ignored",
            "general/minus",
            "Show Ignored",
            None,
            &[],
        ),
        (
            "tests-sort-name",
            "general/sortAlpha",
            "Sort Alphabetically",
            None,
            &[],
        ),
        (
            "tests-sort-duration",
            "general/sortDuration",
            "Sort by Duration",
            None,
            &[],
        ),
        (
            "tests-expand-all",
            "general/expandAll",
            "Expand All",
            None,
            &[],
        ),
        (
            "tests-collapse-all",
            "general/collapseAll",
            "Collapse All",
            None,
            &[],
        ),
        (
            "tests-previous-failed",
            "general/arrowUp",
            "Previous Failed Test",
            None,
            &[],
        ),
        (
            "tests-next-failed",
            "general/arrowDown",
            "Next Failed Test",
            None,
            &[],
        ),
    ];
    assert_icon_buttons(cx, tree.window, &buttons);
}

/// The tests have no Dump Threads and no memory snapshot, and the run is the root of the
/// tree.
#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_tests_have_no_dump_threads_and_no_memory_snapshot(cx: &mut TestAppContext) {
    let tree = open_tree(cx, "test-bar-no-dump", one_failure());
    run_tree(cx, &tree);

    assert!(
        !has_selector(cx, tree.window, "run-dump-threads"),
        "the tests have no Dump Threads"
    );
    assert!(
        !has_selector(cx, tree.window, "run-heap-dump"),
        "the tests have no memory snapshot"
    );
    assert!(
        has_selector(cx, tree.window, "test-row-#test-results"),
        "the run is the root row of the tree"
    );
}

/// The Run window of a program that is alive keeps Dump Threads and the memory snapshot,
/// each with an icon of its own.
#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_program_keeps_dump_threads_and_the_snapshot_with_their_own_icons(cx: &mut TestAppContext) {
    let tree = open_tree(cx, "test-bar-program", one_failure());
    tree.panel
        .update(cx, |panel, _| panel.set_program_pid(Some(4242)));
    tree.window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(RUN_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, tree.window);

    // The reference of the square: the Run window of a program draws its buttons whole.
    let rerun = bounds_of(cx, tree.window, "run-rerun");
    assert_eq!(rerun.size.width, px(ICON_BUTTON), "{rerun:?}");
    assert_eq!(rerun.size.height, px(ICON_BUTTON), "{rerun:?}");

    assert_icon_buttons(
        cx,
        tree.window,
        &[
            (
                "run-dump-threads",
                "general/logs",
                "Dump Threads",
                None,
                &[],
            ),
            (
                "run-heap-dump",
                "general/download",
                "Capture Memory Snapshot",
                None,
                &[],
            ),
        ],
    );
}

/// Every button of the test window keeps its size and ends inside the window, and the
/// durations of a suite and of its tests end in one column.
#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_buttons_keep_their_square_and_the_durations_end_in_one_column(cx: &mut TestAppContext) {
    let tree = open_tree(cx, "test-bar-geometry", one_failure());
    run_tree(cx, &tree);
    let viewport = tree
        .window
        .update(cx, |_, window, _| window.viewport_size())
        .unwrap();
    for selector in [
        "run-rerun",
        "tests-rerun-failed",
        "tests-auto",
        "run-stop",
        "tests-debug-selected",
        "tests-history",
        "tests-show-passed",
        "tests-show-ignored",
        "tests-sort-name",
        "tests-sort-duration",
        "tests-expand-all",
        "tests-collapse-all",
        "tests-previous-failed",
        "tests-next-failed",
    ] {
        let bounds = bounds_of(cx, tree.window, selector);
        assert_eq!(
            bounds.size.width,
            px(ICON_BUTTON),
            "{selector} keeps its width: {bounds:?}"
        );
        assert_eq!(
            bounds.size.height,
            px(ICON_BUTTON),
            "{selector} keeps its height: {bounds:?}"
        );
        assert!(
            bounds.origin.y + bounds.size.height <= viewport.height,
            "{selector} ends inside the window: {bounds:?} in {viewport:?}"
        );
    }
    let end = |cx: &mut TestAppContext, selector: &'static str| {
        let bounds = bounds_of(cx, tree.window, selector);
        bounds.origin.x + bounds.size.width
    };
    let suite = end(cx, "e/c-hint");
    assert_eq!(
        end(cx, "e/c/a-hint"),
        suite,
        "a passed test ends where its suite ends"
    );
    assert_eq!(
        end(cx, "e/c/b-hint"),
        suite,
        "a failed test ends where its suite ends"
    );
}
