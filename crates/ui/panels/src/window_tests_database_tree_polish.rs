//! T-0502: the tree of the Database window after the manual check of batch 36. The icons of
//! the schemas and the tables show in both icon sets; the columns stand under `columns`, and
//! the keys and the indexes follow them; the divider takes the tree to the width the user
//! drags, and the width is kept; a source connects when it opens, when it is double clicked
//! and when a statement runs; a source with a user and no stored password asks for the
//! password in a dialog, and Remember keeps it in the store.
//!
//! `cargo test -p panels window_tests_database_tree_polish`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use database::{
    Column, ColumnKind, DriverKind, Index, PasswordStore, Secret, Source, SourceId, SourceStore,
    Table, TableKind,
};
use ui_kit::gpui;
use ui_kit::gpui::{
    AssetSource as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};
use ui_kit::metrics::ICON;
use ui_kit::{ARRO, INTELLIJ, Theme, icon_file};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, ActivePasswords, DatabasePanel};
use crate::database_tree::{Entry, HintAt};
use crate::window_tests::{
    bounds_of, click, draw, open_window, press, sample_project, type_text, wait_for_signal,
};
use crate::window_tests_database_connect::project_with_h2;

const SOURCE: &str = "owners";

fn source_as(name: &str, user: &str) -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: name.into(),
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

/// A selector as a static name: a test lives as long as the process.
fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

/// Whether an element with the debug selector is on the screen.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, name: &str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector(name.to_owned())).is_some()
}

/// Whether the binary has the file of an icon.
fn in_binary(path: &str) -> bool {
    ui_kit::Assets
        .load(path)
        .ok()
        .flatten()
        .is_some_and(|data| !data.is_empty())
}

fn panel_of(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

/// A store of the system that keeps the passwords in memory.
#[derive(Default)]
struct Passwords {
    entries: Mutex<HashMap<(String, String), String>>,
}

impl Passwords {
    fn holds(&self, service: &str, account: &str) -> bool {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains_key(&(service.to_owned(), account.to_owned()))
    }
}

impl PasswordStore for Passwords {
    fn available(&self) -> Result<(), String> {
        Ok(())
    }

    fn store(&self, service: &str, account: &str, password: &Secret) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                (service.to_owned(), account.to_owned()),
                password.expose().to_owned(),
            );
        Ok(())
    }

    fn load(&self, service: &str, account: &str) -> Option<Secret> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&(service.to_owned(), account.to_owned()))
            .cloned()
            .map(Secret::new)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }
}

/// Opens the window with the Database tool and the sources listed, without a connection. The
/// panel is raised as a user raises it, so that its rows are on the screen.
fn open_listed(
    cx: &mut TestAppContext,
    name: &str,
    sources: Vec<Source>,
    store: Arc<Passwords>,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let dynamic: Arc<dyn PasswordStore> = store;
    cx.update(|cx| cx.set_global(ActivePasswords(dynamic)));
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel_of(cx);
    // The sources of the project arrive from the state folder in the background; a list given
    // before they arrive would be replaced by them, so the list waits for them.
    wait_for_signal(cx, "the store of passwords", |cx| {
        panel.read_with(cx, |panel, _| panel.password_storage_ready_for_test())
    });
    cx.run_until_parked();
    // The project has the driver of the sources (T-0507): a source with a user asks its password.
    panel.update(cx, |panel, _| {
        panel.set_support_for_test(project_with_h2(name))
    });
    panel.update(cx, |panel, cx| panel.sources_for_test(sources, cx));
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    crate::window_tests::with_window(cx, window, |window, cx| window.focus(&focus, cx));
    for _ in 0..6 {
        press(cx, window, "ctrl-shift-up");
    }
    draw(cx, window);
    (window, panel)
}

