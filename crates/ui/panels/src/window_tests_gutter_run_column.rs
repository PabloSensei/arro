//! The gutter of the editor keeps the number of a line that has a run mark. The icon of the
//! run stands in its own column right of the number; a click on the icon runs the line, and
//! a click on the number places a breakpoint.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use editor_view::{EditorEvent, PlaceMark, PlaceTarget, RunMark, RunMarkState};
use ui_kit::gpui::{self, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, Theme, px};
use workspace::Workspace;

use crate::window_tests::draw;
use crate::window_tests_folding::open_text;

fn run_mark(line: u32) -> RunMark {
    RunMark {
        line,
        state: RunMarkState::Ready,
        color: Theme::dark().accent,
    }
}

fn place_mark(line: u32) -> PlaceMark {
    PlaceMark {
        line,
        icon: "nodes/class".into(),
        color: Theme::dark().accent,
        hint: "A place".into(),
        list: false,
        places: vec![PlaceTarget {
            label: "Main".to_owned(),
            file: PathBuf::from("src/Main.txt"),
            offset: 0,
        }],
    }
}

fn click_at(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    at: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// The lines with a breakpoint in the debugger, counted from one.
fn breakpoint_lines(cx: &mut TestAppContext, path: &Path) -> Vec<u32> {
    let debug = cx.update(|cx| cx.global::<crate::debug::ActiveDebug>().0.clone());
    debug.read_with(cx, |panel, _| panel.breakpoint_lines(path))
}

#[ui_kit::gpui::test]
fn a_run_mark_keeps_its_number_and_puts_its_icon_right_of_the_number(cx: &mut TestAppContext) {
    let (_path, window, view) = open_text(cx, "gutter-run-column", "one\ntwo\nthree\n");
    view.update(cx, |view, cx| view.set_run_marks(vec![run_mark(1)], cx));
    draw(cx, window);

    let editor = view
        .read_with(cx, |view, _| view.editor_bounds())
        .expect("the editor is on screen");
    let gutter = view.read_with(cx, |view, _| view.gutter_width());
    let number = view
        .read_with(cx, |view, _| view.line_number_bounds(1))
        .expect("the number of the line with the mark is on screen");
    let icon = view
        .read_with(cx, |view, _| view.run_icon_bounds(1))
        .expect("the run mark has its icon on screen");

    assert!(
        icon.left() >= number.right(),
        "the icon stands right of the number: {icon:?} after {number:?}"
    );
    assert!(
        icon.right() <= editor.left() + px(gutter - 20.),
        "the icon stands left of the fold button: {icon:?} in {editor:?}"
    );
}

#[ui_kit::gpui::test]
fn a_click_on_the_run_icon_runs_the_line_and_a_click_on_the_number_places_a_breakpoint(
    cx: &mut TestAppContext,
) {
    let (path, window, view) = open_text(cx, "gutter-run-clicks", "one\ntwo\nthree\n");
    view.update(cx, |view, cx| view.set_run_marks(vec![run_mark(1)], cx));
    draw(cx, window);

    let runs = Rc::new(RefCell::new(Vec::new()));
    let sink = runs.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &EditorEvent, _| {
            if let EditorEvent::RunMark(line) = event {
                sink.borrow_mut().push(*line);
            }
        })
    });

    let icon = view
        .read_with(cx, |view, _| view.run_icon_bounds(1))
        .expect("the run mark has its icon on screen");
    click_at(cx, window, icon.center());
    assert_eq!(
        runs.borrow().as_slice(),
        &[1],
        "a click on the icon asks for the run of the line"
    );
    assert!(
        breakpoint_lines(cx, &path).is_empty(),
        "a click on the icon places no breakpoint"
    );

    let number = view
        .read_with(cx, |view, _| view.line_number_bounds(1))
        .expect("the number of the line with the mark is on screen");
    click_at(cx, window, number.center());
    assert_eq!(
        breakpoint_lines(cx, &path),
        vec![2],
        "a click on the number places a breakpoint on the line, counted from one"
    );
    assert_eq!(
        runs.borrow().len(),
        1,
        "a click on the number asks for no run"
    );
}

