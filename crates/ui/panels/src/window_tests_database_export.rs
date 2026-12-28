//! T-0573: Export Data of the Database data tab writes CSV, TSV and JSON files to the
//! path the save dialog returns, reports the path, and says when there is nothing to export.
//!
//! `cargo test -p panels window_tests_database_export`

use std::path::PathBuf;

use ui_kit::gpui::{
    self, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
};
use workspace::Workspace;

use crate::window_tests::{bounds_of, click, draw, press, scratch, wait_for_signal};
use crate::window_tests_database_data::{count, data_tab, owners, page, table, wait_for_rows};

fn leaked(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn cell_centre(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    row: usize,
    column: usize,
) -> Point<Pixels> {
    bounds_of(
        cx,
        window,
        leaked(format!("database-data-cell-{row}-{column}")),
    )
    .center()
}

fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

fn open_data_menu_at(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    row: usize,
    column: usize,
) {
    let at = cell_centre(cx, window, row, column);
    right_click(cx, window, at);
    draw(cx, window);
}

fn open_data_menu(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    open_data_menu_at(cx, window, 0, 0);
}

/// The text on the clipboard now.
fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// Puts a text on the clipboard that a copy must replace.
fn clear_clipboard(cx: &mut TestAppContext) {
    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string("before".to_owned())));
}

/// A click at `at` with Shift held, which extends the selection from its anchor.
fn shift_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_click(
        at,
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    );
    cx.run_until_parked();
}

fn menu_path(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    labels: &[&str],
) -> Vec<usize> {
    window
        .read_with(cx, |workspace, _| {
            let mut level = workspace.menu_entries()?.to_vec();
            let mut path = Vec::new();
            for label in labels {
                let index = level
                    .iter()
                    .position(|entry| entry.label.as_ref() == *label)?;
                path.push(index);
                level = level[index].submenu.clone();
            }
            Some(path)
        })
        .unwrap()
        .unwrap_or_else(|| panic!("no menu path {labels:?}"))
}

fn click_menu(cx: &mut TestAppContext, window: WindowHandle<Workspace>, labels: &[&str]) {
    let path = menu_path(cx, window, labels);
    for depth in 1..=path.len() {
        let parts: Vec<String> = path[..depth].iter().map(usize::to_string).collect();
        click(cx, window, leaked(format!("menu-{}", parts.join("-"))));
        draw(cx, window);
    }
}

fn export_formats(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .and_then(|entries| {
                    entries
                        .iter()
                        .find(|entry| entry.label.as_ref() == "Export Data…")
                })
                .map(|entry| {
                    entry
                        .submenu
                        .iter()
                        .map(|format| format.label.to_string())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

fn select_file(cx: &mut TestAppContext, target: PathBuf) {
    assert!(
        cx.did_prompt_for_new_path(),
        "the format opens the save dialog"
    );
    cx.simulate_new_path_selection(move |_| Some(target));
}

fn wait_for_notification(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    serial: usize,
) -> (String, String) {
    wait_for_signal(cx, "the export notification", |cx| {
        window
            .read_with(cx, |workspace, _| workspace.notification_serial() > serial)
            .unwrap_or(false)
    });
    window
        .read_with(cx, |workspace, _| {
            workspace
                .last_notification()
                .map(|(title, text)| (title.to_string(), text.to_string()))
        })
        .unwrap()
        .expect("the export shows a notification")
}

#[ui_kit::gpui::test]
fn copy_menu_offers_tsv_and_json_next_to_csv(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-copy-menu",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-0");
    draw(cx, window);

    open_data_menu(cx, window);
    let labels: Vec<String> = window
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
        .unwrap();
    assert_eq!(
        labels,
        [
            "Copy",
            "Copy as INSERT",
            "Copy as CSV",
            "Copy as TSV",
            "Copy as JSON",
            "Export Data…",
            "",
            "Set NULL",
        ],
        "the copy formats stay before Export Data"
    );
}

#[ui_kit::gpui::test]
fn copy_as_tsv_and_json_take_the_selected_cells(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-copy-cells",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    // One cell: its column is the only column of the copy.
    click(cx, window, "database-data-cell-0-1");
    draw(cx, window);
    open_data_menu_at(cx, window, 0, 1);
    clear_clipboard(cx);
    click_menu(cx, window, &["Copy as TSV"]);
    assert_eq!(clipboard(cx).as_deref(), Some("NAME\nAnn\n"));

    open_data_menu_at(cx, window, 0, 1);
    clear_clipboard(cx);
    click_menu(cx, window, &["Copy as JSON"]);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("[\n{\"NAME\": \"Ann\"}\n]\n")
    );

    // Two rows of two cells.
    click(cx, window, "database-data-cell-0-0");
    draw(cx, window);
    let to = cell_centre(cx, window, 1, 1);
    shift_click(cx, window, to);
    draw(cx, window);
    open_data_menu(cx, window);
    clear_clipboard(cx);
    click_menu(cx, window, &["Copy as TSV"]);
    assert_eq!(clipboard(cx).as_deref(), Some("ID\tNAME\n1\tAnn\n2\tBob\n"));

    open_data_menu(cx, window);
    clear_clipboard(cx);
    click_menu(cx, window, &["Copy as JSON"]);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("[\n{\"ID\": 1, \"NAME\": \"Ann\"},\n{\"ID\": 2, \"NAME\": \"Bob\"}\n]\n")
    );
}

