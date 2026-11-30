//! T-0525: the Edit and Code sections of the main menu stand as IDEA lays them out, the
//! Find submenu holds the search rows and opens by mouse and by the Right arrow, and an
//! action of one section is not shown by the other.

use std::collections::HashSet;
use std::fs;

use ui_kit::MenuEntry;
use ui_kit::gpui;
use ui_kit::gpui::{
    Modifiers, ModifiersChangedEvent, TestAppContext, VisualTestContext, WindowHandle,
};
use workspace::Workspace;

use crate::window_tests::{
    click, draw, open_path, open_sample_window, open_window, press, sample_project,
};

/// The rows of Edit, with the separators left out and the sections named.
const EDIT_ROWS: &[&str] = &[
    "Undo",
    "Redo",
    "Cut",
    "Copy",
    "Copy Reference",
    "Paste",
    "Paste History...",
    "Delete",
    "Find",
    "Select All",
    "Extend Selection",
    "Shrink Selection",
    "Column Selection Mode",
    "Join Lines",
    "Duplicate Line or Selection",
    "Delete Line",
    "Indent Selection",
    "Unindent Line or Selection",
    "Toggle Case",
    "Convert Indents",
    "Sort Lines",
    "Reverse Lines",
    "Toggle Read-Only Attribute",
];

/// The rows of the Find submenu of Edit.
const FIND_ROWS: &[&str] = &[
    "Find...",
    "Replace...",
    "Find Next",
    "Find Previous",
    "Find in Files...",
    "Replace in Files...",
    "Search Structurally...",
    "Replace Structurally...",
    "Add Selection for Next Occurrence",
    "Select All Occurrences",
];

/// The rows of Code, with the separators left out and the sections named.
const CODE_ROWS: &[&str] = &[
    "Override Methods...",
    "Implement Methods...",
    "Show Context Actions",
    "Generate...",
    "Insert Live Template...",
    "Surround With...",
    "Code Completion",
    "Folding",
    "Move Statement Down",
    "Move Statement Up",
    "Move Line Down",
    "Move Line Up",
    "Comment with Line Comment",
    "Comment with Block Comment",
    "Reformat Code",
    "Reformat File...",
    "Auto-Indent Lines",
    "Optimize Imports",
    "Sort Members",
    "Add final Modifiers",
    "Complete Current Statement",
    "Inspect Code...",
    "Run Inspection by Name...",
    "Code Cleanup...",
    "Analyze Stack Trace...",
];

fn sections(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<MenuEntry> {
    window
        .update(cx, |workspace, _, cx| workspace.main_menu(cx))
        .unwrap()
}

/// The section named `label` of the main menu.
fn section<'a>(entries: &'a [MenuEntry], label: &str) -> &'a MenuEntry {
    entries
        .iter()
        .find(|entry| entry.label.as_ref() == label)
        .unwrap_or_else(|| panic!("the menu bar has no {label}"))
}

/// The labels of the rows of a section or a submenu, without its separators.
fn labels(entries: &[MenuEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| !entry.label.is_empty())
        .map(|entry| entry.label.to_string())
        .collect()
}

/// The debug selector of a row at a path.
fn selector(path: &[usize]) -> &'static str {
    let parts: Vec<String> = path.iter().map(|index| index.to_string()).collect();
    Box::leak(format!("menu-{}", parts.join("-")).into_boxed_str())
}

fn bar_selector(index: usize) -> &'static str {
    Box::leak(format!("menu-bar-{index}").into_boxed_str())
}

