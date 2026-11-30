//! T-0535: the Repository Diff opens on its first difference. A file of 200 lines with one
//! difference on line 150 shows that line on both sides, and the caret of the focused pane
//! stands on it; the next and previous difference keys bring each difference into sight.
//!
//! `cargo test -p panels window_tests_t0535`

use std::fs;
use std::path::Path;

use editor_view::EditorView;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::diff_view::DiffView;
use crate::window_tests::{draw, open_path, open_window, press, with_window};
use crate::window_tests_git::{git, git_state, repository_with_origin, wait_for};

/// A file of 200 lines, each named by its number, except the lines in `changed`.
fn numbered(changed: &[usize]) -> String {
    (0..200)
        .map(|line| {
            if changed.contains(&line) {
                format!("changed {line}\n")
            } else {
                format!("line {line}\n")
            }
        })
        .collect()
}

/// Commits `text` to `path` in the scratch repository.
fn commit_file(root: &Path, path: &str, text: &str) {
    fs::write(root.join(path), text).unwrap();
    let git = git();
    git.run(root, ["add", path]).unwrap();
    git.run(root, ["commit", "-m", path]).unwrap();
}

/// Opens the diff of `path` as Local Changes does, and lets the window settle.
fn open_diff(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    path: &Path,
) -> gpui::Entity<DiffView> {
    let state = git_state(cx);
    wait_for(cx, "the repository", |cx| {
        state.read_with(cx, |state, _| state.repo().is_some())
    });
    let weak = window.root(cx).unwrap().downgrade();
    let files = vec![path.to_path_buf()];
    with_window(cx, window, move |window, cx| {
        DiffView::open_list(state.clone(), weak, files, 0, window, cx);
    });
    cx.run_until_parked();
    draw(cx, window);
    window
        .read_with(cx, |workspace, _| {
            workspace
                .overlay_view()
                .and_then(|view| view.downcast::<DiffView>().ok())
        })
        .unwrap()
        .expect("the diff popup is open")
}

/// Draws the window, runs the callbacks that its frame scheduled for the next one, and draws
/// again: the window reveals its first difference in the frame after the one that lays out
/// the panes.
fn settle(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    draw(cx, window);
    window
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    draw(cx, window);
}

/// Whether the last frame painted `line` of `editor` inside the pane of the editor.
fn shows(cx: &TestAppContext, editor: &gpui::Entity<EditorView>, line: usize) -> bool {
    editor.read_with(cx, |editor, _| {
        match (editor.line_bounds(line), editor.editor_bounds()) {
            (Some(row), Some(area)) => row.top() >= area.top() && row.bottom() <= area.bottom(),
            _ => false,
        }
    })
}

#[ui_kit::gpui::test]
fn the_diff_opens_on_the_first_difference_on_both_sides(cx: &mut TestAppContext) {
    let (root, _bare, _git) = repository_with_origin("diff-t0535-open");
    commit_file(&root, "long.txt", &numbered(&[]));
    let path = root.join("long.txt");
    fs::write(&path, numbered(&[149])).unwrap();
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    // The file is open in a tab, so the right pane is a view of the document of the tab.
    open_path(cx, window, &path);
    let view = open_diff(cx, window, &path);
    wait_for(cx, "the difference", |cx| {
        view.read_with(cx, |view, _| view.hunk_count()) == 1
    });
    settle(cx, window);

    let (left, right) = view.read_with(cx, |view, _| (view.left_editor(), view.right_editor()));
    assert!(shows(cx, &left, 149), "the left pane shows line 150");
    assert!(shows(cx, &right, 149), "the right pane shows line 150");
    assert!(
        !shows(cx, &right, 0),
        "the panes did not stay on the first line"
    );
    assert_eq!(
        right.read_with(cx, |editor, _| editor.caret()),
        (149, 0),
        "the caret of the focused pane stands on the difference"
    );
}

#[ui_kit::gpui::test]
fn the_next_and_previous_difference_keys_bring_each_one_into_sight(cx: &mut TestAppContext) {
    let (root, _bare, _git) = repository_with_origin("diff-t0535-walk");
    commit_file(&root, "long.txt", &numbered(&[]));
    let path = root.join("long.txt");
    fs::write(&path, numbered(&[19, 149])).unwrap();
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    open_path(cx, window, &path);
    let view = open_diff(cx, window, &path);
    wait_for(cx, "the two differences", |cx| {
        view.read_with(cx, |view, _| view.hunk_count()) == 2
    });
    settle(cx, window);
    let (left, right) = view.read_with(cx, |view, _| (view.left_editor(), view.right_editor()));
    assert!(shows(cx, &left, 19), "the first difference is in sight");
    assert!(shows(cx, &right, 19), "the first difference is in sight");

    press(cx, window, "f7");
    draw(cx, window);
    assert_eq!(view.read_with(cx, |view, _| view.hunk_index()), 1);
    assert!(
        shows(cx, &left, 149),
        "F7 brings the second difference into sight"
    );
    assert!(
        shows(cx, &right, 149),
        "F7 brings the second difference into sight"
    );

    press(cx, window, "shift-f7");
    draw(cx, window);
    assert_eq!(view.read_with(cx, |view, _| view.hunk_index()), 0);
    assert!(
        shows(cx, &left, 19),
        "Shift+F7 brings the first difference back"
    );
    assert!(
        shows(cx, &right, 19),
        "Shift+F7 brings the first difference back"
    );
}
