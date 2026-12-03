//! T-0545: the Database window after the manual check with a file H2. The schema the driver
//! names (`getSchema()`) is the one a source opens to, even when the tree lists no table of
//! it; a refused connection leaves no `Reading the schema…` line under its source; the
//! password dialog gives the focus back to the tree; a run closes the completion list of the
//! console; the data tab names its source, schema and table in the status bar; and the
//! console saved by the IDE shows no unsaved mark.
//!
//! No test reaches a database: the helper is the stand-in of the project, which stops before
//! it starts, and the answers of a helper arrive directly from the test.
//!
//! `cargo test -p panels window_tests_database_polish_t0545`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{
    Column, ColumnKind, DriverKind, Event, ResultSet, Source, SourceId, Table, TableKind,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, DatabasePanel};
use crate::window_tests::{
    active_path, click, draw, editor_of, open_path, open_window, press, sample_project, type_text,
    wait_for_signal, with_window,
};
use crate::window_tests_database_connect::project_with_h2;
use crate::window_tests_database_sources::open;

const SOURCE: &str = "owners";

/// The source of the tests with the user the password dialog asks about.
fn source(user: &str) -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "PetClinic".into(),
        kind: DriverKind::H2,
        url: "mem:petclinic".into(),
        user: user.into(),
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

/// `schema.NAME` with an id: a table of the schema the test names.
fn table(schema: &str, name: &str) -> Table {
    Table {
        schema: schema.into(),
        name: name.into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER", true)],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// `PUBLIC.OWNERS` with an id and a name.
fn owners() -> Table {
    Table {
        columns: vec![
            column("ID", "INTEGER", true),
            column("NAME", "VARCHAR(40)", false),
        ],
        ..table("PUBLIC", "OWNERS")
    }
}

/// One row that holds 1: the answer of a scripted connection to a query.
fn one_row() -> ResultSet {
    ResultSet {
        columns: vec![column("ID", "INTEGER", true)],
        rows: vec![vec![database::Value::Integer(1)]],
        update_count: None,
        truncated: false,
    }
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

fn entries(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<String> {
    panel
        .read_with(cx, |panel, _| panel.tree_entries_for_test())
        .into_iter()
        .map(|entry| entry.id)
        .collect()
}

/// Whether the element with a debug selector is on the screen, as the frame drawn now shows it.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.debug_bounds(selector).is_some()
}

/// Whether the tree of the panel has the keyboard.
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
fn the_schema_the_driver_names_is_the_default_even_when_the_tree_lacks_it(cx: &mut TestAppContext) {
    let (window, panel) = open(
        cx,
        "database-t0545-schema",
        project_with_h2("database-t0545-schema"),
        vec![source("")],
    );
    // A new H2 database has no table of its own: the tree lists the system schema only.
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(""),
            vec![table("INFORMATION_SCHEMA", "SETTINGS")],
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| {
            panel.default_schema_for_test(&SourceId::new(SOURCE))
        }),
        None,
        "a system schema is never the default"
    );

    // The driver names the schema the connection opens to, `Connection.getSchema()`.
    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::SchemaDone {
                id: 0,
                truncated: false,
                partial: false,
                current_schema: Some("PUBLIC".into()),
            },
            cx,
        );
    });
    draw(cx, window);
    assert_eq!(
        panel.read_with(cx, |panel, _| {
            panel.default_schema_for_test(&SourceId::new(SOURCE))
        }),
        Some("PUBLIC".to_owned()),
        "the schema the driver names is the one the console opens to"
    );
}

