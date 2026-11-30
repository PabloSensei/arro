//! T-0521: the row of actions above the text of a SQL console or a `.sql` script, as
//! DataGrip keeps it. Execute runs the statement at the caret, Stop waits for one, the
//! transaction mode, the schema and the history are the state of the Database window, and
//! the tab of a console is named after its source.
//!
//! `cargo test -p panels window_tests_database_action_bar`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, ResultSet, Source, SourceId, Table, TableKind, Value,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel, ScriptedCommand};
use crate::window_tests::{
    click, draw, open_path, open_window, press, sample_project, wait_for_signal,
};
use crate::window_tests_menus::click_menu_row;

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

fn column(name: &str, type_name: &str) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Other,
        nullable: true,
        primary_key: false,
    }
}

fn tables() -> Vec<Table> {
    vec![Table {
        schema: "PUBLIC".into(),
        name: "OWNERS".into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER"), column("NAME", "VARCHAR")],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }]
}

fn rows() -> ResultSet {
    ResultSet {
        columns: vec![column("ID", "INTEGER")],
        rows: vec![vec![Value::Integer(1)]],
        update_count: None,
        truncated: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// Opens the window, shows Database and hands the source a scripted connection.
fn source_shown(
    cx: &mut TestAppContext,
    name: &str,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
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
            tables(),
            rows(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    (window, panel)
}

fn console_of(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> std::path::PathBuf {
    panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console")
}

/// The text of the probe of a control in the last frame.
fn label_of(name: &str) -> String {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(control, _)| control == name)
        .and_then(|(_, probe)| probe.label)
        .map(|label| label.to_string())
        .unwrap_or_default()
}

/// Whether an element is drawn, for a test that does not need its place.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

#[ui_kit::gpui::test]
fn the_console_row_runs_the_statement_at_the_caret(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-bar-console");
    let console = console_of(cx, &panel);
    fs::write(&console, "SELECT ID FROM OWNERS;\nSELECT 2;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);

    for control in [
        "database-sql-execute",
        "database-sql-stop",
        "database-sql-tx",
        "database-sql-history",
        "database-sql-source",
        "database-sql-schema",
    ] {
        assert!(
            shown(cx, window, control),
            "the row over the console draws {control}"
        );
    }
    assert_eq!(
        label_of("database-sql-source"),
        "PetClinic",
        "the row names the source of the console"
    );
    assert_eq!(label_of("database-sql-tx"), "Tx: Auto");
    assert_eq!(label_of("database-sql-schema"), "PUBLIC");

    press(cx, window, "ctrl-home");
    click(cx, window, "database-sql-execute");
    wait_for_signal(cx, "the result of the statement at the caret", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert_eq!(queries.len(), 1, "one statement ran: {queries:?}");
    assert!(
        queries[0].0.contains("SELECT ID FROM OWNERS"),
        "the statement under the caret ran: {queries:?}"
    );
}

#[ui_kit::gpui::test]
fn the_script_row_picks_the_source_it_runs_against(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-bar-script");
    let root = window
        .read_with(cx, |workspace, _| workspace.root().to_path_buf())
        .unwrap();
    let script = root.join("scripts").join("report.sql");
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::write(&script, "SELECT ID FROM OWNERS;\n").unwrap();
    open_path(cx, window, &script);
    draw(cx, window);

    for control in [
        "database-sql-execute",
        "database-sql-tx",
        "database-sql-history",
        "database-sql-source",
    ] {
        assert!(
            shown(cx, window, control),
            "the row over the script draws {control}"
        );
    }
    assert_eq!(label_of("database-sql-source"), "No data source");

    click(cx, window, "database-sql-source");
    draw(cx, window);
    click_menu_row(cx, window, "PetClinic");
    draw(cx, window);
    assert_eq!(
        label_of("database-sql-source"),
        "PetClinic",
        "the row keeps the source picked for the script"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.file_source(&script)),
        Some(SourceId::new(SOURCE))
    );

    click(cx, window, "database-sql-execute");
    wait_for_signal(cx, "the result of the script statement", |cx| {
        panel.read_with(cx, |panel, _| !panel.results_for_test().is_empty())
    });
    let queries = panel.read_with(cx, |panel, _| panel.queries_for_test());
    assert!(
        queries[0].0.contains("SELECT ID FROM OWNERS"),
        "the statement of the script ran: {queries:?}"
    );
}

#[ui_kit::gpui::test]
fn the_transaction_mode_is_one_state_for_the_row_and_the_window(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-bar-tx");
    let console = console_of(cx, &panel);
    fs::write(&console, "SELECT 1;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);

    click(cx, window, "database-sql-tx");
    draw(cx, window);
    click_menu_row(cx, window, "Manual");
    draw(cx, window);

    assert!(
        panel.read_with(cx, |panel, _| panel.console_manual(&SourceId::new(SOURCE))),
        "the console of the source waits for Commit"
    );
    assert_eq!(label_of("database-sql-tx"), "Tx: Manual");
    assert!(shown(cx, window, "database-sql-commit"));
    assert!(shown(cx, window, "database-sql-rollback"));
    assert!(
        shown(cx, window, "database-console-manual"),
        "the Database window shows the same mode"
    );
    assert!(
        shown(cx, window, "database-console-commit"),
        "the Database window offers Commit as well"
    );

    // The other direction: a press of Auto-commit in the Database window reaches the row.
    click(cx, window, "database-console-auto-commit");
    draw(cx, window);
    assert!(
        !panel.read_with(cx, |panel, _| panel.console_manual(&SourceId::new(SOURCE))),
        "the console of the source commits each statement again"
    );
    assert_eq!(label_of("database-sql-tx"), "Tx: Auto");
    assert!(!shown(cx, window, "database-sql-commit"));
    assert!(!shown(cx, window, "database-sql-rollback"));
}

#[ui_kit::gpui::test]
fn the_stop_of_the_row_waits_for_a_statement(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-bar-stop");
    let console = console_of(cx, &panel);
    fs::write(&console, "SELECT * FROM OWNERS;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    assert!(shown(cx, window, "database-sql-stop"));

    // No statement runs: the grey Stop does nothing.
    click(cx, window, "database-sql-stop");
    assert!(
        panel
            .read_with(cx, |panel, _| panel.queries_for_test())
            .is_empty(),
        "a press on the grey Stop sends no statement"
    );
    assert!(
        !panel
            .read_with(cx, |panel, _| panel.scripted_commands_for_test())
            .contains(&ScriptedCommand::Cancel),
        "a press on the grey Stop asks the driver for nothing"
    );

    panel.update(cx, |panel, _| panel.scripted_hangs_for_test(true));
    click(cx, window, "database-sql-execute");
    wait_for_signal(cx, "the running statement", |cx| {
        panel.read_with(cx, |panel, _| panel.running_for_test())
    });
    draw(cx, window);
    assert!(shown(cx, window, "database-sql-stop"));

    click(cx, window, "database-sql-stop");
    wait_for_signal(cx, "the stopped statement", |cx| {
        !panel.read_with(cx, |panel, _| panel.running_for_test())
    });
    assert!(
        panel
            .read_with(cx, |panel, _| panel.scripted_commands_for_test())
            .contains(&ScriptedCommand::Cancel),
        "the row asks the driver to stop the statement"
    );
}

#[ui_kit::gpui::test]
fn the_tab_of_a_console_is_named_after_its_source(cx: &mut TestAppContext) {
    let (window, panel) = source_shown(cx, "sql-bar-tab");
    let console = console_of(cx, &panel);
    fs::write(&console, "SELECT 1;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);

    let titles: Vec<String> = window
        .read_with(cx, |workspace, _| workspace.tab_titles())
        .unwrap()
        .into_iter()
        .flatten()
        .collect();
    assert!(
        titles.iter().any(|title| title == "PetClinic"),
        "the tab of the console is named after its source: {titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title == "console.sql"),
        "the tab does not show the name of the file in the state folder: {titles:?}"
    );
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.tab_icon(&console))
            .unwrap(),
        Some("toolwindows/database"),
        "the tab of a console carries the icon of a database"
    );
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.status_path_labels())
            .unwrap(),
        ["Scratches and Consoles", "PetClinic"],
        "the path below names the console as its tab does"
    );
}

#[ui_kit::gpui::test]
fn a_file_that_is_not_sql_has_no_row(cx: &mut TestAppContext) {
    let (window, _panel) = source_shown(cx, "sql-bar-plain");
    let root = window
        .read_with(cx, |workspace, _| workspace.root().to_path_buf())
        .unwrap();
    let plain = root.join("notes.txt");
    fs::write(&plain, "SELECT 1;\n").unwrap();
    open_path(cx, window, &plain);
    draw(cx, window);

    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        visual.debug_bounds("database-sql-file-bar").is_none(),
        "a text file has no row of actions"
    );
}

#[ui_kit::gpui::test]
fn execute_over_a_source_not_connected_yet_starts_it_and_shows_the_database_window(
    cx: &mut TestAppContext,
) {
    let root = sample_project("sql-bar-not-connected");
    let window = open_window(cx, root);
    draw(cx, window);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| panel.sources_for_test(vec![source()], cx));
    let console = console_of(cx, &panel);
    fs::create_dir_all(console.parent().unwrap()).unwrap();
    fs::write(&console, "SELECT 1;\n").unwrap();
    open_path(cx, window, &console);
    draw(cx, window);
    assert!(
        !window
            .read_with(cx, |workspace, _| workspace.tool_open(DATABASE_TOOL))
            .unwrap(),
        "the Database window starts closed"
    );

    click(cx, window, "database-sql-execute");
    draw(cx, window);
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.tool_open(DATABASE_TOOL))
            .unwrap(),
        "Execute works before the source is connected, as Ctrl+Enter does, and opens the \
         Database window for the result"
    );
}