#[ui_kit::gpui::test]
fn copy_as_tsv_and_json_take_the_whole_table_with_ctrl_a(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-copy-all",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    click(cx, window, "database-data-cell-0-0");
    draw(cx, window);
    press(cx, window, "ctrl-a");
    draw(cx, window);

    open_data_menu(cx, window);
    clear_clipboard(cx);
    click_menu(cx, window, &["Copy as TSV"]);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("ID\tNAME\tAGE\n1\tAnn\t30\n2\tBob\t40\n")
    );

    open_data_menu(cx, window);
    clear_clipboard(cx);
    click_menu(cx, window, &["Copy as JSON"]);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some(
            "[\n\
             {\"ID\": 1, \"NAME\": \"Ann\", \"AGE\": 30},\n\
             {\"ID\": 2, \"NAME\": \"Bob\", \"AGE\": 40}\n\
             ]\n"
        )
    );
}

#[ui_kit::gpui::test]
fn export_data_offers_the_formats_and_csv_writes_the_whole_table(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-export-csv",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    // One cell is selected, and the export still takes every row and column of the table.
    click(cx, window, "database-data-cell-0-0");
    draw(cx, window);

    open_data_menu(cx, window);
    assert_eq!(
        export_formats(cx, window),
        ["CSV", "TSV", "JSON", "SQL"],
        "Export Data offers the four formats"
    );
    let serial = window
        .read_with(cx, |workspace, _| workspace.notification_serial())
        .unwrap();
    click_menu(cx, window, &["Export Data…", "CSV"]);
    let target = scratch("database-data-export-csv").join("owners.csv");
    select_file(cx, target.clone());
    let (title, text) = wait_for_notification(cx, window, serial);

    assert!(
        target.is_file(),
        "the CSV file is written to the selected path"
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "ID,NAME,AGE\n1,Ann,30\n2,Bob,40\n"
    );
    assert_eq!(title, "Export Data");
    assert_eq!(text, format!("Exported to {}", target.display()));
}

#[ui_kit::gpui::test]
fn export_data_writes_tsv_and_json_files(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-export-formats",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    let directory = scratch("database-data-export-formats");

    for (format, name, expected) in [
        (
            "TSV",
            "owners.tsv",
            "ID\tNAME\tAGE\n1\tAnn\t30\n2\tBob\t40\n",
        ),
        (
            "JSON",
            "owners.json",
            "[\n\
             {\"ID\": 1, \"NAME\": \"Ann\", \"AGE\": 30},\n\
             {\"ID\": 2, \"NAME\": \"Bob\", \"AGE\": 40}\n\
             ]\n",
        ),
    ] {
        open_data_menu(cx, window);
        let serial = window
            .read_with(cx, |workspace, _| workspace.notification_serial())
            .unwrap();
        click_menu(cx, window, &["Export Data…", format]);
        let target = directory.join(name);
        select_file(cx, target.clone());
        let (title, text) = wait_for_notification(cx, window, serial);

        assert!(target.is_file(), "{format} writes its file");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), expected);
        assert_eq!(title, "Export Data");
        assert_eq!(text, format!("Exported to {}", target.display()));
    }
}

#[ui_kit::gpui::test]
fn export_data_writes_a_sql_insert_script(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-export-sql",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);
    // One cell is selected, and the script still takes every row and column of the table.
    click(cx, window, "database-data-cell-0-0");
    draw(cx, window);

    open_data_menu(cx, window);
    let serial = window
        .read_with(cx, |workspace, _| workspace.notification_serial())
        .unwrap();
    click_menu(cx, window, &["Export Data…", "SQL"]);
    let target = scratch("database-data-export-sql").join("owners.sql");
    select_file(cx, target.clone());
    let (title, text) = wait_for_notification(cx, window, serial);

    assert!(
        target.is_file(),
        "the SQL file is written to the selected path"
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "-- Export PUBLIC.OWNERS\n\
         INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\", \"AGE\") VALUES (1, 'Ann', 30);\n\
         INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\", \"AGE\") VALUES (2, 'Bob', 40);\n"
    );
    assert_eq!(title, "Export Data");
    assert_eq!(text, format!("Exported to {}", target.display()));
}

#[ui_kit::gpui::test]
fn export_data_with_no_rows_says_there_is_nothing_to_export(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-export-empty",
        table(),
        vec![page(Vec::new()), count(0)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 0);
    draw(cx, window);

    let serial = window
        .read_with(cx, |workspace, _| workspace.notification_serial())
        .unwrap();
    click(cx, window, "database-data-menu");
    draw(cx, window);
    click_menu(cx, window, &["Export Data…", "CSV"]);
    let (title, text) = wait_for_notification(cx, window, serial);

    assert!(
        !cx.did_prompt_for_new_path(),
        "an empty table does not open the save dialog"
    );
    assert_eq!(title, "Export Data");
    assert_eq!(text, "Nothing to export");
}

#[ui_kit::gpui::test]
fn an_export_that_cannot_write_notifies_the_failure(cx: &mut TestAppContext) {
    let (window, panel) = data_tab(
        cx,
        "database-data-export-failure",
        table(),
        vec![page(owners()), count(2)],
    );
    let _view = wait_for_rows(cx, &panel, &table(), 2);
    draw(cx, window);

    open_data_menu(cx, window);
    let serial = window
        .read_with(cx, |workspace, _| workspace.notification_serial())
        .unwrap();
    click_menu(cx, window, &["Export Data…", "JSON"]);
    let target = scratch("database-data-export-failure")
        .join("missing")
        .join("owners.json");
    select_file(cx, target.clone());
    let (title, text) = wait_for_notification(cx, window, serial);

    assert_eq!(title, "Export failed");
    assert!(
        text.contains(&target.display().to_string()),
        "the failure names the path: {text:?}"
    );
    assert!(
        !target.exists(),
        "the failed write leaves no file at the path"
    );
}
