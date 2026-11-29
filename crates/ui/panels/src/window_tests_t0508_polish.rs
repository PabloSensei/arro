//! The polish of the Commit window, the Git Log, the Settings tree and the preview of
//! Find in Files, the way IntelliJ IDEA draws them: no Shelve button in the row under the
//! message, a summary that is not cut, the hash column off by default, a selected
//! Settings page without a frame and a coloured preview of a source file.
//!
//! `cargo test -p panels window_tests_t0508_polish`

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use editor_view::Languages;
use ui_kit::gpui;
use ui_kit::gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, Theme, clear_shown_tooltips, px, shown_tooltips};
use workspace::{COMMIT_TOOL, Workspace};

use crate::commit::CommitPanel;
use crate::script::ActiveCommitPanel;
use crate::settings::{PageRowLook, SettingsView, page_row_look};
use crate::window_tests::{
    bounds_of, click, draw, open_window, press, scratch, wait_for_file_index, wait_for_signal,
};
use crate::window_tests_git::{git, git_state, has_selector, wait_for, wait_for_repository};

/// A repository with one commit and its file changed after it.
fn repository(name: &str) -> PathBuf {
    let root = scratch(name);
    let git = git();
    git.run(&root, ["init"]).unwrap();
    git.run(&root, ["symbolic-ref", "HEAD", "refs/heads/main"])
        .unwrap();
    git.run(&root, ["config", "user.email", "window-test@example.com"])
        .unwrap();
    git.run(&root, ["config", "user.name", "Window Test"])
        .unwrap();
    fs::write(root.join("main.txt"), "one\n").unwrap();
    git.run(&root, ["add", "main.txt"]).unwrap();
    git.run(&root, ["commit", "-m", "the first commit"])
        .unwrap();
    fs::write(root.join("main.txt"), "one\ntwo\n").unwrap();
    root
}

fn commit_panel(cx: &TestAppContext) -> Entity<CommitPanel> {
    cx.read(|cx| cx.global::<ActiveCommitPanel>().0.clone())
}

/// Opens the window over the repository, waits for its status and shows the Commit
/// window with its header.
fn open_commit(cx: &mut TestAppContext, name: &str) -> (PathBuf, WindowHandle<Workspace>) {
    let root = repository(name);
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    wait_for(cx, "the changed file", |cx| {
        state.read_with(cx, |state, _| !state.status().files.is_empty())
    });
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(COMMIT_TOOL, window, cx)
        })
        .unwrap();
    let focus = commit_panel(cx).read_with(cx, |panel, _| panel.focus());
    window
        .update(cx, |_, window, cx| window.focus(&focus, cx))
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    (root, window)
}

