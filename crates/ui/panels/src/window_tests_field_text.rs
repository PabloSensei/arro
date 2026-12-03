//! The text of a field is one line with one layout: a selection is a highlight in it, and the
//! caret stands over it. Selecting the text moves neither the text nor the caret, and a click
//! on the caret puts it where the text was drawn. The find bar's query is read here.
//!
//! `cargo test -p panels window_tests_field_text`

use std::fs;

use ui_kit::gpui;
use ui_kit::gpui::{Pixels, TestAppContext};

use crate::window_tests::{
    bounds_of, click, draw, open_path, open_sample_window, press, type_text,
};

/// The width and the text that the last frame drew for the probe of a field's text.
fn drawn_text(name: &str) -> (Pixels, String) {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(control, _)| control == name)
        .map(|(_, shown)| {
            (
                shown.label_width,
                shown
                    .label
                    .map(|label| label.to_string())
                    .unwrap_or_default(),
            )
        })
        .unwrap_or_else(|| panic!("no control {name} in the frame"))
}

/// Whether two positions agree within `tolerance` pixels.
fn near(a: Pixels, b: Pixels, tolerance: f32) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= tolerance
}

/// The query of the find bar holds "hello world". Selecting "world" draws the same text at the
/// same place with the same width, the caret stays where it was without the selection, and a
/// click on the caret puts the caret at that boundary, so the typing goes in there.
#[ui_kit::gpui::test]
fn a_selection_in_a_field_moves_neither_the_text_nor_the_caret(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "field-text-selection");
    let path = root.join("src").join("main.txt");
    fs::write(&path, "alpha\nbeta\n").unwrap();
    open_path(cx, window, &path);
    press(cx, window, "ctrl-f");
    type_text(cx, window, "hello world");
    draw(cx, window);

    let (width, label) = drawn_text("bar-query-text");
    assert_eq!(label, "hello world", "the query is drawn as typed");
    let text = bounds_of(cx, window, "bar-query-text");
    let end = bounds_of(cx, window, "bar-query-caret");
    assert!(
        near(end.left(), text.left() + width, 1.0),
        "without a selection the caret stands after the text: {end:?} and {text:?}"
    );

    // The caret after "hello " with no selection: the place that a selection must not move.
    press(cx, window, "home right right right right right right");
    draw(cx, window);
    let plain = bounds_of(cx, window, "bar-query-caret").left();

    // From the end, Shift+Left five times selects "world" and leaves the caret before it.
    press(
        cx,
        window,
        "end shift-left shift-left shift-left shift-left shift-left",
    );
    draw(cx, window);
    let shown = bounds_of(cx, window, "bar-query-text");
    assert!(
        near(shown.left(), text.left(), 0.01) && near(shown.size.width, text.size.width, 0.01),
        "the selection moves neither the start nor the width of the text: {shown:?} and {text:?}"
    );
    assert_eq!(
        drawn_text("bar-query-text"),
        (width, label),
        "the drawn text does not change"
    );

    let caret = bounds_of(cx, window, "bar-query-caret");
    let selection = bounds_of(cx, window, "bar-query-selection");
    assert!(
        near(caret.left(), plain, 0.01),
        "the selection does not move the caret: {caret:?} and {plain:?}"
    );
    assert!(
        near(selection.left(), caret.left(), 0.5),
        "the selection starts at the caret: {selection:?} and {caret:?}"
    );
    assert!(
        near(selection.right(), shown.right(), 1.0),
        "the selection of \"world\" ends with the text: {selection:?} and {shown:?}"
    );

    // The pointer's place is the caret's bar: the click puts the caret on the same boundary.
    click(cx, window, "bar-query-caret");
    draw(cx, window);
    type_text(cx, window, "X");
    draw(cx, window);
    assert_eq!(
        drawn_text("bar-query-text").1,
        "hello Xworld",
        "the click put the caret where the selection starts"
    );
}
