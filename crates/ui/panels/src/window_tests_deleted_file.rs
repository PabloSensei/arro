//! A tab whose file is gone from disk. A clean tab closes. A tab with unsaved text keeps it
//! behind the deleted bar until a save writes the file again. Shelve closes the tab of an
//! untracked file it takes off the disk.

use std::fs;
use std::path::Path;

use fs_watch::FsChange;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{COMMIT_TOOL, Workspace};

use crate::script::ActiveCommitPanel;
use crate::window_tests::{buffer_of, draw, editor_of, open_path, open_sample_window, open_window};
use crate::window_tests_git::{
    git_state, has_selector, repository_with_origin, wait_for, wait_for_repository,
};

/// The watcher's report of a removed file, as the window receives it.
fn file_removed(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    let changes = [FsChange::Removed(path.to_path_buf())];
    window
        .update(cx, |workspace, _, cx| {
            crate::disk_changed(workspace, &changes, cx)
        })
        .unwrap();
    settle(cx);
}

/// Lets the editor read the disk and wait out the moment a save leaves no file.
fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
}

/// Whether a tab of a file with this name is open in any group.
fn tab_open(cx: &TestAppContext, window: WindowHandle<Workspace>, name: &str) -> bool {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .tab_titles()
                .iter()
                .flatten()
                .any(|title| title.contains(name))
        })
        .unwrap()
}

#[ui_kit::gpui::test]
fn a_clean_tab_closes_when_its_file_is_deleted_on_disk(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "deleted-clean-tab");
    let path = root.join("src").join("main.txt");
    open_path(cx, window, &path);
    assert!(tab_open(cx, window, "main.txt"));

    fs::remove_file(&path).unwrap();
    file_removed(cx, window, &path);

    assert!(
        !tab_open(cx, window, "main.txt"),
        "the tab of a file that is gone closes"
    );
}

#[ui_kit::gpui::test]
fn a_file_gone_only_for_a_moment_keeps_its_tab(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "deleted-moment-tab");
    let path = root.join("src").join("main.txt");
    open_path(cx, window, &path);

    // A save that renames a new file over the old one leaves no file for a moment.
    fs::remove_file(&path).unwrap();
    let changes = [FsChange::Removed(path.clone())];
    window
        .update(cx, |workspace, _, cx| {
            crate::disk_changed(workspace, &changes, cx)
        })
        .unwrap();
    cx.run_until_parked();
    fs::write(
        &path,
        "alpha
beta
",
    )
    .unwrap();
    settle(cx);

    assert!(
        tab_open(cx, window, "main.txt"),
        "a file that is back a moment later keeps its tab"
    );
}

#[ui_kit::gpui::test]
fn a_tab_with_unsaved_text_keeps_it_until_a_save_writes_the_file_again(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "deleted-dirty-tab");
    let path = root.join("src").join("main.txt");
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);
    view.update(cx, |view, cx| view.replace_text(0..5, "edited", cx));
    assert!(view.read_with(cx, |view, _| view.is_dirty()));

    fs::remove_file(&path).unwrap();
    file_removed(cx, window, &path);

    assert!(
        tab_open(cx, window, "main.txt"),
        "a tab with unsaved text stays open"
    );
    assert!(view.read_with(cx, |view, _| view.deleted_on_disk()));
    assert_eq!(buffer_of(cx, &view), "edited\nbeta\n");
    draw(cx, window);
    assert!(
        has_selector(cx, window, "editor-deleted-bar"),
        "the bar says the file was deleted on disk"
    );

    view.update(cx, |view, cx| view.save(cx));
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "edited\nbeta\n",
        "Save writes the file again"
    );
    assert!(!view.read_with(cx, |view, _| view.deleted_on_disk()));
}

#[ui_kit::gpui::test]
fn shelving_an_untracked_file_closes_its_tab(cx: &mut TestAppContext) {
    let (root, _bare, _git) = repository_with_origin("deleted-shelve-tab");
    fs::write(root.join("new.txt"), "fresh\n").unwrap();
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    wait_for(cx, "the untracked file", |cx| {
        state.read_with(cx, |state, _| !state.status().files.is_empty())
    });
    let path = root.join("new.txt");
    open_path(cx, window, &path);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(COMMIT_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);

    let panel = cx.read(|cx| cx.global::<ActiveCommitPanel>().0.clone());
    panel.update(cx, |panel, cx| panel.set_checked("new.txt", true, cx));
    panel.update(cx, |panel, cx| panel.shelve(cx));
    wait_for(cx, "the shelf", |cx| {
        panel.read_with(cx, |panel, _| panel.shelves().len() == 1)
    });
    settle(cx);

    assert!(
        !path.exists(),
        "Shelve took the untracked file off the disk"
    );
    assert!(
        !tab_open(cx, window, "new.txt"),
        "the tab of the shelved file closes"
    );
}
