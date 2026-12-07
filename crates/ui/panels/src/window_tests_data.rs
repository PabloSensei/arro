//! T-2002: the window of Arro Data opens without a project. The Database tool is the left
//! dock and is open, a source console opens as an editor tab, and no IDE lock file of Arro
//! appears in the state folder.
//!
//! `cargo test -p panels window_tests_data`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use database::{
    Column, ColumnKind, DriverKind, PasswordStore, ResultSet, Secret, Source, SourceId, Table,
    TableKind, Value,
};
use editor_view::Languages;
use ui_kit::Theme;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{
    AppInfo, DATABASE_RESULTS_TOOL, DATABASE_TOOL, FileIcons, Launch, Layout, PROJECT_TOOL,
    Settings, Workspace,
};

use crate::data_window::RuntimeCheck;
use crate::database_panel::{ActiveDatabase, ActivePasswords, DatabasePanel};
use crate::index::SearchSetup;
use crate::window_popups::{ScratchFileType, ScratchFileTypes};
use crate::window_tests::{click, draw, open_path, press, sample_project};
use crate::window_tests_run::wait_for;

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

fn languages() -> Languages {
    Languages {
        resolve: file_syntax::language_for,
        templates: |_| None,
    }
}

/// A store that holds nothing: a test never reads or writes the passwords of the user.
struct NoPasswords;

impl PasswordStore for NoPasswords {
    fn available(&self) -> Result<(), String> {
        Ok(())
    }

    fn store(&self, _service: &str, _account: &str, _password: &Secret) -> Result<(), String> {
        Ok(())
    }

    fn load(&self, _service: &str, _account: &str) -> Option<Secret> {
        None
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A window built the way `run_data` builds it, without a project: the workspace folder
/// and the state folder are the scratch folders of the test.
fn open_data_window(
    cx: &mut TestAppContext,
    state: PathBuf,
    root: PathBuf,
) -> WindowHandle<Workspace> {
    open_data_window_with(cx, state, root, None)
}

/// [`open_data_window`] with the runtime the window asks for at the start.
fn open_data_window_with(
    cx: &mut TestAppContext,
    state: PathBuf,
    root: PathBuf,
    runtime_check: Option<RuntimeCheck>,
) -> WindowHandle<Workspace> {
    cx.executor().allow_parking();
    let store = store::Store::open(&state.join("state.sqlite"))
        .ok()
        .map(Arc::new);
    cx.update(|cx| {
        cx.set_global(Theme::dark());
        cx.set_global(Settings::default());
        cx.set_global(languages());
        cx.set_global(ActivePasswords(Arc::new(NoPasswords)));
        // The application binds the keys of the whole window before the window opens.
        workspace::bind_keys(cx);
    });
    let launch = Launch {
        root,
        open: None,
        state_dir: state.clone(),
        settings_dir: state,
        icons: FileIcons {
            by_name: Vec::new(),
            fallback: "fileTypes/text",
        },
        background: true,
        info: AppInfo {
            name: "Arro Data",
            updates: false,
            logo: "brand/arro-data.svg",
            report_problem_url: None,
            ..Default::default()
        },
    };
    let window = cx.add_window(move |window, cx| {
        let mut workspace =
            Workspace::new_for_test(launch, Layout::default(), store, Vec::new(), window, cx);
        crate::data_window::install_data(
            &mut workspace,
            languages(),
            ScratchFileTypes(vec![ScratchFileType {
                extension: "sql",
                label: "SQL",
            }]),
            SearchSetup::default(),
            runtime_check,
            window,
            cx,
        );
        workspace
    });
    cx.update(|cx| {
        cx.on_app_quit(|cx| {
            for handle in cx.windows() {
                let Some(handle) = handle.downcast::<Workspace>() else {
                    continue;
                };
                handle
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            }
            async {}
        })
        .detach();
    });
    window
}

fn panel(cx: &TestAppContext) -> ui_kit::gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
}

#[gpui::test]
fn the_database_tool_is_the_open_left_dock_of_a_window_without_a_project(cx: &mut TestAppContext) {
    let state = sample_project("data-window-state");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state.clone(), root);
    draw(cx, window);

    window
        .update(cx, |workspace, _, _| {
            assert!(
                workspace.tool_open(DATABASE_TOOL),
                "the Database tool is open at the start"
            );
            assert!(
                !workspace.tool_open(PROJECT_TOOL),
                "a window without a project has no project tree"
            );
        })
        .unwrap();

    let lock = state.join("ide");
    assert!(
        !lock.exists() || std::fs::read_dir(&lock).unwrap().next().is_none(),
        "the window writes no IDE lock file of Arro"
    );
}

