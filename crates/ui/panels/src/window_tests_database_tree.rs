//! T-0498: the tree of the Database window, as IntelliJ IDEA's Database Explorer shows it. The
//! source is the root, the schema, the group of tables, the table, the columns with their
//! types hang below it; the system schemas are hidden until the options menu lists them; the
//! rows have one height; Collapse All folds the whole tree.
//!
//! `cargo test -p panels window_tests_database_tree`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, DriverKind, Source, SourceId, Table, TableKind};
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::database_tree::Entry;
use crate::window_tests::{
    bounds_of, click, draw, open_window, press, sample_project, type_text, wait_for_signal,
};

const SOURCE: &str = "owners";

fn source() -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::H2,
        url: "mem:petclinic".into(),
        user: "sa".into(),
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

/// A table of the system schema, which the tree hides at first.
fn system_table() -> Table {
    Table {
        schema: "INFORMATION_SCHEMA".into(),
        name: "TABLES".into(),
        ..owners()
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window with the Database tool, and gives the panel a scripted source with the
/// tables.
fn source_with(
    cx: &mut TestAppContext,
    name: &str,
    tables: Vec<Table>,
) -> (gpui::WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            tables,
            database::ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    wait_for_signal(cx, "the tables of the source", |cx| {
        panel.read_with(cx, |panel, _| {
            !panel.tables(&SourceId::new(SOURCE)).is_empty()
        })
    });
    draw(cx, window);
    // A source starts closed, as in the IDE: its chevron opens it.
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    (window, panel)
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

#[ui_kit::gpui::test]
fn the_tree_hangs_the_schema_tables_and_columns_below_the_source(cx: &mut TestAppContext) {
    let (window, panel) = source_with(cx, "database-tree-levels", vec![owners()]);

    let rows = entries(cx, &panel);
    let source_row = find(&rows, "database-source-owners");
    assert_eq!(source_row.depth, 0);
    assert_eq!(source_row.label, "PetClinic");
    assert_eq!(source_row.icon, "databases/h2");
    assert_eq!(source_row.hint.as_deref(), Some("1"));

    let schema = find(&rows, "database-schema-PUBLIC");
    assert_eq!(schema.depth, 1);
    assert_eq!(schema.icon, "databases/schema");

    let group = find(&rows, "database-group-PUBLIC-tables");
    assert_eq!(group.depth, 2);
    assert_eq!(group.label, "tables");
    assert_eq!(group.hint.as_deref(), Some("1"));
    assert_eq!(group.icon, "nodes/folder");

    let table = find(&rows, "database-table-OWNERS");
    assert_eq!(table.depth, 3);
    assert_eq!(table.icon, "databases/table");
    assert!(!table.open, "a table starts closed");
    assert!(
        !rows.iter().any(|row| row.label == "ID"),
        "the columns of a closed table are not listed"
    );

    // A click on the table opens it: its columns come with their types.
    click(cx, window, "database-table-OWNERS");
    let rows = entries(cx, &panel);
    let parts = find(&rows, "database-part-OWNERS-columns");
    assert_eq!(parts.depth, 4);
    assert_eq!(parts.hint.as_deref(), Some("2"));
    let id = find(&rows, "database-column-OWNERS-ID");
    assert_eq!(id.depth, 5);
    assert_eq!(id.hint.as_deref(), Some("INTEGER"));
    assert_eq!(id.icon, "databases/primaryKey");
    let name = find(&rows, "database-column-OWNERS-NAME");
    assert_eq!(name.hint.as_deref(), Some("VARCHAR(40)"));
    assert_eq!(name.icon, "databases/column");
}

#[ui_kit::gpui::test]
fn the_rows_of_the_tree_have_one_height(cx: &mut TestAppContext) {
    let (window, panel) = source_with(cx, "database-tree-heights", vec![owners()]);
    click(cx, window, "database-table-OWNERS");
    draw(cx, window);
    wait_for_signal(cx, "the open table", |cx| {
        entries(cx, &panel).iter().any(|row| row.label == "NAME")
    });
    draw(cx, window);

    let heights: Vec<f32> = [
        "database-source-owners",
        "database-schema-PUBLIC",
        "database-group-PUBLIC-tables",
        "database-table-OWNERS",
        "database-part-OWNERS-columns",
        "database-column-OWNERS-ID",
        "database-column-OWNERS-NAME",
    ]
    .into_iter()
    .map(|selector| f32::from(bounds_of(cx, window, selector).size.height))
    .collect();
    let first = heights[0];
    assert!(first > 0.0);
    assert!(
        heights.iter().all(|height| (height - first).abs() < 0.5),
        "the rows differ in height: {heights:?}"
    );
}

#[ui_kit::gpui::test]
fn the_system_schemas_are_hidden_until_the_menu_lists_them(cx: &mut TestAppContext) {
    let (window, panel) = source_with(cx, "database-tree-system", vec![owners(), system_table()]);

    let rows = entries(cx, &panel);
    assert!(
        !rows
            .iter()
            .any(|row| row.id == "database-schema-INFORMATION_SCHEMA"),
        "the system schema is listed by default"
    );
    let source_row = find(&rows, "database-source-owners");
    assert_eq!(source_row.hint.as_deref(), Some("1 of 2"));

    panel.update(cx, |panel, cx| panel.toggle_system_schemas(cx));
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        rows.iter()
            .any(|row| row.id == "database-schema-INFORMATION_SCHEMA"),
        "the system schema is not listed after the toggle"
    );
    assert_eq!(
        find(&rows, "database-source-owners").hint.as_deref(),
        Some("2")
    );
}

#[ui_kit::gpui::test]
fn collapse_all_folds_the_tree_and_a_click_on_the_source_opens_it(cx: &mut TestAppContext) {
    let (window, panel) = source_with(cx, "database-tree-collapse", vec![owners()]);
    assert!(
        entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-OWNERS")
    );

    click(cx, window, "database-collapse-all");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert_eq!(rows.len(), 1, "only the source is left: {rows:#?}");
    assert!(!rows[0].open);

    // The chevron opens the source; its schema stays folded, as Collapse All left it. A click
    // on the name only selects the source.
    click(cx, window, "database-source-owners-chevron");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        rows.iter().any(|row| row.id == "database-schema-PUBLIC"),
        "the chevron does not open the source: {rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.id == "database-table-OWNERS"),
        "the schema opened with its source: {rows:#?}"
    );

    // The schema opens, and its group of tables stays folded until the group is clicked.
    click(cx, window, "database-schema-PUBLIC");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(
        rows.iter()
            .any(|row| row.id == "database-group-PUBLIC-tables"),
        "the schema does not open by a click: {rows:#?}"
    );
    assert!(!rows.iter().any(|row| row.id == "database-table-OWNERS"));

    click(cx, window, "database-group-PUBLIC-tables");
    draw(cx, window);
    assert!(
        entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-OWNERS"),
        "the group does not open by a click"
    );
}

#[ui_kit::gpui::test]
fn a_view_is_listed_in_the_views_of_its_schema(cx: &mut TestAppContext) {
    let view = Table {
        name: "OPEN_OWNERS".into(),
        kind: TableKind::View,
        ..owners()
    };
    let (_window, panel) = source_with(cx, "database-tree-views", vec![owners(), view]);

    let rows = entries(cx, &panel);
    let views = find(&rows, "database-group-PUBLIC-views");
    assert_eq!(views.label, "views");
    assert_eq!(views.hint.as_deref(), Some("1"));
    assert_eq!(
        find(&rows, "database-table-OPEN_OWNERS").icon,
        "databases/view"
    );
}

#[ui_kit::gpui::test]
fn the_filter_lists_the_tables_whose_names_contain_its_text(cx: &mut TestAppContext) {
    let vets = Table {
        name: "VETS".into(),
        ..owners()
    };
    let (window, panel) = source_with(cx, "database-tree-filter", vec![owners(), vets]);
    assert!(
        entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-VETS")
    );

    click(cx, window, "database-filter");
    draw(cx, window);
    type_text(cx, window, "own");
    draw(cx, window);
    let rows = entries(cx, &panel);
    assert!(rows.iter().any(|row| row.id == "database-table-OWNERS"));
    assert!(
        !rows.iter().any(|row| row.id == "database-table-VETS"),
        "a table that does not match is still listed: {rows:#?}"
    );

    // Escape closes the field, and the tree lists every table again.
    press(cx, window, "escape");
    draw(cx, window);
    assert!(
        !panel.read_with(cx, |panel, _| panel.tree_filter_open_for_test()),
        "escape did not close the filter field"
    );
    assert!(
        entries(cx, &panel)
            .iter()
            .any(|row| row.id == "database-table-VETS"),
        "the closed filter still hides the tables"
    );
}
