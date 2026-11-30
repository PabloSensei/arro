//! T-0512: the Shelf tab of the Commit window as IntelliJ IDEA draws it. One tree holds the
//! shelves and their files, the icons sit above it, the diff of the selected file sits under
//! it, and the menus of a shelf and of a file act on them. Every repository is a scratch folder.

use std::fs;
use std::path::{Path, PathBuf};

use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::window_tests::{bounds_of, click, open_window, press, type_text};
use crate::window_tests_git::{
    git, git_state, has_selector, repository_with_origin, wait_for, wait_for_repository,
};
use crate::window_tests_shelf::{click_menu, commit_panel, focus, menu_index, show_commit};

/// Adds a file in its folder to the repository, as a commit of its own.
fn commit_nested(root: &Path, path: &str) {
    let absolute = root.join(path);
    fs::create_dir_all(absolute.parent().unwrap()).unwrap();
    fs::write(&absolute, "class Main {\n}\n").unwrap();
    let git = git();
    git.run(root, ["add", path]).unwrap();
    git.run(root, ["commit", "-m", "add a file in a folder"])
        .unwrap();
}

/// A repository with the given files in their folders, and the window open on it.
pub(crate) fn project_with(
    cx: &mut TestAppContext,
    name: &str,
    files: &[&str],
) -> (PathBuf, WindowHandle<Workspace>) {
    let (root, _bare, _git) = repository_with_origin(name);
    for &path in files {
        commit_nested(&root, path);
    }
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    wait_for_repository(cx, &git_state(cx));
    (root, window)
}

/// Changes the files on disk, then shelves them from the Commit tab with a message.
pub(crate) fn shelve_changes(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    root: &Path,
    paths: &[&str],
) {
    for &path in paths {
        fs::write(root.join(path), "class Changed {\n}\n").unwrap();
    }
    let state = git_state(cx);
    state.update(cx, |state, cx| state.refresh(cx));
    wait_for(cx, "the changed files", |cx| {
        state.read_with(cx, |state, _| state.status().files.len() == paths.len())
    });
    show_commit(cx, window);
    let panel = commit_panel(cx);
    let handle = panel.read_with(cx, |panel, _| panel.focus());
    focus(cx, window, handle);
    type_text(cx, window, "my work");
    panel.update(cx, |panel, cx| panel.shelve(cx));
    wait_for(cx, "the shelf with its files", |cx| {
        panel.read_with(cx, |panel, _| {
            panel.shelves().len() == 1 && panel.shelves()[0].files.len() == paths.len()
        })
    });
}

/// Opens the Shelf tab, which selects the first shelf and its first file.
pub(crate) fn open_shelf_tab(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    click(cx, window, "shelf-tab");
    wait_for(cx, "the tree of the shelves", |cx| {
        has_selector(cx, window, "shelf-row-0")
    });
}

/// Right-clicks the middle of the element with a debug selector, which opens its menu.
fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let bounds = bounds_of(cx, window, selector);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(bounds.center(), MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

#[ui_kit::gpui::test]
fn a_shelf_has_an_icon_a_name_and_a_time_and_its_file_an_icon_a_name_and_a_grey_folder(
    cx: &mut TestAppContext,
) {
    let (root, window) = project_with(cx, "shelf-tree-rows", &["src/app/Main.rs"]);
    shelve_changes(cx, window, &root, &["src/app/Main.rs"]);
    open_shelf_tab(cx, window);
    for selector in [
        "shelf-row-0-icon",
        "shelf-row-0-name",
        "shelf-row-0-date",
        "shelf-file-0-0-icon",
        "shelf-file-0-0-name",
        "shelf-file-0-0-path",
    ] {
        assert!(
            has_selector(cx, window, selector),
            "no {selector} on the Shelf tab"
        );
    }
}

#[ui_kit::gpui::test]
fn the_arrow_of_a_shelf_closes_and_opens_its_files(cx: &mut TestAppContext) {
    let (root, window) = project_with(cx, "shelf-tree-arrow", &["src/app/Main.rs"]);
    shelve_changes(cx, window, &root, &["src/app/Main.rs"]);
    open_shelf_tab(cx, window);
    assert!(has_selector(cx, window, "shelf-file-0-0"));
    click(cx, window, "shelf-row-0-arrow");
    wait_for(cx, "the files of the closed shelf to go", |cx| {
        !has_selector(cx, window, "shelf-file-0-0")
    });
    click(cx, window, "shelf-row-0-arrow");
    wait_for(cx, "the files of the open shelf", |cx| {
        has_selector(cx, window, "shelf-file-0-0")
    });
}

#[ui_kit::gpui::test]
fn the_tree_starts_below_the_icons_and_the_diff_below_the_tree(cx: &mut TestAppContext) {
    let paths = ["src/app/Main.rs", "src/app/Util.rs"];
    let (root, window) = project_with(cx, "shelf-tree-layout", &paths);
    shelve_changes(cx, window, &root, &paths);
    open_shelf_tab(cx, window);
    let icons = bounds_of(cx, window, "shelf-unshelve");
    let first = bounds_of(cx, window, "shelf-row-0");
    assert!(
        first.top() >= icons.bottom(),
        "the first row {first:?} lies under the icons {icons:?}"
    );
    let last = bounds_of(cx, window, "shelf-file-0-1");
    let diff = bounds_of(cx, window, "shelf-diff");
    assert!(
        diff.top() >= last.bottom(),
        "the diff {diff:?} lies over the tree, which ends at {last:?}"
    );
}

#[ui_kit::gpui::test]
fn without_a_selected_file_the_preview_says_how_to_select_one(cx: &mut TestAppContext) {
    let (root, window) = project_with(cx, "shelf-tree-hint", &["src/app/Main.rs"]);
    shelve_changes(cx, window, &root, &["src/app/Main.rs"]);
    open_shelf_tab(cx, window);
    let panel = commit_panel(cx);
    wait_for(cx, "the diff of the first file", |cx| {
        panel.read_with(cx, |panel, _| panel.shelf_preview_hunks() == 1)
    });
    let handle = panel.read_with(cx, |panel, _| panel.focus());
    focus(cx, window, handle);
    // Down moves the selection to the shelf again and takes the file away.
    press(cx, window, "down");
    wait_for(cx, "the hint of the preview", |cx| {
        has_selector(cx, window, "shelf-hint")
    });
    assert!(!has_selector(cx, window, "shelf-no-changes"));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shelf_preview_hunks()),
        0
    );
    click(cx, window, "shelf-file-0-0");
    wait_for(cx, "the diff of the selected file", |cx| {
        panel.read_with(cx, |panel, _| panel.shelf_preview_hunks() == 1)
    });
    assert!(!has_selector(cx, window, "shelf-hint"));
}

