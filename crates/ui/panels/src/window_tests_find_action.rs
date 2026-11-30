//! Find Action: the main shortcut and the icon of each command, and what Ctrl+Shift+A shows
//! without a query, which is a hint and no list of commands.

use keymap::workspace as keys;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::palette::Palette;
use crate::window_tests::{draw, open_palette, open_sample_window, press, type_text};

fn palette(cx: &TestAppContext, window: WindowHandle<Workspace>) -> gpui::Entity<Palette> {
    let view = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .expect("a popup is open");
    view.downcast::<Palette>()
        .expect("the popup is the palette")
}

/// The commands on screen: the title, the key at the right edge and the icon at the left.
fn commands(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
) -> Vec<(String, Option<String>, &'static str)> {
    palette(cx, window).read_with(cx, |palette, _| palette.action_rows_text())
}

/// Every command and tool window that Find Action lists, in the same shape, whatever the query.
fn all_commands(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
) -> Vec<(String, Option<String>, &'static str)> {
    palette(cx, window).read_with(cx, |palette, _| palette.command_entries())
}

/// The key of the command with this title.
fn key_of(rows: &[(String, Option<String>, &'static str)], title: &str) -> Option<String> {
    rows.iter()
        .find(|(row, _, _)| row == title)
        .unwrap_or_else(|| panic!("no {title} in Find Action: {rows:?}"))
        .1
        .clone()
}

/// The icon of the command with this title.
fn icon_of(rows: &[(String, Option<String>, &'static str)], title: &str) -> &'static str {
    rows.iter()
        .find(|(row, _, _)| row == title)
        .unwrap_or_else(|| panic!("no {title} in Find Action: {rows:?}"))
        .2
}

/// The key of a test on this platform: the keymap of macOS binds the windows to Command.
fn platform_key(windows: &'static str, mac: &'static str) -> &'static str {
    if keymap::platform().uses_command() {
        mac
    } else {
        windows
    }
}

/// The hint that the empty popup draws, as the last frame has it.
fn empty_hint() -> String {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(name, _)| name == "palette-empty-hint")
        .and_then(|(_, bounds)| bounds.label)
        .map_or_else(String::new, |label| label.to_string())
}

/// Opens Find Action on a fresh popup, types the query and returns the commands on screen.
fn search(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    query: &str,
) -> Vec<(String, Option<String>, &'static str)> {
    open_palette(cx, window, keys::FIND_ACTION);
    type_text(cx, window, query);
    draw(cx, window);
    commands(cx, window)
}

fn close(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    press(cx, window, "escape");
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn find_action_shows_the_main_shortcut_of_each_command(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "find-action-main-keys");
    open_palette(cx, window, keys::FIND_ACTION);
    draw(cx, window);
    let all = all_commands(cx, window);

    // The first key of the keymap file, as the menus write it, not the keymap spelling.
    assert_eq!(key_of(&all, "Undo").as_deref(), Some("Ctrl+Z"), "{all:?}");
    assert_eq!(
        key_of(&all, "Redo").as_deref(),
        Some("Ctrl+Shift+Z"),
        "{all:?}"
    );
    assert_eq!(key_of(&all, "Find").as_deref(), Some("Ctrl+F"), "{all:?}");
    for (title, key, _) in &all {
        let Some(key) = key else { continue };
        let lower = key.to_lowercase();
        for part in ["ctrl-", "alt-", "shift-", "cmd-"] {
            assert!(!lower.contains(part), "{title} shows {key}");
        }
    }

    // A query lists the row of the command with the same key.
    close(cx, window);
    let rows = search(cx, window, "undo");
    assert_eq!(key_of(&rows, "Undo").as_deref(), Some("Ctrl+Z"), "{rows:?}");
}

#[ui_kit::gpui::test]
fn ctrl_shift_a_without_a_query_lists_no_command_and_says_how_to_start(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "find-action-empty");
    press(cx, window, platform_key("ctrl-shift-a", "cmd-shift-a"));
    draw(cx, window);

    let rows = commands(cx, window);
    assert!(
        rows.is_empty(),
        "no command is listed without a query, Backspace included: {rows:?}"
    );
    assert_eq!(
        empty_hint(),
        "Type to search actions",
        "the empty list says how to start"
    );

    type_text(cx, window, "about");
    draw(cx, window);
    let rows = commands(cx, window);
    assert!(
        rows.iter().any(|(title, _, _)| title == "About Arro"),
        "a query finds About Arro: {rows:?}"
    );
}

#[ui_kit::gpui::test]
fn find_action_shows_the_icon_of_the_menu_row(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "find-action-icons");
    open_palette(cx, window, keys::FIND_ACTION);
    draw(cx, window);
    let all = all_commands(cx, window);

    assert_eq!(icon_of(&all, "Cut"), "general/cut", "{all:?}");
    assert_eq!(icon_of(&all, "Copy"), "general/copy", "{all:?}");
    assert_eq!(icon_of(&all, "Paste"), "general/paste", "{all:?}");
    assert_eq!(icon_of(&all, "Fetch"), "general/download", "{all:?}");
    // Undo has no icon in its menu row, so the row has none.
    assert_eq!(icon_of(&all, "Undo"), "", "{all:?}");

    // The row that a query lists has the same icon.
    close(cx, window);
    let rows = search(cx, window, "cut");
    assert_eq!(icon_of(&rows, "Cut"), "general/cut", "{rows:?}");
}