#[ui_kit::gpui::test]
fn a_refused_connection_takes_the_reading_of_the_schema_away(cx: &mut TestAppContext) {
    let (window, panel) = open(
        cx,
        "database-t0545-refused",
        project_with_h2("database-t0545-refused"),
        vec![source("")],
    );
    // Right opens the source, which reads its schema from the helper.
    press(cx, window, "right");
    draw(cx, window);
    let id = panel.update(cx, |panel, _| {
        panel.attempt_for_test(&SourceId::new(SOURCE))
    });
    draw(cx, window);
    assert!(
        entries(cx, &panel)
            .iter()
            .any(|id| id == "database-reading-owners"),
        "the open source shows its reading"
    );

    panel.update(cx, |panel, cx| {
        panel.answer_for_test(
            SourceId::new(SOURCE),
            Event::Error {
                id,
                sql_state: None,
                code: None,
                message: "Wrong user name or password".into(),
                cancelled: false,
            },
            cx,
        );
    });
    draw(cx, window);
    assert!(
        !entries(cx, &panel)
            .iter()
            .any(|id| id == "database-reading-owners"),
        "the refused connection leaves no reading behind"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.last_error()),
        Some("The connection failed: Wrong user name or password".to_owned())
    );
}

#[ui_kit::gpui::test]
fn the_password_dialog_gives_the_focus_back_to_the_tree(cx: &mut TestAppContext) {
    let (window, panel) = open(
        cx,
        "database-t0545-focus",
        project_with_h2("database-t0545-focus"),
        vec![source("sa")],
    );
    click(cx, window, "database-source-owners-chevron");
    wait_for_signal(cx, "the password dialog", |cx| {
        shown(cx, window, "database-password-field")
    });
    click(cx, window, "database-password-cancel");
    wait_for_signal(cx, "the dialog to close", |cx| {
        !shown(cx, window, "database-password-field")
    });
    assert!(
        tree_focused(cx, window, &panel),
        "the focus returns to the tree the dialog was asked from"
    );

    // The key of the tree reaches the tree, not the Run action of the editor.
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    press(cx, window, "ctrl-shift-f10");
    wait_for_signal(cx, "the console of the source", |cx| {
        active_path(cx, window) == Some(console.clone())
    });
}

#[ui_kit::gpui::test]
fn a_run_closes_the_completion_list_of_the_console(cx: &mut TestAppContext) {
    let root = sample_project("database-t0545-completion");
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
            source(""),
            vec![owners()],
            one_row(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    fs::write(&console, "").expect("the console of the test is empty");
    open_path(cx, window, &console);
    let view = editor_of(cx, window, &console);

    // The first letter opens the list of keywords the language offers.
    type_text(cx, window, "S");
    wait_for_signal(cx, "the completion list of the console", |cx| {
        view.read_with(cx, |view, _| view.completion_rows().is_some())
    });

    press(cx, window, "ctrl-enter");
    draw(cx, window);
    assert!(
        view.read_with(cx, |view, _| view.completion_rows().is_none()),
        "running the statement closes the list that stood over the result"
    );
    wait_for_signal(cx, "the rows of the statement", |cx| {
        panel.read_with(cx, |panel, _| panel.result().is_some())
    });
}

#[ui_kit::gpui::test]
fn the_data_tab_names_its_source_schema_and_table_in_the_status_bar(cx: &mut TestAppContext) {
    let window = open_window(cx, sample_project("database-t0545-data"));
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(""),
            vec![owners()],
            one_row(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    with_window(cx, window, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_data(SourceId::new(SOURCE), owners(), window, cx)
        });
    });
    draw(cx, window);

    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.status_path_labels())
            .unwrap(),
        ["PetClinic", "PUBLIC", "OWNERS"],
        "the status path names the source, the schema and the table"
    );
}

#[ui_kit::gpui::test]
fn the_console_saved_by_the_ide_shows_no_unsaved_mark(cx: &mut TestAppContext) {
    let window = open_window(cx, sample_project("database-t0545-console-mark"));
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(""),
            vec![owners()],
            one_row(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    fs::write(&console, "").expect("the console of the test is empty");
    open_path(cx, window, &console);
    type_text(cx, window, "select 1");
    draw(cx, window);

    let status = window
        .read_with(cx, |workspace, cx| workspace.editor_status(cx))
        .unwrap()
        .expect("the console is the active tab");
    assert!(
        status.dirty,
        "the console holds text the disk has not: the test would pass without the rule"
    );
    let dirty = window
        .read_with(cx, |workspace, cx| workspace.tab_dirty_on_screen(cx))
        .unwrap();
    assert_eq!(
        dirty,
        vec![vec![false]],
        "a console the IDE saves itself carries no unsaved mark"
    );
}