/// A click on the icon of a test opens the menu of the test, as a click on its mark did before.
/// The fixture of the test menus is Windows-only, so the test is too.
#[cfg(windows)]
mod test_menu {
    use ui_kit::Modifiers;
    use ui_kit::gpui;
    use ui_kit::gpui::{TestAppContext, VisualTestContext};

    use crate::window_tests::draw;
    use crate::window_tests_test_marks_menu::{menu_labels, open_mark, open_probe};

    #[ui_kit::gpui::test]
    fn a_click_on_the_icon_of_a_test_opens_its_menu(cx: &mut TestAppContext) {
        let probe = open_probe(cx, "gutter-run-icon-menu", false);
        let view = open_mark(cx, &probe);
        draw(cx, probe.window);
        let icon = view
            .read_with(cx, |view, _| view.run_icon_bounds(1))
            .expect("the mark of the test has its icon on screen");

        let mut visual = VisualTestContext::from_window(probe.window.into(), cx);
        visual.simulate_click(icon.center(), Modifiers::default());
        cx.run_until_parked();
        draw(cx, probe.window);

        let labels = menu_labels(cx, probe.window);
        assert!(
            labels.iter().any(|label| label == "Run 'works()'"),
            "a click on the icon opens the menu of the test: {labels:?}"
        );
    }
}

#[ui_kit::gpui::test]
fn a_breakpoint_hides_the_number_of_its_line_and_stands_centred_on_it(cx: &mut TestAppContext) {
    let text: String = (1..=12).map(|line| format!("line {line}\n")).collect();
    let (path, window, view) = open_text(cx, "gutter-breakpoint-number", &text);
    draw(cx, window);

    let number = view
        .read_with(cx, |view, _| view.line_number_bounds(9))
        .expect("the number of the tenth line is on screen");
    click_at(cx, window, number.center());
    assert_eq!(
        breakpoint_lines(cx, &path),
        vec![10],
        "a click on the number places a breakpoint on the tenth line"
    );

    let dot = view
        .read_with(cx, |view, _| view.number_mark_bounds(9))
        .expect("the breakpoint covers the number of its line");
    let number = view
        .read_with(cx, |view, _| view.line_number_bounds(9))
        .expect("the number of the tenth line is still on screen");
    let row = view
        .read_with(cx, |view, _| view.line_bounds(9))
        .expect("the tenth line is on screen");
    assert!(
        view.read_with(cx, |view, _| view.number_hidden(9)),
        "a breakpoint hides the number of its line"
    );
    assert!(
        !view.read_with(cx, |view, _| view.number_hidden(0)),
        "a line without a mark keeps its number"
    );
    assert!(
        (f32::from(dot.center().x) - f32::from(number.center().x)).abs() < 0.5,
        "the dot stands centred on the number: {dot:?} over {number:?}"
    );
    assert!(
        (f32::from(dot.center().y) - f32::from(row.center().y)).abs() < 1.,
        "the dot stands in the middle of its row: {dot:?} in {row:?}"
    );
}

#[ui_kit::gpui::test]
fn each_kind_of_mark_hides_the_number_of_its_line(cx: &mut TestAppContext) {
    let (_path, window, view) = open_text(cx, "gutter-mark-kinds", "one\ntwo\nthree\nfour\n");
    view.update(cx, |view, cx| {
        view.set_function_breakpoints(vec![0], cx);
        view.set_field_watchpoints(vec![1], cx);
        view.set_breakpoints(vec![2], cx);
        view.set_temporary_breakpoints(vec![2], cx);
        view.set_execution_line(Some(3), cx);
    });
    draw(cx, window);

    for line in 0..4 {
        assert!(
            view.read_with(cx, |view, _| view.number_hidden(line)),
            "the mark of line {} hides its number",
            line + 1
        );
    }
}

