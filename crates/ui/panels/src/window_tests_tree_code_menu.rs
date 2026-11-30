//! The code rows of the menu of the project tree: Find in Files, Replace in Files,
//! Reformat Code and Optimize Imports, on a folder and on a file, without a real window.

use std::path::{Path, PathBuf};

use lang_api::{ActionEntry, ActionKind, DocumentEdit, SourceEdit};
use ui_kit::MenuEntry;
use ui_kit::gpui;
use ui_kit::gpui::{Entity, TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::finder::{ActiveFinder, Finder, Scope};
use crate::window_tests::{buffer_of, draw, editor_of, open_path, wait_for_signal};
use crate::window_tests_lang::{FakeLanguage, edit_in, open_window_with, project, uri_of};
use crate::window_tests_menus::click_menu_row;
use crate::window_tests_reformat_scope::{focus_project, project_panel};

/// The project of the tests: a folder of two files the fake language reads, one it does
/// not, so the greyed rows can be seen.
fn open_project(cx: &mut TestAppContext, name: &str) -> (PathBuf, WindowHandle<Workspace>) {
    let root = project(
        name,
        &[
            ("src/First.txt", "alpha\n"),
            ("src/Second.txt", "beta\n"),
            ("src/readme.md", "notes\n"),
        ],
    );
    let window = open_window_with(cx, root.clone(), FakeLanguage::new());
    cx.run_until_parked();
    draw(cx, window);
    (root, window)
}

fn select_in_tree(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    let panel = project_panel(cx);
    let path = path.to_path_buf();
    panel.update(cx, |panel, cx| panel.select_path(&path, cx));
    focus_project(cx, window, &panel);
}

fn menu(cx: &mut TestAppContext) -> Vec<MenuEntry> {
    let panel = project_panel(cx);
    let (_, entries) = panel.update(cx, |panel, cx| panel.context_menu_entries(cx));
    entries
}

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

fn row<'a>(entries: &'a [MenuEntry], label: &str) -> &'a MenuEntry {
    entries
        .iter()
        .find(|entry| entry.label.as_ref() == label)
        .unwrap_or_else(|| panic!("the menu has no row {label}"))
}

fn row_index(entries: &[MenuEntry], label: &str) -> usize {
    entries
        .iter()
        .position(|entry| entry.label.as_ref() == label)
        .unwrap_or_else(|| panic!("the menu has no row {label}"))
}

fn wait_for_finder(cx: &mut TestAppContext) -> Entity<Finder> {
    wait_for_signal(cx, "Find in Files", |cx| {
        cx.read(|cx| {
            cx.try_global::<ActiveFinder>()
                .is_some_and(|finder| finder.0.is_some())
        })
    });
    cx.read(|cx| {
        cx.global::<ActiveFinder>()
            .0
            .clone()
            .expect("Find in Files is open")
    })
}

fn key_label(key: &str) -> String {
    keymap::shortcut_label(key, keymap::platform())
}

fn shortcut_of(entries: &[MenuEntry], label: &str) -> Option<String> {
    row(entries, label)
        .shortcut
        .as_ref()
        .map(ToString::to_string)
}

/// The organize action of the fake server with the edits it sends for the file.
fn organize(uri: &str, edits: Vec<DocumentEdit>) -> ActionEntry {
    ActionEntry {
        title: "Organize Imports".to_owned(),
        kind: Some(ActionKind::OrganizeImports),
        code: Some("source.organizeImports".to_owned()),
        preferred: true,
        edits: vec![SourceEdit {
            uri: uri.to_owned(),
            edits,
        }],
        renames: Vec::new(),
        handle: None,
        resolve: None,
        rename: None,
    }
}

#[gpui::test]
fn the_menu_of_a_folder_lists_the_code_rows_in_idea_order(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-code-menu");
    select_in_tree(cx, window, &root.join("src"));
    let entries = menu(cx);

    // The four rows stand under Paste, in the order of IDEA: the searches, then the rows
    // that change the code.
    let mut previous = row_index(&entries, "Paste");
    for label in [
        "Find in Files…",
        "Replace in Files…",
        "Reformat Code",
        "Optimize Imports",
    ] {
        let index = row_index(&entries, label);
        assert!(
            index > previous,
            "the row {label} stands under the row before it"
        );
        previous = index;
    }

    assert_eq!(
        shortcut_of(&entries, "Find in Files…"),
        Some(key_label("ctrl-shift-f")),
        "Find in Files shows the key of its command"
    );
    assert_eq!(
        shortcut_of(&entries, "Replace in Files…"),
        Some(key_label("ctrl-shift-r")),
        "Replace in Files shows the key of its command"
    );
    assert_eq!(
        shortcut_of(&entries, "Reformat Code"),
        Some(key_label("ctrl-alt-l")),
        "Reformat Code shows the key of its command"
    );
    assert_eq!(
        shortcut_of(&entries, "Optimize Imports"),
        Some(key_label("ctrl-alt-o")),
        "Optimize Imports shows the key of its command"
    );

    assert_eq!(row(&entries, "Find in Files…").icon, Some("general/search"));
    assert_eq!(
        row(&entries, "Replace in Files…").icon,
        Some("general/replace")
    );
    for label in [
        "Find in Files…",
        "Replace in Files…",
        "Reformat Code",
        "Optimize Imports",
    ] {
        assert!(
            row(&entries, label).is_enabled(),
            "the row {label} applies to a folder"
        );
    }
}

