//! The editor of the window draws the indent guides of nested blocks, the guide of the caret
//! block in its own colour, and the fold markers under the pointer and on the caret row.

use std::path::PathBuf;

use editor_view::Languages;
use ui_kit::gpui::{self, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, point, px};
use workspace::Workspace;

use crate::window_tests::{
    bounds_of, draw, editor_of, line_height, open_path, press, wait_for_parse_signal,
};
use crate::window_tests_lang::{FakeLanguage, open_window_with, project};

/// Three nested blocks, the objects and the array. The rows 0 to 6 are indented 0, 4, 8, 12,
/// 8, 4 and 0 columns; the last row is the empty line after the file. JSON folds like code,
/// and its parse finishes in the window tests.
const NESTED: &str = "{\n    \"a\": {\n        \"b\": [\n            1\n        ]\n    }\n}\n";

/// Opens the nested file in a window with the fake language and lets it draw. The window
/// of the tests reads the syntax of the files only with the languages of the file syntax crate.
fn open_nested(cx: &mut TestAppContext, name: &str) -> (WindowHandle<Workspace>, PathBuf) {
    let root = project(name, &[("src/nested.json", NESTED)]);
    let window = open_window_with(cx, root.clone(), FakeLanguage::new());
    cx.run_until_parked();
    cx.update(|cx| {
        cx.set_global(Languages {
            resolve: file_syntax::language_for,
            templates: |_| None,
        });
    });
    draw(cx, window);
    let path = root.join("src").join("nested.json");
    open_path(cx, window, &path);
    // The folds of the file come from its parse, which runs in the background.
    wait_for_parse_signal(cx, window, &path);
    draw(cx, window);
    (window, path)
}

/// Moves the pointer to the window point (`x`, `y`) and lets the editor draw again.
fn move_pointer(cx: &mut TestAppContext, window: WindowHandle<Workspace>, x: f32, y: f32) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn indent_guides_stand_at_every_step_a_row_is_indented_past(cx: &mut TestAppContext) {
    let (window, path) = open_nested(cx, "metrics-guides");
    let view = editor_of(cx, window, &path);
    let guides = view.read_with(cx, |view, _| view.indent_guide_columns());
    let expected = [
        (0, vec![]),
        (1, vec![]),
        (2, vec![4]),
        (3, vec![4, 8]),
        (4, vec![4]),
        (5, vec![]),
        (6, vec![]),
    ];
    assert_eq!(
        &guides[..expected.len()],
        expected.as_slice(),
        "a row has a guide at each step it is indented past, not at the step it starts at"
    );
}

#[ui_kit::gpui::test]
fn the_guide_of_the_caret_block_is_drawn_in_its_own_colour(cx: &mut TestAppContext) {
    let (window, path) = open_nested(cx, "metrics-caret-guide");
    // Two rows down: the caret is on the `if` row, indented 8 columns, inside the body that
    // the guide at column 4 belongs to. That guide runs through the three rows of the body.
    press(cx, window, "down down");
    draw(cx, window);
    let view = editor_of(cx, window, &path);
    let active = view.read_with(cx, |view, _| view.active_indent_guide());
    assert_eq!(active, Some((4, vec![2, 3, 4])));

    // One row further, on the `1` row indented 12: the innermost guide there is at column 8.
    press(cx, window, "down");
    draw(cx, window);
    let active = view.read_with(cx, |view, _| view.active_indent_guide());
    assert_eq!(active, Some((8, vec![3])));
}

#[test]
fn the_defaults_of_settings_give_ten_pixel_columns_and_the_idea_line() {
    let defaults = workspace::Settings::default();
    assert_eq!(defaults.font_size, 13.);
    assert_eq!(defaults.line_spacing, 1.2);
    let scale = 1.25;
    let column = 0.6 * editor_view::snapped_font_size(defaults.font_size, scale) * scale;
    assert!(
        (column - 10.).abs() <= 0.3,
        "a column is {column} physical pixels"
    );
    let line = editor_view::line_height_for(defaults.font_size, defaults.line_spacing) * scale;
    assert!(
        (26. ..=27.).contains(&line),
        "a line is {line} physical pixels"
    );
}

#[ui_kit::gpui::test]
fn fold_markers_show_under_the_pointer_in_the_gutter_and_on_the_caret_row(cx: &mut TestAppContext) {
    let (window, path) = open_nested(cx, "metrics-fold-hover");
    let view = editor_of(cx, window, &path);
    let markers = |cx: &TestAppContext| view.read_with(cx, |view, _| view.fold_markers());
    // The caret is on row 0, so only its block shows a marker.
    assert_eq!(markers(cx), vec![(0, false)]);

    let height = line_height(cx);
    let bounds = bounds_of(cx, window, "editor-body-0");
    let left = f32::from(bounds.left());
    let row_y = |row: usize| f32::from(bounds.top()) + height * row as f32 + height / 2.;

    // Into the gutter of row 1: the open blocks of the rows on screen show their markers.
    move_pointer(cx, window, left + 8., row_y(1));
    assert_eq!(markers(cx), vec![(0, false), (1, false), (2, false)]);

    // Left of the editor, in another part of the window: the gutter is not under the pointer.
    move_pointer(cx, window, left - 40., row_y(1));
    assert_eq!(
        markers(cx),
        vec![(0, false)],
        "a pointer outside the editor does not keep the markers open"
    );
}

/// The font of IntelliJ IDEA, 13 and 1.2, is read as it is: Arro takes the same numbers, so
/// the default of both programs is the same size and spacing.
#[test]
fn an_idea_font_of_13_and_spacing_1_2_is_read_as_it_is() {
    let font = crate::idea_import::parse_editor_font(
        r#"<application>
  <component name="EditorColorsSchemeImpl">
    <option name="EDITOR_FONT_SIZE" value="13" />
    <option name="EDITOR_LINE_SPACING" value="1.2" />
  </component>
</application>"#,
    );
    assert_eq!(font.size, Some(13.));
    assert_eq!(font.line_spacing, Some(1.2));
}
