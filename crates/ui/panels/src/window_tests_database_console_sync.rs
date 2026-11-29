//! T-0492: the Database window without a window, for the faults of the manual check of
//! 2026-11-28: Submit by the pointer while the console of the source is open, the default
//! schema and the tree of the schemas, the schema read again after a statement that changes
//! it, and a run of the console that replaces its unpinned result tab.
//!
//! `cargo test -p panels window_tests_database_console_sync`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use database::{Column, ColumnKind, ResultSet, SourceId, Table, TableKind};
use ui_kit::ScriptSpots;
use ui_kit::gpui;
use ui_kit::gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, WindowHandle, point,
};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_data::DatabaseDataView;
use crate::database_panel::{DatabasePanel, ScriptedCommand, ScriptedReply};
use crate::window_tests::{
    bounds_of, click, draw, editor_of, open_path, open_window, press, sample_project, type_text,
    wait_for_signal, with_window,
};
use crate::window_tests_database_data::{
    count, data_tab, owners, page, source, table, wait_for_rows,
};

fn source_id() -> SourceId {
    SourceId::new("owners")
}

/// The answer of an UPDATE that changed one row.
fn updated() -> ScriptedReply {
    ScriptedReply {
        result: ResultSet {
            update_count: Some(1),
            ..ResultSet::default()
        },
        error: None,
    }
}

fn column(name: &str, type_name: &str) -> Column {
    Column {
        name: name.into(),
        type_name: type_name.into(),
        kind: ColumnKind::Text,
        nullable: true,
        primary_key: false,
    }
}

/// A table of a schema, with two columns.
fn named(schema: &str, name: &str) -> Table {
    Table {
        schema: schema.into(),
        name: name.into(),
        kind: TableKind::Table,
        columns: vec![column("ID", "INTEGER"), column("NAME", "VARCHAR")],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        partial: false,
    }
}

/// Opens the window, shows Database and gives the source a scripted connection with the
/// tables of the test.
fn shown_with_tables(
    cx: &mut TestAppContext,
    name: &str,
    tables: Vec<Table>,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let window = open_window(cx, sample_project(name));
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = cx.update(|cx| {
        cx.global::<crate::database_panel::ActiveDatabase>()
            .0
            .clone()
    });
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source(),
            tables,
            ResultSet::default(),
            None,
            Arc::new(AtomicBool::new(false)),
            cx,
        );
    });
    draw(cx, window);
    (window, panel)
}

/// Two presses of the left button on `selector`, the second one with two clicks, as a
/// double click of the pointer sends them.
fn double_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for clicks in 1..=2 {
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: clicks,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: clicks,
        });
    }
    cx.run_until_parked();
    draw(cx, window);
}

/// The pointer moves in steps from `from` to `to`, and each step hovers what it passes.
fn travel(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for step in 1..=10 {
        let t = step as f32 / 10.;
        let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        visual.simulate_mouse_move(at, None, Modifiers::default());
    }
    cx.run_until_parked();
    draw(cx, window);
}

/// A press and a release of the left button at `at`.
fn press_at(cx: &mut TestAppContext, window: WindowHandle<Workspace>, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

/// The data tab of the table, with the console of its source open in a tab. Bob's name is
/// edited by a double click, a new text and Enter, and nothing is submitted yet.
fn edited_with_console_open(
    cx: &mut TestAppContext,
    name: &str,
    console_runs: bool,
) -> (
    WindowHandle<Workspace>,
    gpui::Entity<DatabasePanel>,
    gpui::Entity<DatabaseDataView>,
) {
    let (window, panel) = data_tab(
        cx,
        name,
        table(),
        vec![
            page(owners()),
            count(2),
            updated(),
            page(owners()),
            count(2),
        ],
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);

    // The console of the source is open in a tab, and the data tab comes back to the front.
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&source_id()))
        .expect("the source has a console");
    fs::write(&console, "SELECT * FROM OWNERS;\n").unwrap();
    open_path(cx, window, &console);
    if console_runs {
        press(cx, window, "ctrl-enter");
    }
    with_window(cx, window, |window, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_data(source_id(), table(), window, cx)
        });
    });
    draw(cx, window);

    double_click(cx, window, "database-data-cell-1-1");
    press(cx, window, "ctrl-a");
    type_text(cx, window, "Bob Lee");
    press(cx, window, "enter");
    draw(cx, window);
    assert!(
        view.read_with(cx, |view, _| view.model_for_test().is_dirty()),
        "the edit waits for Submit"
    );
    (window, panel, view)
}

