//! T-0507: a source whose driver jar is gone does not connect silently. Expanding it names the
//! missing driver and offers the download and asks no password; a driver of the project takes
//! the connection to the helper after the password dialog; an attempt that was cancelled or
//! refused asks for the password again; the buttons of the tree name themselves. No test reads
//! the store of the machine or the network: the store is a stand-in and the language side is
//! the stand-in below.
//!
//! `cargo test -p panels window_tests_database_connect`

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base::Cancel;
use database::{
    DownloadProgress, Driver, DriverKind, DriverPackage, Launch, PasswordStore, Secret, Source,
    SourceId, Suggestion, Support, VendorTemplate,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{DATABASE_TOOL, Workspace};

use crate::database_panel::{ActiveDatabase, ActivePasswords, DatabasePanel};
use crate::window_tests::{
    click, draw, open_window, press, sample_project, scratch, type_text, wait_for_settled_bounds,
    wait_for_signal, with_window,
};
use crate::window_tests_tooltips::assert_tooltip;

const SOURCE: &str = "local-h2";
const JAR: &str = "h2-2.5.252.jar";

/// The language side of the window for the drivers of one project. Its H2 driver has the jars
/// given; a helper stops before it starts, and it records the jars it was asked for.
#[derive(Default)]
pub(crate) struct ProjectDrivers {
    jars: Vec<PathBuf>,
    calls: Mutex<Vec<Vec<PathBuf>>>,
}

impl ProjectDrivers {
    /// The language side with the H2 driver of the project, made of `jars`.
    pub(crate) fn h2(jars: Vec<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            jars,
            calls: Mutex::new(Vec::new()),
        })
    }

    /// The jars each helper was asked for, in order.
    fn calls(&self) -> Vec<Vec<PathBuf>> {
        self.calls
            .lock()
            .expect("the calls of the stand-in")
            .clone()
    }
}

impl Support for ProjectDrivers {
    fn vendors(&self) -> Vec<VendorTemplate> {
        Vec::new()
    }

    fn drivers(&self) -> Vec<Driver> {
        if self.jars.is_empty() {
            return Vec::new();
        }
        vec![Driver {
            kind: DriverKind::H2,
            label: "H2".into(),
            jars: self.jars.clone(),
            module: None,
        }]
    }

    fn suggestions(&self) -> Vec<Suggestion> {
        Vec::new()
    }

    fn helper(&self, jars: &[PathBuf]) -> Result<Launch, String> {
        self.calls
            .lock()
            .expect("the calls of the stand-in")
            .push(jars.to_vec());
        Err("the stand-in helper stops here".into())
    }

    fn packages(&self) -> Vec<DriverPackage> {
        vec![DriverPackage {
            kind: DriverKind::H2,
            coordinate: "com.h2database:h2".into(),
            license: "MPL-2.0 or EPL-1.0".into(),
            repository: "the stand-in repository".into(),
        }]
    }

    fn versions(&self, _kind: DriverKind) -> Result<Vec<String>, String> {
        Ok(vec!["2.5.252".to_owned()])
    }

    fn download(
        &self,
        _kind: DriverKind,
        _version: Option<&str>,
        _progress: &DownloadProgress,
        _cancel: &Cancel,
    ) -> Result<PathBuf, String> {
        Err("the stand-in repository is not read in this test".into())
    }
}

/// The store of the test: it is ready and keeps nothing, so no test reads or writes a password
/// of a user.
struct NoKeys;

