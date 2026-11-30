//! The rows of code vision stay out of a comparison. The working side of a diff is an
//! editor of the file, and a count above a declaration would add a row that the other side
//! of the diff does not have.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ui_kit::gpui::{self, TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::diff_view::DiffView;
use crate::window_tests::{draw, editor_of, open_path, with_window};
use crate::window_tests_git::{
    git, git_state, repository_with_origin, wait_for, wait_for_repository,
};
use crate::window_tests_lang::{FakeLanguage, open_window_with};

const BASE: &str = "one\nvoid m() {}\n";
const CURRENT: &str = "ONE\nvoid m() {}\n";

/// A repository whose `main.txt` is `BASE` in the last commit and `CURRENT` on disk: the
/// diff has one hunk above the declaration.
fn repository(name: &str) -> PathBuf {
    let (root, _bare, _git) = repository_with_origin(name);
    fs::write(root.join("main.txt"), BASE).unwrap();
    let git = git();
    git.run(&root, ["add", "main.txt"]).unwrap();
    git.run(&root, ["commit", "--allow-empty", "-m", "base"])
        .unwrap();
    fs::write(root.join("main.txt"), CURRENT).unwrap();
    root
}

/// A language that counts the usages of the declaration on the second line.
fn language() -> Arc<FakeLanguage> {
    let language = FakeLanguage::new();
    language.set_code_lens(vec![(
        4,
        "2 usages".to_owned(),
        "show.references".to_owned(),
    )]);
    language
}

/// The editor asks after a pause, as it does for the hints in the text.
fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
}

fn labels(
    cx: &TestAppContext,
    view: &gpui::Entity<editor_view::EditorView>,
) -> Vec<(usize, String)> {
    view.read_with(cx, |view, _| view.code_vision_texts())
}

/// Shows the diff of `path` over the window, and waits for its hunk.
fn open_diff(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    path: &Path,
) -> gpui::Entity<DiffView> {
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    let weak = window.root(cx).unwrap().downgrade();
    let shown = path.to_path_buf();
    with_window(cx, window, move |window, cx| {
        DiffView::open(state.clone(), weak, shown, window, cx);
    });
    cx.run_until_parked();
    draw(cx, window);
    let view = window
        .read_with(cx, |workspace, _| {
            workspace
                .overlay_view()
                .and_then(|view| view.downcast::<DiffView>().ok())
        })
        .unwrap()
        .expect("the diff window is open");
    wait_for(cx, "the changed line", |cx| {
        view.read_with(cx, |view, _| view.hunk_count()) == 1
    });
    settle(cx);
    view
}

#[ui_kit::gpui::test]
fn the_diff_of_an_open_file_shows_no_code_vision_rows_and_the_tab_keeps_its_row(
    cx: &mut TestAppContext,
) {
    let root = repository("compare-vision-tab");
    let main = root.join("main.txt");
    let window = open_window_with(cx, root.clone(), language());
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &main);
    let tab = editor_of(cx, window, &main);
    settle(cx);
    assert_eq!(
        labels(cx, &tab),
        [(1, "2 usages".to_owned())],
        "the tab of the file shows its count"
    );

    let view = open_diff(cx, window, &main);
    let left = view.read_with(cx, |view, _| view.left_editor());
    let right = view.read_with(cx, |view, _| view.right_editor());
    assert_ne!(
        right, tab,
        "the right pane is a view of the document of the tab"
    );
    assert!(labels(cx, &left).is_empty(), "the left pane shows no count");
    assert!(
        labels(cx, &right).is_empty(),
        "the right pane shows no count"
    );
    assert_eq!(
        labels(cx, &tab),
        [(1, "2 usages".to_owned())],
        "the tab keeps its count"
    );
}

#[ui_kit::gpui::test]
fn the_diff_of_a_file_without_a_tab_shows_no_code_vision_rows(cx: &mut TestAppContext) {
    let root = repository("compare-vision-no-tab");
    let main = root.join("main.txt");
    let window = open_window_with(cx, root.clone(), language());
    cx.run_until_parked();
    draw(cx, window);

    let view = open_diff(cx, window, &main);
    let left = view.read_with(cx, |view, _| view.left_editor());
    let right = view.read_with(cx, |view, _| view.right_editor());
    assert!(labels(cx, &left).is_empty(), "the left pane shows no count");
    assert!(
        labels(cx, &right).is_empty(),
        "the right pane shows no count"
    );
}