#[ui_kit::gpui::test]
fn the_menus_of_a_shelf_and_of_its_file_hold_their_actions(cx: &mut TestAppContext) {
    let (root, window) = project_with(cx, "shelf-tree-menus", &["src/app/Main.rs"]);
    shelve_changes(cx, window, &root, &["src/app/Main.rs"]);
    open_shelf_tab(cx, window);
    right_click(cx, window, "shelf-row-0");
    wait_for(cx, "the menu of the shelf", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace.menu_entries().is_some_and(|entries| {
                    entries
                        .iter()
                        .any(|entry| entry.label.as_ref() == "Rename...")
                })
            })
            .unwrap()
    });
    for label in ["Unshelve...", "Rename...", "Delete"] {
        menu_index(cx, window, label);
    }
    press(cx, window, "escape");
    right_click(cx, window, "shelf-file-0-0");
    wait_for(cx, "the menu of the file", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace.menu_entries().is_some_and(|entries| {
                    entries
                        .iter()
                        .any(|entry| entry.label.as_ref() == "Show Diff")
                })
            })
            .unwrap()
    });
    for label in ["Show Diff", "Unshelve...", "Delete"] {
        menu_index(cx, window, label);
    }
}

#[ui_kit::gpui::test]
fn the_delete_of_a_file_takes_only_that_file_out_of_its_shelf(cx: &mut TestAppContext) {
    let paths = ["src/app/Main.rs", "src/app/Util.rs"];
    let (root, window) = project_with(cx, "shelf-tree-delete-file", &paths);
    shelve_changes(cx, window, &root, &paths);
    open_shelf_tab(cx, window);
    right_click(cx, window, "shelf-file-0-0");
    click_menu(cx, window, "Delete");
    wait_for(cx, "the question about the file", |cx| {
        has_selector(cx, window, "prompt")
    });
    press(cx, window, "enter");
    let panel = commit_panel(cx);
    wait_for(cx, "the shelf keeps one file", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .shelves()
                .first()
                .is_some_and(|shelf| shelf.files.len() == 1)
        })
    });
}

#[ui_kit::gpui::test]
fn the_group_button_draws_the_folders_and_drops_the_grey_paths(cx: &mut TestAppContext) {
    let (root, window) = project_with(cx, "shelf-tree-group", &["src/app/Main.rs"]);
    shelve_changes(cx, window, &root, &["src/app/Main.rs"]);
    open_shelf_tab(cx, window);
    click(cx, window, "shelf-group");
    wait_for(cx, "the folder of the file", |cx| {
        has_selector(cx, window, "shelf-folder-0-src/app")
    });
    assert!(has_selector(cx, window, "shelf-file-0-0-name"));
    assert!(!has_selector(cx, window, "shelf-file-0-0-path"));
}

#[ui_kit::gpui::test]
fn an_empty_shelf_tab_says_no_shelved_changes(cx: &mut TestAppContext) {
    let (_root, window) = project_with(cx, "shelf-tree-empty", &["src/app/Main.rs"]);
    show_commit(cx, window);
    click(cx, window, "shelf-tab");
    wait_for(cx, "the empty tab", |cx| {
        has_selector(cx, window, "shelf-empty")
    });
}