/// Opens the window with a source that has the tables, as a scripted connection gives it.
fn open_connected(
    cx: &mut TestAppContext,
    name: &str,
    tables: Vec<Table>,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let (window, panel) = open_listed(cx, name, Vec::new(), Arc::new(Passwords::default()));
    panel.update(cx, |panel, cx| {
        panel.connect_for_test(
            source_as("PetClinic", "sa"),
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
    (window, panel)
}

fn entries(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> Vec<Entry> {
    panel.read_with(cx, |panel, _| panel.tree_entries_for_test())
}

fn connect_attempts(cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>) -> usize {
    panel.read_with(cx, |panel, _| panel.connect_log_for_test().len())
}

/// A press and a release of the left button on the element, with the click count given.
fn left_click(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    name: &'static str,
    clicks: usize,
) {
    let position = bounds_of(cx, window, name).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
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
    cx.run_until_parked();
    draw(cx, window);
}

/// A drag of the left button from one point to another, in steps, as a pointer moves.
fn drag(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    from: gpui::Point<Pixels>,
    to: gpui::Point<Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_move(from, None, Modifiers::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    for step in 1..=8 {
        let fraction = step as f32 / 8.;
        visual.simulate_mouse_move(
            point(
                from.x + (to.x - from.x) * fraction,
                from.y + (to.y - from.y) * fraction,
            ),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
    }
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

fn tree_width(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> f32 {
    f32::from(bounds_of(cx, window, "database-tree-pane").size.width)
}

#[ui_kit::gpui::test]
fn the_schema_and_table_icons_show_in_both_icon_sets(cx: &mut TestAppContext) {
    let table = owners();
    let (window, _panel) = open_connected(cx, "polish-icons", vec![table]);
    click(cx, window, "database-source-owners-chevron");
    for set in [ARRO, INTELLIJ] {
        window
            .update(cx, |workspace, _, cx| workspace.assign_icon_set(set, cx))
            .unwrap();
        draw(cx, window);
        for name in ["databases/schema", "databases/table", "databases/h2"] {
            for dark in [false, true] {
                let path = icon_file(set, name, dark, ICON).to_string();
                assert!(in_binary(&path), "{set}: {path} is in the binary");
            }
            let dark = cx.read(|cx| cx.global::<Theme>().dark);
            let path = icon_file(set, name, dark, ICON).to_string();
            assert!(shown(cx, window, &path), "{set}: {name} is on the screen");
        }
    }
}

#[ui_kit::gpui::test]
fn the_columns_stand_under_their_part_and_the_keys_and_indexes_follow_them(
    cx: &mut TestAppContext,
) {
    let table = Table {
        indexes: vec![Index {
            name: "OWNERS_NAME".into(),
            columns: vec!["NAME".into()],
            unique: false,
        }],
        ..owners()
    };
    let (window, panel) = open_connected(cx, "polish-order", vec![table]);
    click(cx, window, "database-source-owners-chevron");
    click(cx, window, "database-table-OWNERS");
    let ids: Vec<String> = entries(cx, &panel)
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(
        ids,
        [
            "database-source-owners",
            "database-schema-PUBLIC",
            "database-group-PUBLIC-tables",
            "database-table-OWNERS",
            "database-part-OWNERS-columns",
            "database-column-OWNERS-ID",
            "database-column-OWNERS-NAME",
            "database-part-OWNERS-keys",
            "database-part-OWNERS-indexes",
        ],
        "the columns come right under their part, and the closed keys and indexes follow them"
    );
    let entries = entries(cx, &panel);
    let column = entries
        .iter()
        .find(|entry| entry.id == "database-column-OWNERS-NAME")
        .unwrap();
    assert_eq!(column.hint.as_deref(), Some("VARCHAR(40)"));
    assert_eq!(column.hint_at, HintAt::Cut, "the type is cut first");
}

#[ui_kit::gpui::test]
fn the_divider_takes_the_tree_to_the_width_the_user_drags_and_keeps_it(cx: &mut TestAppContext) {
    let (window, panel) = open_connected(cx, "polish-drag", vec![owners()]);
    let before = tree_width(cx, window);
    let split = bounds_of(cx, window, "database-tree-split").center();
    drag(cx, window, split, point(split.x + px(80.), split.y));
    let after = tree_width(cx, window);
    assert!(
        (after - (before + 80.)).abs() <= 2.,
        "the tree grew by the drag: {before} -> {after}"
    );
    let width = panel.read_with(cx, |panel, _| panel.tree_width_for_test());
    assert!(width.is_some_and(|width| (width - after).abs() <= 2.));
    let state = panel.read_with(cx, |panel, _| panel.state_dir_for_test());
    wait_for_signal(cx, "the width is kept with the sources", |_| {
        SourceStore::load(&state)
            .tree_width
            .is_some_and(|kept| (kept - after).abs() <= 2.)
    });
}

#[ui_kit::gpui::test]
fn the_tree_is_at_least_240_pixels_and_wide_enough_for_its_longest_upper_name(
    cx: &mut TestAppContext,
) {
    let (window, _panel) = open_listed(
        cx,
        "polish-width-short",
        vec![source_as("DB", "")],
        Arc::new(Passwords::default()),
    );
    assert!(
        tree_width(cx, window) >= 240.,
        "the narrowest tree is 240 px"
    );
    let long = "A considerably longer connection name for the tree of the database window";
    let (window, _panel) = open_listed(
        cx,
        "polish-width-long",
        vec![source_as(long, "")],
        Arc::new(Passwords::default()),
    );
    assert!(
        tree_width(cx, window) > 240.,
        "a long name widens the tree by default"
    );
}

#[ui_kit::gpui::test]
fn expanding_a_source_connects_it_without_a_button(cx: &mut TestAppContext) {
    let (window, panel) = open_listed(
        cx,
        "polish-expand",
        vec![source_as("PetClinic", "")],
        Arc::new(Passwords::default()),
    );
    assert!(!shown(cx, window, "database-password-field"));
    click(cx, window, "database-source-owners-chevron");
    wait_for_signal(cx, "the connection of the expanded source", |cx| {
        connect_attempts(cx, &panel) == 1
    });
    let entries = entries(cx, &panel);
    let source = entries
        .iter()
        .find(|entry| entry.id == "database-source-owners")
        .unwrap();
    assert!(source.open, "the source opens by its chevron");
    assert!(
        !shown(cx, window, "database-password"),
        "the password field of the toolbar is gone"
    );
}

#[ui_kit::gpui::test]
fn a_double_click_on_a_source_connects_it_and_opens_its_console(cx: &mut TestAppContext) {
    let (window, panel) = open_listed(
        cx,
        "polish-double",
        vec![source_as("PetClinic", "")],
        Arc::new(Passwords::default()),
    );
    left_click(cx, window, "database-source-owners", 1);
    assert_eq!(
        connect_attempts(cx, &panel),
        0,
        "a single click only selects"
    );
    left_click(cx, window, "database-source-owners", 2);
    wait_for_signal(cx, "the connection of the double click", |cx| {
        connect_attempts(cx, &panel) >= 1
    });
}

#[ui_kit::gpui::test]
fn a_statement_of_an_unconnected_console_connects_the_source_and_runs(cx: &mut TestAppContext) {
    let (_window, panel) = open_listed(
        cx,
        "polish-run",
        vec![source_as("PetClinic", "")],
        Arc::new(Passwords::default()),
    );
    panel.update(cx, |panel, cx| {
        panel.run_statement_for_test(SourceId::new(SOURCE), "select 1".into(), cx)
    });
    wait_for_signal(cx, "the connection of the run", |cx| {
        connect_attempts(cx, &panel) == 1
    });
}

#[ui_kit::gpui::test]
fn a_source_with_a_user_asks_for_its_password_in_a_dialog(cx: &mut TestAppContext) {
    let store = Arc::new(Passwords::default());
    let (window, panel) = open_listed(
        cx,
        "polish-dialog",
        vec![source_as("PetClinic", "sa")],
        store.clone(),
    );
    wait_for_signal(cx, "the store is read", |cx| {
        panel.read_with(cx, |panel, _| panel.password_storage_ready_for_test())
    });
    click(cx, window, "database-source-owners-chevron");
    wait_for_signal(cx, "the password dialog", |cx| {
        shown(cx, window, "database-password-field")
    });
    assert_eq!(
        connect_attempts(cx, &panel),
        0,
        "nothing connects before the password"
    );
    type_text(cx, window, "pw");
    press(cx, window, "enter");
    wait_for_signal(cx, "the connection with the password", |cx| {
        connect_attempts(cx, &panel) == 1
    });
    assert!(
        !shown(cx, window, "database-password-field"),
        "the dialog closes"
    );
    assert!(
        panel.read_with(cx, |panel, _| {
            panel.has_cached_password_for_test(&SourceId::new(SOURCE))
        }),
        "the password stays for the session"
    );
    assert!(
        !store.holds(&database::service_of(&SourceId::new(SOURCE)), "sa"),
        "without Remember the store keeps nothing"
    );
}

#[ui_kit::gpui::test]
fn remember_puts_the_password_into_the_store(cx: &mut TestAppContext) {
    let store = Arc::new(Passwords::default());
    let (window, panel) = open_listed(
        cx,
        "polish-remember",
        vec![source_as("PetClinic", "sa")],
        store.clone(),
    );
    wait_for_signal(cx, "the store is read", |cx| {
        panel.read_with(cx, |panel, _| panel.password_storage_ready_for_test())
    });
    click(cx, window, "database-source-owners-chevron");
    wait_for_signal(cx, "the password dialog", |cx| {
        shown(cx, window, "database-password-field")
    });
    click(cx, window, "database-password-remember");
    type_text(cx, window, "pw");
    press(cx, window, "enter");
    wait_for_signal(cx, "the connection with the password", |cx| {
        connect_attempts(cx, &panel) == 1
    });
    assert!(store.holds(&database::service_of(&SourceId::new(SOURCE)), "sa"));
}

/// The chevron folds its schema once: the press does not reach the row, which would fold it again.
#[ui_kit::gpui::test]
fn a_chevron_folds_a_schema_once(cx: &mut TestAppContext) {
    let (window, panel) = open_connected(cx, "polish-chevron", vec![owners()]);
    click(cx, window, "database-source-owners-chevron");
    let group_shown = |cx: &mut TestAppContext, panel: &gpui::Entity<DatabasePanel>| {
        entries(cx, panel)
            .iter()
            .any(|entry| entry.id == "database-group-PUBLIC-tables")
    };
    assert!(group_shown(cx, &panel));
    click(cx, window, "database-schema-PUBLIC-chevron");
    assert!(!group_shown(cx, &panel), "the chevron folds the schema");
    click(cx, window, "database-schema-PUBLIC-chevron");
    assert!(group_shown(cx, &panel), "and opens it again, once");
}
