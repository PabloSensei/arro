//! T-0491: a click in a field of the Welcome screen makes it the field of the keys, a
//! folder can be picked for a clone and for a new project, and the clone says where it
//! goes. The frames of the fields are drawn by `ui-kit` with the border of a field of a
//! dialog; `check-fields` keeps them on its one renderer.
//!
//! `cargo test -p panels window_tests_start_fields`

use std::path::PathBuf;

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use ui_kit::{Theme, px};

use crate::start::{ProjectTemplate, StartScreen};
use crate::window_tests::{bounds_of, click, draw, sample_project, scratch};
use crate::window_tests_start_welcome::dialog_window;

/// The welcome screen in a window of the test platform, without starting a program of the
/// project and with the templates the release falls back to when the application has no
/// generators.
fn open(cx: &mut TestAppContext, name: &str) -> WindowHandle<StartScreen> {
    let root = sample_project(name);
    let templates = vec![ProjectTemplate {
        label: "Plain",
        files: |_| Vec::new(),
    }];
    let screen = cx.add_window(|window, cx| {
        cx.set_global(Theme::dark());
        let mut screen = StartScreen::new_for_test(
            vec![root.clone()],
            scratch(&format!("start-fields-state-{name}")),
            templates,
            window,
            cx,
        );
        screen.keep_window_for_test();
        screen
    });
    cx.run_until_parked();
    draw(cx, screen);
    screen
}

fn press(cx: &mut TestAppContext, window: WindowHandle<StartScreen>, keys: &str) {
    cx.simulate_keystrokes(window.into(), keys);
    cx.run_until_parked();
}

fn type_text(cx: &mut TestAppContext, window: WindowHandle<StartScreen>, text: &str) {
    cx.simulate_input(window.into(), text);
    cx.run_until_parked();
}

/// A click in Directory makes it the field of the keys, and the summary under it shows the
/// folder the clone goes into.
#[ui_kit::gpui::test]
fn a_click_in_the_clone_directory_takes_the_typing_and_the_clone_shows_its_folder(
    cx: &mut TestAppContext,
) {
    let screen = open(cx, "start-fields-clone");
    click(cx, screen, "start-clone");
    let screen = dialog_window(cx, "clone");
    draw(cx, screen);
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.mode_name())
            .unwrap(),
        "clone"
    );

    type_text(cx, screen, "https://host/a/b.git");
    draw(cx, screen);
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.url_text().to_owned())
            .unwrap(),
        "https://host/a/b.git"
    );

    click(cx, screen, "start-location");
    draw(cx, screen);
    press(cx, screen, "ctrl-a");
    type_text(cx, screen, "E:\\x");
    draw(cx, screen);

    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.location.text.clone())
            .unwrap(),
        "E:\\x"
    );
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.url_text().to_owned())
            .unwrap(),
        "https://host/a/b.git",
        "the click in Directory leaves the URL alone"
    );

    let target = PathBuf::from("E:\\x").join("b").display().to_string();
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.clone_target_for_test())
            .unwrap(),
        Some(target)
    );
    assert!(
        bounds_of(cx, screen, "start-clone-target").size.width > px(0.),
        "the folder of the clone is on screen"
    );
}

/// A click in Location, then in Name, moves the typing of New Project with the click.
#[ui_kit::gpui::test]
fn a_click_in_the_new_project_fields_takes_the_typing(cx: &mut TestAppContext) {
    let screen = open(cx, "start-fields-new");
    click(cx, screen, "start-new");
    let screen = dialog_window(cx, "new");
    draw(cx, screen);
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.mode_name())
            .unwrap(),
        "new"
    );

    click(cx, screen, "start-location");
    draw(cx, screen);
    press(cx, screen, "ctrl-a");
    type_text(cx, screen, "D:/work");
    draw(cx, screen);
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.location.text.clone())
            .unwrap(),
        "D:/work"
    );
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.name.text.clone())
            .unwrap(),
        "",
        "the click in Location leaves the name alone"
    );

    click(cx, screen, "start-name");
    draw(cx, screen);
    type_text(cx, screen, "demo");
    draw(cx, screen);
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.name.text.clone())
            .unwrap(),
        "demo"
    );
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.location.text.clone())
            .unwrap(),
        "D:/work",
        "the click in Name leaves the location alone"
    );
}

/// The form of the language, which the release opens: a click in Location, then in Name,
/// moves the typing there as well.
#[ui_kit::gpui::test]
fn a_click_in_the_wizard_fields_takes_the_typing(cx: &mut TestAppContext) {
    let name = "start-fields-wizard";
    let screen = crate::window_tests_new_project::open(
        cx,
        name,
        crate::window_tests_new_project::generators(name),
    );

    click(cx, screen, "new-project-location");
    draw(cx, screen);
    press(cx, screen, "ctrl-a");
    type_text(cx, screen, "C:/made");
    draw(cx, screen);
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen
                .wizard_for_test()
                .location_text()
                .to_owned())
            .unwrap(),
        "C:/made"
    );
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen
                .wizard_for_test()
                .name_text()
                .to_owned())
            .unwrap(),
        "",
        "the click in Location leaves the name alone"
    );

    click(cx, screen, "new-project-name");
    draw(cx, screen);
    type_text(cx, screen, "demo");
    draw(cx, screen);
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen
                .wizard_for_test()
                .name_text()
                .to_owned())
            .unwrap(),
        "demo"
    );
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen
                .wizard_for_test()
                .location_text()
                .to_owned())
            .unwrap(),
        "C:/made",
        "the click in Name leaves the location alone"
    );
}

/// The `...` button beside Directory of a clone asks for a folder and puts it into the
/// field, without opening the folder.
#[ui_kit::gpui::test]
fn the_folder_button_of_a_clone_puts_the_picked_folder_into_directory(cx: &mut TestAppContext) {
    let screen = open(cx, "start-fields-browse");
    click(cx, screen, "start-clone");
    let screen = dialog_window(cx, "clone");
    draw(cx, screen);

    click(cx, screen, "start-directory-browse");
    assert!(cx.did_prompt_for_paths(), "the button asks for a folder");
    let picked = scratch("start-fields-picked");
    cx.simulate_path_prompt_response(|_| Some(vec![picked.clone()]));
    cx.run_until_parked();
    draw(cx, screen);

    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.location.text.clone())
            .unwrap(),
        picked.display().to_string()
    );
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen.mode_name())
            .unwrap(),
        "clone",
        "picking a folder does not open it"
    );
}

/// The `...` button of Location in New Project puts the picked folder into the field and
/// leaves the typing there.
#[ui_kit::gpui::test]
fn the_folder_button_of_a_new_project_puts_the_picked_folder_into_location(
    cx: &mut TestAppContext,
) {
    let name = "start-fields-browse-wizard";
    let screen = crate::window_tests_new_project::open(
        cx,
        name,
        crate::window_tests_new_project::generators(name),
    );

    click(cx, screen, "new-project-location-browse");
    assert!(cx.did_prompt_for_paths(), "the button asks for a folder");
    let picked = scratch("start-fields-picked-wizard");
    cx.simulate_path_prompt_response(|_| Some(vec![picked.clone()]));
    cx.run_until_parked();
    draw(cx, screen);

    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen
                .wizard_for_test()
                .location_text()
                .to_owned())
            .unwrap(),
        picked.display().to_string()
    );

    type_text(cx, screen, "made");
    assert_eq!(
        screen
            .read_with(cx, |screen, _| screen
                .wizard_for_test()
                .location_text()
                .to_owned())
            .unwrap(),
        format!("{}made", picked.display()),
        "the typing goes on in the field the button filled"
    );
}
