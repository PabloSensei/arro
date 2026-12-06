//! T-0550: Alt+F8 starts the Evaluate window with an expression chosen from the editor, the
//! selected variable of the Variables tree or the history of the session, in that order. An
//! empty field shows the hint of the field and keeps the buttons inactive.
//!
//! `cargo test -p panels window_tests_t0550`

use std::fs;
use std::path::PathBuf;

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::window_tests::{click, draw, editor_of, open_path, open_sample_window, press};
use crate::window_tests_debug_actions::{debug_panel, shown};

/// The text of the field `name` in the last frame, when the field is not empty.
fn field_text(name: &str) -> Option<String> {
    let key = format!("{name}-text");
    ui_kit::test_bounds()
        .into_iter()
        .find(|(shown, _)| *shown == key)
        .and_then(|(_, shown)| shown.label.map(|label| label.to_string()))
}

/// The text of the hint of the empty field `name` in the last frame.
fn field_hint(name: &str) -> Option<String> {
    let key = format!("{name}-placeholder");
    ui_kit::test_bounds()
        .into_iter()
        .find(|(shown, _)| *shown == key)
        .and_then(|(_, shown)| shown.label.map(|label| label.to_string()))
}

/// A window with a source whose first line starts with an indent, and the caret on that indent,
/// where the caret stands after a stop. There is no selection and no word under the caret.
fn window_on_an_indent(cx: &mut TestAppContext, name: &str) -> (PathBuf, WindowHandle<Workspace>) {
    let (root, window) = open_sample_window(cx, name);
    let path = root.join("src").join("main.txt");
    fs::write(&path, "    alpha\n        items\n").unwrap();
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);
    click(cx, window, "editor-body-0");
    view.update(cx, |view, cx| view.restore_caret(0, 2, cx));
    draw(cx, window);
    (path, window)
}

#[ui_kit::gpui::test]
fn alt_f8_on_an_indent_starts_with_the_selected_variable(cx: &mut TestAppContext) {
    let (_path, window) = window_on_an_indent(cx, "t0550-variable");
    debug_panel(cx).update(cx, |panel, _| panel.select_variable_for_test(0, "items"));

    press(cx, window, "alt-f8");
    ui_kit::clear_test_bounds();
    draw(cx, window);

    assert!(
        shown(cx, window, "evaluate-window"),
        "Alt+F8 opens the Evaluate window"
    );
    assert_eq!(
        field_text("evaluate-field").as_deref(),
        Some("items"),
        "the field starts with the name of the selected variable"
    );
}

#[ui_kit::gpui::test]
fn alt_f8_on_an_indent_starts_with_the_last_expression(cx: &mut TestAppContext) {
    let (_path, window) = window_on_an_indent(cx, "t0550-history");
    debug_panel(cx).update(cx, |panel, cx| panel.evaluate("items".to_owned(), cx));
    assert_eq!(
        debug_panel(cx).read_with(cx, |panel, _| panel.evaluate_history().to_vec()),
        ["items".to_owned()],
        "the session keeps the expression"
    );

    press(cx, window, "alt-f8");
    ui_kit::clear_test_bounds();
    draw(cx, window);

    assert!(
        shown(cx, window, "evaluate-window"),
        "Alt+F8 opens the Evaluate window"
    );
    assert_eq!(
        field_text("evaluate-field").as_deref(),
        Some("items"),
        "without an expression of the editor the field starts with the last one of the history"
    );
}

#[ui_kit::gpui::test]
fn alt_f8_without_any_expression_shows_the_hint_and_inactive_buttons(cx: &mut TestAppContext) {
    let (_path, window) = window_on_an_indent(cx, "t0550-empty");

    press(cx, window, "alt-f8");
    ui_kit::clear_test_bounds();
    draw(cx, window);

    assert!(
        shown(cx, window, "evaluate-window"),
        "Alt+F8 opens the Evaluate window"
    );
    assert_eq!(
        field_text("evaluate-field"),
        None,
        "the field is empty without a selection, a word and a history"
    );
    assert_eq!(
        field_hint("evaluate-field").as_deref(),
        Some("Expression"),
        "the empty field shows its hint"
    );

    // The buttons look disabled and take no expression: a click and Enter leave the window as
    // it was.
    click(cx, window, "evaluate-run");
    click(cx, window, "evaluate-add-watch");
    press(cx, window, "enter");
    draw(cx, window);

    assert!(
        shown(cx, window, "evaluate-window"),
        "the window stays open"
    );
    assert!(
        debug_panel(cx).read_with(cx, |panel, _| panel.evaluate_history().is_empty()),
        "nothing was evaluated"
    );
    assert!(
        debug_panel(cx).read_with(cx, |panel, _| panel.watch_expressions().is_empty()),
        "no watch was added"
    );
}
