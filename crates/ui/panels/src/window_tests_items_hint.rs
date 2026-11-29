//! T-0511: the line of a problem stands right after its message, as IDEA writes
//! `Typo: In word 'Dynex' :49`, and a long message is cut before it. A group keeps its hint
//! right after the label, as it names the detail of a node.
//!
//! `cargo test -p panels window_tests_items_hint`

use lang_api::Severity;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use ui_kit::metrics::{ROW_PADDING_X, SPACE_M, SPACE_XL};
use ui_kit::px;
use workspace::{PROBLEMS_TOOL, Workspace};

use crate::problems::{ActiveProblems, Problem};
use crate::window_tests::{bounds_of, draw, open_path, open_sample_window};

fn show_problems(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(PROBLEMS_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

fn problem(line: usize, message: &str) -> Problem {
    Problem {
        line,
        column: 0,
        severity: Severity::Hint,
        message: message.to_owned(),
    }
}

/// The line of every problem starts one gap after its message, and none of them stands in
/// a column at the right edge of the row.
#[ui_kit::gpui::test]
fn the_line_of_every_problem_follows_its_message(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "items-hint-follow");
    let main = root.join("src").join("main.txt");
    open_path(cx, window, &main);
    let problems = cx.update(|cx| cx.global::<ActiveProblems>().0.clone());
    problems.update(cx, |hub, cx| {
        hub.set_file_problems(
            main.clone(),
            vec![problem(1, "Typo: In word 'Hoeller'"), problem(4, "unused")],
            cx,
        );
    });
    show_problems(cx, window);

    let rows = [
        bounds_of(cx, window, "item-row-0"),
        bounds_of(cx, window, "item-row-1"),
    ];
    let labels = [
        bounds_of(cx, window, "item-0-label"),
        bounds_of(cx, window, "item-1-label"),
    ];
    let hints = [
        bounds_of(cx, window, "item-0-hint"),
        bounds_of(cx, window, "item-1-hint"),
    ];

    for ((row, label), hint) in rows.iter().zip(&labels).zip(&hints) {
        let gap = f32::from(hint.left() - label.right());
        assert!(
            (gap - SPACE_M).abs() < 0.01,
            "the line starts {gap} px after its message, and the row gives {SPACE_M} px"
        );
        assert!(
            hint.right() <= row.right(),
            "no line leaves its row: {hint:?} in {row:?}"
        );
        assert!(
            hint.right() < row.right() - px(ROW_PADDING_X + SPACE_XL),
            "the line follows the text rather than standing at the right edge: {hint:?} in {row:?}"
        );
    }
    assert_eq!(
        hints[1].size.width, hints[0].size.width,
        "the line is short enough to keep its whole text"
    );
    assert!(
        hints[0].left() != hints[1].left(),
        "the lines follow their messages rather than making one column at the right edge"
    );
}

/// A message longer than the room left in the row is cut, and the line keeps its whole
/// text right after it.
#[ui_kit::gpui::test]
fn a_long_message_is_cut_before_its_line(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "items-hint-cut");
    let main = root.join("src").join("main.txt");
    open_path(cx, window, &main);
    let long = "A problem message that is much longer than the room left in the row of the list of places. ".repeat(4);
    let problems = cx.update(|cx| cx.global::<ActiveProblems>().0.clone());
    problems.update(cx, |hub, cx| {
        hub.set_file_problems(
            main.clone(),
            vec![problem(1, "unused"), problem(4, &long)],
            cx,
        );
    });
    show_problems(cx, window);

    let row = bounds_of(cx, window, "item-row-1");
    let short_hint = bounds_of(cx, window, "item-0-hint");
    let hint = bounds_of(cx, window, "item-1-hint");
    let label = bounds_of(cx, window, "item-1-label");

    assert!(
        label.right() <= hint.left(),
        "the message stops before its line: {label:?} and {hint:?}"
    );
    assert!(
        (f32::from(hint.left() - label.right()) - SPACE_M).abs() < 0.01,
        "the line starts one gap after the cut message"
    );
    assert!(
        label.size.width < row.size.width,
        "the message of the long row does not take the whole row: {label:?} in {row:?}"
    );
    assert_eq!(
        hint.size.width, short_hint.size.width,
        "the line of the long row keeps its whole text"
    );
    assert!(
        hint.right() <= row.right() - px(ROW_PADDING_X),
        "the line of the long row stays inside its row: {hint:?} in {row:?}"
    );
}

/// A group keeps its hint right after its label: it names the detail of the node rather
/// than a column of the list.
#[ui_kit::gpui::test]
fn a_group_keeps_its_hint_right_after_its_label(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "items-hint-group");
    let main = root.join("src").join("main.txt");
    open_path(cx, window, &main);
    let problems = cx.update(|cx| cx.global::<ActiveProblems>().0.clone());
    problems.update(cx, |hub, cx| {
        hub.set_file_problems(
            main.clone(),
            vec![problem(1, "unused"), problem(4, "style")],
            cx,
        );
    });
    show_problems(cx, window);

    let label = bounds_of(cx, window, "group-0-label");
    let hint = bounds_of(cx, window, "group-0-hint");
    let gap = f32::from(hint.left() - label.right());
    assert!(
        (gap - SPACE_M).abs() < 0.01,
        "the hint of a group starts {gap} px after its label, and the row gives {SPACE_M} px"
    );
    assert!(
        hint.left() < label.right() + px(SPACE_M * 4.),
        "the hint of a group follows its label rather than standing in the right column: {hint:?}"
    );
}