#[ui_kit::gpui::test]
fn a_second_click_on_the_number_takes_the_breakpoint_away(cx: &mut TestAppContext) {
    let (path, window, view) = open_text(cx, "gutter-number-toggle", "one\ntwo\nthree\n");
    draw(cx, window);
    let number = view
        .read_with(cx, |view, _| view.line_number_bounds(0))
        .expect("the number of the first line is on screen");

    click_at(cx, window, number.center());
    assert_eq!(
        breakpoint_lines(cx, &path),
        vec![1],
        "a click on the number places a breakpoint"
    );
    click_at(cx, window, number.center());
    assert!(
        breakpoint_lines(cx, &path).is_empty(),
        "a click on the number of a breakpoint takes it away"
    );
}

#[ui_kit::gpui::test]
fn a_click_on_the_place_badge_in_the_icon_column_asks_for_the_place(cx: &mut TestAppContext) {
    let (_path, window, view) = open_text(cx, "gutter-place-badge", "one\ntwo\nthree\n");
    view.update(cx, |view, cx| view.set_place_marks(vec![place_mark(1)], cx));
    draw(cx, window);

    let places = Rc::new(RefCell::new(Vec::new()));
    let sink = places.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &EditorEvent, _| {
            if let EditorEvent::PlaceMark(line) = event {
                sink.borrow_mut().push(*line);
            }
        })
    });

    let editor = view
        .read_with(cx, |view, _| view.editor_bounds())
        .expect("the editor is on screen");
    let gutter = view.read_with(cx, |view, _| view.gutter_width());
    let row = view
        .read_with(cx, |view, _| view.line_bounds(1))
        .expect("the second line is on screen");
    // The icon column stands 22 to 38 pixels left of the right edge of the gutter.
    let at = gpui::point(editor.left() + px(gutter - 30.), row.center().y);
    click_at(cx, window, at);
    assert_eq!(
        places.borrow().as_slice(),
        &[1],
        "a click on the badge in the icon column asks for the place of its line"
    );
}

#[ui_kit::gpui::test]
fn a_run_mark_wins_the_icon_column_over_a_place_badge(cx: &mut TestAppContext) {
    let (_path, window, view) = open_text(cx, "gutter-run-wins", "one\ntwo\nthree\n");
    view.update(cx, |view, cx| {
        view.set_run_marks(vec![run_mark(1)], cx);
        view.set_place_marks(vec![place_mark(1)], cx);
    });
    draw(cx, window);

    let runs = Rc::new(RefCell::new(Vec::new()));
    let places = Rc::new(RefCell::new(Vec::new()));
    let (run_sink, place_sink) = (runs.clone(), places.clone());
    let _subscription = cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &EditorEvent, _| match event {
            EditorEvent::RunMark(line) => run_sink.borrow_mut().push(*line),
            EditorEvent::PlaceMark(line) => place_sink.borrow_mut().push(*line),
            _ => {}
        })
    });

    let icon = view
        .read_with(cx, |view, _| view.run_icon_bounds(1))
        .expect("the run mark has its icon on screen");
    click_at(cx, window, icon.center());
    assert_eq!(
        runs.borrow().as_slice(),
        &[1],
        "the icon of the run answers for the line"
    );
    assert!(
        places.borrow().is_empty(),
        "the badge of the place gives way to the icon of the run"
    );
}

#[ui_kit::gpui::test]
fn a_file_of_three_digits_keeps_a_gutter_of_64_to_68_pixels(cx: &mut TestAppContext) {
    let text: String = (1..=120).map(|line| format!("line {line}\n")).collect();
    let (_path, window, view) = open_text(cx, "gutter-three-digits", &text);
    draw(cx, window);
    let gutter = view.read_with(cx, |view, _| view.gutter_width());
    assert!(
        (64. ..=68.).contains(&gutter),
        "a file of up to three digits keeps a gutter of 64 to 68 pixels: {gutter}"
    );
}
