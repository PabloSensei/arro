//! Local History: Put Label from the project tree marks the file or folder of the row,
//! independent of the active editor, while the command marks the active file or the root.

use std::path::Path;

use ui_kit::Modifiers;
use ui_kit::gpui;
use ui_kit::gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::project::ActiveProjectPanel;
use crate::window_tests::{
    bounds_of, draw, editor_of, open_path, open_window, press, sample_project, type_text,
    wait_for_signal,
};
use crate::window_tests_menus::{click_menu_path, show_project};

fn right_click(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) {
    let position = bounds_of(cx, window, selector).center();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    draw(cx, window);
}

fn wait_for_tree_row(cx: &mut TestAppContext, path: &Path) {
    let panel = cx.update(|cx| cx.global::<ActiveProjectPanel>().0.clone());
    wait_for_signal(cx, "the project tree row", |cx| {
        panel.read_with(cx, |panel, _| panel.tree().index_of(path).is_some())
    });
}

fn open_put_label_from_tree(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    row: &'static str,
) {
    right_click(cx, window, row);
    click_menu_path(cx, window, &["Local History", "Put Label..."]);
    draw(cx, window);
}

fn run_command(cx: &mut TestAppContext, window: WindowHandle<Workspace>, id: &str) {
    let ran = window
        .update(cx, |workspace, window, cx| {
            workspace.run_command(id, window, cx)
        })
        .unwrap();
    assert!(ran, "{id} is not a registered command");
    cx.run_until_parked();
    draw(cx, window);
}

fn has_label(cx: &mut TestAppContext, path: &Path, label: &str) -> bool {
    cx.update(|cx| {
        crate::history::get(cx).is_some_and(|history| {
            history
                .file_history(path)
                .iter()
                .any(|revision| revision.label.as_deref() == Some(label))
        })
    })
}

fn version_lines(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| crate::history_view::report(cx))
        .into_iter()
        .filter(|line| line.starts_with("history-version"))
        .collect()
}

fn wait_for_history(cx: &mut TestAppContext) {
    wait_for_signal(cx, "the local history", |cx| {
        cx.update(|cx| crate::history::get(cx).is_some())
    });
}

#[gpui::test]
fn window_tests_t0579_tree_put_label_marks_the_file_row_not_the_root(cx: &mut TestAppContext) {
    let root = sample_project("t0579-file-label");
    let readme = root.join("README.txt");
    let main = root.join("src").join("main.txt");
    let window = open_window(cx, root.clone());
    wait_for_history(cx);
    show_project(cx, window);
    wait_for_tree_row(cx, &readme);
    wait_for_tree_row(cx, &root.join("src"));

    // An editor of another file stays active; the tree row decides the label path.
    open_path(cx, window, &main);
    let view = editor_of(cx, window, &main);
    view.update(cx, |view, cx| {
        view.replace_text(0..5, "saved", cx);
        assert!(view.save_blocking(cx).is_none());
    });
    wait_for_signal(cx, "the saved version", |cx| {
        cx.update(|cx| {
            crate::history::get(cx).is_some_and(|history| !history.file_history(&main).is_empty())
        })
    });
    show_project(cx, window);

    // An empty label records nothing and leaves the prompt open.
    open_put_label_from_tree(cx, window, "tree-row-README.txt");
    press(cx, window, "enter");
    draw(cx, window);
    cx.run_until_parked();
    assert!(
        !has_label(cx, &readme, "") && !has_label(cx, &main, ""),
        "an empty label is not recorded"
    );
    press(cx, window, "escape");
    draw(cx, window);

    open_put_label_from_tree(cx, window, "tree-row-README.txt");
    type_text(cx, window, "file-mark");
    press(cx, window, "enter");
    wait_for_signal(cx, "the label on the file row", |cx| {
        has_label(cx, &readme, "file-mark")
    });
    let (on_readme, on_main, label_path) = cx.update(|cx| {
        let history = crate::history::get(cx).unwrap();
        let revisions = history.file_history(&readme);
        let label = revisions
            .iter()
            .find(|revision| revision.label.as_deref() == Some("file-mark"))
            .map(|revision| revision.path.clone());
        (
            revisions
                .iter()
                .any(|revision| revision.label.as_deref() == Some("file-mark")),
            history
                .file_history(&main)
                .iter()
                .any(|revision| revision.label.as_deref() == Some("file-mark")),
            label,
        )
    });
    assert!(on_readme, "the file keeps the label");
    assert_eq!(label_path.as_deref(), Some(readme.as_path()));
    assert!(!on_main, "another file does not see the label");

    // The history window of that file shows the label; the other file does not.
    open_path(cx, window, &readme);
    run_command(cx, window, "local_history.show");
    wait_for_signal(cx, "the label in the history window", |cx| {
        version_lines(cx)
            .iter()
            .any(|line| line.contains("Label: file-mark"))
    });
    press(cx, window, "escape");
    draw(cx, window);

    open_path(cx, window, &main);
    run_command(cx, window, "local_history.show");
    let lines = version_lines(cx);
    assert!(
        lines.iter().any(|line| line.contains("Saved")),
        "the history window lists the saved version: {lines:?}"
    );
    assert!(
        lines.iter().all(|line| !line.contains("file-mark")),
        "another file's history has no file-mark: {lines:?}"
    );
    press(cx, window, "escape");
    draw(cx, window);
}

