//! The width of the graph column of the Git Log without a window: it follows the lanes
//! of the commits the filter shows, so the log of one file keeps the width of its own
//! lines instead of the width of the whole history. The repository lives in a scratch
//! folder, so the machine is left alone.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use ui_kit::metrics::SPACE_S;
use ui_kit::px;
use vcs::GitRunner;
use workspace::{LOG_TOOL, Workspace};

use crate::git_log::ActiveGitLog;
use crate::window_tests::{bounds_of, draw, open_window, scratch};
use crate::window_tests_git::{git, git_state, wait_for, wait_for_repository};

/// The room one lane of the graph takes, as the panel lays it out.
const LANE_WIDTH: f32 = 12.;

/// `main` with three branches that meet at one octopus merge, and `side` that changes
/// `side.txt` three times with another change between each pair. The log of the file
/// therefore skips the commits that do not touch it.
fn repository(name: &str) -> (PathBuf, GitRunner) {
    let root = scratch(name);
    let git = git();
    git.run(&root, ["init"]).unwrap();
    git.run(&root, ["symbolic-ref", "HEAD", "refs/heads/main"])
        .unwrap();
    git.run(&root, ["config", "user.email", "window-test@example.com"])
        .unwrap();
    git.run(&root, ["config", "user.name", "Window Test"])
        .unwrap();
    fs::write(root.join("main.txt"), "base\n").unwrap();
    git.run(&root, ["add", "."]).unwrap();
    git.run(&root, ["commit", "-m", "base"]).unwrap();

    for branch in ["b1", "b2", "b3"] {
        git.run(&root, ["switch", "-c", branch]).unwrap();
        fs::write(root.join(format!("{branch}.txt")), format!("{branch}\n")).unwrap();
        git.run(&root, ["add", "."]).unwrap();
        git.run(&root, ["commit", "-m", branch]).unwrap();
        git.run(&root, ["switch", "main"]).unwrap();
    }

    git.run(&root, ["switch", "-c", "side"]).unwrap();
    for (file, text, message) in [
        ("side.txt", "one\n", "side one"),
        ("other.txt", "other\n", "side other"),
        ("side.txt", "two\n", "side two"),
        ("other.txt", "other again\n", "side other again"),
        ("side.txt", "three\n", "side three"),
    ] {
        fs::write(root.join(file), text).unwrap();
        git.run(&root, ["add", "."]).unwrap();
        git.run(&root, ["commit", "-m", message]).unwrap();
    }
    git.run(&root, ["switch", "main"]).unwrap();
    fs::write(root.join("main.txt"), "base\nmore\n").unwrap();
    git.run(&root, ["add", "."]).unwrap();
    git.run(&root, ["commit", "-m", "main change"]).unwrap();
    git.run(
        &root,
        [
            "merge",
            "--no-ff",
            "side",
            "b1",
            "b2",
            "b3",
            "-m",
            "merge side and the branches",
        ],
    )
    .unwrap();
    (root, git)
}

fn show_log(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(LOG_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    wait_for(cx, "the commits of the log", |cx| {
        cx.read(|cx| {
            cx.try_global::<ActiveGitLog>()
                .is_some_and(|panel| !panel.0.read(cx).commits().is_empty())
        })
    });
    cx.executor().advance_clock(Duration::from_millis(5000));
    cx.run_until_parked();
    draw(cx, window);
}

fn log<T>(cx: &TestAppContext, read: impl FnOnce(&crate::git_log::GitLogPanel) -> T) -> T {
    cx.read(|cx| read(cx.global::<ActiveGitLog>().0.read(cx)))
}

#[ui_kit::gpui::test]
fn the_graph_column_follows_the_lanes_of_a_file_filter(cx: &mut TestAppContext) {
    let (root, _git) = repository("git-log-graph-width");
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    show_log(cx, window);
    wait_for(cx, "the whole log", |cx| {
        log(cx, |panel| panel.commits().len()) == 11
    });
    draw(cx, window);
    let whole = bounds_of(cx, window, "log-graph-dot-0");
    assert!(
        whole.size.width >= px(LANE_WIDTH * 3.),
        "the octopus merge opens several lanes: {whole:?}"
    );

    let panel = cx.read(|cx| cx.global::<ActiveGitLog>().0.clone());
    panel.update(cx, |panel, cx| panel.show_path(root.join("side.txt"), cx));
    wait_for(cx, "the log of one file", |cx| {
        log(cx, |panel| panel.commits().len()) == 3
    });
    cx.run_until_parked();
    draw(cx, window);

    let graph = bounds_of(cx, window, "log-graph-dot-0");
    let text = bounds_of(cx, window, "log-text-0");
    assert!(
        graph.size.width >= px(LANE_WIDTH),
        "the graph keeps the lane of the file: {graph:?}"
    );
    assert!(
        graph.size.width <= px(LANE_WIDTH * 2.),
        "the log of the file keeps one or two lanes, not the width of the whole history: {graph:?}"
    );
    let gap = text.left() - graph.right();
    assert!(
        gap >= px(SPACE_S - 1.) && gap <= px(SPACE_S + 1.),
        "the subject starts one gap after the graph: {text:?} and {graph:?}"
    );
}
