//! The documentation beside the completion list when the caret is on the last row the editor
//! shows: the list stands above that row, and the documentation never covers the list. A
//! window too narrow for the list and the documentation side by side stacks them, and a long
//! comment scrolls inside the frame it is given.

use std::fs;
use std::path::{Path, PathBuf};

use lang_api::CompletionEntry;
use ui_kit::gpui;
use ui_kit::gpui::{
    Bounds, Pixels, Point, ScrollDelta, ScrollEvent, Size, TestAppContext, VisualTestContext,
    WindowHandle, size,
};
use ui_kit::metrics::{CODE_LINE_HEIGHT, SPACE_XL};
use ui_kit::{Modifiers, point, px};
use workspace::Workspace;

use crate::window_tests::{
    bounds_of, draw, editor_of, line_height, open_path, press, sample_project, type_text,
};
use crate::window_tests_speed::{SpeedLanguage, open_window};

/// The gap between the list and its documentation.
const GAP: f32 = 4.;
/// Half a pixel: the layout rounds the edges of the boxes.
const SLACK: f32 = 0.5;
/// The rows the list shows at most, as `MAX_SHOWN` of the editor.
const SHOWN: usize = 12;

/// Fourteen entries that share the prefix, so the list shows its most rows and scrolls. Only
/// the first one has a comment.
fn entries() -> Vec<CompletionEntry> {
    (0..14)
        .map(|index| CompletionEntry {
            label: format!("alpha{index}"),
            insert_text: Some(format!("alpha{index}")),
            documentation: (index == 0).then(long_documentation),
            ..CompletionEntry::default()
        })
        .collect()
}

/// Twelve lines of a comment, each one longer than the box beside the list: the comment has
/// more rows than the frame holds.
fn long_documentation() -> String {
    (0..12)
        .map(|line| {
            format!(
                "Line {line} of a comment that is long enough to wrap inside the box beside the list and keep on going."
            )
        })
        .collect::<Vec<_>>()
        // Blank lines make each line a paragraph of its own: a single newline joins them.
        .join("\n\n")
}

/// Resizes the window and lets it lay out again.
fn resize(cx: &mut TestAppContext, window: WindowHandle<Workspace>, width: f32, height: f32) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.resize(size(px(width), px(height)));
        window.bounds_changed(cx);
    });
    cx.run_until_parked();
    draw(cx, window);
}

/// Turns the wheel down by `lines` with the pointer at `position`.
fn wheel_down(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    position: Point<Pixels>,
    lines: f32,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., -lines)),
        modifiers: Modifiers::default(),
        ..Default::default()
    });
    cx.run_until_parked();
    draw(cx, window);
}

/// A file of `lines` empty lines: a caret that moves down over them stays on empty rows.
fn write_lines(root: &Path, lines: usize) -> PathBuf {
    let path = root.join("src").join("main.txt");
    fs::write(&path, "\n".repeat(lines)).unwrap();
    path
}

/// The caret row and the text area as the last frame drew them.
fn caret_line(cx: &TestAppContext, view: &gpui::Entity<editor_view::EditorView>) -> Bounds<Pixels> {
    view.read_with(cx, |view, _| view.caret_line_bounds())
        .expect("the frame drew the row of the caret")
}

fn text_area(cx: &TestAppContext, view: &gpui::Entity<editor_view::EditorView>) -> Bounds<Pixels> {
    view.read_with(cx, |view, _| view.editor_bounds())
        .expect("the frame laid out the text")
}

/// Opens the sample project at a file of many lines, in a window of `width` by `height`, and
/// walks the caret down until its row is the last one the editor shows in full.
fn open_at_last_row(
    cx: &mut TestAppContext,
    name: &str,
    width: f32,
    height: f32,
) -> (
    WindowHandle<Workspace>,
    gpui::Entity<editor_view::EditorView>,
) {
    let root = sample_project(name);
    let path = write_lines(&root, 200);
    let language = SpeedLanguage::new();
    language.set_entries(entries());
    let window = open_window(cx, root, language);
    cx.run_until_parked();
    draw(cx, window);
    resize(cx, window, width, height);
    open_path(cx, window, &path);
    window
        .update(cx, |workspace, window, cx| {
            workspace.focus_editor(window, cx)
        })
        .unwrap();
    let view = editor_of(cx, window, &path);
    let row = px(line_height(cx));
    for _ in 0..400 {
        let line = caret_line(cx, &view);
        let text = text_area(cx, &view);
        if line.bottom() + row > text.bottom() {
            break;
        }
        press(cx, window, "down");
        draw(cx, window);
    }
    let line = caret_line(cx, &view);
    let text = text_area(cx, &view);
    assert!(
        line.bottom() <= text.bottom() + px(SLACK) && line.bottom() + row > text.bottom(),
        "the caret row {line:?} is the last one the editor shows in {text:?}"
    );
    (window, view)
}