/// T-2004: the window of Arro Data hides the chrome of a project: the menu keeps the
/// sections that do not need one, the left stripe keeps the Database button and the title
/// bar keeps its tools.
#[gpui::test]
fn a_window_without_a_project_hides_the_chrome_of_a_project(cx: &mut TestAppContext) {
    let state = sample_project("data-window-chrome");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state, root);
    draw(cx, window);

    window
        .update(cx, |workspace, _, cx| {
            assert!(
                !workspace.has_project_chrome(),
                "the window shows no chrome of a project"
            );
            let sections: Vec<String> = workspace
                .main_menu(cx)
                .iter()
                .map(|section| section.label.to_string())
                .collect();
            for kept in ["File", "Edit", "View", "Navigate", "Window", "Help"] {
                assert!(
                    sections.iter().any(|label| label == kept),
                    "the menu keeps {kept}"
                );
            }
            for gone in ["Code", "Refactor", "Build", "Run", "Git"] {
                assert!(
                    !sections.iter().any(|label| label == gone),
                    "the menu drops {gone}"
                );
            }
        })
        .unwrap();

    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        visual.debug_bounds("stripe-s-database").is_some(),
        "the Database button is in the left stripe"
    );
    for gone in [
        "stripe-s-project",
        "stripe-s-run",
        "stripe-s-debug",
        "stripe-s-build",
        "stripe-s-terminal",
        "stripe-s-log",
    ] {
        assert!(
            visual.debug_bounds(gone).is_none(),
            "{gone} is not in the left stripe"
        );
    }
    assert!(
        visual.debug_bounds("t-project").is_none(),
        "the title bar shows no project"
    );
    assert!(
        visual.debug_bounds("t-config").is_none(),
        "the title bar shows no run configuration"
    );
    assert!(
        visual.debug_bounds("t-search").is_some(),
        "the title bar keeps Search Everywhere"
    );
    assert!(
        visual.debug_bounds("t-settings").is_some(),
        "the title bar keeps Settings"
    );
}

/// T-2006: Arro Data has a logo of its own and no tracker of the Arro IDE: the About
/// window takes the logo of the product, and Help has no "Report a Problem…" row.
#[gpui::test]
fn the_product_has_its_own_logo_and_no_report_problem_row(cx: &mut TestAppContext) {
    let state = sample_project("data-window-identity");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state, root);
    draw(cx, window);

    window
        .update(cx, |workspace, window, cx| {
            let info = *workspace.info();
            assert_eq!(
                info.logo, "brand/arro-data.svg",
                "the product has a logo of its own"
            );
            assert_eq!(
                info.report_problem_url, None,
                "the product has no tracker of its own yet"
            );
            let help = workspace
                .main_menu(cx)
                .into_iter()
                .find(|section| section.label == "Help")
                .expect("the menu has Help");
            assert!(
                !help
                    .submenu
                    .iter()
                    .any(|row| row.label == "Report a Problem…"),
                "Help has no row of the tracker of the Arro IDE"
            );
            assert!(
                !help
                    .submenu
                    .iter()
                    .any(|row| row.id.as_deref() == Some("app.report_problem")),
                "the report command is not in the menu"
            );
            workspace.run_command("app.about", window, cx);
        })
        .unwrap();
    draw(cx, window);

    let about = window
        .read_with(cx, |workspace, _| {
            workspace
                .overlay_view()
                .and_then(|view| view.downcast::<workspace::AboutView>().ok())
        })
        .unwrap()
        .expect("About did not open");
    assert_eq!(
        about.read_with(cx, |about, _| about.info().logo),
        "brand/arro-data.svg",
        "About shows the logo of the product"
    );
}

#[gpui::test]
fn a_console_of_a_source_opens_as_an_editor_tab(cx: &mut TestAppContext) {
    let state = sample_project("data-window-console");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state, root);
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

    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    open_path(cx, window, &console);
    window
        .update(cx, |workspace, _, _| {
            assert_eq!(
                workspace.active_path().as_deref(),
                Some(console.as_path()),
                "the console is the active tab"
            );
        })
        .unwrap();
}

/// T-2005: a window whose runtime is missing says so and offers its page and a second
/// search. The second search finds it once the flag changes; the flag stands in for the
/// machine, so the test does not depend on the runtime it runs on.
const MISSING_RUNTIME: &str = "Runtime not found";
const MISSING_RUNTIME_DETAIL: &str = "Install the runtime, then press Check Again.";
const DOWNLOAD_RUNTIME: &str = "Download runtime";
const RUNTIME_URL: &str = "https://example.com/runtime";
const FOUND_RUNTIME: &str = "Runtime found";

