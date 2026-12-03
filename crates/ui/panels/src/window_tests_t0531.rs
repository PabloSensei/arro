//! A label above a declaration stands over the first line of it: over its first
//! annotation, under its documentation comment, as IDEA draws it. A declaration without
//! annotations keeps the row it had.

use std::time::Duration;

use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::{draw, editor_of, open_path};
use crate::window_tests_lang::{FakeLanguage, open_window_with, project};

/// The editor asks after a pause, as it does for the hints in the text.
fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
}

#[ui_kit::gpui::test]
fn a_label_stands_over_the_first_annotation_and_a_plain_declaration_keeps_its_line(
    cx: &mut TestAppContext,
) {
    // Lines: 0-2 the documentation of the method, 3 its annotation, 4 the method, 6 a
    // method without annotations.
    let text = "/**\n * Doc.\n */\n@GetMapping(\"/owners\")\npublic String show() { return \"\"; }\n\nvoid plain() {}\n";
    let root = project("code-vision-start", &[("src/Main.txt", text)]);
    let main = root.join("src").join("Main.txt");
    let language = FakeLanguage::new();
    language.set_code_lens(vec![
        (
            text.find("String show").unwrap(),
            "2 usages".to_owned(),
            "show.references".to_owned(),
        ),
        (
            text.find("void plain").unwrap(),
            "0 usages".to_owned(),
            "show.references".to_owned(),
        ),
    ]);
    // Every declaration runs from its first line to the line of its name, the end
    // excluded: the documentation is not a part of the declaration, its annotation is.
    language.set_declaration_spans(vec![3..5, 6..7]);
    let window = open_window_with(cx, root.clone(), language);
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &main);
    let view = editor_of(cx, window, &main);
    settle(cx);

    let labels = view.read_with(cx, |view, _| view.code_vision_texts());
    assert_eq!(
        labels,
        [(3, "2 usages".to_owned()), (6, "no usages".to_owned())],
        "the row of an annotated declaration stands over its annotation, under its documentation"
    );
}