/// Whether two boxes share a pixel, with the half pixel of the layout to spare.
fn overlaps(left: Bounds<Pixels>, right: Bounds<Pixels>) -> bool {
    let slack = px(SLACK);
    left.right() - slack > right.left()
        && right.right() - slack > left.left()
        && left.bottom() - slack > right.top()
        && right.bottom() - slack > left.top()
}

/// Whether a box stands in the window.
fn inside(bounds: Bounds<Pixels>, viewport: Size<Pixels>) -> bool {
    let slack = px(SLACK);
    bounds.left() >= -slack
        && bounds.top() >= -slack
        && bounds.right() <= viewport.width + slack
        && bounds.bottom() <= viewport.height + slack
}

/// Whether a distance is the gap between the list and its documentation.
fn is_gap(distance: Pixels) -> bool {
    (f32::from(distance) - GAP).abs() <= 1.5
}

/// Types a letter on the caret row: the list of the entries opens above that row, because the
/// row is the last one the editor shows.
fn open_list(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    type_text(cx, window, "a");
    draw(cx, window);
}

/// The list and its documentation as the last frame drew them, and the caret row. Checks what
/// every placement keeps: the list above the caret, both in the window, the documentation clear
/// of the list and a gap from it, and no taller than the cap.
fn check_placement(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    view: &gpui::Entity<editor_view::EditorView>,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let list = bounds_of(cx, window, "completion-popup");
    let doc = bounds_of(cx, window, "completion-doc");
    let caret = caret_line(cx, view);
    let viewport = window
        .update(cx, |_, window, _| window.viewport_size())
        .unwrap();
    assert!(
        list.bottom() <= caret.top() + px(SLACK),
        "the list {list:?} stands above the caret row {caret:?}"
    );
    assert!(inside(list, viewport), "the list {list:?} is in the window");
    assert!(
        inside(doc, viewport),
        "the documentation {doc:?} is in the window"
    );
    assert!(
        !overlaps(list, doc),
        "the documentation {doc:?} covers the list {list:?}"
    );
    let beside = is_gap(doc.left() - list.right()) || is_gap(list.left() - doc.right());
    let stacked = is_gap(list.top() - doc.bottom());
    assert!(
        beside || stacked,
        "the documentation {doc:?} stands a gap from the list {list:?}"
    );
    let row = px(CODE_LINE_HEIGHT.max(line_height(cx)));
    let cap = row * SHOWN as f32 + px(10.) + px(SPACE_XL);
    assert!(
        doc.size.height <= cap + px(SLACK),
        "the documentation is {} px tall, more than the cap {cap:?}",
        doc.size.height
    );
    (list, doc)
}

/// The documentation scrolls: its last row runs past its frame, and the wheel over the frame
/// moves the rows up.
fn check_scroll(cx: &mut TestAppContext, window: WindowHandle<Workspace>, doc: Bounds<Pixels>) {
    let last = bounds_of(cx, window, "completion-doc-row-7");
    assert!(
        last.bottom() > doc.bottom(),
        "the last row {last:?} runs past the frame {doc:?}"
    );
    let first = bounds_of(cx, window, "completion-doc-row-0").top();
    wheel_down(cx, window, doc.center(), 3.);
    let moved = bounds_of(cx, window, "completion-doc-row-0").top();
    assert!(
        moved < first - px(1.),
        "the wheel over the documentation moves its rows: {first:?} -> {moved:?}"
    );
}

#[ui_kit::gpui::test]
fn the_documentation_stands_beside_a_list_above_the_last_row_of_a_wide_window(
    cx: &mut TestAppContext,
) {
    let (window, view) = open_at_last_row(cx, "completion-doc-place-wide", 1600., 1000.);
    open_list(cx, window);
    let (list, doc) = check_placement(cx, window, &view);
    assert!(
        is_gap(doc.left() - list.right()) || is_gap(list.left() - doc.right()),
        "a wide window has room beside the list: {doc:?} and {list:?}"
    );
    check_scroll(cx, window, doc);
}

#[ui_kit::gpui::test]
fn the_documentation_stacks_above_a_list_above_the_last_row_of_a_narrow_window(
    cx: &mut TestAppContext,
) {
    let (window, view) = open_at_last_row(cx, "completion-doc-place-narrow", 800., 900.);
    open_list(cx, window);
    let (list, doc) = check_placement(cx, window, &view);
    assert!(
        is_gap(list.top() - doc.bottom()),
        "a narrow window stacks the documentation above the list: {doc:?} and {list:?}"
    );
    check_scroll(cx, window, doc);
}