/// The labels of the menu that is open in the window.
fn menu_labels(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
        .read_with(cx, |workspace, _| {
            workspace
                .menu_entries()
                .map(|entries| {
                    entries
                        .iter()
                        .map(|entry| entry.label.to_string())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

/// Runs the row `label` of the open submenu `parent`, as a click does.
fn invoke_submenu_row(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    parent: &str,
    label: &str,
) {
    let action = window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().and_then(|entries| {
                entries
                    .iter()
                    .find(|entry| entry.label.as_ref() == parent)
                    .and_then(|entry| entry.submenu.iter().find(|row| row.label.as_ref() == label))
                    .and_then(|row| row.on_click.clone())
            })
        })
        .unwrap()
        .unwrap_or_else(|| panic!("{parent} has no row {label}"));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| action(window, cx));
    cx.run_until_parked();
    draw(cx, window);
}

/// Hovers the middle of an element until its tooltip shows, and returns the text of it.
fn hover_text(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) -> String {
    clear_shown_tooltips();
    let bounds = bounds_of(cx, window, selector);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_move(bounds.center(), None, Modifiers::default());
    drop(visual);
    // The first wait shows the tooltip, and the second one lets it become ready.
    for _ in 0..2 {
        draw(cx, window);
        cx.executor()
            .advance_clock(ui_kit::TOOLTIP_DELAY + Duration::from_millis(100));
        cx.run_until_parked();
    }
    draw(cx, window);
    shown_tooltips()
        .into_iter()
        .last()
        .map(|(text, _)| text)
        .unwrap_or_else(|| panic!("{selector} at {bounds:?} shows no tooltip"))
}

#[gpui::test]
fn the_commit_row_has_no_shelve_button_and_the_window_menu_has_it(cx: &mut TestAppContext) {
    let (_root, window) = open_commit(cx, "t0508-commit-menu");

    assert!(
        !has_selector(cx, window, "commit-shelve"),
        "the row under the message keeps Commit and Commit and Push only"
    );
    assert!(has_selector(cx, window, "commit-go"));
    assert!(has_selector(cx, window, "commit-push"));

    // The buttons of a header show under the pointer: the row is hovered first.
    crate::window_tests::click_header_button(cx, window, "commit-header", "commit-options");
    draw(cx, window);
    let labels = menu_labels(cx, window);
    assert!(
        labels.iter().any(|label| label == "Shelve Changes..."),
        "the menu of the window has Shelve Changes: {labels:?}"
    );
}

#[gpui::test]
fn the_summary_of_the_changes_stands_in_the_group_row_and_is_not_cut(cx: &mut TestAppContext) {
    let (_root, window) = open_commit(cx, "t0508-commit-summary");

    let summary = commit_panel(cx).read_with(cx, |panel, cx| panel.summary_text(cx));
    assert!(
        has_selector(cx, window, "commit-summary"),
        "the summary stands in the row of the change list above the tree"
    );
    let row = bounds_of(cx, window, "changelist-active");
    let text = bounds_of(cx, window, "commit-summary");
    assert!(
        text.left() >= row.left() && text.right() <= row.right(),
        "the summary stays inside the group row: {text:?} of {row:?}"
    );
    assert_eq!(
        hover_text(cx, window, "commit-summary"),
        summary,
        "the tooltip of the summary names it whole"
    );
}

#[gpui::test]
fn the_buttons_of_a_narrow_commit_window_do_not_overlap(cx: &mut TestAppContext) {
    let (_root, window) = open_commit(cx, "t0508-commit-narrow");
    // The Commit window is the left dock: four steps make it about 300 logical px wide,
    // the width of the window in the report.
    for _ in 0..4 {
        press(cx, window, "ctrl-shift-left");
    }
    draw(cx, window);

    let panel = bounds_of(cx, window, "commit-panel");
    let commit = bounds_of(cx, window, "commit-go");
    let push = bounds_of(cx, window, "commit-push");
    assert!(
        (290. ..=310.).contains(&f32::from(panel.size.width)),
        "the window is about 300 logical px wide: {panel:?}"
    );
    for (name, button) in [("Commit", commit), ("Commit and Push", push)] {
        assert!(
            button.size.width > px(0.),
            "the {name} button keeps its width: {button:?}"
        );
        assert!(
            button.left() >= panel.left() - px(1.) && button.right() <= panel.right() + px(1.),
            "the {name} button stays inside the window: {button:?} of {panel:?}"
        );
    }
    assert!(
        commit.right() <= push.left(),
        "the buttons do not paint over each other: {commit:?} and {push:?}"
    );
}

#[gpui::test]
fn the_log_hides_the_hash_column_until_show_columns_and_keeps_the_choice(cx: &mut TestAppContext) {
    let root = repository("t0508-log-columns");
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    press(cx, window, "alt-9");
    wait_for(cx, "the log", |cx| has_selector(cx, window, "log-commit-0"));
    cx.executor().advance_clock(Duration::from_millis(5000));
    cx.run_until_parked();
    draw(cx, window);

    assert!(
        !has_selector(cx, window, "log-hash-0"),
        "the hash column is off, as IDEA has it by default"
    );
    assert!(has_selector(cx, window, "log-subject-0"));

    click(cx, window, "log-view-options");
    draw(cx, window);
    let columns = window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().and_then(|entries| {
                entries
                    .iter()
                    .find(|entry| entry.label.as_ref() == "Show Columns")
                    .map(|entry| {
                        entry
                            .submenu
                            .iter()
                            .map(|row| row.label.to_string())
                            .collect::<Vec<_>>()
                    })
            })
        })
        .unwrap()
        .expect("View Options has Show Columns");
    assert_eq!(columns, ["Hash"], "Show Columns lists the hash");
    invoke_submenu_row(cx, window, "Show Columns", "Hash");
    wait_for(cx, "the hash column", |cx| {
        has_selector(cx, window, "log-hash-0")
    });

    let file = root.join(".arro").join("git.toml");
    wait_for(cx, "the saved columns", |_| {
        fs::read_to_string(&file)
            .map(|text| text.contains("log_hash = true"))
            .unwrap_or(false)
    });

    // A new window over the same project opens the column as the user left it.
    let second = open_window(cx, root.clone());
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    press(cx, second, "alt-9");
    wait_for(cx, "the log of the new window", |cx| {
        has_selector(cx, second, "log-commit-0")
    });
    cx.executor().advance_clock(Duration::from_millis(5000));
    cx.run_until_parked();
    draw(cx, second);
    assert!(
        has_selector(cx, second, "log-hash-0"),
        "the hash column survives a new window"
    );
}

