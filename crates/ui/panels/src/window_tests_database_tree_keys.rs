//! T-0542: the tree of the Database window takes its keys, as IntelliJ IDEA's Database Explorer
//! does. Down selects the next source; Right opens a source, which connects it, and then goes
//! to the first child of an open row; Left folds a row or goes to its parent; Enter opens the
//! data of a table; Ctrl+Shift+F10 opens the console of the source with the focus in it, and no
//! run configuration takes the key.
//!
//! No test reaches a database: the helper is the stand-in of the project, which stops before it
//! starts, and the tables of a source are given to the tree directly.
//!
//! `cargo test -p panels window_tests_database_tree_keys`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Support, Table, TableKind, Value,
};
use ui_kit::gpui::{self, ClipboardItem, Focusable, TestAppContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_tree::Entry;
use crate::window_tests::{
    active_path, draw, editor_of, open_window, press, sample_project, wait_for_signal, with_window,
};
use crate::window_tests_database_connect::project_with_h2;
use crate::window_tests_database_sources::open;

const FIRST: &str = "first";
const SECOND: &str = "second";
const OWNERS: &str = "owners";

/// A source with no user: it connects without the password dialog.
fn source(id: &str, name: &str) -> Source {
    Source {
        id: SourceId::new(id),
        name: name.into(),
        kind: DriverKind::H2,
        url: "mem:petclinic".into(),
        user: String::new(),
        module: None,
        driver_jar: None,
    }
}

fn column(name: &str, type_name: &str, primary_key: bool) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Integer,
        nullable: !primary_key,
        primary_key,
    }
}

/// `PUBLIC.OWNERS` with an id and a name.
fn owners() -> Table {
    Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR(40)", false),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// The helper of the tests: the project has the H2 driver, and the helper stops before it
/// starts.
fn fake_helper(name: &str) -> Arc<dyn Support> {
    project_with_h2(name)
}

/// Opens the Database tool over the sources, with the panel focused and the first source
/// selected.
fn open_tree(
    cx: &mut TestAppContext,
    name: &str,
    sources: Vec<Source>,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    open(cx, name, fake_helper(name), sources)
}

fn entries(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<Entry> {
    panel.read_with(cx, |panel, _| panel.tree_entries_for_test())
}

fn find<'a>(entries: &'a [Entry], id: &str) -> &'a Entry {
    entries
        .iter()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("no row {id} in {entries:#?}"))
}

/// The text on the clipboard now.
fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// One column and one row that holds 1: the answer of a scripted connection to a query.
fn one_row() -> ResultSet {
    ResultSet {
        columns: vec![column("ID", "INTEGER", true)],
        rows: vec![vec![Value::Integer(1)]],
        update_count: None,
        truncated: false,
    }
}

