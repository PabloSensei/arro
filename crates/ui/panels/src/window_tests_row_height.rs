//! The rows of the editor are a whole number of device pixels high in the scale of the window,
//! and the row on top stays the row it was when that height changes.

use std::fs;

use ui_kit::gpui::{self, TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::window_tests::{draw, editor_of, line_height, open_path, open_window, sample_project};

fn set_ui_scale(cx: &mut TestAppContext, window: WindowHandle<Workspace>, scale: f32) {
    window
        .update(cx, |workspace, _, cx| {
            workspace.update_settings(|settings| *settings = settings.with_ui_scale(scale), cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn a_jump_before_the_first_frame_keeps_its_line_on_screen(cx: &mut TestAppContext) {
    let root = sample_project("row-height-jump");
    let path = root.join("src").join("main.txt");
    let text: String = (1..=3000).map(|line| format!("line {line}\n")).collect();
    fs::write(&path, text).unwrap();
    let window = open_window(cx, root);
    cx.run_until_parked();
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);
    view.update(cx, |view, cx| view.go_to_line(1500, cx));
    cx.run_until_parked();
    draw(cx, window);
    draw(cx, window);

    assert!(
        view.read_with(cx, |view, _| view.line_number_bounds(1500))
            .is_some(),
        "the line the jump went to is on screen after the first frames"
    );
}

#[ui_kit::gpui::test]
fn a_change_of_the_row_height_keeps_the_row_on_top(cx: &mut TestAppContext) {
    let root = sample_project("row-height-top");
    let path = root.join("src").join("main.txt");
    let text: String = (1..=3000).map(|line| format!("line {line}\n")).collect();
    fs::write(&path, text).unwrap();
    let window = open_window(cx, root);
    cx.run_until_parked();
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);
    view.update(cx, |view, cx| view.go_to_line(1500, cx));
    cx.run_until_parked();
    draw(cx, window);
    draw(cx, window);

    let height = line_height(cx);
    let row_before = view.read_with(cx, |view, _| view.scroll_top()) / height;
    set_ui_scale(cx, window, 1.5);
    let height_after = line_height(cx);
    assert!(
        (height_after - height).abs() > 0.01,
        "the scale changes the height of a row: {height} to {height_after}"
    );
    let row_after = view.read_with(cx, |view, _| view.scroll_top()) / height_after;
    assert!(
        (row_after - row_before).abs() < 0.5,
        "the row on top stays the same row: {row_before} then {row_after}"
    );
}

#[ui_kit::gpui::test]
fn a_row_is_26_device_pixels_on_a_display_of_115_dpi(cx: &mut TestAppContext) {
    let root = sample_project("row-height-115");
    let path = root.join("src").join("main.txt");
    let window = open_window(cx, root);
    cx.run_until_parked();
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);
    draw(cx, window);

    // Windows reports a display of 115 DPI as a scale of 115 / 96.
    let display = 115. / 96.;
    cx.simulate_window_scale_factor_change(window.into(), display);
    cx.run_until_parked();
    draw(cx, window);
    draw(cx, window);

    let scale = window
        .update(cx, |_, window, _| window.scale_factor())
        .unwrap();
    assert!(
        (scale - display).abs() < 1e-3,
        "the window is on the display: {scale}"
    );
    let device = view.read_with(cx, |view, _| view.line_height()) * scale;
    assert!(
        (device - 26.).abs() < 0.01,
        "a row is 26 device pixels at 115 DPI: {device}"
    );
}
