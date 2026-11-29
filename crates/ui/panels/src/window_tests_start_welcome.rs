//! T-0494: the welcome screen as IntelliJ IDEA shows it. Typed letters filter the projects at
//! once, the arrows move the row and Enter opens it, Delete and the menu of a project take it
//! out of the list and out of the saved list, an empty list shows the three buttons, New
//! Project and Get from VCS open a window of their own, and Customize changes the theme and
//! the interface scale through the settings.
//!
//! `cargo test -p panels window_tests_start_welcome`

use std::path::PathBuf;

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use ui_kit::{Theme, ThemeCatalog, px};

use crate::start::{ProjectTemplate, StartScreen};
use crate::window_tests::{bounds_of, click, draw, scratch};

fn templates() -> Vec<ProjectTemplate> {
    vec![ProjectTemplate {
        label: "Plain",
        files: |_| Vec::new(),
    }]
}

/// The folders of projects named by `names`, the first one the latest opened.
fn projects(name: &str, names: &[&str]) -> Vec<PathBuf> {
    let root = scratch(name);
    names
        .iter()
        .map(|project| {
            let folder = root.join(project);
            std::fs::create_dir_all(&folder).unwrap();
            folder
        })
        .collect()
}

/// The state of a test: the saved list of the projects, as the application keeps it.
fn save_recent(state: &std::path::Path, recent: &[PathBuf]) {
    let store = store::Store::open(&state.join(workspace::STATE_DATABASE)).unwrap();
    for project in recent.iter().rev() {
        workspace::remember_project(&store, project).unwrap();
    }
}

/// The welcome screen in a window of the test platform, with the projects saved in its state
/// and no program started for a project.
fn open(cx: &mut TestAppContext, name: &str, recent: Vec<PathBuf>) -> WindowHandle<StartScreen> {
    let state = scratch(&format!("welcome-state-{name}"));
    save_recent(&state, &recent);
    let screen = cx.add_window(|window, cx| {
        cx.set_global(Theme::dark());
        let mut screen = StartScreen::new_for_test(recent, state, templates(), window, cx);
        screen.keep_window_for_test();
        screen
    });
    cx.run_until_parked();
    draw(cx, screen);
    screen
}

/// A selector made at run time, for the clicks of a test.
fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn press(cx: &mut TestAppContext, window: WindowHandle<StartScreen>, keys: &str) {
    cx.simulate_keystrokes(window.into(), keys);
    cx.run_until_parked();
}

fn type_text(cx: &mut TestAppContext, window: WindowHandle<StartScreen>, text: &str) {
    cx.simulate_input(window.into(), text);
    cx.run_until_parked();
}