fn selected(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Option<SourceId> {
    panel.read_with(cx, |panel, _| panel.selected_source_for_test())
}

fn connects(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<SourceId> {
    panel.read_with(cx, |panel, _| panel.connect_log_for_test())
}

/// Whether the panel has the keyboard, so that the keys reach its tree.
fn tree_focused(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    panel: &gpui::Entity<DatabasePanel>,
) -> bool {
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    window
        .update(cx, |_, window, _| focus.is_focused(window))
        .unwrap()
}

#[ui_kit::gpui::test]
fn down_selects_the_next_source(cx: &mut TestAppContext) {
    let (window, panel) = open_tree(
        cx,
        "tree-keys-down",
        vec![source(FIRST, "First"), source(SECOND, "Second")],
    );
    assert!(
        tree_focused(cx, window, &panel),
        "the tree has the keyboard when the window opens"
    );
    assert_eq!(
        selected(cx, &panel),
        Some(SourceId::new(FIRST)),
        "the first source is selected when the window opens"
    );
    press(cx, window, "down");
    draw(cx, window);
    assert_eq!(
        selected(cx, &panel),
        Some(SourceId::new(SECOND)),
        "Down selects the second source"
    );
}

#[ui_kit::gpui::test]
fn right_opens_the_source_connects_it_and_shows_its_schemas(cx: &mut TestAppContext) {
    let (window, panel) = open_tree(cx, "tree-keys-right", vec![source(OWNERS, "PetClinic")]);
    panel.update(cx, |panel, cx| {
        panel.tables_for_test(SourceId::new(OWNERS), vec![owners()], cx)
    });
    draw(cx, window);
    assert!(
        !entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-schema-PUBLIC"),
        "a source starts closed, so no schema shows"
    );
    press(cx, window, "right");
    draw(cx, window);
    assert_eq!(
        connects(cx, &panel),
        vec![SourceId::new(OWNERS)],
        "Right connects the source once"
    );
    let rows = entries(cx, &panel);
    assert!(
        find(&rows, "database-source-owners").open,
        "Right opens the source: {rows:#?}"
    );
    assert!(
        rows.iter().any(|row| row.id == "database-schema-PUBLIC"),
        "the schema of the source shows: {rows:#?}"
    );
}

#[ui_kit::gpui::test]
fn left_folds_the_open_source(cx: &mut TestAppContext) {
    let (window, panel) = open_tree(cx, "tree-keys-left", vec![source(OWNERS, "PetClinic")]);
    panel.update(cx, |panel, cx| {
        panel.tables_for_test(SourceId::new(OWNERS), vec![owners()], cx)
    });
    draw(cx, window);
    press(cx, window, "right");
    draw(cx, window);
    press(cx, window, "left");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        !find(&rows, "database-source-owners").open,
        "Left folds the open source: {rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.id == "database-schema-PUBLIC"),
        "the schema hides with its source: {rows:#?}"
    );
}

#[ui_kit::gpui::test]
fn a_second_right_goes_to_the_first_child_and_left_goes_back_to_the_parent(
    cx: &mut TestAppContext,
) {
    let (window, panel) = open_tree(cx, "tree-keys-child", vec![source(OWNERS, "PetClinic")]);
    panel.update(cx, |panel, cx| {
        panel.tables_for_test(SourceId::new(OWNERS), vec![owners()], cx)
    });
    draw(cx, window);
    press(cx, window, "right");
    // The source is open now, so the second Right goes to its first child: the schema.
    press(cx, window, "right");
    draw(cx, window);
    // Left folds the open schema; the source stays open, which shows the cursor was on the schema.
    press(cx, window, "left");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        !find(&rows, "database-schema-PUBLIC").open,
        "Left folds the schema the cursor is on: {rows:#?}"
    );
    assert!(
        find(&rows, "database-source-owners").open,
        "the source stays open: {rows:#?}"
    );
    // A folded row takes Left to its parent, and an open source folds on the next Left.
    press(cx, window, "left");
    press(cx, window, "left");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        !find(&rows, "database-source-owners").open,
        "Left on the folded schema goes to the source, which then folds: {rows:#?}"
    );
}

#[ui_kit::gpui::test]
fn enter_on_a_table_opens_its_data(cx: &mut TestAppContext) {
    let (window, panel) = open_tree(cx, "tree-keys-enter", vec![source(OWNERS, "PetClinic")]);
    panel.update(cx, |panel, cx| {
        panel.tables_for_test(SourceId::new(OWNERS), vec![owners()], cx)
    });
    draw(cx, window);
    press(cx, window, "right");
    // The rows below the source: the schema, its group of tables, and the table.
    for _ in 0..3 {
        press(cx, window, "down");
    }
    draw(cx, window);
    press(cx, window, "enter");
    draw(cx, window);
    let opened = panel.read_with(cx, |panel, cx| {
        panel
            .data_view_for_test(&SourceId::new(OWNERS), &owners(), cx)
            .is_some()
    });
    assert!(opened, "Enter on the table opens its data");
}