#[gpui::test]
fn window_tests_t0579_tree_put_label_marks_the_folder_row_and_shows_in_its_files(
    cx: &mut TestAppContext,
) {
    let root = sample_project("t0579-folder-label");
    let readme = root.join("README.txt");
    let src = root.join("src");
    let main = src.join("main.txt");
    let window = open_window(cx, root.clone());
    wait_for_history(cx);
    show_project(cx, window);
    wait_for_tree_row(cx, &readme);
    wait_for_tree_row(cx, &src);

    // The README stays open in the editor while the folder row takes the label.
    open_path(cx, window, &readme);
    show_project(cx, window);
    open_put_label_from_tree(cx, window, "tree-row-src");
    type_text(cx, window, "folder-mark");
    press(cx, window, "enter");
    wait_for_signal(cx, "the label on the folder row", |cx| {
        has_label(cx, &main, "folder-mark")
    });
    assert!(
        !has_label(cx, &readme, "folder-mark"),
        "a file outside the folder does not see its label"
    );

    open_path(cx, window, &main);
    run_command(cx, window, "local_history.show");
    wait_for_signal(cx, "the label in the file history", |cx| {
        version_lines(cx)
            .iter()
            .any(|line| line.contains("Label: folder-mark"))
    });
    // The Labels switch keeps the label rows alone.
    crate::window_tests::click(cx, window, "history-only-labels");
    draw(cx, window);
    let lines = version_lines(cx);
    assert!(
        !lines.is_empty() && lines.iter().all(|line| line.contains("Label:")),
        "the labels alone are left: {lines:?}"
    );
    press(cx, window, "escape");
    draw(cx, window);
}

#[gpui::test]
fn window_tests_t0579_put_label_command_marks_the_active_file(cx: &mut TestAppContext) {
    let root = sample_project("t0579-command-file");
    let readme = root.join("README.txt");
    let main = root.join("src").join("main.txt");
    let window = open_window(cx, root.clone());
    wait_for_history(cx);
    open_path(cx, window, &main);
    run_command(cx, window, "local_history.put_label");
    type_text(cx, window, "editor-mark");
    press(cx, window, "enter");
    wait_for_signal(cx, "the label of the active editor", |cx| {
        has_label(cx, &main, "editor-mark")
    });
    assert!(
        !has_label(cx, &readme, "editor-mark"),
        "another file does not see the editor label"
    );
}

#[gpui::test]
fn window_tests_t0579_put_label_command_without_an_editor_marks_the_root(cx: &mut TestAppContext) {
    let root = sample_project("t0579-command-root");
    let window = open_window(cx, root.clone());
    wait_for_history(cx);
    let active = window
        .read_with(cx, |workspace, _| workspace.active_editor().is_some())
        .unwrap();
    assert!(!active, "no editor is open yet");

    run_command(cx, window, "local_history.put_label");
    type_text(cx, window, "root-mark");
    press(cx, window, "enter");
    wait_for_signal(cx, "the label of the root", |cx| {
        cx.update(|cx| {
            crate::history::get(cx).is_some_and(|history| {
                history.folder_history(&root).iter().any(|revision| {
                    revision.label.as_deref() == Some("root-mark") && revision.path == root
                })
            })
        })
    });
}
