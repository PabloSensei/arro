//! T-0512: the rows of the Shelf preview are drawn in the code font, with the numbers of the lines,
//! as the unified list of the Diff window draws them. Every repository is a scratch folder.

use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests_git::{has_selector, wait_for};
use crate::window_tests_shelf::commit_panel;
use crate::window_tests_shelf_idea::{open_shelf_tab, project_with, shelve_changes};

#[ui_kit::gpui::test]
fn the_rows_of_the_shelf_preview_are_drawn_in_the_code_font(cx: &mut TestAppContext) {
    let paths = ["src/app/Main.rs"];
    let (root, window) = project_with(cx, "shelf-code-font", &paths);
    shelve_changes(cx, window, &root, &paths);
    open_shelf_tab(cx, window);
    let panel = commit_panel(cx);
    wait_for(cx, "the diff of the first file", |cx| {
        panel.read_with(cx, |panel, _| panel.shelf_preview_hunks() == 1)
    });
    // The selector sits on the element that sets the code font, the hunk of the preview.
    wait_for(cx, "the rows of the preview in the code font", |cx| {
        has_selector(cx, window, "diff-code-hunk")
    });
}