fn names(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> Vec<String> {
    screen
        .read_with(cx, |screen, _| screen.shown_names_for_test())
        .unwrap()
}

/// The saved list of the projects of a screen, as the application reads it back.
fn saved_projects(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> Vec<PathBuf> {
    let state = screen
        .read_with(cx, |screen, _| screen.state_dir_for_test())
        .unwrap();
    let store = store::Store::open(&state.join(workspace::STATE_DATABASE)).unwrap();
    workspace::load_recent(&store)
}

fn message(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> Option<String> {
    screen
        .read_with(cx, |screen, _| screen.message_for_test())
        .unwrap()
}

fn page(cx: &mut TestAppContext, screen: WindowHandle<StartScreen>) -> &'static str {
    screen
        .read_with(cx, |screen, _| screen.page_name())
        .unwrap()
}

/// The windows of the start screen that are open, the welcome window among them.
fn screens(cx: &mut TestAppContext) -> Vec<WindowHandle<StartScreen>> {
    cx.windows()
        .into_iter()
        .filter_map(|handle| handle.downcast::<StartScreen>())
        .collect()
}

/// The window of a dialog of the welcome screen, found by its mode.
pub(crate) fn dialog_window(cx: &mut TestAppContext, mode: &str) -> WindowHandle<StartScreen> {
    cx.run_until_parked();
    let found = screens(cx).into_iter().find(|screen| {
        screen
            .read_with(cx, |screen, _| screen.mode_name() == mode)
            .unwrap_or(false)
    });
    found.unwrap_or_else(|| panic!("the {mode} dialog is open"))
}

#[ui_kit::gpui::test]
fn typing_letters_filters_the_projects_without_a_click(cx: &mut TestAppContext) {
    let recent = projects("welcome-filter", &["shop", "tools", "notes"]);
    let screen = open(cx, "welcome-filter", recent);
    assert_eq!(names(cx, screen), ["shop", "tools", "notes"]);

    type_text(cx, screen, "oo");
    assert_eq!(names(cx, screen), ["tools"]);

    press(cx, screen, "backspace backspace");
    assert_eq!(names(cx, screen), ["shop", "tools", "notes"]);
}

#[ui_kit::gpui::test]
fn the_arrows_move_the_row_and_enter_opens_it(cx: &mut TestAppContext) {
    let recent = projects("welcome-keys", &["shop", "tools", "notes"]);
    let tools = recent[1].clone();
    let screen = open(cx, "welcome-keys", recent);

    press(cx, screen, "down");
    press(cx, screen, "enter");

    assert_eq!(
        message(cx, screen),
        Some(format!("Would open {}", tools.display()))
    );
}

#[ui_kit::gpui::test]
fn delete_takes_the_selected_project_out_of_the_list_and_the_saved_list(cx: &mut TestAppContext) {
    let recent = projects("welcome-delete", &["shop", "tools"]);
    let screen = open(cx, "welcome-delete", recent.clone());

    press(cx, screen, "delete");

    assert_eq!(names(cx, screen), ["tools"]);
    assert_eq!(saved_projects(cx, screen), vec![recent[1].clone()]);
}

#[ui_kit::gpui::test]
fn the_menu_of_a_project_lists_its_actions_and_remove_takes_it_away(cx: &mut TestAppContext) {
    let recent = projects("welcome-menu", &["shop", "tools"]);
    let tools = recent[1].clone();
    let screen = open(cx, "welcome-menu", recent.clone());

    click(cx, screen, "start-recent-menu-1");
    draw(cx, screen);
    let labels = screen
        .read_with(cx, |screen, _| screen.menu_labels_for_test())
        .unwrap();
    assert_eq!(labels.len(), 4, "Open, Show, Copy Path and Remove");
    assert_eq!(labels[0], "Open");
    assert!(labels.contains(&"Copy Path"));
    assert_eq!(labels[3], "Remove from Recent Projects");

    // Show in the file manager goes through the platform, which the test records.
    ui_kit::clear_revealed_paths();
    click(cx, screen, "menu-1");
    draw(cx, screen);
    assert_eq!(ui_kit::revealed_paths(), vec![tools.clone()]);

    click(cx, screen, "start-recent-menu-1");
    draw(cx, screen);
    click(cx, screen, "menu-3");
    draw(cx, screen);
    assert_eq!(names(cx, screen), ["shop"]);
    assert_eq!(
        saved_projects(cx, screen),
        vec![recent[0].clone()],
        "the saved list lost the project too"
    );
}

#[ui_kit::gpui::test]
fn an_empty_list_shows_the_greeting_with_the_three_buttons(cx: &mut TestAppContext) {
    let screen = open(cx, "welcome-empty", Vec::new());

    for shown in ["start-new", "start-open", "start-clone"] {
        assert!(
            bounds_of(cx, screen, shown).size.width > px(0.),
            "{shown} is shown"
        );
    }
}

#[ui_kit::gpui::test]
fn new_project_and_get_from_vcs_open_windows_of_their_own(cx: &mut TestAppContext) {
    let screen = open(
        cx,
        "welcome-dialogs",
        projects("welcome-dialogs-projects", &["shop"]),
    );

    click(cx, screen, "start-new");
    let created = dialog_window(cx, "new");
    assert_eq!(screens(cx).len(), 2, "the welcome window and New Project");

    click(cx, screen, "start-clone");
    dialog_window(cx, "clone");
    assert_eq!(screens(cx).len(), 3, "a window of Get from VCS too");

    // The window that is open already comes to the front; no second one opens.
    click(cx, screen, "start-new");
    assert_eq!(screens(cx).len(), 3);

    click(cx, created, "start-cancel");
    assert_eq!(screens(cx).len(), 2, "Cancel closes the dialog only");
}

#[ui_kit::gpui::test]
fn customize_changes_the_theme_through_the_settings(cx: &mut TestAppContext) {
    let screen = open(
        cx,
        "welcome-customize",
        projects("welcome-customize-projects", &["shop"]),
    );
    let settings_dir = scratch("welcome-customize-settings");
    std::fs::create_dir_all(&settings_dir).unwrap();
    screen
        .update(cx, |screen, _, _| {
            screen.set_settings_dir_for_test(settings_dir.clone());
        })
        .unwrap();

    click(cx, screen, "start-tab-customize");
    draw(cx, screen);
    assert_eq!(page(cx, screen), "customize");

    click(cx, screen, "start-theme");
    draw(cx, screen);
    let current = cx.update(|cx| cx.global::<Theme>().id());
    let target = ThemeCatalog::builtin()
        .library()
        .themes()
        .iter()
        .map(|theme| theme.id.clone())
        .find(|id| id != current)
        .expect("a second theme to choose");
    click(cx, screen, selector(format!("start-theme-{target}")));
    cx.run_until_parked();

    assert_eq!(cx.update(|cx| cx.global::<Theme>().id()), target.as_str());
    let settings = cx.update(|cx| cx.try_global::<workspace::Settings>().cloned());
    let settings = settings.expect("the choice is in the settings");
    assert_eq!(settings.theme, target);
    assert!(!settings.theme_sync_with_os);
    let written = std::fs::read_to_string(settings_dir.join(workspace::SETTINGS_FILE)).unwrap();
    assert!(
        written.contains(&format!("\"theme\": \"{target}\"")),
        "the settings file names the theme: {written}"
    );

    click(cx, screen, "start-tab-projects");
    draw(cx, screen);
    assert_eq!(page(cx, screen), "projects");
}

#[ui_kit::gpui::test]
fn the_keys_of_the_list_wait_for_the_projects_tab_and_the_menu(cx: &mut TestAppContext) {
    let recent = projects("welcome-tab-keys", &["shop", "tools"]);
    let screen = open(cx, "welcome-tab-keys", recent.clone());

    // On Customize the keys reach no project: Delete, Enter and typing leave the list alone.
    click(cx, screen, "start-tab-customize");
    draw(cx, screen);
    press(cx, screen, "delete");
    press(cx, screen, "enter");
    type_text(cx, screen, "oo");
    assert_eq!(names(cx, screen), ["shop", "tools"]);
    assert_eq!(saved_projects(cx, screen), recent);
    assert_eq!(message(cx, screen), None);

    // While the menu of a project is open, its keys do not act on the row behind it; Escape
    // closes the menu.
    click(cx, screen, "start-tab-projects");
    draw(cx, screen);
    click(cx, screen, "start-recent-menu-1");
    draw(cx, screen);
    press(cx, screen, "enter");
    press(cx, screen, "delete");
    assert_eq!(names(cx, screen), ["shop", "tools"]);
    assert_eq!(saved_projects(cx, screen), recent);
    assert_eq!(message(cx, screen), None);
    press(cx, screen, "escape");
    let open_menu = screen
        .read_with(cx, |screen, _| screen.menu_labels_for_test())
        .unwrap();
    assert!(open_menu.is_empty(), "Escape closes the menu");
}
