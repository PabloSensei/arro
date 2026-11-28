//! Alt+F8 starts the Evaluate window with the text of the editor: the selected text, or without
//! a selection the expression under the caret. The window runs what it starts with, and the
//! panel keeps that expression in its history.

use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::{click, draw, editor_of, open_path, open_sample_window, press};
use crate::window_tests_debug_actions::{debug_panel, shown};

/// The expressions the Evaluate window has run, oldest first.
fn evaluated(cx: &mut TestAppContext) -> Vec<String> {
    debug_panel(cx).read_with(cx, |panel, _| panel.evaluate_history().to_vec())
}

#[ui_kit::gpui::test]
fn alt_f8_with_a_selection_starts_with_the_selected_text(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "evaluate-prefill-selection");
    let path = root.join("src").join("main.txt");
    open_path(cx, window, &path);
    draw(cx, window);
    let view = editor_of(cx, window, &path);
    click(cx, window, "editor-body-0");
    view.update(cx, |view, cx| view.restore_caret(0, 0, cx));
    press(
        cx,
        window,
        "shift-right shift-right shift-right shift-right shift-right",
    );
    press(cx, window, "alt-f8");
    draw(cx, window);
    assert!(
        shown(cx, window, "evaluate-window"),
        "Alt+F8 opens the Evaluate window"
    );
    press(cx, window, "enter");
    cx.run_until_parked();
    assert_eq!(
        evaluated(cx),
        ["alpha".to_owned()],
        "the window starts with the selected text"
    );
}

#[ui_kit::gpui::test]
fn alt_f8_without_a_selection_starts_with_the_word_under_the_caret(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "evaluate-prefill-word");
    let path = root.join("src").join("main.txt");
    open_path(cx, window, &path);
    draw(cx, window);
    let view = editor_of(cx, window, &path);
    click(cx, window, "editor-body-0");
    // Line two is `beta`, and the caret stands inside it.
    view.update(cx, |view, cx| view.restore_caret(1, 2, cx));
    press(cx, window, "alt-f8");
    draw(cx, window);
    assert!(
        shown(cx, window, "evaluate-window"),
        "Alt+F8 opens the Evaluate window"
    );
    press(cx, window, "enter");
    cx.run_until_parked();
    assert_eq!(
        evaluated(cx),
        ["beta".to_owned()],
        "without a selection the window starts with the word under the caret"
    );
}