/// Whether a Submit went out as its transaction: auto-commit turned off, then the commit.
fn committed(cx: &TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> bool {
    let commands = panel.read_with(cx, |panel, _| panel.scripted_commands_for_test());
    let off = commands
        .iter()
        .position(|command| matches!(command, ScriptedCommand::AutoCommit(false)));
    let commit = commands
        .iter()
        .position(|command| matches!(command, ScriptedCommand::Commit));
    matches!((off, commit), (Some(off), Some(commit)) if off < commit)
}

#[ui_kit::gpui::test]
fn submit_by_mouse_saves_the_row_while_the_console_is_open(cx: &mut TestAppContext) {
    let (window, panel, view) =
        edited_with_console_open(cx, "database-console-submit-mouse", false);

    click(cx, window, "database-data-submit");
    wait_for_signal(cx, "the commit of the table", |cx| committed(cx, &panel));
    wait_for_signal(cx, "the page after the commit", |cx| {
        view.read_with(cx, |view, _| {
            !view.model_for_test().is_dirty() && view.total_for_test().is_some()
        })
    });
}

#[ui_kit::gpui::test]
fn submit_by_mouse_saves_the_row_after_a_statement_of_the_console_ran(cx: &mut TestAppContext) {
    let (window, panel, _) = edited_with_console_open(cx, "database-console-submit-ran", true);

    click(cx, window, "database-data-submit");
    wait_for_signal(cx, "the commit of the table", |cx| committed(cx, &panel));
}

#[ui_kit::gpui::test]
fn submit_after_the_pointer_crossed_the_toolbar_saves_the_row(cx: &mut TestAppContext) {
    let (window, panel, _) = edited_with_console_open(cx, "database-console-submit-toolbar", false);
    let add = bounds_of(cx, window, "database-data-add").center();
    let delete = bounds_of(cx, window, "database-data-delete").center();
    let submit = bounds_of(cx, window, "database-data-submit").center();
    travel(cx, window, add, delete);
    travel(cx, window, delete, submit);
    press_at(cx, window, submit);
    let tooltips = ui_kit::shown_tooltips();
    assert!(
        committed(cx, &panel),
        "Submit after the toolbar is taken; tooltips {tooltips:?}"
    );
}

#[ui_kit::gpui::test]
fn submit_after_the_pointer_crossed_the_grid_saves_the_row(cx: &mut TestAppContext) {
    let (window, panel, _) = edited_with_console_open(cx, "database-console-submit-grid", false);
    let cell = bounds_of(cx, window, "database-data-cell-1-1").center();
    let above = bounds_of(cx, window, "database-data-cell-0-1").center();
    let submit = bounds_of(cx, window, "database-data-submit").center();
    travel(cx, window, cell, above);
    travel(cx, window, above, submit);
    press_at(cx, window, submit);
    let tooltips = ui_kit::shown_tooltips();
    assert!(
        committed(cx, &panel),
        "Submit after the grid is taken; tooltips {tooltips:?}"
    );
}

#[ui_kit::gpui::test]
fn the_default_schema_is_the_users_one_and_each_schema_is_one_group(cx: &mut TestAppContext) {
    // The driver lists the product schema, then the user's, then the product schema again.
    let (_, panel) = shown_with_tables(
        cx,
        "database-schema-default",
        vec![
            named("INFORMATION_SCHEMA", "CONSTANTS"),
            named("PUBLIC", "PETS"),
            named("INFORMATION_SCHEMA", "USERS"),
        ],
    );
    let default = panel.read_with(cx, |panel, _| panel.default_schema_for_test(&source_id()));
    assert_eq!(default.as_deref(), Some("PUBLIC"));
    let tree = panel.read_with(cx, |panel, _| panel.tree_for_test(&source_id()));
    assert_eq!(
        tree,
        vec![
            ("PUBLIC".to_owned(), vec!["PETS".to_owned()]),
            (
                "INFORMATION_SCHEMA".to_owned(),
                vec!["CONSTANTS".to_owned(), "USERS".to_owned()]
            ),
        ]
    );
}

#[ui_kit::gpui::test]
fn a_statement_that_creates_a_table_reads_the_schema_again(cx: &mut TestAppContext) {
    let (window, panel) =
        shown_with_tables(cx, "database-schema-ddl", vec![named("PUBLIC", "OWNERS")]);
    // The schema the connection answers once the table exists.
    panel.update(cx, |panel, _| {
        panel.scripted_schema_for_test(vec![named("PUBLIC", "OWNERS"), named("PUBLIC", "PETS")])
    });
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&source_id()))
        .expect("the source has a console");
    // The caret starts on the statement that creates the table; the other two read it.
    let text = "CREATE TABLE PETS(id int primary key, name varchar(40));
