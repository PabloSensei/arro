//! The text of the Run and Debug consoles as IDEA selects it: a drag over the lines, a
//! double click on a word, Ctrl+C, Ctrl+A and the rows of the context menu.
//!
//! `cargo test -p panels window_tests_console_selection`

use ui_kit::gpui;
use ui_kit::gpui::{
    MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext, WindowHandle,
};
use ui_kit::{Modifiers, point, px};
use workspace::{DEBUG_TOOL, RUN_TOOL, Workspace};

use crate::window_tests::{bounds_of, click, draw, open_sample_window, press};
use crate::window_tests_run::{debug_panel, run_panel};

fn show_run(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(RUN_TOOL, window, cx)
        })
        .unwrap();
}

fn show_debug(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DEBUG_TOOL, window, cx)
        })
        .unwrap();
}

/// Puts lines into the console of the Run tool window the way a program writes them.
fn seed(cx: &mut TestAppContext, window: WindowHandle<Workspace>, lines: &[&str]) {
    let panel = run_panel(cx);
    window
        .update(cx, |_, _, cx| {
            panel.update(cx, |panel, cx| {
                panel.seed_console_lines(lines);
                cx.notify();
            });
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// The labels of the open menu and whether the row runs its action.
fn menu_rows(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<(String, bool)> {
    window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().map(|entries| {
                entries
                    .iter()
                    .map(|entry| (entry.label.to_string(), entry.is_enabled()))
                    .collect::<Vec<_>>()
            })
        })
        .unwrap()
        .expect("the console menu opens")
}

fn drag(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    drop(visual);
    cx.run_until_parked();
    draw(cx, window);
}

fn double_click(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    at: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for clicks in 1..=2 {
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: clicks,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: clicks,
        });
    }
    drop(visual);
    cx.run_until_parked();
    draw(cx, window);
}

fn right_click(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    at: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    drop(visual);
    cx.run_until_parked();
    draw(cx, window);
}

/// The row of a console started at its left edge, so that the place in the text is the
/// first byte of the line.
fn line_start(bounds: gpui::Bounds<gpui::Pixels>, pad: f32) -> gpui::Point<gpui::Pixels> {
    point(bounds.left() + px(pad + 1.), bounds.center().y)
}

/// The row of a console ended at its right edge, past the text of a short line.
fn line_end(bounds: gpui::Bounds<gpui::Pixels>) -> gpui::Point<gpui::Pixels> {
    point(bounds.right() - px(20.), bounds.center().y)
}

#[ui_kit::gpui::test]
fn a_drag_over_two_lines_copies_them(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-selection-drag");
    show_run(cx, window);
    seed(cx, window, &["alpha", "beta gamma", "delta epsilon"]);

    let second = bounds_of(cx, window, "run-console-line-1");
    let third = bounds_of(cx, window, "run-console-line-2");
    drag(cx, window, line_start(second, 12.), line_end(third));

    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("beta gamma\ndelta epsilon"),
        "the lines the drag covers go to the clipboard"
    );
}

#[ui_kit::gpui::test]
fn ctrl_a_and_ctrl_c_copy_the_whole_output(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-selection-all");
    show_run(cx, window);
    seed(cx, window, &["alpha", "beta", "gamma"]);

    press(cx, window, "ctrl-a");
    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("alpha\nbeta\ngamma"),
        "Select All takes every line of the output"
    );
}

#[ui_kit::gpui::test]
fn the_console_menu_puts_copy_first_and_it_waits_for_a_selection(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-selection-menu");
    show_run(cx, window);
    seed(cx, window, &["alpha", "beta"]);

    let line = bounds_of(cx, window, "run-console-line-1");
    right_click(cx, window, line.center());
    let entries = menu_rows(cx, window);
    assert_eq!(entries[0].0, "Copy");
    assert!(!entries[0].1, "Copy is grey without a selection");
    assert_eq!(entries[1].0, "Select All");
    assert_eq!(entries[2].0, "Clear All");

    // A selection turns Copy on.
    press(cx, window, "escape");
    draw(cx, window);
    drag(cx, window, line_start(line, 12.), line_end(line));
    right_click(cx, window, line.center());
    let entries = menu_rows(cx, window);
    assert!(entries[0].1, "Copy applies to the selected text");
}

#[ui_kit::gpui::test]
fn a_double_click_takes_the_word_under_the_pointer(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-selection-word");
    show_run(cx, window);
    seed(cx, window, &["betaword", "second"]);

    let line = bounds_of(cx, window, "run-console-line-0");
    double_click(cx, window, line_start(line, 12.));
    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("betaword"),
        "a double click takes the whole word"
    );
}

#[ui_kit::gpui::test]
fn a_wrapped_console_selects_whole_lines(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-selection-wrap");
    show_run(cx, window);
    seed(cx, window, &["alpha", "beta", "gamma"]);
    click(cx, window, "run-soft-wrap");
    draw(cx, window);

    let second = bounds_of(cx, window, "run-console-line-1");
    let third = bounds_of(cx, window, "run-console-line-2");
    drag(cx, window, line_start(second, 12.), line_end(third));

    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("beta\ngamma"),
        "the wrapped console selects whole lines"
    );
}

#[ui_kit::gpui::test]
fn a_drag_in_the_debug_console_copies_its_lines(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "debug-console-selection");
    show_debug(cx, window);
    let debug = debug_panel(cx);
    debug.update(cx, |panel, cx| {
        panel.push_output("one", false, cx);
        panel.push_output("two three", false, cx);
        panel.push_output("four", false, cx);
        panel.show_console(cx);
    });
    cx.run_until_parked();
    draw(cx, window);

    let second = bounds_of(cx, window, "debug-console-line-1");
    let third = bounds_of(cx, window, "debug-console-line-2");
    drag(cx, window, line_start(second, 8.), line_end(third));

    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("two three\nfour"),
        "the Debug console selects and copies the same way"
    );
}