#[gpui::test]
fn find_in_files_from_a_folder_searches_that_folder(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-find-folder");
    let folder = root.join("src");
    select_in_tree(cx, window, &folder);
    open_menu(cx, window);
    click_menu_row(cx, window, "Find in Files…");

    let finder = wait_for_finder(cx);
    let (scope, directory) = finder.read_with(cx, |finder, _| {
        (finder.scope(), finder.directory().map(Path::to_path_buf))
    });
    assert_eq!(scope, Scope::Directory, "the search keeps to the folder");
    assert_eq!(directory.as_deref(), Some(folder.as_path()));
}

#[gpui::test]
fn find_in_files_from_a_file_searches_its_folder(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-find-file");
    let file = root.join("src").join("First.txt");
    select_in_tree(cx, window, &file);
    open_menu(cx, window);
    click_menu_row(cx, window, "Find in Files…");

    let finder = wait_for_finder(cx);
    let (scope, directory) = finder.read_with(cx, |finder, _| {
        (finder.scope(), finder.directory().map(Path::to_path_buf))
    });
    assert_eq!(scope, Scope::Directory, "the search keeps to a folder");
    assert_eq!(directory.as_deref(), Some(root.join("src").as_path()));
}

#[gpui::test]
fn reformat_code_of_a_file_formats_that_file(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-reformat-file");
    let file = root.join("src").join("First.txt");
    open_path(cx, window, &file);
    let view = editor_of(cx, window, &file);
    select_in_tree(cx, window, &file);
    open_menu(cx, window);
    click_menu_row(cx, window, "Reformat Code");

    wait_for_signal(cx, "the formatted file", |cx| {
        buffer_of(cx, &view) == "// formatted\nalpha\n"
    });
    let (title, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("the run reports at its end");
    assert_eq!(title.as_ref(), "Reformat");
    assert_eq!(text.as_ref(), "Reformatted 1 file");
}

#[gpui::test]
fn optimize_imports_of_a_file_changes_its_imports(cx: &mut TestAppContext) {
    let root = project(
        "tree-optimize-file",
        &[("src/Imports.txt", "import a;\nvalue\n")],
    );
    let file = root.join("src").join("Imports.txt");
    let language = FakeLanguage::new();
    language.set_actions(vec![organize(
        &uri_of(&file),
        vec![edit_in("import a;\nvalue\n", 0, 9, "")],
    )]);
    let window = open_window_with(cx, root.clone(), language);
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &file);
    let view = editor_of(cx, window, &file);
    select_in_tree(cx, window, &file);
    open_menu(cx, window);
    click_menu_row(cx, window, "Optimize Imports");

    wait_for_signal(cx, "the imports of the file", |cx| {
        buffer_of(cx, &view) == "\nvalue\n"
    });
}

#[gpui::test]
fn the_code_rows_are_grey_for_a_file_the_language_does_not_read(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "tree-code-grey");
    select_in_tree(cx, window, &root.join("src").join("readme.md"));
    let entries = menu(cx);

    for label in ["Reformat Code", "Optimize Imports"] {
        let entry = row(&entries, label);
        assert!(
            !entry.is_enabled(),
            "the row {label} is shown but greyed for a file of another language"
        );
    }
}

#[gpui::test]
fn a_window_without_a_language_layer_has_no_code_rows(cx: &mut TestAppContext) {
    let root = project("tree-code-none", &[("src/First.txt", "alpha\n")]);
    let window = crate::window_tests::open_window(cx, root.clone());
    cx.run_until_parked();
    draw(cx, window);
    select_in_tree(cx, window, &root.join("src"));
    let entries = menu(cx);

    let labels: Vec<String> = entries
        .iter()
        .map(|entry| entry.label.to_string())
        .collect();
    assert!(
        labels.iter().any(|label| label == "Find in Files…"),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "Replace in Files…"),
        "{labels:?}"
    );
    for label in ["Reformat Code", "Optimize Imports"] {
        assert!(
            !labels.iter().any(|row| row == label),
            "the row {label} needs a language layer: {labels:?}"
        );
    }
}
