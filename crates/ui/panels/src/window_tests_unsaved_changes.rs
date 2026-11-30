//! An edit of a file shows in the changes before the file is saved, as IDEA lists a file as
//! modified as soon as its text differs from the last commit.

use std::fs;

use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::{editor_of, open_path, open_window};
use crate::window_tests_git::{git_state, repository_with_origin, wait_for, wait_for_repository};

fn listed(cx: &mut TestAppContext, state: &ui_kit::gpui::Entity<crate::git::GitState>) -> bool {
    state.read_with(cx, |state, _| {
        state
            .status()
            .files
            .iter()
            .any(|file| file.path == "main.txt")
    })
}

#[ui_kit::gpui::test]
fn an_unsaved_edit_lists_its_file_until_the_text_is_the_committed_one_again(
    cx: &mut TestAppContext,
) {
    let (root, _bare, _git) = repository_with_origin("unsaved-edit-listed");
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    let path = root.join("main.txt");
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);
    assert!(!listed(cx, &state), "a clean file is no change");

    view.update(cx, |view, cx| view.replace_text(0..5, "edited", cx));
    wait_for(cx, "the edited file in the changes", |cx| {
        listed(cx, &state)
    });
    assert_eq!(
        fs::read_to_string(&path).unwrap().replace("\r\n", "\n"),
        "alpha\nbeta\n",
        "the file on disk is not saved yet"
    );
    assert!(
        state.read_with(cx, |state, _| state.has_local_changes()),
        "the window counts the edit as a change"
    );

    view.update(cx, |view, cx| view.replace_text(0..6, "alpha", cx));
    wait_for(cx, "the file to leave the changes", |cx| {
        !listed(cx, &state)
    });
}