#[gpui::test]
fn the_labels_of_a_commit_follow_its_subject(cx: &mut TestAppContext) {
    let root = repository("t0508-log-labels");
    let window = open_window(cx, root);
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    press(cx, window, "alt-9");
    wait_for(cx, "the log", |cx| has_selector(cx, window, "log-commit-0"));
    cx.executor().advance_clock(Duration::from_millis(5000));
    cx.run_until_parked();
    draw(cx, window);
    wait_for(cx, "the settled row", |cx| {
        has_selector(cx, window, "log-labels-0") && has_selector(cx, window, "log-author-0")
    });

    let subject = bounds_of(cx, window, "log-subject-0");
    let labels = bounds_of(cx, window, "log-labels-0");
    assert!(
        labels.left() >= subject.right() - px(1.),
        "the labels follow the subject rather than the end of the column: \
         {labels:?} and {subject:?}"
    );
    assert!(
        labels.left() <= subject.right() + px(16.),
        "the labels stand right after the subject: {labels:?} and {subject:?}"
    );
}

#[gpui::test]
fn the_selected_settings_page_has_no_frame(cx: &mut TestAppContext) {
    let theme = Theme::dark();
    let chosen = page_row_look(true, true, &theme);
    assert_eq!(
        chosen,
        PageRowLook {
            background: Some(theme.selection),
            border: None,
        },
        "the selected page is a filled row with the selection colour and no frame"
    );
    let unfocused = page_row_look(true, false, &theme);
    assert_eq!(unfocused.background, Some(theme.selection_inactive));
    assert_eq!(unfocused.border, None, "no focus frame on the tree");

    let (_root, window) = crate::window_tests::open_sample_window(cx, "t0508-settings-page");
    press(cx, window, "ctrl-alt-s");
    draw(cx, window);
    click(cx, window, "settings-page-appearance");
    draw(cx, window);
    let view = window
        .read_with(cx, |workspace, _| {
            workspace
                .overlay_view()
                .and_then(|view| view.downcast::<SettingsView>().ok())
        })
        .unwrap()
        .expect("the Settings window is open");
    let focused = window
        .update(cx, |_, window, cx| {
            view.read_with(cx, |view, _| view.pages_focused_for_test(window))
        })
        .unwrap();
    assert!(
        focused,
        "a click on a page gives the keys to the tree, so the fill is the active selection"
    );
    assert!(has_selector(cx, window, "settings-page-chosen-appearance"));
}

#[gpui::test]
fn the_preview_of_a_source_file_has_the_keyword_colour_of_the_editor(cx: &mut TestAppContext) {
    let source =
        "package petclinic;\n\n// the owner\nclass Owner {\n    String name = \"pet\";\n}\n";
    let root = scratch("t0508-preview-syntax");
    let (extension, _) = window_language::scratch_file_type();
    fs::write(root.join(format!("Owner.{extension}")), source).unwrap();
    let window = open_window(cx, root);
    cx.run_until_parked();
    draw(cx, window);
    wait_for_file_index(cx);
    cx.update(|cx| {
        cx.set_global(Languages {
            resolve: window_language::language_for,
            templates: |_| None,
        });
    });
    let finder = crate::window_tests_finder_scope::wait_for_finder(cx, window);
    wait_for_signal(cx, "the file list of the dialog", |cx| {
        finder.read_with(cx, |finder, cx| !finder.files().read(cx).is_empty())
    });
    finder.update(cx, |finder, cx| finder.search("Owner", cx));
    wait_for_signal(cx, "the answer of the search", |cx| {
        !finder.read_with(cx, |finder, _| finder.is_searching())
    });
    draw(cx, window);

    let preview = finder.read_with(cx, |finder, _| finder.preview().clone());
    wait_for_signal(cx, "the preview of the selected row", |cx| {
        preview.read_with(cx, |preview, _| preview.is_ready())
    });
    let editor = preview
        .read_with(cx, |preview, _| preview.editor().cloned())
        .expect("the preview has an editor");
    wait_for_signal(cx, "the parse of the preview", |cx| {
        editor.read_with(cx, |view, _| view.syntax_generation() > 0)
    });
    draw(cx, window);

    let theme = cx.update(|cx| *cx.global::<Theme>());
    let runs = preview.read_with(cx, |preview, cx| preview.coloured_runs(cx));
    let colour = |word: &str| {
        runs.iter()
            .find(|(text, _)| text == word)
            .map(|(_, color)| *color)
            .unwrap_or_else(|| panic!("the preview paints {word}: {runs:?}"))
    };
    assert_eq!(
        colour("class"),
        theme.keyword,
        "the keyword of the source file takes the keyword colour of the editor theme"
    );
    assert_eq!(
        colour("\"pet\""),
        theme.string,
        "a string keeps the string colour"
    );
    assert!(
        runs.iter()
            .any(|(text, color)| text.contains("the owner") && *color == theme.comment),
        "the comment keeps the comment colour: {runs:?}"
    );

    // The match of the search is painted over the syntax colours.
    let marked = preview
        .read_with(cx, |preview, _| preview.highlight_text())
        .expect("the selected match is painted");
    assert!(
        marked.eq_ignore_ascii_case("owner"),
        "the selected match is still marked: {marked}"
    );
}
