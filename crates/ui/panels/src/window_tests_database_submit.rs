//! T-0498: Submit with the mouse. A click saves the text of a cell that is still being
//! edited, a statement that the helper stopped rolls the transaction back, and a
//! transaction that has lost its answer says why at the next click.
//!
//! `cargo test -p panels window_tests_database_submit`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use database::ResultSet;
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::database_panel::{
    DataEvent, DataRequest, DatabasePanel, ScriptedCommand, ScriptedReply,
};
use crate::window_tests::{click, press, type_text, wait_for_signal};
use crate::window_tests_database_data::{
    count, data_tab, owners, page, table, update, wait_for_rows,
};

/// A statement that the helper answers with an error.
fn failing() -> ScriptedReply {
    ScriptedReply {
        result: ResultSet::default(),
        error: Some("Constraint violated; nothing was changed".to_owned()),
    }
}

/// The replies of a table with one row to save: the page, its count, the update of the save,
/// and the page and count that the table reads after the commit.
fn replies_for_one_save(first: ScriptedReply) -> Vec<ScriptedReply> {
    vec![page(owners()), count(2), first, page(owners()), count(2)]
}

/// Whether the connection has received a command that `check` accepts.
fn received(
    cx: &mut TestAppContext,
    panel: &gpui::Entity<DatabasePanel>,
    check: impl Fn(&ScriptedCommand) -> bool,
) -> bool {
    panel.read_with(cx, |panel, _| {
        panel.scripted_commands_for_test().iter().any(check)
    })
}

/// The statements the connection has received, in order.
fn statements(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<String> {
    panel
        .read_with(cx, |panel, _| panel.scripted_commands_for_test())
        .into_iter()
        .filter_map(|command| match command {
            ScriptedCommand::Query { sql, .. } => Some(sql),
            _ => None,
        })
        .collect()
}

fn is_commit(command: &ScriptedCommand) -> bool {
    matches!(command, ScriptedCommand::Commit)
}

fn is_rollback(command: &ScriptedCommand) -> bool {
    matches!(command, ScriptedCommand::Rollback)
}

/// Opens row 0 of the table at its name and types a new text after the old one.
fn type_new_name(
    cx: &mut TestAppContext,
    window: ui_kit::gpui::WindowHandle<workspace::Workspace>,
) {
    press(cx, window, "down");
    press(cx, window, "right");
    press(cx, window, "enter");
    type_text(cx, window, " Lee");
}

#[ui_kit::gpui::test]
fn a_click_on_submit_saves_the_text_of_the_open_editor(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-submit-editor",
        table(),
        replies_for_one_save(update()),
    );
    wait_for_rows(cx, &panel, &table(), 2);

    // The editor is still open: the name is typed, Enter is not pressed.
    type_new_name(cx, window);
    click(cx, window, "database-data-submit");

    wait_for_signal(cx, "the commit of the transaction", |cx| {
        received(cx, &panel, is_commit)
    });
    let texts = statements(cx, &panel);
    assert!(
        texts
            .iter()
            .any(|sql| sql.starts_with("UPDATE") && sql.contains("Lee")),
        "the click did not save the typed text: {texts:?}"
    );
}

#[ui_kit::gpui::test]
fn enter_then_a_click_on_submit_saves_the_row(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-submit-enter",
        table(),
        replies_for_one_save(update()),
    );
    wait_for_rows(cx, &panel, &table(), 2);

    type_new_name(cx, window);
    press(cx, window, "enter");
    click(cx, window, "database-data-submit");

    wait_for_signal(cx, "the commit of the transaction", |cx| {
        received(cx, &panel, is_commit)
    });
    let texts = statements(cx, &panel);
    assert!(
        texts
            .iter()
            .any(|sql| sql.starts_with("UPDATE") && sql.contains("Lee")),
        "the row was not saved: {texts:?}"
    );
}

#[ui_kit::gpui::test]
fn a_statement_that_the_helper_stopped_rolls_the_transaction_back(cx: &mut TestAppContext) {
    let (_window, panel) = data_tab(
        cx,
        "database-submit-stopped",
        table(),
        replies_for_one_save(update()),
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);

    // The transaction is open and its statement is in flight when the helper says that the
    // statement was stopped, not that it failed.
    view.update(cx, |view, _| view.stall_submit_for_test());
    view.update(cx, |view, cx| {
        view.event_for_test(
            DataRequest::Statement(0),
            DataEvent::Done {
                update_count: None,
                cancelled: true,
            },
            cx,
        )
    });

    wait_for_signal(cx, "the rollback of the transaction", |cx| {
        received(cx, &panel, is_rollback)
    });
    let error = view.read_with(cx, |view, _| view.error_for_test());
    assert_eq!(error.as_deref(), Some("The statement was cancelled."));
}

#[ui_kit::gpui::test]
fn a_click_on_a_transaction_that_lost_its_answer_says_why(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-submit-stalled",
        table(),
        replies_for_one_save(update()),
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);
    view.update(cx, |view, _| view.stall_submit_for_test());

    click(cx, window, "database-data-submit");

    let error = view.read_with(cx, |view, _| view.error_for_test());
    let status = view.read_with(cx, |view, _| view.status_for_test());
    assert!(
        error.is_some() || status.is_some(),
        "the click went through without a word of why"
    );
    wait_for_signal(cx, "the rollback of the lost transaction", |cx| {
        received(cx, &panel, is_rollback)
    });
}

#[ui_kit::gpui::test]
fn a_second_click_after_an_error_says_why(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-submit-twice",
        table(),
        replies_for_one_save(failing()),
    );
    let view = wait_for_rows(cx, &panel, &table(), 2);

    type_new_name(cx, window);
    press(cx, window, "enter");
    click(cx, window, "database-data-submit");
    wait_for_signal(cx, "the rollback after the error", |cx| {
        received(cx, &panel, is_rollback)
    });
    assert!(
        view.read_with(cx, |view, _| view.error_for_test())
            .is_some(),
        "the error of the statement is not shown"
    );

    click(cx, window, "database-data-submit");
    let error = view.read_with(cx, |view, _| view.error_for_test());
    let status = view.read_with(cx, |view, _| view.status_for_test());
    assert!(
        error.is_some() || status.is_some(),
        "the second click went through without a word of why"
    );
}
