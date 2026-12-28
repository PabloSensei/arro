//! The context menu of the editor with the groups of IDEA: the top-level rows in their
//! order, the nested Refactor and Extract/Introduce rows of a language, and the rows a
//! file without a language leaves out. No window of the machine is opened.

use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, point, px};
use workspace::Workspace;

use crate::window_tests::{
    bounds_of, draw, line_height, open_path, open_window, press, sample_project,
};
use crate::window_tests_lang::{FakeLanguage, open_window_with, project};

/// Right-clicks the text of the editor at `line` and `column`.
fn right_click_text(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    line: usize,
    column: usize,
) {
    let height = line_height(cx);
    let bounds = bounds_of(cx, window, "editor-body-0");
    let position = point(
        bounds.left() + px(67. + column as f32 * 8.),
        bounds.top() + px(height * line as f32 + height / 2.),
    );
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    drop(visual);
    cx.run_until_parked();
    draw(cx, window);
}

/// The labels of the rows of the open menu, from the top. A separator has an empty label.
fn top_labels(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry.label.to_string())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

/// The second column of the `labels` row inside `entries`, as a test names a submenu.
fn submenu<'a>(entries: &'a [ui_kit::MenuEntry], label: &str) -> &'a [ui_kit::MenuEntry] {
    entries
        .iter()
        .find(|entry| entry.label == label)
        .unwrap_or_else(|| panic!("the menu has no row {label}"))
        .submenu
        .as_slice()
}

#[ui_kit::gpui::test]
fn the_top_of_the_menu_is_the_groups_of_idea_in_order(cx: &mut TestAppContext) {
    let root = project("menu-idea-groups", &[("src/Main.txt", "alpha beta\n")]);
    let path = root.join("src").join("Main.txt");
    let window = open_window_with(cx, root, FakeLanguage::new());
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);

    // A selection gives Cut and Copy; the fake language gives the refactorings and the
    // navigation rows.
    press(cx, window, "ctrl-a");
    right_click_text(cx, window, 0, 1);

    let labels = top_labels(cx, window);
    assert_eq!(
        labels,
        [
            "Show Context Actions",
            "Ask AI...",
            "Explain Code",
            "Review Code",
            "Write Tests",
            "Find Bugs",
            "",
            "Cut",
            "Copy",
            "Paste",
            "Copy / Paste Special",
            "Column Selection Mode",
            "",
            "Find Usages",
            "Go To",
            "Folding",
            "",
            "Refactor",
            "Generate...",
            "",
            "Run",
            "Debug",
            "Run Selection in Terminal",
            "",
            "Local History",
        ],
        "the top of the menu is the groups of IDEA, each after a separator"
    );
}

#[ui_kit::gpui::test]
fn refactor_nests_extract_and_introduce_with_their_keys(cx: &mut TestAppContext) {
    let root = project("menu-idea-refactor", &[("src/Main.txt", "alpha beta\n")]);
    let path = root.join("src").join("Main.txt");
    let window = open_window_with(cx, root, FakeLanguage::new());
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);
    right_click_text(cx, window, 0, 1);

    let entries = window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().map(<[_]>::to_vec)
        })
        .unwrap()
        .expect("the right click opens the menu");
    let refactor = submenu(&entries, "Refactor");
    let names: Vec<&str> = refactor
        .iter()
        .filter(|entry| !entry.label.is_empty())
        .map(|entry| entry.label.as_ref())
        .collect();
    assert_eq!(
        names,
        [
            "Rename...",
            "Change Signature...",
            "Move...",
            "Extract/Introduce",
            "Inline...",
        ],
        "Refactor holds the edit rows and the extract submenu"
    );

    let extract = submenu(refactor, "Extract/Introduce");
    assert_eq!(
        extract[4].label, "",
        "a separator stands before the extraction of a method"
    );
    let rows: Vec<&str> = extract
        .iter()
        .filter(|entry| !entry.label.is_empty())
        .map(|entry| entry.label.as_ref())
        .collect();
    assert_eq!(
        rows,
        [
            "Variable...",
            "Constant...",
            "Field...",
            "Parameter...",
            "Method..."
        ],
        "Extract/Introduce lists the classic rows in the order of IDEA"
    );
    for (label, keys) in [
        ("Variable...", "ctrl-alt-v"),
        ("Constant...", "ctrl-alt-c"),
        ("Field...", "ctrl-alt-f"),
        ("Parameter...", "ctrl-alt-p"),
        ("Method...", "ctrl-alt-m"),
    ] {
        let row = extract
            .iter()
            .find(|entry| entry.label == label)
            .unwrap_or_else(|| panic!("no row {label}"));
        let expected = keymap::shortcut_label(keys, keymap::platform());
        assert_eq!(
            row.shortcut.as_deref(),
            Some(expected.as_str()),
            "{label} names its key"
        );
    }

    // The section rows carry the icons IDEA shows, where the set of the project has them.
    assert_eq!(
        entries
            .iter()
            .find(|entry| entry.label == "Local History")
            .and_then(|entry| entry.icon),
        Some("general/history"),
        "Local History keeps the history icon"
    );
    assert_eq!(
        entries
            .iter()
            .find(|entry| entry.label == "Refactor")
            .and_then(|entry| entry.icon),
        None,
        "no bulb icon of the set means no icon on Refactor"
    );
}

/// Every row of a menu, the rows of the submenus included.
fn all_rows(entries: &[ui_kit::MenuEntry], rows: &mut Vec<(String, bool)>) {
    for entry in entries {
        if !entry.label.is_empty() {
            rows.push((entry.label.to_string(), entry.is_enabled()));
        }
        all_rows(&entry.submenu, rows);
    }
}

#[ui_kit::gpui::test]
fn a_file_without_a_language_hides_every_row_that_does_not_apply(cx: &mut TestAppContext) {
    let root = sample_project("menu-idea-plain");
    let path = root.join("src").join("main.txt");
    let window = open_window(cx, root);
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);

    // A caret alone is not a selection, so Cut and Copy stay out of the menu.
    right_click_text(cx, window, 0, 2);
    let labels = top_labels(cx, window);
    for row in ["Cut", "Copy"] {
        assert!(
            !labels.iter().any(|label| label == row),
            "the menu of a caret has no {row}: {labels:?}"
        );
    }
    assert!(labels.iter().any(|label| label == "Paste"));
    press(cx, window, "escape");

    // The selection keeps the clipboard rows, and nothing the language would give is here.
    press(cx, window, "ctrl-a");
    right_click_text(cx, window, 0, 2);
    let labels = top_labels(cx, window);
    for row in [
        "Refactor",
        "Go To",
        "Find Usages",
        "Generate...",
        "Diagrams",
    ] {
        assert!(
            !labels.iter().any(|label| label == row),
            "the menu of a file without a language has no {row}: {labels:?}"
        );
    }

    // Every row that is shown runs now: only Paste waits for its empty clipboard.
    let entries = window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().map(<[_]>::to_vec)
        })
        .unwrap()
        .expect("the right click opens the menu");
    let mut rows = Vec::new();
    all_rows(&entries, &mut rows);
    let inactive: Vec<&str> = rows
        .iter()
        .filter(|(_, enabled)| !enabled)
        .map(|(label, _)| label.as_str())
        .collect();
    assert_eq!(
        inactive,
        ["Paste"],
        "only Paste is grey, as its clipboard is empty"
    );
}