SELECT * FROM NOPE;
SELECT * FROM PETS;
";
    fs::write(&console, text).unwrap();
    open_path(cx, window, &console);
    press(cx, window, "ctrl-enter");

    wait_for_signal(cx, "the table of the statement in the tree", |cx| {
        panel
            .read_with(cx, |panel, _| panel.tree_for_test(&source_id()))
            .iter()
            .any(|(schema, names)| schema == "PUBLIC" && names.iter().any(|name| name == "PETS"))
    });

    // Without a Refresh the console knows PETS: NOPE stays marked, PETS is not marked.
    let nope = text.find("NOPE").expect("the text names NOPE");
    let pets = text.rfind("PETS").expect("the text names PETS");
    let view = editor_of(cx, window, &console);
    wait_for_signal(cx, "NOPE marked and PETS not marked", |cx| {
        let marks = view.read_with(cx, |view, _| view.diagnostic_marks());
        marks
            .iter()
            .any(|(_, range)| range.start == nope && range.end == nope + 4)
            && !marks
                .iter()
                .any(|(_, range)| range.start == pets && range.end == pets + 4)
    });
}

#[ui_kit::gpui::test]
fn a_run_of_the_console_replaces_its_result_tab_unless_the_tab_is_pinned(cx: &mut TestAppContext) {
    let (window, panel) = shown_with_tables(
        cx,
        "database-console-tabs-run",
        vec![named("PUBLIC", "OWNERS")],
    );
    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&source_id()))
        .expect("the source has a console");
    fs::write(&console, "SELECT 1;\n").unwrap();
    open_path(cx, window, &console);

    press(cx, window, "ctrl-enter");
    press(cx, window, "ctrl-enter");
    let tabs = panel.read_with(cx, |panel, _| panel.results_for_test().len());
    assert_eq!(tabs, 1, "the second run replaces the first tab");

    click(cx, window, "database-result-pin-0");
    press(cx, window, "ctrl-enter");
    let tabs = panel.read_with(cx, |panel, _| panel.results_for_test().len());
    assert_eq!(tabs, 2, "a run next to a pinned tab opens a tab of its own");
}

#[ui_kit::gpui::test]
fn the_submit_button_is_a_spot_for_a_script(cx: &mut TestAppContext) {
    // A scripted run records the spots of its elements; the window draws the button with one
    // only when the table of spots exists before the button is drawn.
    cx.update(|cx| {
        cx.default_global::<ScriptSpots>();
    });
    let (window, _, _) = edited_with_console_open(cx, "database-console-submit-spot", false);
    let spot = cx
        .read(|cx| {
            cx.try_global::<ScriptSpots>()
                .and_then(|spots| spots.find("database-data-submit"))
        })
        .expect("the Submit button has a spot");
    let button = bounds_of(cx, window, "database-data-submit");
    assert!(
        (f32::from(spot.center().x) - f32::from(button.center().x)).abs() < 1.
            && (f32::from(spot.center().y) - f32::from(button.center().y)).abs() < 1.,
        "the spot is where the button is: {spot:?} against {button:?}"
    );
}
