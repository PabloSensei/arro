//! Search Everywhere without a query: a double Shift lists the recent files under All, and Find
//! Action lists the commands run from it lately, so that the list is never the whole alphabet.
//!
//! cargo test -p panels window_tests_search_empty

use keymap::workspace as keys;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::palette::Palette;
use crate::window_tests::{draw, open_palette, open_sample_window, press, type_text};
use crate::window_tests_ui::double_shift;

fn palette(cx: &TestAppContext, window: WindowHandle<Workspace>) -> gpui::Entity<Palette> {
    let view = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .expect("a popup is open");
    view.downcast::<Palette>()
        .expect("the popup is the palette")
}

#[ui_kit::gpui::test]
fn double_shift_lists_the_recent_files_under_all_without_a_query(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "search-empty-recent");
    for file in ["src/main.txt", "src/notes.txt"] {
        window
            .update(cx, |workspace, window, cx| {
                workspace.open_file(root.join(file), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    }
    draw(cx, window);

    double_shift(cx, window);
    draw(cx, window);
    let titles: Vec<String> = palette(cx, window).read_with(cx, |palette, _| {
        palette
            .rows_text()
            .into_iter()
            .map(|(title, _)| title)
            .collect()
    });
    for name in ["main.txt", "notes.txt"] {
        assert!(
            titles.iter().any(|title| title == name),
            "{name} is listed without a query: {titles:?}"
        );
    }
}

#[ui_kit::gpui::test]
fn find_action_lists_the_commands_run_from_it_when_the_query_is_empty(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "search-empty-run");
    open_palette(cx, window, keys::FIND_ACTION);
    type_text(cx, window, "select all");
    draw(cx, window);
    press(cx, window, "enter");
    cx.run_until_parked();
    draw(cx, window);

    open_palette(cx, window, keys::FIND_ACTION);
    draw(cx, window);
    let rows = palette(cx, window).read_with(cx, |palette, _| palette.action_rows_text());
    let titles: Vec<&str> = rows.iter().map(|(title, _, _)| title.as_str()).collect();
    assert_eq!(
        titles,
        ["Select all"],
        "only the command run from Find Action is listed: {rows:?}"
    );
}
