//! T-0486: the New Project wizard without the small rough edges. An opened form shows a
//! grey hint under Name rather than a red error, the error comes once the name is touched
//! or Create is pressed, and a double or triple click on a field moves the input there as
//! a single click does. The hint under Build system names what the first build really does.
//!
//! `cargo test -p panels window_tests_new_project_wizard`

use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{
    MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext, WindowHandle,
};

use crate::start::StartScreen;
use crate::window_tests::{bounds_of, click, draw};
use crate::window_tests_new_project::{generators, open};

/// Presses the left button `count` times at `position`, as the system reports a double or
/// a triple click: every press carries its number in the sequence.
fn click_times(
    cx: &mut TestAppContext,
    screen: WindowHandle<StartScreen>,
    selector: &'static str,
    count: usize,
) {
    let position = bounds_of(cx, screen, selector).center();
    let mut visual = VisualTestContext::from_window(screen.into(), cx);
    for click_count in 1..=count {
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count,
        });
    }
    cx.run_until_parked();
}

fn name_of(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> String {
    screen
        .read_with(cx, |screen, _| {
            screen.wizard_for_test().name_text().to_owned()
        })
        .unwrap()
}

fn location_of(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> String {
    screen
        .read_with(cx, |screen, _| {
            screen.wizard_for_test().location_text().to_owned()
        })
        .unwrap()
}

fn error_of(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> Option<String> {
    screen
        .read_with(cx, |screen, _| screen.wizard_for_test().error_text())
        .unwrap()
}

#[ui_kit::gpui::test]
fn an_opened_wizard_shows_no_name_error_and_the_error_comes_once_the_name_is_touched(
    cx: &mut TestAppContext,
) {
    let screen = open(cx, "wizard-name", generators("wizard-name"));

    assert_eq!(
        error_of(cx, screen),
        None,
        "an opened form shows no red error under Name"
    );

    // Typing into the name and erasing it marks the field as touched: now the reason it
    // cannot be written shows.
    cx.simulate_input(screen.into(), "demo");
    cx.run_until_parked();
    cx.simulate_keystrokes(screen.into(), "backspace backspace backspace backspace");
    cx.run_until_parked();
    draw(cx, screen);

    assert_eq!(name_of(cx, screen), "");
    assert_eq!(
        error_of(cx, screen).as_deref(),
        Some("The name is empty"),
        "the touched name shows the error"
    );

    // The same for an untouched form whose Create was pressed.
    let screen = open(cx, "wizard-create", generators("wizard-create"));
    click(cx, screen, "new-project-create");
    draw(cx, screen);
    assert_eq!(
        error_of(cx, screen).as_deref(),
        Some("The name is empty"),
        "Create says why the project is not written"
    );
}

#[ui_kit::gpui::test]
fn a_double_and_a_triple_click_on_the_location_move_the_input_there(cx: &mut TestAppContext) {
    for count in [2, 3] {
        let screen = open(
            cx,
            &format!("wizard-click-{count}"),
            generators(&format!("wizard-click-{count}")),
        );
        assert_eq!(name_of(cx, screen), "");

        click_times(cx, screen, "new-project-location", count);
        draw(cx, screen);
        cx.simulate_input(screen.into(), "x");
        cx.run_until_parked();
        draw(cx, screen);

        assert_eq!(
            name_of(cx, screen),
            "",
            "a click of {count} on Location leaves Name alone"
        );
        assert!(
            location_of(cx, screen).ends_with('x'),
            "a click of {count} puts the input in Location: {}",
            location_of(cx, screen)
        );
    }
}

#[ui_kit::gpui::test]
fn the_press_of_the_location_moves_the_input_there_before_the_release(cx: &mut TestAppContext) {
    let screen = open(cx, "wizard-press", generators("wizard-press"));
    let position = bounds_of(cx, screen, "new-project-location").center();
    let mut visual = VisualTestContext::from_window(screen.into(), cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 2,
        first_mouse: false,
    });
    cx.run_until_parked();
    cx.simulate_input(screen.into(), "y");
    cx.run_until_parked();

    assert_eq!(name_of(cx, screen), "");
    assert!(
        location_of(cx, screen).ends_with('y'),
        "the press itself moves the input, whatever the click count is"
    );
}

#[ui_kit::gpui::test]
fn the_hint_under_build_system_follows_the_chosen_tool(cx: &mut TestAppContext) {
    let screen = open(cx, "wizard-hint", generators("wizard-hint"));
    // The first field of a plain project is its build system.
    let hint = |cx: &mut TestAppContext| {
        screen
            .read_with(cx, |screen, _| screen.wizard_for_test().hint_of(0))
            .unwrap()
            .unwrap_or_default()
    };

    let first = hint(cx);
    assert!(first.contains("first build downloads"), "{first}");

    click(cx, screen, "new-project-choice-build");
    draw(cx, screen);
    click(cx, screen, "new-project-choice-build-gradle");
    draw(cx, screen);
    let second = hint(cx);
    assert!(second.contains("offers to download Gradle"), "{second}");
    assert_ne!(first, second);
}