#[gpui::test]
fn a_missing_runtime_offers_a_download_and_a_second_search(cx: &mut TestAppContext) {
    let available = Arc::new(AtomicBool::new(false));
    let installed = available.clone();
    let check = RuntimeCheck {
        available: Arc::new(move || installed.load(Ordering::SeqCst)),
        missing_title: MISSING_RUNTIME,
        missing_detail: MISSING_RUNTIME_DETAIL,
        download_label: DOWNLOAD_RUNTIME,
        download_url: RUNTIME_URL,
        found_title: FOUND_RUNTIME,
    };
    let state = sample_project("data-window-runtime");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window_with(cx, state, root, Some(check));

    wait_for(cx, "the notice of the missing runtime", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace
                    .last_notification()
                    .is_some_and(|(title, _)| title == MISSING_RUNTIME)
            })
            .unwrap()
    });
    let (title, text) = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .expect("the missing runtime has a notice");
    assert_eq!(title, MISSING_RUNTIME);
    assert_eq!(text, MISSING_RUNTIME_DETAIL);
    let buttons: Vec<String> = window
        .read_with(cx, |workspace, _| workspace.last_notification_buttons())
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(buttons, [DOWNLOAD_RUNTIME, "Check Again"]);

    available.store(true, Ordering::SeqCst);
    draw(cx, window);
    click(cx, window, "notification-action-check");
    wait_for(cx, "the notice of the runtime that was found", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace
                    .last_notification()
                    .is_some_and(|(title, _)| title == FOUND_RUNTIME)
            })
            .unwrap()
    });
}

/// T-2007: the first search at the start of the window stays quiet. A runtime that is
/// already installed needs no notice; only the second search, which the user asks for,
/// says that it found the runtime.
#[gpui::test]
fn a_runtime_found_at_the_start_needs_no_notice(cx: &mut TestAppContext) {
    let searched = Arc::new(AtomicBool::new(false));
    let flag = searched.clone();
    let check = RuntimeCheck {
        available: Arc::new(move || {
            flag.store(true, Ordering::SeqCst);
            true
        }),
        missing_title: MISSING_RUNTIME,
        missing_detail: MISSING_RUNTIME_DETAIL,
        download_label: DOWNLOAD_RUNTIME,
        download_url: RUNTIME_URL,
        found_title: FOUND_RUNTIME,
    };
    let state = sample_project("data-window-runtime-found");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window_with(cx, state, root, Some(check));

    // The answer of the search crosses a channel to a task of the window. Wait for the
    // search itself, then for a few turns of the executor, so a notice it may show is
    // there before the test looks.
    let mut turns = 0;
    wait_for(cx, "the quiet search for the runtime", |cx| {
        cx.run_until_parked();
        if !searched.load(Ordering::SeqCst) {
            return false;
        }
        turns += 1;
        turns >= 3
    });
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.last_notification().is_none())
            .unwrap(),
        "a runtime found at the start needs no notice"
    );
}

/// T-2008: a statement opens the results in the bottom dock, under the editor, and the left
/// dock keeps the tree of the sources alone.
#[gpui::test]
fn query_results_open_in_the_bottom_dock_of_a_window_without_a_project(cx: &mut TestAppContext) {
    let state = sample_project("data-window-results");
    let root = state.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let window = open_data_window(cx, state, root);
    draw(cx, window);
    window
        .update(cx, |workspace, _, _| {
            assert!(
                workspace.tool_open(DATABASE_TOOL),
                "the tree of the sources is the open left dock at the start"
            );
            assert!(
                !workspace.tool_open(DATABASE_RESULTS_TOOL),
                "the dock of the results starts closed"
            );
        })
        .unwrap();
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

    let console = panel
        .read_with(cx, |panel, _| panel.console_path(&SourceId::new(SOURCE)))
        .expect("the source has a console");
    std::fs::write(&console, "SELECT ID FROM OWNERS;\n").unwrap();
    open_path(cx, window, &console);
    press(cx, window, "ctrl-enter");

    wait_for(cx, "the rows of the statement", |cx| {
        panel.read_with(cx, |panel, _| {
            panel.result().is_some_and(|result| result.rows.len() == 1)
        })
    });
    draw(cx, window);

    window
        .update(cx, |workspace, _, _| {
            assert!(
                workspace.tool_open(DATABASE_RESULTS_TOOL),
                "the statement opened the results in the bottom dock"
            );
            assert!(
                workspace.tool_open(DATABASE_TOOL),
                "the tree of the sources stays in the left dock"
            );
        })
        .unwrap();

    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        visual.debug_bounds("stripe-s-database-results").is_some(),
        "the left stripe has the Results button"
    );
    assert!(
        visual.debug_bounds("database-results-panel").is_some(),
        "the results panel is in the bottom dock"
    );
    assert!(
        visual.debug_bounds("database-tree-split").is_none(),
        "the left dock shows the tree alone"
    );
}
