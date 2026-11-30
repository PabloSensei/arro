//! The Run window of the tests as IDEA draws it: the stripe on the left starts and stops the
//! run, the bar over the tree shows and sorts its rows, and a class nested in another class
//! is written with a dot while the build tool keeps its binary name with `$`.
//!
//! `cargo test -p panels window_tests_test_window_idea`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use runner::{TestRequest, TestSite};
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::{bounds_of, draw};
use crate::window_tests_git::has_selector;
use crate::window_tests_run::wait_for;
use crate::window_tests_test_marks_menu::{click_menu, menu_labels, open_probe};
use crate::window_tests_test_tree_status::{class_run, open_tree, run_tree, runs};

/// The buttons of the stripe on the left of the Run window, in the order of IDEA.
const STRIPE: [&str; 6] = [
    "run-rerun",
    "tests-rerun-failed",
    "tests-auto",
    "run-stop",
    "tests-debug-selected",
    "tests-history",
];

/// The buttons over the tree, in the order of IDEA: what shows, how it sorts, the walk
/// through the tree, and the failures.
const TOOLBAR: [&str; 8] = [
    "tests-show-passed",
    "tests-show-ignored",
    "tests-sort-name",
    "tests-sort-duration",
    "tests-expand-all",
    "tests-collapse-all",
    "tests-previous-failed",
    "tests-next-failed",
];

#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_stripe_on_the_left_keeps_the_buttons_of_the_run_window_in_the_order_of_idea(
    cx: &mut TestAppContext,
) {
    let tree = open_tree(
        cx,
        "test-idea-stripe",
        class_run(&[("a", "passed"), ("b", "failed")]),
    );
    run_tree(cx, &tree);

    let mut previous: Option<gpui::Bounds<gpui::Pixels>> = None;
    for selector in STRIPE {
        let bounds = bounds_of(cx, tree.window, selector);
        if let Some(previous) = previous {
            assert_eq!(
                bounds.origin.x, previous.origin.x,
                "{selector} stands in the stripe"
            );
            assert!(
                bounds.origin.y > previous.origin.y,
                "{selector} stands below the button before it"
            );
        }
        previous = Some(bounds);
    }
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_bar_over_the_tree_keeps_the_buttons_of_idea_and_has_no_show_only_failed(
    cx: &mut TestAppContext,
) {
    let tree = open_tree(
        cx,
        "test-idea-toolbar",
        class_run(&[("a", "passed"), ("b", "failed")]),
    );
    run_tree(cx, &tree);

    assert!(
        !has_selector(cx, tree.window, "tests-only-failed"),
        "IDEA has no Show Only Failed: Show Passed off gives the same"
    );
    let mut previous: Option<gpui::Bounds<gpui::Pixels>> = None;
    for selector in TOOLBAR {
        let bounds = bounds_of(cx, tree.window, selector);
        if let Some(previous) = previous {
            assert_eq!(
                bounds.origin.y, previous.origin.y,
                "{selector} stands in the bar over the tree"
            );
            assert!(
                bounds.origin.x > previous.origin.x,
                "{selector} stands after the button before it"
            );
        }
        previous = Some(bounds);
    }
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_window_of_a_nested_class_names_it_with_dots_and_runs_its_binary_name(
    cx: &mut TestAppContext,
) {
    let tree = open_tree(
        cx,
        "test-idea-nested-title",
        class_run(&[("works", "passed")]),
    );
    let request = TestRequest {
        suite: Some("demo.PetControllerTests$ProcessCreationFormHasErrors".into()),
        ..TestRequest::default()
    };

    tree.panel
        .update(cx, |panel, cx| panel.run_tests(request, cx));

    let title = tree.panel.read_with(cx, |panel, _| panel.run_title());
    assert_eq!(
        title, "Tests: PetControllerTests.ProcessCreationFormHasErrors",
        "the title writes the nested class with a dot, as IDEA does"
    );
    wait_for(cx, "the run of the nested class", |cx| {
        runs(&tree).len() == 1 && tree.panel.read_with(cx, |panel, _| panel.idle())
    });
    let requests = runs(&tree);
    assert_eq!(
        requests[0].suite.as_deref(),
        Some("demo.PetControllerTests$ProcessCreationFormHasErrors"),
        "the build tool takes the binary name with $"
    );
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn the_menu_of_a_nested_class_names_it_with_dots_and_keeps_the_colours_of_run_and_debug(
    cx: &mut TestAppContext,
) {
    let probe = open_probe(cx, "test-idea-nested-menu", false);
    let site = TestSite {
        suite: "demo.PetControllerTests$ProcessCreationFormHasErrors".into(),
        case: None,
        line: 1,
    };
    probe
        .window
        .update(cx, |workspace, window, cx| {
            crate::marks::show_test_menu(&site, workspace, window, cx);
        })
        .unwrap();
    draw(cx, probe.window);

    assert_eq!(
        menu_labels(cx, probe.window),
        [
            "Run 'PetControllerTests.ProcessCreationFormHasErrors'",
            "Debug 'PetControllerTests.ProcessCreationFormHasErrors'",
            "Modify Run Configuration..."
        ],
        "the mark of the class writes the name with a dot"
    );
    let entries = probe
        .window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().map(<[_]>::to_vec)
        })
        .unwrap()
        .unwrap_or_default();
    let run = entries
        .iter()
        .find(|entry| {
            entry.label.as_ref() == "Run 'PetControllerTests.ProcessCreationFormHasErrors'"
        })
        .expect("the menu has the Run row");
    assert_eq!(run.icon, Some("run/run"));
    assert!(
        run.colored_icon,
        "the green triangle of Run is drawn without the grey of the row"
    );
    let debug = entries
        .iter()
        .find(|entry| {
            entry.label.as_ref() == "Debug 'PetControllerTests.ProcessCreationFormHasErrors'"
        })
        .expect("the menu has the Debug row");
    assert!(
        debug.colored_icon,
        "the green bug of Debug is drawn without the grey of the row"
    );

    click_menu(
        cx,
        probe.window,
        "Run 'PetControllerTests.ProcessCreationFormHasErrors'",
    );
    wait_for(cx, "the run of the class from the menu", |_| {
        probe.plain.lock().unwrap().len() == 1
    });
    let request = probe.plain.lock().unwrap()[0].clone();
    assert_eq!(
        request.suite.as_deref(),
        Some("demo.PetControllerTests$ProcessCreationFormHasErrors"),
        "the menu runs the class by its binary name"
    );
}
