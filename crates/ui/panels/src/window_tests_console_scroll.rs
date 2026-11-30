//! A drag of the console that leaves it: the console scrolls toward the pointer while
//! the button is held, the selection reaches the lines that were not on screen, and a
//! release outside ends it. A filtered selection copies only the lines the filter keeps.
//!
//! `cargo test -p panels window_tests_console_scroll`

use std::time::Duration;

use ui_kit::gpui::{self, MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, point, px};
use workspace::{DEBUG_TOOL, RUN_TOOL, Workspace};

use crate::window_tests::{bounds_of, click, draw, open_sample_window, press, type_text};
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
    cx.run_until_parked();
    draw(cx, window);
    click(cx, window, "debug-tab-console");
    cx.run_until_parked();
    draw(cx, window);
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

/// The lines the program of the Debug tool window wrote.
fn push_debug(cx: &mut TestAppContext, lines: std::ops::Range<usize>) {
    let debug = debug_panel(cx);
    let text = lines
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    debug.update(cx, |panel, cx| panel.push_output(text, false, cx));
    cx.run_until_parked();
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    VisualTestContext::from_window(window.into(), cx)
        .debug_bounds(selector)
        .is_some()
}

fn press_drag(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
    drop(visual);
    cx.run_until_parked();
}

fn release(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    at: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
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
fn a_drag_below_the_console_scrolls_and_selects_the_lines_beyond_it(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-scroll-below");
    show_run(cx, window);
    let lines: Vec<String> = (1..=300).map(|index| format!("line {index}")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    seed(cx, window, &refs);
    assert!(
        !drawn(cx, window, "run-console-line-60"),
        "the far lines start out of view"
    );

    let second = bounds_of(cx, window, "run-console-line-1");
    let area = bounds_of(cx, window, "scroll-area-run-console");
    let below = point(area.center().x, area.bottom() + px(60.));
    press_drag(cx, window, line_start(second, 12.), below);

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        !drawn(cx, window, "run-console-line-0"),
        "the held drag scrolled the console away from its first lines"
    );

    release(cx, window, below);
    press(cx, window, "ctrl-c");
    let text = clipboard(cx).expect("the drag put its lines on the clipboard");
    let copied: Vec<&str> = text.lines().collect();
    assert_eq!(
        copied.first(),
        Some(&"line 2"),
        "the copy starts at the line of the press"
    );
    assert!(
        copied.contains(&"line 60"),
        "the selection reached a line that was not on screen: {copied:?}"
    );
    assert!(
        copied.last().is_some_and(|line| *line != "line 2"),
        "the selection reached past the line of the press"
    );
}

#[ui_kit::gpui::test]
fn a_drag_over_filtered_lines_copies_only_the_visible_ones(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-scroll-filter");
    show_run(cx, window);
    seed(
        cx,
        window,
        &["alpha one", "hidden", "alpha two", "hidden too"],
    );

    click(cx, window, "run-console-filter");
    draw(cx, window);
    type_text(cx, window, "alpha");
    draw(cx, window);

    let first = bounds_of(cx, window, "run-console-line-0");
    let second = bounds_of(cx, window, "run-console-line-2");
    press_drag(cx, window, line_start(first, 12.), line_end(second));
    release(cx, window, line_end(second));

    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("alpha one\nalpha two"),
        "the filter hides the lines between the two the drag covers"
    );
}

#[ui_kit::gpui::test]
fn output_during_a_drag_does_not_scroll_the_console(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "console-scroll-output");
    show_debug(cx, window);
    push_debug(cx, 0..300);
    draw(cx, window);

    let debug = debug_panel(cx);
    let before = debug.read_with(cx, |panel, _| panel.console_scroll_y());
    let first = bounds_of(cx, window, "debug-console-line-298");
    let second = bounds_of(cx, window, "debug-console-line-299");
    press_drag(cx, window, line_start(first, 8.), line_end(second));

    push_debug(cx, 300..302);
    draw(cx, window);
    assert_eq!(
        debug.read_with(cx, |panel, _| panel.console_scroll_y()),
        before,
        "new lines leave the view of a held drag alone"
    );

    release(cx, window, line_end(second));
}
