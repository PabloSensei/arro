//! The small differences from IDEA: the 40 px stripe buttons with 20 px icons, the icons
//! of the tree menu, the side stripe of the Run window of a program, and the rows of
//! Search Everywhere that repeat a class file or match only scattered action letters.
//!
//! `cargo test -p panels window_tests_idea_polish`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;

use keymap::workspace as keys;
use ui_kit::MenuEntry;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::metrics::{STRIPE_BUTTON, STRIPE_ICON};
use workspace::{RUN_TOOL, Workspace};

use crate::palette::Palette;
use crate::window_tests::{
    bounds_of, click, draw, open_palette, press, sample_project, type_text, wait_for_file_index,
    wait_for_project_index,
};
use crate::window_tests_reformat_scope::{focus_project, project_panel};
#[cfg(windows)]
use crate::window_tests_run::{EchoRun, open_with};
use crate::window_tests_run::{run_panel, setup, wait_for};
use crate::window_tests_ui::{
    double_shift, navigation_project, open_test_window, wait_for as wait_ui,
};

/// The tolerance of a measured size: layout rounds logical pixels to device pixels.
const TOLERANCE: f32 = 0.5;

fn close_to(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() <= TOLERANCE,
        "{what}: {actual} instead of {expected}"
    );
}

fn has(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

fn icon_of(entries: &[MenuEntry], label: &str) -> Option<&'static str> {
    entries
        .iter()
        .find(|entry| entry.label.as_ref() == label)
        .and_then(|entry| entry.icon)
}

/// The palette popup that a search opened.
fn palette(cx: &TestAppContext, window: WindowHandle<Workspace>) -> gpui::Entity<Palette> {
    let view = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .expect("a popup is open");
    view.downcast::<Palette>()
        .expect("the popup is the palette")
}

fn rows(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<(String, String)> {
    palette(cx, window).read_with(cx, |palette, _| palette.rows_text())
}

fn titles(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    rows(cx, window)
        .into_iter()
        .map(|(title, _)| title)
        .collect()
}

fn overlay_open(cx: &TestAppContext, window: WindowHandle<Workspace>) -> bool {
    window
        .read_with(cx, |workspace, _| workspace.overlay_view().is_some())
        .unwrap_or(false)
}

/// Opens Search Everywhere on All with `query`, closing a popup a previous try left open.
fn search_all(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    query: &str,
) -> Vec<String> {
    if overlay_open(cx, window) {
        press(cx, window, "escape");
        draw(cx, window);
    }
    double_shift(cx, window);
    draw(cx, window);
    type_text(cx, window, query);
    draw(cx, window);
    titles(cx, window)
}

#[ui_kit::gpui::test]
fn a_stripe_button_is_forty_squares_with_a_twenty_pixel_icon(cx: &mut TestAppContext) {
    let (_, window) = crate::window_tests::open_sample_window(cx, "polish-stripe-size");
    let button = bounds_of(cx, window, "stripe-s-project");
    close_to(f32::from(button.size.width), STRIPE_BUTTON, "stripe width");
    close_to(
        f32::from(button.size.height),
        STRIPE_BUTTON,
        "stripe height",
    );

    // The icon of the Project window of the stripe at the size the set draws it.
    let theme = cx.read(|cx| *cx.global::<ui_kit::Theme>());
    let path = ui_kit::icon_file(
        theme.icon_set(),
        "toolwindows/project",
        theme.dark,
        STRIPE_ICON,
    );
    let path: &'static str = Box::leak(path.to_string().into_boxed_str());
    let icon = bounds_of(cx, window, path);
    close_to(f32::from(icon.size.width), STRIPE_ICON, "stripe icon width");
    close_to(
        f32::from(icon.size.height),
        STRIPE_ICON,
        "stripe icon height",
    );
    assert!(
        button.contains(&icon.center()),
        "the icon stands inside its button: {icon:?} in {button:?}"
    );
}

#[ui_kit::gpui::test]
fn the_rows_of_the_tree_menu_carry_the_icons_of_idea(cx: &mut TestAppContext) {
    let (_root, window) = crate::window_tests::open_sample_window(cx, "polish-tree-icons");
    let panel = project_panel(cx);
    focus_project(cx, window, &panel);
    press(cx, window, "menu");
    wait_for(cx, "the tree menu", |cx| {
        window
            .read_with(cx, |workspace, _| workspace.menu_entries().is_some())
            .unwrap_or(false)
    });
    let entries = window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().map(<[_]>::to_vec)
        })
        .unwrap();
    let entries = entries.expect("the tree menu is open");

    for (label, icon) in [
        ("New", "general/add"),
        ("Cut", "general/cut"),
        ("Copy", "general/copy"),
        ("Paste", "general/paste"),
        ("Local History", "general/history"),
        ("Copy Path", "general/link"),
    ] {
        assert_eq!(
            icon_of(&entries, label),
            Some(icon),
            "the row {label} shows the icon {icon}"
        );
    }

    // Reveal in Explorer sits under Open In. The Git submenu shows only in a repository, so
    // window_tests_tree_menu_idea checks its icon there.
    let open_in = entries
        .iter()
        .find(|entry| entry.label.as_ref() == "Open In")
        .expect("the tree menu has the Open In submenu");
    assert_eq!(
        icon_of(&open_in.submenu, "Reveal in Explorer"),
        Some("general/locate"),
        "the row Reveal in Explorer shows its icon inside Open In"
    );
    press(cx, window, "escape");
}