fn has_selector(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// An Alt tap: the press and the release, without another key between them.
fn alt_tap(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let change = |modifiers| ModifiersChangedEvent {
        modifiers,
        ..ModifiersChangedEvent::default()
    };
    visual.simulate_event(change(Modifiers {
        alt: true,
        ..Modifiers::default()
    }));
    visual.simulate_event(change(Modifiers::default()));
    cx.run_until_parked();
}

/// The highlighted row of the deepest open menu level.
fn highlight(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Option<Vec<usize>> {
    window
        .read_with(cx, |workspace, _| workspace.menu_highlight())
        .unwrap()
}

/// The labels of every row of a section, the rows of its submenus included.
fn all_labels(entries: &[MenuEntry], found: &mut Vec<String>) {
    for entry in entries {
        if entry.label.is_empty() {
            continue;
        }
        found.push(entry.label.to_string());
        all_labels(&entry.submenu, found);
    }
}

/// The commands of every row of a section, the rows of its submenus included.
fn all_ids(entries: &[MenuEntry], found: &mut Vec<String>) {
    for entry in entries {
        if entry.label.is_empty() {
            continue;
        }
        if let Some(id) = &entry.id {
            found.push(id.to_string());
        }
        all_ids(&entry.submenu, found);
    }
}

#[gpui::test]
fn the_edit_and_code_sections_stand_as_idea_lays_them_out(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "t0525-edit-code");
    let entries = sections(cx, window);

    let edit = section(&entries, "Edit");
    assert_eq!(labels(&edit.submenu), EDIT_ROWS, "the rows of Edit");

    let find = edit
        .submenu
        .iter()
        .find(|entry| entry.label.as_ref() == "Find")
        .expect("Edit has a Find submenu");
    assert_eq!(labels(&find.submenu), FIND_ROWS, "the rows of Edit > Find");

    let code = section(&entries, "Code");
    assert_eq!(labels(&code.submenu), CODE_ROWS, "the rows of Code");
}

#[gpui::test]
fn no_action_stands_in_both_the_edit_and_the_code_sections(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "t0525-no-duplicates");
    let entries = sections(cx, window);

    let mut edit_labels = Vec::new();
    all_labels(&section(&entries, "Edit").submenu, &mut edit_labels);
    let mut code_labels = Vec::new();
    all_labels(&section(&entries, "Code").submenu, &mut code_labels);
    let edit_set: HashSet<&String> = edit_labels.iter().collect();
    let shared: Vec<&String> = code_labels
        .iter()
        .filter(|label| edit_set.contains(label))
        .collect();
    assert!(
        shared.is_empty(),
        "these rows stand in both Edit and Code: {shared:?}"
    );

    let mut edit_ids = Vec::new();
    all_ids(&section(&entries, "Edit").submenu, &mut edit_ids);
    let mut code_ids = Vec::new();
    all_ids(&section(&entries, "Code").submenu, &mut code_ids);
    let edit_set: HashSet<&String> = edit_ids.iter().collect();
    let shared: Vec<&String> = code_ids.iter().filter(|id| edit_set.contains(id)).collect();
    assert!(
        shared.is_empty(),
        "these commands stand in both Edit and Code: {shared:?}"
    );
}

#[gpui::test]
fn the_find_submenu_of_edit_opens_by_mouse_and_by_the_right_arrow(cx: &mut TestAppContext) {
    let (_, window) = open_sample_window(cx, "t0525-find-open");
    let entries = sections(cx, window);
    let edit = entries
        .iter()
        .position(|entry| entry.label.as_ref() == "Edit")
        .expect("the menu bar has Edit");
    let find = section(&entries, "Edit")
        .submenu
        .iter()
        .position(|entry| entry.label.as_ref() == "Find")
        .expect("Edit has Find");

    // A click on the row with the submenu opens it at once.
    click(cx, window, bar_selector(edit));
    draw(cx, window);
    click(cx, window, selector(&[find]));
    draw(cx, window);
    assert!(
        has_selector(cx, window, selector(&[find, 0])),
        "a click on Edit > Find does not open the submenu"
    );
    assert!(
        has_selector(cx, window, selector(&[find])),
        "the click closes the menu instead of opening the submenu"
    );

    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !has_selector(cx, window, selector(&[find, 0])),
        "Escape leaves the submenu open"
    );
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.menu_entries().is_some())
            .unwrap(),
        "Escape closes the whole menu instead of its submenu"
    );
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.menu_entries().is_none())
            .unwrap(),
        "Escape leaves the menu open"
    );

    // Alt, Right and Down walk to the Find row; Right opens its submenu.
    alt_tap(cx, window);
    press(cx, window, "right");
    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.menu_bar_section())
            .unwrap(),
        Some(edit),
        "Down opens Edit"
    );
    press(cx, window, "down");
    assert_eq!(
        highlight(cx, window).and_then(|path| path.last().copied()),
        Some(0),
        "Down highlights the first row"
    );
    let mut steps = 0;
    while highlight(cx, window).and_then(|path| path.last().copied()) != Some(find) {
        press(cx, window, "down");
        steps += 1;
        assert!(steps < 64, "the arrow keys never reach Edit > Find");
    }
    press(cx, window, "right");
    draw(cx, window);
    let path = highlight(cx, window).unwrap_or_default();
    assert_eq!(
        path.first().copied(),
        Some(find),
        "Right opens the submenu of the highlighted Find row: {path:?}"
    );
    assert!(
        has_selector(cx, window, selector(&[find, 0])),
        "the arrow keys open Edit > Find"
    );
}

#[gpui::test]
fn find_from_the_submenu_of_edit_opens_search_in_the_editor(cx: &mut TestAppContext) {
    let root = sample_project("t0525-find-search");
    let path = root.join("src").join("main.txt");
    fs::write(&path, "alpha beta\n").unwrap();
    let window = open_window(cx, root);
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);

    let entries = sections(cx, window);
    let edit = entries
        .iter()
        .position(|entry| entry.label.as_ref() == "Edit")
        .expect("the menu bar has Edit");
    let find = section(&entries, "Edit")
        .submenu
        .iter()
        .position(|entry| entry.label.as_ref() == "Find")
        .expect("Edit has Find");

    click(cx, window, bar_selector(edit));
    draw(cx, window);
    click(cx, window, selector(&[find]));
    draw(cx, window);
    click(cx, window, selector(&[find, 0]));
    draw(cx, window);

    assert!(
        has_selector(cx, window, "bar-query"),
        "Edit > Find > Find... does not open search in the editor"
    );
}
