//! The menu of a file and of a folder in the project tree as IDEA groups it, without a real
//! window: Refactor, Open In, Local History and Git are submenus, Find Usages is a row of the
//! top level, and the Git submenu shows only in a repository.

use std::path::{Path, PathBuf};

use ui_kit::MenuEntry;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::window_tests::draw;
use crate::window_tests_git::{git, git_state, wait_for, wait_for_repository};
use crate::window_tests_lang::{FakeLanguage, open_window_with, project};
use crate::window_tests_menus::click_menu_row;
use crate::window_tests_reformat_scope::{focus_project, project_panel};

/// A project of two text files of the fake language in `src`. With `repository`, the project
/// is a repository whose one commit holds both files; `changes` are written after that commit,
/// so they show as changed or untracked files from the first read of the repository.
fn open_project(
    cx: &mut TestAppContext,
    name: &str,
    repository: bool,
    changes: &[(&str, &str)],
) -> (PathBuf, WindowHandle<Workspace>) {
    let root = project(
        name,
        &[("src/First.txt", "alpha\n"), ("src/Second.txt", "beta\n")],
    );
    if repository {
        let git = git();
        git.run(&root, ["init"]).unwrap();
        git.run(&root, ["config", "user.email", "window-test@example.com"])
            .unwrap();
        git.run(&root, ["config", "user.name", "Window Test"])
            .unwrap();
        git.run(&root, ["add", "."]).unwrap();
        git.run(&root, ["commit", "-m", "base"]).unwrap();
    }
    for (path, text) in changes {
        std::fs::write(root.join(path), text).unwrap();
    }
    let window = open_window_with(cx, root.clone(), FakeLanguage::new());
    cx.run_until_parked();
    if repository {
        let state = git_state(cx);
        wait_for_repository(cx, &state);
        if !changes.is_empty() {
            wait_for(cx, "the changed files of the repository", |cx| {
                state.read_with(cx, |state, _| state.status().files.len() >= changes.len())
            });
        }
    }
    draw(cx, window);
    (root, window)
}

fn select_in_tree(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    let panel = project_panel(cx);
    let path = path.to_path_buf();
    panel.update(cx, |panel, cx| panel.select_path(&path, cx));
    focus_project(cx, window, &panel);
}

/// The rows of the menu of the selected row of the tree.
fn menu(cx: &mut TestAppContext) -> Vec<MenuEntry> {
    let panel = project_panel(cx);
    let (_, entries) = panel.update(cx, |panel, cx| panel.context_menu_entries(cx));
    entries
}

fn labels(entries: &[MenuEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| entry.label.to_string())
        .collect()
}

/// The labels of the rows of the submenu `title` on the top level.
fn submenu_of(entries: &[MenuEntry], title: &str) -> Vec<String> {
    let row = entries
        .iter()
        .find(|entry| entry.label.as_ref() == title)
        .unwrap_or_else(|| panic!("the menu has no submenu {title}: {:?}", labels(entries)));
    labels(&row.submenu)
}

fn shortcut_of(entries: &[MenuEntry], label: &str) -> Option<String> {
    entries
        .iter()
        .find(|entry| entry.label.as_ref() == label)?
        .shortcut
        .as_ref()
        .map(ToString::to_string)
}

fn shortcut_in(entries: &[MenuEntry], title: &str, label: &str) -> Option<String> {
    let row = entries.iter().find(|entry| entry.label.as_ref() == title)?;
    shortcut_of(&row.submenu, label)
}

/// The icon of the top-level row `label`.
fn icon_of(entries: &[MenuEntry], label: &str) -> Option<&'static str> {
    entries
        .iter()
        .find(|entry| entry.label.as_ref() == label)
        .and_then(|entry| entry.icon)
}

/// Opens the menu of the selected row of the tree, as a right click does.
fn open_menu(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    let panel = project_panel(cx);
    let (position, entries) = panel.update(cx, |panel, cx| panel.context_menu_entries(cx));
    window
        .update(cx, |workspace, _, cx| {
            workspace.show_menu(position, entries, cx)
        })
        .unwrap();
    draw(cx, window);
}

fn key_label(key: &str) -> String {
    keymap::shortcut_label(key, keymap::platform())
}

