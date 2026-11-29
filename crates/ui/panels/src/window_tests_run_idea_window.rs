//! T-0511: the Run window of IDEA. The header names the window and keeps a tab for every
//! run with a cross; the search and the filter stand in the row of the Console tab, so the
//! output starts one row higher; the list of runs fades the icon of a temporary
//! configuration, and the line of a problem follows its message.
//!
//! cargo test -p panels window_tests_run_idea_window

use lang_api::Severity;
use runner::RunConfig;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::metrics::SPACE_M;
use ui_kit::px;
use workspace::{PROBLEMS_TOOL, RUN_TOOL, Workspace};

use crate::problems::{ActiveProblems, Problem};
use crate::window_tests::{bounds_of, click, draw, open_path, open_sample_window};
use crate::window_tests_run::{run_panel, wait_for};

/// The first run of the window: the name of the configuration and one line of output.
const RUN: &str = "PetClinicApplication";

fn has(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &str) -> bool {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    VisualTestContext::from_window(window.into(), cx)
        .debug_bounds(selector)
        .is_some()
}

fn show_tool(cx: &mut TestAppContext, window: WindowHandle<Workspace>, tool: &'static str) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(tool, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

/// A finished run of [`RUN`], as the console leaves it: the tab of the run is in the
/// header and no process runs.
fn seed_run(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    let panel = run_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.seed_run(RUN, &["the program started"]);
        cx.notify();
    });
    cx.run_until_parked();
    draw(cx, window);
}

fn probe(name: &str) -> Option<ui_kit::TestBounds> {
    ui_kit::test_bounds()
        .into_iter()
        .find(|(shown, _)| shown == name)
        .map(|(_, bounds)| bounds)
}

fn config(name: &str) -> RunConfig {
    RunConfig {
        name: name.into(),
        provider: "fixture".into(),
        assemble_first: false,
        settings: Default::default(),
        ..RunConfig::default()
    }
}

#[ui_kit::gpui::test]
fn the_header_names_the_window_and_keeps_the_run_in_a_tab_with_a_cross(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "run-window-tabs");
    show_tool(cx, window, RUN_TOOL);
    seed_run(cx, window);

    let title = probe("run-title").expect("the header names the window");
    assert_eq!(
        title.label.as_deref(),
        Some("Run"),
        "the window is called Run, as IDEA calls it"
    );
    let tab = bounds_of(cx, window, "run-tab-current");
    assert!(tab.size.height > px(0.), "the run of the window has a tab");
    let label = probe("run-tab-current").expect("the tab of the run");
    assert_eq!(
        label.label.as_deref(),
        Some(RUN),
        "the tab names the configuration of the run"
    );
    let cross = bounds_of(cx, window, "run-tab-current-close");
    assert!(
        cross.size.height > px(0.),
        "the tab carries the cross that closes it"
    );
    assert!(
        cross.right() <= tab.right() + px(1.),
        "the cross stands inside the tab: {cross:?} in {tab:?}"
    );
}

#[ui_kit::gpui::test]
fn the_cross_of_a_finished_run_removes_its_tab(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "run-window-close");
    show_tool(cx, window, RUN_TOOL);
    seed_run(cx, window);
    assert!(
        has(cx, window, "run-tab-current"),
        "the run has a tab before the cross is pressed"
    );

    click(cx, window, "run-tab-current-close");
    draw(cx, window);
    assert!(
        !has(cx, window, "run-tab-current"),
        "the tab of the closed run is gone"
    );
    let panel = run_panel(cx);
    assert!(
        panel.read_with(cx, |panel, _| panel.text().is_empty()),
        "the console of the closed run is gone with its tab"
    );
    assert!(
        !has(cx, window, "run-close-confirm"),
        "a finished run closes at once, without a question"
    );
}

/// The search and the filter stand in the row of the Console tab, and the field of the
/// filter takes no row of its own: the output starts where it did.
#[ui_kit::gpui::test]
fn the_search_and_the_filter_share_the_row_of_the_console_tab(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "run-window-tools-row");
    show_tool(cx, window, RUN_TOOL);
    seed_run(cx, window);

    let tab = bounds_of(cx, window, "run-console-tab");
    let find = bounds_of(cx, window, "run-console-find");
    let filter = bounds_of(cx, window, "run-console-filter");
    let same_row = |left: ui_kit::gpui::Bounds<ui_kit::gpui::Pixels>,
                    right: ui_kit::gpui::Bounds<ui_kit::gpui::Pixels>| {
        f32::from(left.center().y - right.center().y).abs() <= 1.
    };
    assert!(
        same_row(tab, find),
        "the magnifier is in the row of the Console tab: {find:?} and {tab:?}"
    );
    assert!(
        same_row(tab, filter),
        "the filter is in the row of the Console tab: {filter:?} and {tab:?}"
    );
    assert!(
        find.left() > tab.right(),
        "the magnifier stands at the right of the tabs"
    );

    let output = bounds_of(cx, window, "scroll-area-run-console");
    click(cx, window, "run-console-filter");
    draw(cx, window);
    let field = bounds_of(cx, window, "run-console-filter-row");
    assert!(
        field.size.height > px(0.),
        "the funnel shows the field of the filter"
    );
    assert!(
        same_row(tab, field),
        "the field of the filter stands in the row of the tabs, not in a row of its own: {field:?} and {tab:?}"
    );
    let after = bounds_of(cx, window, "scroll-area-run-console");
    assert_eq!(
        after.top(),
        output.top(),
        "opening the filter leaves the output where it was, one row below the tabs"
    );
}

