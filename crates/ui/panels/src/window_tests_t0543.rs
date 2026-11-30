//! The widgets of the title bar give way before the window buttons: a long branch and a
//! long run configuration are cut with an ellipsis at a cap of their own, so that the
//! cross of the window stays inside the window at any width a test opens.

use std::sync::Arc;
use std::time::Duration;

use proc_sup::ProcessSpec;
use project_model::ProjectModel;
use runner::{RunConfig, RunConfigProvider, RunPlan};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle, px, size};
use workspace::Workspace;

use crate::window_tests::{bounds_of, draw, sample_project};
use crate::window_tests_run::{open_with, run_panel, setup, wait_for};
use crate::window_tests_tooltips::hover;

/// A branch longer than the cap of the branch widget: the title bar cuts it with an ellipsis.
const BRANCH: &str = "feature/some/very/long/branch/name/for/the/test";
/// A configuration longer than the cap of the configuration widget.
const CONFIG: &str = "PetClinicApplicationWithAnExtremelyLongConfigurationName";
/// The widest the title bar draws these two widgets, in logical pixels.
const BRANCH_MAX: f32 = 200.;
const CONFIG_MAX: f32 = 220.;

struct LongConfig;

impl RunConfigProvider for LongConfig {
    fn id(&self) -> &'static str {
        "fixture"
    }

    fn discover(&self, _: &ProjectModel) -> base::Result<Vec<RunConfig>> {
        Ok(vec![RunConfig {
            name: CONFIG.to_owned(),
            provider: "fixture".to_owned(),
            assemble_first: false,
            settings: Default::default(),
            ..RunConfig::default()
        }])
    }

    fn plan(&self, _: &RunConfig, _: &ProjectModel) -> base::Result<RunPlan> {
        Ok(RunPlan {
            before: None,
            program: ProcessSpec::new("cmd").args(["/d", "/c", "exit", "0"]),
            grace: Duration::from_secs(1),
        })
    }
}

/// A window with the long branch and the long configuration selected, ready to measure.
fn long_titles(cx: &mut TestAppContext, name: &str) -> WindowHandle<Workspace> {
    let root = sample_project(name);
    let mut project = setup(&root);
    project.providers = vec![Arc::new(LongConfig)];
    let window = open_with(cx, &root, project);
    let panel = run_panel(cx);
    wait_for(cx, "a run configuration", |cx| {
        !panel.read_with(cx, |panel, _| panel.state().configs.is_empty())
    });
    assert!(
        panel.update(cx, |panel, cx| panel.select_named(CONFIG, cx)),
        "the long configuration is in the run list"
    );
    window
        .update(cx, |workspace, _, cx| {
            workspace.set_branch(Some(BRANCH.to_owned()), cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    window
}

fn resize(cx: &mut TestAppContext, window: WindowHandle<Workspace>, width: f32) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.resize(size(px(width), px(1000.)));
        window.bounds_changed(cx);
    });
    cx.run_until_parked();
    draw(cx, window);
}

fn width(bounds: ui_kit::gpui::Bounds<ui_kit::gpui::Pixels>) -> f32 {
    f32::from(bounds.size.width)
}

fn right(bounds: ui_kit::gpui::Bounds<ui_kit::gpui::Pixels>) -> f32 {
    f32::from(bounds.right())
}

/// Every widget of the title bar and the cross of the window stay inside the toolbar, and
/// the two named widgets keep their caps.
fn assert_titles_fit(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    assert_titles_fit_at_least(cx, window, 0.5);
}

/// The same, with the share of its cap that each named widget keeps at least.
fn assert_titles_fit_at_least(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    share: f32,
) {
    let toolbar = bounds_of(cx, window, "toolbar");
    for selector in [
        "t-project",
        "t-branch",
        "t-config",
        "w-min",
        "w-max",
        "w-close",
    ] {
        let bounds = bounds_of(cx, window, selector);
        assert!(
            f32::from(bounds.left()) >= 0. && right(bounds) <= right(toolbar) + 0.5,
            "{selector} leaves the window: {bounds:?} outside the toolbar {toolbar:?}"
        );
    }
    let branch = bounds_of(cx, window, "t-branch");
    assert!(
        width(branch) <= BRANCH_MAX + 0.5 && width(branch) > BRANCH_MAX * share,
        "the long branch is cut at its cap, not dropped: {branch:?}"
    );
    let config = bounds_of(cx, window, "t-config");
    assert!(
        width(config) <= CONFIG_MAX + 0.5 && width(config) > CONFIG_MAX * share,
        "the long configuration is cut at its cap, not dropped: {config:?}"
    );
}

#[ui_kit::gpui::test]
fn a_wide_window_keeps_the_window_buttons_inside(cx: &mut TestAppContext) {
    let window = long_titles(cx, "t0543-wide");
    resize(cx, window, 1600.);
    assert_titles_fit(cx, window);
}

#[ui_kit::gpui::test]
fn a_narrow_window_keeps_the_window_buttons_inside(cx: &mut TestAppContext) {
    let window = long_titles(cx, "t0543-narrow");
    resize(cx, window, 1000.);
    assert_titles_fit(cx, window);
}

/// The width a window of the report reaches on a screen of two device pixels per point:
/// the widgets give way there too.
#[ui_kit::gpui::test]
fn a_compact_window_keeps_the_window_buttons_inside(cx: &mut TestAppContext) {
    let window = long_titles(cx, "t0543-compact");
    resize(cx, window, 800.);
    // So narrow a bar has no room for both names at half their caps next to the project:
    // every name gives way there, and each keeps a part of itself.
    assert_titles_fit_at_least(cx, window, 0.3);
}

#[ui_kit::gpui::test]
fn a_cut_title_shows_the_whole_name_in_its_tooltip(cx: &mut TestAppContext) {
    let window = long_titles(cx, "t0543-tooltips");
    resize(cx, window, 1000.);

    let (branch, branch_key) = hover(cx, window, "t-branch");
    assert_eq!(branch, BRANCH, "the tooltip names the whole branch");
    assert_eq!(branch_key, None, "the branch has no key");

    let (config, config_key) = hover(cx, window, "t-config");
    assert_eq!(config, CONFIG, "the tooltip names the whole configuration");
    assert_eq!(config_key, None, "the configuration has no key");
}