#[gpui::test]
fn the_file_menu_nests_refactor_open_in_local_history_and_git(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-idea-file", true, &[]);
    select_in_tree(cx, window, &root.join("src").join("First.txt"));
    let entries = menu(cx);
    let top = labels(&entries);

    // The rows that moved into a submenu are gone from the top level.
    for label in [
        "Rename...",
        "Reveal in Explorer",
        "Show History",
        "Local History...",
        "Open in Terminal",
    ] {
        assert!(
            !top.iter().any(|row| row == label),
            "the row {label} is in a submenu: {top:?}"
        );
    }
    for title in ["Refactor", "Open In", "Local History", "Git", "Find Usages"] {
        assert!(
            top.iter().any(|row| row == title),
            "the top level has {title}: {top:?}"
        );
    }

    let refactor = submenu_of(&entries, "Refactor");
    for label in ["Rename...", "Move...", "Copy...", "Safe Delete..."] {
        assert!(
            refactor.iter().any(|row| row == label),
            "Refactor has {label}: {refactor:?}"
        );
    }
    assert_eq!(
        submenu_of(&entries, "Open In"),
        vec!["Reveal in Explorer", "Open in Terminal"]
    );
    assert_eq!(
        submenu_of(&entries, "Local History"),
        vec!["Show History", "Put Label..."]
    );
    // The file is clean: Git offers its history and nothing that changes the file.
    assert_eq!(submenu_of(&entries, "Git"), vec!["Show History"]);

    assert_eq!(
        shortcut_in(&entries, "Refactor", "Rename..."),
        Some(key_label("shift-f6")),
        "Rename shows the key of its tree row"
    );
    assert_eq!(
        shortcut_in(&entries, "Refactor", "Safe Delete..."),
        Some(key_label("alt-delete")),
        "Safe Delete shows the key of its tree row"
    );
    assert_eq!(
        shortcut_of(&entries, "Delete..."),
        Some(key_label("delete")),
        "Delete shows the key of its tree row"
    );

    // The Local History submenu and the Git submenu carry the icons of their rows.
    assert_eq!(icon_of(&entries, "Local History"), Some("general/history"));
    assert_eq!(icon_of(&entries, "Git"), Some("toolwindows/vcs"));
}

#[gpui::test]
fn the_folder_menu_nests_the_same_submenus_without_find_usages(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-idea-folder", true, &[]);
    select_in_tree(cx, window, &root.join("src"));
    let entries = menu(cx);
    let top = labels(&entries);

    assert!(
        !top.iter().any(|row| row == "Find Usages"),
        "a folder has no Find Usages row: {top:?}"
    );
    assert_eq!(submenu_of(&entries, "Refactor"), vec!["Rename..."]);
    assert_eq!(
        submenu_of(&entries, "Open In"),
        vec!["Reveal in Explorer", "Open in Terminal"]
    );
    assert_eq!(
        submenu_of(&entries, "Local History"),
        vec!["Show History", "Put Label..."]
    );
    assert_eq!(submenu_of(&entries, "Git"), vec!["Show History"]);
    assert!(
        top.iter().any(|row| row == "Compare With..."),
        "a folder keeps Compare With: {top:?}"
    );
}

#[gpui::test]
fn outside_a_repository_the_menu_has_no_git_submenu(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-idea-no-git", false, &[]);
    select_in_tree(cx, window, &root.join("src").join("First.txt"));
    let entries = menu(cx);
    let top = labels(&entries);

    assert!(
        !top.iter().any(|row| row == "Git"),
        "no repository, no Git submenu: {top:?}"
    );
    assert_eq!(
        submenu_of(&entries, "Local History"),
        vec!["Show History", "Put Label..."]
    );
}

#[gpui::test]
fn the_root_of_the_tree_has_no_refactor_and_no_delete(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-idea-root", false, &[]);
    select_in_tree(cx, window, &root);
    let top = labels(&menu(cx));

    assert!(
        !top.iter().any(|row| row == "Refactor"),
        "the root has nothing to rename: {top:?}"
    );
    assert!(
        !top.iter().any(|row| row == "Delete..."),
        "the root cannot be deleted from its menu: {top:?}"
    );
}

#[gpui::test]
fn a_changed_file_offers_rollback_and_a_new_file_offers_add_to_vcs(cx: &mut TestAppContext) {
    let (root, window) = open_project(
        cx,
        "tree-idea-git-rows",
        true,
        &[("src/First.txt", "changed\n"), ("src/New.txt", "fresh\n")],
    );

    select_in_tree(cx, window, &root.join("src").join("First.txt"));
    let changed = submenu_of(&menu(cx), "Git");
    assert!(
        changed.iter().any(|row| row == "Rollback..."),
        "a changed file rolls back: {changed:?}"
    );
    assert!(
        !changed.iter().any(|row| row == "Add to VCS"),
        "a tracked file is not added again: {changed:?}"
    );

    select_in_tree(cx, window, &root.join("src").join("New.txt"));
    let untracked = submenu_of(&menu(cx), "Git");
    assert!(
        untracked.iter().any(|row| row == "Add to VCS"),
        "a new file is added to Git: {untracked:?}"
    );
    assert!(
        !untracked.iter().any(|row| row == "Rollback..."),
        "a new file has nothing to roll back: {untracked:?}"
    );
}

#[gpui::test]
fn find_usages_of_a_file_without_a_type_says_so(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-idea-usages", false, &[]);
    select_in_tree(cx, window, &root.join("src").join("First.txt"));
    open_menu(cx, window);
    click_menu_row(cx, window, "Find Usages");

    // The fake language reports no type for its file, so the window says why instead of
    // opening the editor.
    wait_for(cx, "the notice of Find Usages", |cx| {
        window
            .read_with(cx, |workspace, _| workspace.last_notification())
            .ok()
            .flatten()
            .is_some()
    });
    let (title, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("Find Usages reports at its end");
    assert_eq!(title.as_ref(), "Find Usages");
    assert_eq!(text.as_ref(), "The file has no type to take");
}