/// The side stripe of the Run window of a program: Rerun, Stop, Soft-Wrap, Scroll to the
/// End, Clear All and Pin Tab, and Dump Threads and the memory snapshot only while the
/// program is alive.
#[ui_kit::gpui::test]
fn the_run_stripe_offers_wrap_scroll_clear_pin_and_the_live_program_tools(cx: &mut TestAppContext) {
    let (_root, window) = crate::window_tests::open_sample_window(cx, "polish-run-stripe");
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(RUN_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);

    for selector in [
        "run-rerun",
        "run-stop",
        "run-soft-wrap",
        "run-scroll-end",
        "run-clear-all",
        "run-pin",
    ] {
        assert!(has(cx, window, selector), "the stripe has {selector}");
    }
    assert!(
        !has(cx, window, "run-dump-threads"),
        "no Dump Threads without a program"
    );
    assert!(
        !has(cx, window, "run-heap-dump"),
        "no memory snapshot without a program"
    );

    let panel = run_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.set_program_pid(Some(4242));
        cx.notify();
    });
    cx.run_until_parked();
    draw(cx, window);
    assert!(
        has(cx, window, "run-dump-threads"),
        "Dump Threads comes with a live program"
    );
    assert!(
        has(cx, window, "run-heap-dump"),
        "the memory snapshot comes with a live program"
    );
}

/// Soft-Wrap wraps the lines of the console, and Clear All empties it without stopping the
/// program.
#[cfg(windows)]
#[ui_kit::gpui::test]
fn soft_wrap_and_clear_all_work_on_the_console(cx: &mut TestAppContext) {
    let root = sample_project("polish-run-console");
    let mut project = setup(&root);
    project.providers = vec![Arc::new(EchoRun)];
    let window = open_with(cx, &root, project);
    let panel = run_panel(cx);

    wait_for(cx, "a run configuration", |cx| {
        !panel.read_with(cx, |panel, _| panel.state().configs.is_empty())
    });
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(RUN_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);

    let finished = panel.read_with(cx, |panel, _| panel.finished_generation());
    press(cx, window, "shift-f10");
    wait_for(cx, "the output of the program", |cx| {
        panel.read_with(cx, |panel, _| {
            panel.finished_generation() > finished
                && panel
                    .text()
                    .iter()
                    .any(|line| line.contains("hello from run"))
        })
    });
    draw(cx, window);
    assert!(
        has(cx, window, "run-console-line-0"),
        "the console lists its lines without Soft-Wrap"
    );
    assert!(
        !has(cx, window, "run-console-wrapped"),
        "the list is not wrapped yet"
    );

    click(cx, window, "run-soft-wrap");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.wraps()),
        "the button turns Soft-Wrap on"
    );
    assert!(
        has(cx, window, "run-console-wrapped"),
        "Soft-Wrap wraps the console"
    );

    click(cx, window, "run-clear-all");
    draw(cx, window);
    assert!(
        panel.read_with(cx, |panel, _| panel.text().is_empty()),
        "Clear All empties the console"
    );
}

/// Search Everywhere does not repeat in All the file of a class shown under Classes, and
/// the scattered letters of `owner` do not reach the actions.
#[ui_kit::gpui::test]
fn search_everywhere_hides_the_class_file_and_the_scattered_actions(cx: &mut TestAppContext) {
    let root = navigation_project("polish-search-everywhere");
    fs::write(
        root.join("src").join("Keeper.txt"),
        "class Keeper\n    method keep\n",
    )
    .unwrap();
    let window = open_test_window(cx, root);
    cx.run_until_parked();
    draw(cx, window);
    wait_for_project_index(cx);
    wait_for_file_index(cx);

    wait_ui(cx, "the Keeper class in Search Everywhere", |cx| {
        search_all(cx, window, "Keeper")
            .iter()
            .any(|title| title == "Keeper")
    });
    let all = titles(cx, window);
    assert!(
        all.iter().any(|title| title == "Keeper"),
        "Classes shows the class: {all:?}"
    );
    assert!(
        !all.iter().any(|title| title == "Keeper.txt"),
        "Files does not repeat the file of the class: {all:?}"
    );

    click(cx, window, "palette-chip-Files");
    draw(cx, window);
    let files = titles(cx, window);
    assert!(
        files.iter().any(|title| title == "Keeper.txt"),
        "the Files tab keeps the file: {files:?}"
    );
    press(cx, window, "escape");
    draw(cx, window);

    open_palette(cx, window, keys::FIND_ACTION);
    type_text(cx, window, "owner");
    draw(cx, window);
    let actions = titles(cx, window);
    assert!(
        !actions
            .iter()
            .any(|title| title == "Soft-Wrap in This Editor"),
        "owner does not match the scattered letters of Soft-Wrap in This Editor: {actions:?}"
    );
    assert!(
        !actions
            .iter()
            .any(|title| title == "Download Sources for All"),
        "owner does not match the scattered letters of Download Sources for All: {actions:?}"
    );
    press(cx, window, "escape");
}