impl PasswordStore for NoKeys {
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

/// A source of H2 with a user, whose driver jar is `driver_jar`.
fn source(driver_jar: Option<PathBuf>) -> Source {
    Source {
        id: SourceId::new(SOURCE),
        name: "local-h2".into(),
        kind: DriverKind::H2,
        url: "mem:petclinic".into(),
        user: "sa".into(),
        module: None,
        driver_jar,
    }
}

/// The jar of the source as the state of a project names it, in a folder that exists and
/// without the file: the download was interrupted.
fn gone_jar(name: &str) -> PathBuf {
    let folder = scratch(&format!("{name}-drivers"))
        .join("com.h2database")
        .join("h2")
        .join("2.5.252");
    fs::create_dir_all(&folder).expect("the folder of the driver");
    folder.join(JAR)
}

/// A jar of the project's H2 driver, which is a file.
fn project_jar(name: &str) -> PathBuf {
    let folder = scratch(&format!("{name}-project"));
    fs::create_dir_all(&folder).expect("the folder of the project driver");
    let jar = folder.join(JAR);
    fs::write(&jar, b"the stand-in jar").expect("the jar of the project driver");
    jar
}

/// The language side of a project whose H2 driver is a jar that is a file, for the window tests
/// that connect a source with a user: the driver is there, so the dialog asks the password.
pub(crate) fn project_with_h2(name: &str) -> Arc<dyn Support> {
    ProjectDrivers::h2(vec![project_jar(name)])
}

fn panel(cx: &TestAppContext) -> gpui::Entity<DatabasePanel> {
    cx.update(|cx| cx.global::<ActiveDatabase>().0.clone())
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

/// Opens the Database tool with the source of `driver_jar` and the drivers of `project`, as a
/// user sees the source in the tree.
fn source_shown(
    cx: &mut TestAppContext,
    name: &str,
    project: Arc<ProjectDrivers>,
    driver_jar: Option<PathBuf>,
) -> (WindowHandle<Workspace>, gpui::Entity<DatabasePanel>) {
    let keys: Arc<dyn PasswordStore> = Arc::new(NoKeys);
    cx.update(|cx| cx.set_global(ActivePasswords(keys)));
    let root = sample_project(name);
    let window = open_window(cx, root);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(DATABASE_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    let panel = panel(cx);
    // The store is read in the background when the window is built; the source is put in place
    // after that read, as the sources of the project arrive.
    wait_for_signal(cx, "the store of passwords", |cx| {
        panel.read_with(cx, |panel, _| panel.password_storage_ready_for_test())
    });
    cx.run_until_parked();
    let support: Arc<dyn Support> = project;
    panel.update(cx, |panel, cx| {
        panel.set_support_for_test(support);
        panel.sources_for_test(vec![source(driver_jar)], cx);
    });
    let focus = panel.read_with(cx, |panel, _| panel.focus());
    with_window(cx, window, |window, cx| window.focus(&focus, cx));
    for _ in 0..6 {
        press(cx, window, "ctrl-shift-up");
    }
    wait_for_settled_bounds(cx, window, "database-panel");
    draw(cx, window);
    (window, panel)
}

/// The chevron of the source row in the tree: a press on it opens the source.
const CHEVRON: &str = "database-source-local-h2-chevron";

#[ui_kit::gpui::test]
fn a_source_whose_driver_is_gone_names_the_driver_when_it_opens(cx: &mut TestAppContext) {
    let project = ProjectDrivers::h2(Vec::new());
    let (window, panel) = source_shown(
        cx,
        "connect-gone",
        project.clone(),
        Some(gone_jar("connect-gone")),
    );

    click(cx, window, CHEVRON);

    wait_for_signal(cx, "the notice of the missing driver", |cx| {
        shown(cx, window, "database-driver-missing")
    });
    assert!(
        shown(cx, window, "database-download-driver"),
        "the notice offers the download"
    );
    assert!(
        !shown(cx, window, "database-password-field"),
        "no password is asked for a source that cannot connect"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.driver_message_for_test()),
        Some("No H2 driver.".to_owned())
    );
    assert!(
        project.calls().is_empty(),
        "no helper starts without a driver"
    );
}

#[ui_kit::gpui::test]
fn a_project_driver_takes_the_connection_after_the_password(cx: &mut TestAppContext) {
    let jar = project_jar("connect-project");
    let project = ProjectDrivers::h2(vec![jar.clone()]);
    let (window, panel) = source_shown(
        cx,
        "connect-project",
        project.clone(),
        Some(gone_jar("connect-project")),
    );

    click(cx, window, CHEVRON);
    wait_for_signal(cx, "the password dialog", |cx| {
        shown(cx, window, "database-password-field")
    });
    assert!(
        !shown(cx, window, "database-driver-missing"),
        "the driver of the project serves the source"
    );
    type_text(cx, window, "pet");
    click(cx, window, "database-password-ok");

    wait_for_signal(cx, "the helper of the source", |_| {
        !project.calls().is_empty()
    });
    assert_eq!(
        project.calls(),
        vec![vec![jar]],
        "the helper gets the jar of the project"
    );
    wait_for_signal(cx, "the answer of the helper", |cx| {
        panel.read_with(cx, |panel, _| panel.last_error().is_some())
    });
    let error = panel
        .read_with(cx, |panel, _| panel.last_error())
        .unwrap_or_default();
    assert!(error.contains("the stand-in helper stops here"), "{error}");
}

#[ui_kit::gpui::test]
fn a_cancelled_password_is_asked_again_at_the_next_attempt(cx: &mut TestAppContext) {
    let project = ProjectDrivers::h2(vec![project_jar("connect-cancel")]);
    let (window, _panel) = source_shown(
        cx,
        "connect-cancel",
        project.clone(),
        Some(gone_jar("connect-cancel")),
    );

    click(cx, window, CHEVRON);
    wait_for_signal(cx, "the password dialog", |cx| {
        shown(cx, window, "database-password-field")
    });
    click(cx, window, "database-password-cancel");
    wait_for_signal(cx, "the dialog to close", |cx| {
        !shown(cx, window, "database-password-field")
    });
    assert!(
        project.calls().is_empty(),
        "a cancelled dialog starts no helper"
    );

    click(cx, window, "database-connect");
    wait_for_signal(cx, "the password asked again", |cx| {
        shown(cx, window, "database-password-field")
    });
    assert!(project.calls().is_empty(), "the second attempt asks first");
}

#[ui_kit::gpui::test]
fn a_refused_connection_asks_the_password_again(cx: &mut TestAppContext) {
    let project = ProjectDrivers::h2(vec![project_jar("connect-refused")]);
    let (window, panel) = source_shown(
        cx,
        "connect-refused",
        project.clone(),
        Some(gone_jar("connect-refused")),
    );

    click(cx, window, CHEVRON);
    wait_for_signal(cx, "the password dialog", |cx| {
        shown(cx, window, "database-password-field")
    });
    type_text(cx, window, "wrong");
    click(cx, window, "database-password-ok");
    wait_for_signal(cx, "the answer of the helper", |cx| {
        panel.read_with(cx, |panel, _| panel.last_error().is_some())
    });
    assert_eq!(
        project.calls().len(),
        1,
        "the first attempt started a helper"
    );

    // The refused attempt marks the source: the next attempt asks in the dialog, whatever the
    // window holds, and does not start a helper before the answer.
    click(cx, window, "database-connect");
    wait_for_signal(cx, "the password asked again", |cx| {
        shown(cx, window, "database-password-field")
    });
    assert_eq!(
        project.calls().len(),
        1,
        "the second attempt asks before it starts a helper"
    );
}

#[ui_kit::gpui::test]
fn the_buttons_of_the_tree_name_themselves(cx: &mut TestAppContext) {
    let (window, _panel) = source_shown(
        cx,
        "connect-tooltips",
        ProjectDrivers::h2(Vec::new()),
        Some(gone_jar("connect-tooltips")),
    );

    assert_tooltip(cx, window, "database-add", "Data Source", None);
    assert_tooltip(cx, window, "database-refresh", "Refresh Schema", None);
    assert_tooltip(cx, window, "database-connect", "Connect", None);
    assert_tooltip(cx, window, "database-console", "Jump to Console", None);
    assert_tooltip(cx, window, "database-stop", "Stop", None);
    assert_tooltip(cx, window, "database-filter", "Filter", None);
    assert_tooltip(cx, window, "database-collapse-all", "Collapse All", None);
}

#[ui_kit::gpui::test]
fn a_jar_named_with_both_separators_is_found(cx: &mut TestAppContext) {
    // The state file of a project may name the jar with both separators; the file is the same.
    let jar = project_jar("connect-separators");
    let mixed = PathBuf::from(format!(
        "{}/{JAR}",
        jar.parent().expect("the folder of the jar").display()
    ));
    assert!(mixed.is_file(), "the mixed path names the jar");
    let (window, _panel) = source_shown(
        cx,
        "connect-separators",
        ProjectDrivers::h2(Vec::new()),
        Some(mixed),
    );

    click(cx, window, CHEVRON);
    wait_for_signal(cx, "the password dialog", |cx| {
        shown(cx, window, "database-password-field")
    });
    assert!(
        !shown(cx, window, "database-driver-missing"),
        "the jar of the source is found"
    );
}
