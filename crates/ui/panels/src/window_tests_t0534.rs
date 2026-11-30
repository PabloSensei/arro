//! Choose Run/Debug Configuration as IDEA shows it: the configuration of the caret
//! first, the saved configurations with the icon of their kind and their number, and Edit
//! Configurations last in a window as tall as the list. Find Action finds Run... and
//! Debug..., and Debug... opens the debug chooser.
//!
//! cargo test -p panels window_tests_t0534

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]
use std::path::{Path, PathBuf};
use std::sync::Arc;

use keymap::workspace as keys;
use project_model::ProjectModel;
use runner::{
    RunConfig, RunConfigProvider, RunPlan, TestListen, TestProvider, TestRequest, TestSite,
};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::palette::Palette;
use crate::run::RunPanel;
use crate::window_tests::{
    bounds_of, draw, editor_of, open_palette, open_path, press, sample_project, type_text,
};
use crate::window_tests_run::{open_with, run_panel, setup, wait_for};

/// A class with one test on line 2, from one.
const SOURCE: &str =
    "class OwnerControllerTests {\n    void initCreationForm() {\n        check();\n    }\n}\n";

/// A provider with one kind of configuration, so a stored one has an icon of its kind.
struct IconRuns;

impl RunConfigProvider for IconRuns {
    fn id(&self) -> &'static str {
        "fixture"
    }

    fn discover(&self, _: &ProjectModel) -> base::Result<Vec<RunConfig>> {
        Ok(Vec::new())
    }

    fn plan(&self, _: &RunConfig, _: &ProjectModel) -> base::Result<RunPlan> {
        Err("the chooser test starts nothing".into())
    }

    fn icon(&self, _: &RunConfig) -> &'static str {
        "run/application"
    }
}

/// A test provider that plans no run: the chooser tests only read the rows.
struct PlainTests;

impl TestProvider for PlainTests {
    fn plan(&self, _: &ProjectModel, _: &TestRequest, _: &TestListen) -> base::Result<RunPlan> {
        Err("the chooser test starts nothing".into())
    }
}

/// The test of the class, on the line of `void initCreationForm`, one-based.
fn find_tests(text: &str, _: &Path) -> Vec<TestSite> {
    text.lines()
        .position(|line| line.contains("void initCreationForm"))
        .map(|index| {
            vec![TestSite {
                suite: "demo.OwnerControllerTests".into(),
                case: Some("initCreationForm".into()),
                line: index as u32 + 1,
            }]
        })
        .unwrap_or_default()
}

/// The popup that is open.
fn palette(cx: &TestAppContext, window: WindowHandle<Workspace>) -> gpui::Entity<Palette> {
    let view = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .expect("a popup is open");
    view.downcast::<Palette>()
        .expect("the popup is the palette")
}

/// A project with one stored configuration and a class of one test, and the window of it.
fn open_chooser(
    cx: &mut TestAppContext,
    name: &str,
) -> (WindowHandle<Workspace>, PathBuf, gpui::Entity<RunPanel>) {
    let root = sample_project(name);
    let file = root.join("src").join("OwnerControllerTests.code");
    std::fs::write(&file, SOURCE).unwrap();
    let config = RunConfig {
        name: "PetClinicApplication".into(),
        provider: "fixture".into(),
        assemble_first: false,
        ..RunConfig::default()
    };
    let configs = runner::configs_file(&root);
    std::fs::create_dir_all(configs.parent().unwrap()).unwrap();
    runner::save_configs(&configs, &[config]).unwrap();
    let mut project = setup(&root);
    project.providers = vec![Arc::new(IconRuns)];
    project.tests = Some(Arc::new(PlainTests));
    project.test_sites = find_tests;
    let window = open_with(cx, &root, project);
    let panel = run_panel(cx);
    wait_for(cx, "the stored configuration", |cx| {
        panel.read_with(cx, |panel, _| {
            panel
                .state()
                .configs
                .iter()
                .any(|name| name.as_ref() == "PetClinicApplication")
        })
    });
    open_path(cx, window, &file);
    (window, file, panel)
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn alt_shift_f9_lists_the_caret_configuration_and_the_saved_ones_compactly(
    cx: &mut TestAppContext,
) {
    let (window, file, _panel) = open_chooser(cx, "t0534-choose-debug");
    let view = editor_of(cx, window, &file);
    view.update(cx, |view, cx| view.restore_caret(1, 8, cx));
    press(cx, window, "alt-shift-f9");
    draw(cx, window);

    let palette = palette(cx, window);
    let rows = palette.read_with(cx, |palette, _| palette.run_rows_text());
    assert_eq!(
        rows.first().map(|(title, _, _)| title.as_str()),
        Some("initCreationForm()"),
        "the first row is the test under the caret: {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|(title, number, icon)| title == "PetClinicApplication"
                && number.as_deref() == Some("1")
                && *icon == "run/application"),
        "the saved configuration has the icon of its kind and its number: {rows:?}"
    );
    assert_eq!(
        rows.last().map(|(title, _, _)| title.as_str()),
        Some("Edit Configurations..."),
        "the dialog is the last row: {rows:?}"
    );

    let bounds = bounds_of(cx, window, "palette");
    let viewport = window
        .update(cx, |_, window, _| window.viewport_size())
        .unwrap();
    assert!(
        f32::from(bounds.size.height) < f32::from(viewport.height) / 2.,
        "three rows leave the window shorter than half the window: {} of {}",
        f32::from(bounds.size.height),
        f32::from(viewport.height)
    );
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn find_action_finds_debug_and_opens_the_debug_chooser(cx: &mut TestAppContext) {
    let (window, _file, _panel) = open_chooser(cx, "t0534-find-debug");
    open_palette(cx, window, keys::FIND_ACTION);
    type_text(cx, window, "debug");
    draw(cx, window);

    let rows = palette(cx, window).read_with(cx, |palette, _| palette.action_rows_text());
    let expected = keymap::shortcut_label("alt-shift-f9", keymap::platform());
    let found = rows
        .iter()
        .find(|(title, _, _)| title == "Debug...")
        .unwrap_or_else(|| panic!("no Debug... in Find Action: {rows:?}"));
    assert_eq!(
        found.1.as_deref(),
        Some(expected.as_str()),
        "Debug... shows the key of Choose Debug Configuration: {rows:?}"
    );
    let debug_key = keymap::shortcut_label("shift-f9", keymap::platform());
    let named = rows
        .iter()
        .find(|(title, _, _)| title == "Debug 'PetClinicApplication'")
        .unwrap_or_else(|| panic!("no Debug 'PetClinicApplication' in Find Action: {rows:?}"));
    assert_eq!(
        named.1.as_deref(),
        Some(debug_key.as_str()),
        "the row of the selected configuration shows the key of Debug: {rows:?}"
    );

    let all = palette(cx, window).read_with(cx, |palette, _| palette.rows_text());
    let target = all
        .iter()
        .position(|(title, _)| title == "Debug...")
        .unwrap_or_else(|| panic!("no row Debug...: {all:?}"));
    for _ in 0..target {
        press(cx, window, "down");
    }
    press(cx, window, "enter");
    draw(cx, window);

    let opened = palette(cx, window);
    assert!(
        opened.read_with(cx, |palette, _| palette.is_debug_chooser()),
        "Enter opens the debug chooser"
    );
    let chosen = opened.read_with(cx, |palette, _| palette.run_rows_text());
    assert!(
        chosen
            .iter()
            .any(|(title, _, _)| title == "PetClinicApplication"),
        "the chooser lists the configuration: {chosen:?}"
    );
}
