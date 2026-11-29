//! T-0501: the New Project and Get from VCS windows as IntelliJ IDEA draws them. Cancel and
//! Esc close a window without a project, Enter runs the primary action, the folder icon
//! inside a path field asks for a folder (Shift+Enter too), the JDK is chosen from a list
//! with its folder and the link to the download page, the advanced settings are folded at
//! first, and the Customize tab changes the icon set through the settings.
//!
//! `cargo test -p panels window_tests_start_dialogs`

use std::sync::Arc;

use base::Cancel;
use project_model::scaffold::{Choice, Created, Field, Generator, Request};
use ui_kit::Theme;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};

use crate::start::{ProjectTemplate, StartScreen};
use crate::window_tests::{click, draw, scratch, wait_for_signal};
use crate::window_tests_start_welcome::dialog_window;

/// A generator of the test: the fields the window shows, and a project of no files.
struct Stub {
    fields: Vec<Field>,
}

impl Generator for Stub {
    fn label(&self) -> &str {
        "Stub"
    }

    fn fields(&self) -> Vec<Field> {
        self.fields.clone()
    }

    fn create(&self, _request: &Request, _cancel: &Cancel) -> Result<Created, String> {
        Ok(Created::default())
    }
}

fn stub(fields: Vec<Field>) -> Vec<Arc<dyn Generator>> {
    vec![Arc::new(Stub { fields })]
}

/// A selector made at run time, for the clicks of a test.
fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

