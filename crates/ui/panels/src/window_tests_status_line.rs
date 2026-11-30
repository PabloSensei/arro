//! The status bar, the title bar and the header of a tool window, read in a window: the Insert
//! mode is named only while it overwrites, the language line shows only while the server works,
//! the path ends with the declarations at the caret, the branch sits in the title bar, and the
//! buttons of a tool window header show under the pointer.

use std::fs;

use ui_kit::VisualTestContext;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::window_tests::{
    draw, editor_of, hover_control, open_path, open_sample_window, open_window, press,
    sample_project,
};
use crate::window_tests_ui::{open_test_window, wait_for_outline};

/// Whether the last frame draws the element with the debug selector.
pub(crate) fn shown(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

#[ui_kit::gpui::test]
fn the_status_bar_names_the_insert_mode_only_while_it_overwrites(cx: &mut TestAppContext) {
    let root = sample_project("status-line-insert");
    let window = open_window(cx, root.clone());
    open_path(cx, window, &root.join("src").join("main.txt"));
    draw(cx, window);
    assert!(
        !shown(cx, window, "st-insert"),
        "Insert is not named in the status bar"
    );

    press(cx, window, "insert");
    draw(cx, window);
    assert!(
        shown(cx, window, "st-insert"),
        "Overwrite is named while it replaces the character under the caret"
    );

    press(cx, window, "insert");
    draw(cx, window);
    assert!(
        !shown(cx, window, "st-insert"),
        "the mode is not named once Insert inserts again"
    );
}

#[ui_kit::gpui::test]
fn the_language_line_shows_only_while_the_server_works(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "status-line-language");
    window
        .update(cx, |workspace, _, cx| {
            workspace.set_language_status(Some("Language server importing".into()), cx);
            workspace.editor_chrome_changed(cx);
        })
        .unwrap();
    draw(cx, window);
    assert!(
        shown(cx, window, "st-language"),
        "a server that is importing is named in the status bar"
    );

    window
        .update(cx, |workspace, _, cx| {
            workspace.set_language_status(Some("Language server ready".into()), cx);
            workspace.editor_chrome_changed(cx);
        })
        .unwrap();
    draw(cx, window);
    assert!(
        !shown(cx, window, "st-language"),
        "a ready server leaves the status bar quiet"
    );
}

#[ui_kit::gpui::test]
fn the_path_ends_with_the_declarations_at_the_caret(cx: &mut TestAppContext) {
    let root = sample_project("status-line-crumbs");
    let owner = root.join("src").join("Owner.txt");
    fs::write(&owner, "class Owner\n    method getOwner\n        body\n").unwrap();
    // The fixture language reads the declarations of a `.txt` file, as the caret tests do.
    let window = open_test_window(cx, root.clone());
    open_path(cx, window, &owner);
    wait_for_outline(cx, window, &owner);
    let view = editor_of(cx, window, &owner);
    view.update(cx, |view, cx| view.restore_caret(2, 0, cx));
    draw(cx, window);

    let crumbs: Vec<String> = window
        .read_with(cx, |workspace, cx| workspace.editor_status(cx))
        .unwrap()
        .map(|status| {
            status
                .crumbs
                .iter()
                .map(|crumb| crumb.label.clone())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        crumbs,
        ["Owner", "getOwner"],
        "the path closes with the class and the method at the caret"
    );
    assert!(
        shown(cx, window, "st-crumb-1"),
        "the method is drawn at the end of the path"
    );
    assert!(
        !shown(cx, window, "editor-crumbs"),
        "the breadcrumb strip under the editor is off by default"
    );
}

#[ui_kit::gpui::test]
fn the_branch_sits_in_the_title_bar_and_the_status_bar_leaves_it_out(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "status-line-branch");
    window
        .update(cx, |workspace, _, cx| {
            workspace.set_branch(Some("fix-test".to_owned()), cx);
        })
        .unwrap();
    draw(cx, window);
    assert!(
        shown(cx, window, "t-branch"),
        "the title bar shows the branch"
    );
    assert!(
        !shown(cx, window, "st-branch"),
        "the status bar does not repeat the branch"
    );
}

#[ui_kit::gpui::test]
fn the_header_buttons_of_project_show_under_the_pointer(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "status-line-header");
    assert!(
        shown(cx, window, "project-header"),
        "the header row of Project stays on screen"
    );
    assert!(
        !shown(cx, window, "project-new"),
        "New is not drawn until the pointer reaches the window"
    );
    assert!(
        !shown(cx, window, "project-options"),
        "Options is not drawn until the pointer reaches the window"
    );

    hover_control(cx, window, "project-header");
    assert!(
        shown(cx, window, "project-new"),
        "New is drawn under the pointer"
    );
    assert!(
        shown(cx, window, "project-options"),
        "Options is drawn under the pointer"
    );
}