#[ui_kit::gpui::test]
fn ctrl_shift_f10_opens_the_console_of_the_selected_source_with_the_focus(cx: &mut TestAppContext) {
    let (window, panel) = open_tree(
        cx,
        "tree-keys-console",
        vec![source(FIRST, "First"), source(SECOND, "Second")],
    );
    press(cx, window, "down");
    press(cx, window, "ctrl-shift-f10");
    draw(cx, window);
    let directory = panel.read_with(cx, |panel, _| panel.state_dir_for_test());
    let console = database::ensure_console(&directory, &SourceId::new(SECOND))
        .expect("the console file of the second source");
    assert_eq!(
        active_path(cx, window),
        Some(console.clone()),
        "the console of the selected source opens"
    );
    let view = editor_of(cx, window, &console);
    let focus = view.read_with(cx, |view, cx| view.focus_handle(cx));
    let focused = window
        .update(cx, |_, window, _| focus.is_focused(window))
        .unwrap();
    assert!(focused, "the console has the keyboard");
}

#[ui_kit::gpui::test]
fn ctrl_shift_f10_in_the_database_window_starts_no_run_configuration(cx: &mut TestAppContext) {
    let (window, _panel) = open_tree(cx, "tree-keys-run", vec![source(FIRST, "First")]);
    press(cx, window, "ctrl-shift-f10");
    draw(cx, window);
    // A run configuration with no file open reports it as a notification of the Run title.
    let title = window
        .read_with(cx, |workspace, _| {
            workspace
                .last_notification()
                .map(|(title, _)| title.to_string())
        })
        .unwrap();
    assert_ne!(
        title.as_deref(),
        Some("Run"),
        "Ctrl+Shift+F10 in the Database window does not start a run configuration"
    );
}

#[ui_kit::gpui::test]
fn ctrl_c_copies_the_name_of_the_tree_row_when_no_cell_is_selected(cx: &mut TestAppContext) {
    let (window, _panel) = open_tree(cx, "tree-keys-copy-name", vec![source(OWNERS, "PetClinic")]);
    cx.write_to_clipboard(ClipboardItem::new_string("before".to_owned()));
    press(cx, window, "ctrl-c");
    draw(cx, window);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("PetClinic"),
        "Ctrl+C with the tree in focus copies the name of the row the cursor is on"
    );
}

#[ui_kit::gpui::test]
fn ctrl_c_copies_the_selected_cell_until_a_tree_key_takes_the_selection(cx: &mut TestAppContext) {
    let root = sample_project("tree-keys-cell");
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = cx.update(|cx| cx.global::<ActiveDatabase>().0.clone());
    // The window reads the saved sources when it is built; that read lands before the source
    // of the test is put in place.
    cx.run_until_parked();
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(OWNERS, "PetClinic"),
            vec![owners()],
            one_row(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        )
    });
    draw(cx, window);
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    with_window(cx, window, |window, cx| window.focus(&focus, cx));
    panel.update(cx, |panel, cx| {
        panel.run_statement_for_test(SourceId::new(OWNERS), "SELECT ID FROM OWNERS".into(), cx)
    });
    wait_for_signal(cx, "the rows of the statement", |cx| {
        panel.read_with(cx, |panel, _| {
            panel.results_for_test().len() == 1 && !panel.running_for_test()
        })
    });
    panel.update(cx, |panel, _| panel.select_cell_for_test(0, 0));
    assert!(
        tree_focused(cx, window, &panel),
        "the panel keeps the keyboard while a cell is selected"
    );
    cx.write_to_clipboard(ClipboardItem::new_string("before".to_owned()));
    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("1"),
        "a selected cell copies its value, though the panel has the focus"
    );
    // Down is a key of the tree: the cell is no longer the selection, so the next Ctrl+C copies
    // the name of the row the cursor is on.
    press(cx, window, "down");
    cx.write_to_clipboard(ClipboardItem::new_string("before".to_owned()));
    press(cx, window, "ctrl-c");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("PetClinic"),
        "a key of the tree takes the selection from the cell"
    );
}