/// A tab of an earlier run closes with its cross, and the run of the window keeps its own.
#[ui_kit::gpui::test]
fn the_cross_of_an_earlier_run_removes_its_tab(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "run-window-close-old");
    show_tool(cx, window, RUN_TOOL);
    seed_run(cx, window);
    let panel = run_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.seed_drained_run("First");
        cx.notify();
    });
    draw(cx, window);
    assert!(
        has(cx, window, "run-tab-0"),
        "the earlier run keeps a tab beside the run of the window"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.content_tabs()),
        ["PetClinicApplication".to_owned(), "First".to_owned()],
        "the window lists the run of the window and the earlier one"
    );

    // The cross of a tab shows once its tab has the front, as the editor tabs do.
    click(cx, window, "run-tab-0");
    draw(cx, window);
    click(cx, window, "run-tab-0-close");
    draw(cx, window);
    assert!(
        !has(cx, window, "run-tab-0"),
        "the tab of the closed earlier run is gone"
    );
    assert!(
        has(cx, window, "run-tab-current"),
        "the run of the window keeps its tab"
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.content_tabs()),
        ["PetClinicApplication".to_owned()],
        "the list of tabs loses the closed run alone"
    );
}

/// A temporary configuration is not in the file, so IDEA fades the icon of its row: the
/// text and the icon of a stored configuration stay as they are.
#[ui_kit::gpui::test]
fn a_temporary_configuration_fades_the_icon_of_its_row(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "run-window-temporary-icon");
    let panel = run_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.choose_configuration(config("Stored"), cx)
    });
    panel.update(cx, |panel, cx| panel.save_selected(cx));
    wait_for(cx, "the saved configuration", |cx| {
        let state = panel.read_with(cx, |panel, _| panel.state());
        state.configs.len() == 1 && !state.is_temporary(0)
    });
    panel.update(cx, |panel, cx| {
        panel.choose_configuration(config("Scratch"), cx)
    });
    draw(cx, window);

    click(cx, window, "t-config");
    draw(cx, window);
    let entries = window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .map(<[_]>::to_vec)
                .unwrap_or_default()
        })
        .unwrap();
    let stored = entries
        .iter()
        .find(|entry| entry.label == "Stored")
        .expect("the row of the stored configuration");
    assert!(
        !stored.faded_icon,
        "a stored configuration keeps a solid icon"
    );
    assert!(
        stored.colored_icon,
        "the icon of a run keeps the colours of its file"
    );
    let temporary = entries
        .iter()
        .find(|entry| entry.label == "Scratch")
        .expect("the row of the temporary configuration");
    assert!(
        temporary.faded_icon,
        "a temporary configuration draws its icon see-through"
    );
    assert!(
        temporary.colored_icon,
        "only the icon fades: it keeps the colours of its file"
    );
}

/// The line of a problem follows its message, as IDEA writes `Typo: In word 'Dynex' :49`,
/// rather than standing in a column at the right edge of the window.
#[ui_kit::gpui::test]
fn the_line_of_a_problem_follows_its_message(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "run-window-problem-line");
    let main = root.join("src").join("main.txt");
    open_path(cx, window, &main);
    let problems = cx.update(|cx| cx.global::<ActiveProblems>().0.clone());
    problems.update(cx, |hub, cx| {
        hub.set_file_problems(
            main.clone(),
            vec![Problem {
                line: 48,
                column: 4,
                severity: Severity::Hint,
                message: "Typo: In word 'Dynex'".into(),
            }],
            cx,
        );
    });
    show_tool(cx, window, PROBLEMS_TOOL);

    let row = bounds_of(cx, window, "item-row-0");
    let label = bounds_of(cx, window, "item-0-label");
    let hint = bounds_of(cx, window, "item-0-hint");
    let gap = f32::from(hint.left() - label.right());
    assert!(
        (gap - SPACE_M).abs() < 0.01,
        "the line starts {gap} px after the message, and the row gives {SPACE_M} px"
    );
    let to_label = f32::from(hint.left() - label.right());
    let to_edge = f32::from(row.right() - hint.right());
    assert!(
        to_label < to_edge,
        "the line stands after the text rather than against the right edge: {hint:?} in {row:?}"
    );
}