/// The welcome window, with no program started for a project.
fn open(cx: &mut TestAppContext, name: &str) -> WindowHandle<StartScreen> {
    let templates = vec![ProjectTemplate {
        label: "Plain",
        files: |_| Vec::new(),
    }];
    let screen = cx.add_window(|window, cx| {
        cx.set_global(Theme::dark());
        let mut screen = StartScreen::new_for_test(
            Vec::new(),
            scratch(&format!("start-dialogs-state-{name}")),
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

/// The windows of the start screen that are open, the welcome window among them.
fn screens(cx: &mut TestAppContext) -> usize {
    cx.windows()
        .into_iter()
        .filter(|handle| handle.clone().downcast::<StartScreen>().is_some())
        .count()
}

fn press(cx: &mut TestAppContext, window: WindowHandle<StartScreen>, keys: &str) {
    cx.simulate_keystrokes(window.into(), keys);
    cx.run_until_parked();
}

fn message(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> Option<String> {
    screen
        .read_with(cx, |screen, _| screen.message_for_test())
        .unwrap()
}

/// Whether the element with a selector stands in the window.
fn shown(
    cx: &mut TestAppContext,
    screen: WindowHandle<StartScreen>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(screen.into(), cx);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.debug_bounds(selector).is_some()
}

/// The New Project window of a welcome window with the fields of `generator`.
fn open_new(cx: &mut TestAppContext, name: &str, fields: Vec<Field>) -> WindowHandle<StartScreen> {
    let screen = open(cx, name);
    screen
        .update(cx, |screen, _, _| {
            screen.set_generators_for_test(stub(fields));
        })
        .unwrap();
    draw(cx, screen);
    click(cx, screen, "start-new");
    let dialog = dialog_window(cx, "new");
    draw(cx, dialog);
    dialog
}

/// The Get from VCS window of a welcome window.
fn open_clone(cx: &mut TestAppContext, name: &str) -> WindowHandle<StartScreen> {
    let screen = open(cx, name);
    click(cx, screen, "start-clone");
    let dialog = dialog_window(cx, "clone");
    draw(cx, dialog);
    dialog
}

#[ui_kit::gpui::test]
fn cancel_and_escape_close_the_dialogs_without_a_project(cx: &mut TestAppContext) {
    let screen = open(cx, "start-dialogs-cancel");
    screen
        .update(cx, |screen, _, _| {
            screen.set_generators_for_test(stub(Vec::new()));
        })
        .unwrap();
    draw(cx, screen);
    click(cx, screen, "start-new");
    let dialog = dialog_window(cx, "new");
    assert_eq!(screens(cx), 2, "the welcome window and New Project");
    click(cx, dialog, "new-project-cancel");
    assert_eq!(screens(cx), 1, "Cancel closes New Project only");

    click(cx, screen, "start-new");
    let dialog = dialog_window(cx, "new");
    press(cx, dialog, "escape");
    assert_eq!(screens(cx), 1, "Escape closes New Project only");

    click(cx, screen, "start-clone");
    let dialog = dialog_window(cx, "clone");
    assert_eq!(screens(cx), 2, "the welcome window and Get from VCS");
    click(cx, dialog, "start-cancel");
    assert_eq!(screens(cx), 1, "Cancel closes Get from VCS only");

    click(cx, screen, "start-clone");
    let dialog = dialog_window(cx, "clone");
    press(cx, dialog, "escape");
    assert_eq!(screens(cx), 1, "Escape closes Get from VCS only");
    assert_eq!(message(cx, screen), None, "the dialogs left no message");
}

#[ui_kit::gpui::test]
fn enter_runs_the_primary_action_of_both_dialogs(cx: &mut TestAppContext) {
    let dialog = open_new(cx, "start-dialogs-enter-new", Vec::new());
    let parent = scratch("start-dialogs-enter-new-project");
    dialog
        .update(cx, |screen, _, _| {
            screen.set_new_project_fields_for_test("demo", &parent.display().to_string());
        })
        .unwrap();
    draw(cx, dialog);
    press(cx, dialog, "enter");
    wait_for_signal(cx, "the project Enter made", |cx| {
        dialog
            .read_with(cx, |screen, _| screen.message_for_test())
            .unwrap()
            .unwrap_or_default()
            .starts_with("Would open")
    });
    assert!(
        parent.join("demo").is_dir(),
        "Enter pressed Create in New Project"
    );

    let dialog = open_clone(cx, "start-dialogs-enter-clone");
    let missing = scratch("start-dialogs-enter-clone-missing").join("nowhere");
    dialog
        .update(cx, |screen, _, _| {
            screen.set_fields_for_test(
                "",
                &missing.display().to_string(),
                &missing.display().to_string(),
            );
        })
        .unwrap();
    draw(cx, dialog);
    press(cx, dialog, "enter");
    wait_for_signal(cx, "the clone Enter started", |cx| {
        dialog
            .read_with(cx, |screen, _| screen.message_for_test())
            .unwrap()
            .unwrap_or_default()
            .starts_with("Clone failed")
    });
}

#[ui_kit::gpui::test]
fn the_folder_icon_inside_the_field_asks_for_a_folder(cx: &mut TestAppContext) {
    let dialog = open_new(cx, "start-dialogs-browse-new", Vec::new());
    click(cx, dialog, "new-project-location-browse");
    assert!(cx.did_prompt_for_paths(), "the icon asks for a folder");
    let picked = scratch("start-dialogs-browse-new-picked");
    cx.simulate_path_prompt_response(|_| Some(vec![picked.clone()]));
    cx.run_until_parked();
    draw(cx, dialog);
    assert_eq!(location_of(cx, dialog), picked.display().to_string());

    // Shift+Enter in the field opens the same picker.
    press(cx, dialog, "shift-enter");
    let second = scratch("start-dialogs-browse-new-second");
    cx.simulate_path_prompt_response(|_| Some(vec![second.clone()]));
    cx.run_until_parked();
    draw(cx, dialog);
    assert_eq!(location_of(cx, dialog), second.display().to_string());

    let dialog = open_clone(cx, "start-dialogs-browse-clone");
    click(cx, dialog, "start-directory-browse");
    let picked = scratch("start-dialogs-browse-clone-picked");
    cx.simulate_path_prompt_response(|_| Some(vec![picked.clone()]));
    cx.run_until_parked();
    draw(cx, dialog);
    assert_eq!(
        dialog
            .read_with(cx, |screen, _| screen.location.text.clone())
            .unwrap(),
        picked.display().to_string()
    );
    assert_eq!(
        dialog
            .read_with(cx, |screen, _| screen.mode_name())
            .unwrap(),
        "clone",
        "picking a folder does not open it"
    );
}

fn location_of(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> String {
    screen
        .read_with(cx, |screen, _| {
            screen.wizard_for_test().location_text().to_owned()
        })
        .unwrap()
}

#[ui_kit::gpui::test]
fn the_jdk_is_chosen_from_a_list_with_its_folder_and_the_download_link(cx: &mut TestAppContext) {
    let fields = vec![
        Field::choice(
            "jdk",
            "JDK",
            vec![
                Choice::new("C:/jdk/17", "JDK 17.0.1").with_hint("C:/jdk/17"),
                Choice::new("C:/jdk/25", "JDK 25.0.5").with_hint("C:/jdk/25"),
            ],
        )
        .with_link(
            "Download JDK\u{2026}",
            "https://adoptium.net/temurin/releases/",
        ),
    ];
    let dialog = open_new(cx, "start-dialogs-jdk", fields);
    assert_eq!(
        dialog
            .read_with(cx, |screen, _| screen.wizard_for_test().value("jdk"))
            .unwrap()
            .as_deref(),
        Some("C:/jdk/17"),
        "the first JDK is in force"
    );

    click(cx, dialog, "new-project-choice-jdk");
    draw(cx, dialog);
    assert!(
        shown(
            cx,
            dialog,
            selector("new-project-choice-jdk-C:/jdk/25".to_owned())
        ),
        "the list names the second JDK"
    );
    assert!(
        shown(cx, dialog, "new-project-link-jdk"),
        "the list ends with the page that offers a download"
    );
    click(
        cx,
        dialog,
        selector("new-project-choice-jdk-C:/jdk/25".to_owned()),
    );
    draw(cx, dialog);
    assert_eq!(
        dialog
            .read_with(cx, |screen, _| screen.wizard_for_test().value("jdk"))
            .unwrap()
            .as_deref(),
        Some("C:/jdk/25"),
        "the click takes the value of the list"
    );
}

#[ui_kit::gpui::test]
fn the_advanced_settings_are_folded_at_first_and_open_on_a_click(cx: &mut TestAppContext) {
    let fields = vec![
        Field::text("comment", "Comment", ""),
        Field::text("group", "GroupId", "org.example").advanced(),
    ];
    let dialog = open_new(cx, "start-dialogs-advanced", fields);
    assert!(
        !dialog
            .read_with(cx, |screen, _| screen.wizard_for_test().advanced_open())
            .unwrap(),
        "the block is folded at first"
    );
    assert!(
        !shown(cx, dialog, "new-project-field-group"),
        "a field of the folded block is out of sight"
    );
    assert!(shown(cx, dialog, "new-project-advanced"));

    click(cx, dialog, "new-project-advanced");
    draw(cx, dialog);
    assert!(
        dialog
            .read_with(cx, |screen, _| screen.wizard_for_test().advanced_open())
            .unwrap(),
        "the click opens the block"
    );
    assert!(
        shown(cx, dialog, "new-project-field-group"),
        "the fields of the block are in sight"
    );
}

#[ui_kit::gpui::test]
fn customize_changes_the_icon_set_through_the_settings(cx: &mut TestAppContext) {
    let screen = open(cx, "start-dialogs-icons");
    let settings_dir = scratch("start-dialogs-icons-settings");
    std::fs::create_dir_all(&settings_dir).unwrap();
    screen
        .update(cx, |screen, _, _| {
            screen.set_settings_dir_for_test(settings_dir.clone());
        })
        .unwrap();

    click(cx, screen, "start-tab-customize");
    draw(cx, screen);
    click(cx, screen, "start-icons");
    draw(cx, screen);
    click(cx, screen, selector("start-icons-arro".to_owned()));
    cx.run_until_parked();

    assert_eq!(
        cx.update(|cx| cx.global::<Theme>().icon_set()),
        "arro",
        "the window draws with the chosen set"
    );
    let settings = cx.update(|cx| cx.try_global::<workspace::Settings>().cloned());
    assert_eq!(
        settings.expect("the choice is in the settings").icon_set,
        "arro"
    );
    let written = std::fs::read_to_string(settings_dir.join(workspace::SETTINGS_FILE)).unwrap();
    assert!(
        written.contains("\"icon_set\": \"arro\""),
        "the settings file names the set: {written}"
    );
}
