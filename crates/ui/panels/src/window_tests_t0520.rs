//! T-0520: Local Changes in one place, unversioned files with Add to VCS, and the Stash tab
//! of the Commit window. The setting picks between the Commit window and the Git window, new
//! files reach the tree without a manual Refresh, and the stash list, its files and the diff
//! preview work on a repository of the test.

use std::fs;
use std::path::{Path, PathBuf};

use ui_kit::Theme;
use ui_kit::gpui;
use ui_kit::gpui::{Entity, TestAppContext, WindowHandle};
use vcs::Change;
use workspace::{COMMIT_TOOL, LOG_TOOL, PROJECT_TOOL, Workspace};

use crate::commit::{CommitPanel, Tab};
use crate::git::{GitState, Kind};
use crate::git_log::GitTab;
use crate::project::ActiveProjectPanel;
use crate::script::ActiveCommitPanel;
use crate::settings::SettingsView;
use crate::settings_catalog::SettingsPage;
use crate::window_tests::{
    bounds_of, click, draw, open_sample_window, press, scratch, type_text, with_window,
};
use crate::window_tests_git::{git, git_state, has_selector, wait_for, wait_for_repository};
use crate::window_tests_git_log_icons::open_window_with_icons;
use crate::window_tests_git_window::{log, open_log, use_git_window_tabs};

/// A repository with a committed file and a changed one, so the trees have a row to show.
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
    fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
    fs::write(root.join("ignored.txt"), "ignored\n").unwrap();
    git.run(&root, ["add", "main.txt", ".gitignore"]).unwrap();
    git.run(&root, ["commit", "-m", "base"]).unwrap();
    fs::write(root.join("main.txt"), "two\n").unwrap();
    fs::write(root.join("ignored.txt"), "ignored again\n").unwrap();
    root
}

fn commit_panel(cx: &TestAppContext) -> Entity<CommitPanel> {
    cx.read(|cx| cx.global::<ActiveCommitPanel>().0.clone())
}

fn show_commit(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(COMMIT_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let focus = commit_panel(cx).read_with(cx, |panel, _| panel.focus());
    window
        .update(cx, |_, window, cx| window.focus(&focus, cx))
        .unwrap();
    draw(cx, window);
}

fn summary(cx: &TestAppContext) -> Vec<String> {
    commit_panel(cx).read_with(cx, |panel, cx| panel.tree_summary(cx))
}

fn open(
    cx: &mut TestAppContext,
    name: &str,
) -> (PathBuf, WindowHandle<Workspace>, Entity<GitState>) {
    let root = repository(name);
    let window = open_window_with_icons(cx, root.clone());
    cx.run_until_parked();
    let state = git_state(cx);
    wait_for_repository(cx, &state);
    wait_for(cx, "the changed file", |cx| {
        state.read_with(cx, |state, _| {
            state
                .status()
                .files
                .iter()
                .any(|file| file.path == "main.txt")
        })
    });
    (root, window, state)
}

fn index_of(state: &Entity<GitState>, cx: &TestAppContext, path: &str) -> usize {
    state.read_with(cx, |state, _| {
        state
            .status()
            .files
            .iter()
            .position(|file| file.path == path)
            .unwrap_or_else(|| panic!("the status has no file {path}"))
    })
}

#[ui_kit::gpui::test]
fn the_default_setting_keeps_local_changes_in_the_commit_window(cx: &mut TestAppContext) {
    let (_root, window, _state) = open(cx, "t0520-default");
    draw(cx, window);

    assert!(
        has_selector(cx, window, "stripe-s-commit"),
        "the Commit button of the left stripe exists with the setting on"
    );
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(LOG_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    assert!(
        !has_selector(cx, window, "git-tab-local"),
        "the Git window has no Local Changes tab while the Commit window holds them"
    );
    assert!(has_selector(cx, window, "git-tab-log"));

    show_commit(cx, window);
    assert!(
        has_selector(cx, window, "commit-panel"),
        "the Commit window draws the changes"
    );
}

#[ui_kit::gpui::test]
fn the_setting_moves_local_changes_to_the_git_window_without_a_restart(cx: &mut TestAppContext) {
    let (_root, window, _state) = open(cx, "t0520-switch");
    show_commit(cx, window);
    assert!(has_selector(cx, window, "commit-panel"));

    use_git_window_tabs(cx, window);
    draw(cx, window);
    assert!(
        !window
            .update(cx, |workspace, _, _| workspace.tool_open(COMMIT_TOOL))
            .unwrap(),
        "the setting closes the Commit tool window"
    );
    assert!(
        !has_selector(cx, window, "stripe-s-commit"),
        "the stripe loses the Commit button too"
    );

    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(LOG_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    for tab in ["git-tab-local", "git-tab-shelf", "git-tab-stash"] {
        assert!(
            has_selector(cx, window, tab),
            "the Git window has the {tab} tab with the setting off"
        );
    }

    press(cx, window, "alt-0");
    draw(cx, window);
    assert!(
        !window
            .update(cx, |workspace, _, _| workspace.tool_open(COMMIT_TOOL))
            .unwrap(),
        "Alt+0 does not open the Commit window with the setting off"
    );

    click(cx, window, "git-tab-local");
    wait_for(cx, "the Local Changes tab", |cx| {
        log(cx, |panel| panel.tab()) == GitTab::LocalChanges
    });
    assert!(
        has_selector(cx, window, "commit-panel-local"),
        "Local Changes shows the same tree and message"
    );

    click(cx, window, "git-tab-log");
    press(cx, window, "ctrl-k");
    wait_for(cx, "Ctrl+K opens Local Changes", |cx| {
        log(cx, |panel| panel.tab()) == GitTab::LocalChanges
            && window
                .read_with(cx, |workspace, _| workspace.tool_open(LOG_TOOL))
                .unwrap()
    });

    // The switch back applies at once: the Commit window and its button return, and the
    // Git window loses the tabs of the changes.
    window
        .update(cx, |workspace, _, cx| {
            workspace.update_settings(|settings| settings.git_non_modal_commit = true, cx)
        })
        .unwrap();
    draw(cx, window);
    assert!(has_selector(cx, window, "stripe-s-commit"));
    for tab in ["git-tab-local", "git-tab-shelf", "git-tab-stash"] {
        assert!(
            !has_selector(cx, window, tab),
            "the {tab} tab leaves the Git window with the setting on"
        );
    }
    wait_for(cx, "the Log tab after the switch", |cx| {
        log(cx, |panel| panel.tab()) == GitTab::Log
    });
}

#[ui_kit::gpui::test]
fn the_settings_search_finds_the_non_modal_commit_interface(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "t0520-settings");
    window
        .update(cx, |workspace, window, cx| {
            SettingsView::show_at(workspace, window, cx, Some("git_non_modal_commit"));
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    let chosen = |page: SettingsPage| {
        Box::leak(
            format!(
                "settings-page-chosen-{}",
                page.title().to_lowercase().replace(' ', "-")
            )
            .into_boxed_str(),
        )
    };
    assert!(
        has_selector(cx, window, chosen(SettingsPage::Git)),
        "the window opens on Version Control | Git"
    );
    assert!(
        has_selector(cx, window, "settings-git-non-modal-commit"),
        "the row of the setting is drawn"
    );

    type_text(cx, window, "non-modal");
    draw(cx, window);
    assert!(
        has_selector(cx, window, chosen(SettingsPage::Git))
            && has_selector(cx, window, "settings-git-non-modal-commit"),
        "the search finds the setting by its name"
    );
}

#[ui_kit::gpui::test]
fn a_new_file_appears_in_unversioned_files_without_a_manual_refresh(cx: &mut TestAppContext) {
    let (root, window, state) = open(cx, "t0520-untracked");
    show_commit(cx, window);
    assert!(
        !summary(cx).iter().any(|row| row.contains("ignored.txt")),
        "an ignored file is not in the tree"
    );

    // A file in the root, then a file in a folder that did not exist when the window opened.
    fs::write(root.join("new.txt"), "new\n").unwrap();
    wait_for(cx, "the new file in the tree", |cx| {
        summary(cx)
            .iter()
            .any(|row| row == "Unversioned Files 1 file")
            && state.read_with(cx, |state, _| {
                state
                    .status()
                    .files
                    .iter()
                    .any(|file| file.path == "new.txt")
            })
    });
    fs::create_dir_all(root.join("fresh")).unwrap();
    fs::write(root.join("fresh/inside.txt"), "inside\n").unwrap();
    wait_for(cx, "the file in the new folder", |cx| {
        summary(cx)
            .iter()
            .any(|row| row == "Unversioned Files 2 files")
    });
    draw(cx, window);
    let rows = summary(cx);
    assert!(rows.iter().any(|row| row == "fresh"), "{rows:?}");
    assert!(rows.iter().any(|row| row == "inside.txt"), "{rows:?}");

    let theme = cx.update(|cx| *cx.global::<Theme>());
    let files = state.read_with(cx, |state, _| state.status().files.clone());
    let new = files.iter().find(|file| file.path == "new.txt").unwrap();
    assert_eq!(Kind::of(new), Kind::Untracked);
    assert_ne!(
        Kind::Untracked.color(&theme),
        theme.accent,
        "an unversioned file is not the blue of the accent"
    );
}

#[ui_kit::gpui::test]
fn an_unversioned_file_starts_unticked_and_add_to_vcs_moves_it_to_changes(cx: &mut TestAppContext) {
    let (root, window, state) = open(cx, "t0520-add");
    fs::write(root.join("new.txt"), "new\n").unwrap();
    show_commit(cx, window);
    wait_for(cx, "the new file", |cx| {
        state.read_with(cx, |state, _| {
            state
                .status()
                .files
                .iter()
                .any(|file| file.path == "new.txt")
        })
    });
    draw(cx, window);
    assert!(
        !commit_panel(cx).read_with(cx, |panel, _| panel.is_checked("new.txt")),
        "an unversioned file starts without a tick"
    );

    let index = index_of(&state, cx, "new.txt");
    click(cx, window, selector(format!("commit-row-{index}")));
    press(cx, window, "ctrl-alt-a");
    wait_for(cx, "the file joins the index", |cx| {
        state.read_with(cx, |state, _| {
            state
                .status()
                .files
                .iter()
                .find(|file| file.path == "new.txt")
                .is_some_and(|file| file.index == Change::Added)
        })
    });
    draw(cx, window);
    let rows = summary(cx);
    assert!(
        rows.iter().any(|row| row == "Changes 2 files"),
        "the file is an ordinary change now: {rows:?}"
    );
    assert!(
        !rows.iter().any(|row| row == "Unversioned Files 1 file"),
        "Unversioned Files is gone: {rows:?}"
    );
}

#[ui_kit::gpui::test]
fn ctrl_alt_a_in_the_editor_adds_its_unversioned_file_to_git(cx: &mut TestAppContext) {
    let (root, window, state) = open(cx, "t0520-add-editor");
    let file = root.join("editor.txt");
    fs::write(&file, "new\n").unwrap();
    wait_for(cx, "the new file", |cx| {
        state.read_with(cx, |state, _| {
            state
                .status()
                .files
                .iter()
                .any(|file| file.path == "editor.txt")
        })
    });
    crate::window_tests::open_path(cx, window, &file);
    draw(cx, window);
    press(cx, window, "ctrl-alt-a");
    wait_for(cx, "the file of the editor joins the index", |cx| {
        state.read_with(cx, |state, _| {
            state
                .status()
                .files
                .iter()
                .find(|file| file.path == "editor.txt")
                .is_some_and(|file| file.index == Change::Added)
        })
    });
}

#[ui_kit::gpui::test]
fn a_file_created_by_the_new_menu_reaches_the_tree(cx: &mut TestAppContext) {
    let (root, window, state) = open(cx, "t0520-new-menu");
    show_commit(cx, window);
    let panel = cx.read(|cx| cx.global::<ActiveProjectPanel>().0.clone());
    with_window(cx, window, |_, cx| {
        panel.update(cx, |panel, cx| panel.select_path(&root, cx))
    });
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(PROJECT_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    press(cx, window, "alt-insert");
    draw(cx, window);
    click(cx, window, "menu-0");
    draw(cx, window);
    type_text(cx, window, "made.txt");
    press(cx, window, "enter");
    draw(cx, window);
    assert_eq!(fs::read_to_string(root.join("made.txt")).unwrap(), "");

    wait_for(cx, "the file of the New menu in the changes", |cx| {
        state.read_with(cx, |state, _| {
            state
                .status()
                .files
                .iter()
                .any(|file| file.path == "made.txt")
        })
    });
    draw(cx, window);
    assert!(
        summary(cx).iter().any(|row| row == "made.txt"),
        "the Commit tree shows the file the New menu made"
    );
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

/// A stash of the change of `main.txt`, made by git before the window opens.
fn stash_work(root: &Path) {
    let git = git();
    git.run(root, ["stash", "push", "-m", "my work"]).unwrap();
}

#[ui_kit::gpui::test]
fn the_stash_tab_lists_the_stash_its_files_and_the_diff(cx: &mut TestAppContext) {
    let (root, window, _state) = open(cx, "t0520-stash-show");
    stash_work(&root);
    show_commit(cx, window);
    click(cx, window, "stash-tab");
    wait_for(cx, "the stash list", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| !panel.stashes().is_empty())
    });
    wait_for(cx, "the files of the stash", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| !panel.stash_files(0).is_empty())
    });
    draw(cx, window);
    assert!(has_selector(cx, window, "stash-row-0"));
    let stash = commit_panel(cx).read_with(cx, |panel, _| panel.stashes()[0].clone());
    assert_eq!(
        stash.message, "On main: my work",
        "git's message for the stash"
    );
    assert_eq!(
        stash.branch.as_deref(),
        Some("main"),
        "the branch is read from the message"
    );
    assert!(!stash.date.is_empty(), "the date of the stash is shown");

    let file = commit_panel(cx).read_with(cx, |panel, _| {
        panel.stash_files(0).first().map(|(path, _)| path.clone())
    });
    let file = file.expect("the stash holds a file");
    assert_eq!(file, "main.txt");
    click(cx, window, selector("stash-file-0-0".to_owned()));
    wait_for(cx, "the diff of the stash file", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| panel.stash_preview_hunks() > 0)
    });
    draw(cx, window);
    assert!(has_selector(cx, window, "stash-diff"));

    assert!(
        bounds_of(cx, window, "stash-apply").top() < bounds_of(cx, window, "stash-row-0").bottom(),
        "the toolbar sits above the tree"
    );
}

#[ui_kit::gpui::test]
fn the_stash_tab_applies_and_drops_a_stash(cx: &mut TestAppContext) {
    let (root, window, state) = open(cx, "t0520-stash-actions");
    stash_work(&root);
    show_commit(cx, window);
    click(cx, window, "stash-tab");
    wait_for(cx, "the stash list", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| panel.stashes().len() == 1)
    });
    draw(cx, window);

    // Apply puts the changes back and keeps the stash, as IDEA's Apply does.
    click(cx, window, "stash-apply");
    wait_for(cx, "the applied changes", |cx| {
        state.read_with(cx, |state, _| {
            state.busy().is_none()
                && state
                    .status()
                    .files
                    .iter()
                    .any(|file| file.path == "main.txt" && file.worktree == Change::Modified)
        })
    });
    assert!(
        state
            .read_with(cx, |state, _| state.repo())
            .is_some_and(|repo| repo.stash_list().is_ok_and(|list| list.len() == 1)),
        "Apply keeps the stash"
    );

    // Drop takes it away after the question of the toolbar.
    wait_for(cx, "the stash list again", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| panel.stashes().len() == 1)
    });
    draw(cx, window);
    click(cx, window, "stash-drop");
    wait_for(cx, "the drop question", |cx| {
        has_selector(cx, window, "prompt")
    });
    press(cx, window, "enter");
    wait_for(cx, "the dropped stash", |cx| {
        state
            .read_with(cx, |state, _| state.repo())
            .is_some_and(|repo| repo.stash_list().is_ok_and(|list| list.is_empty()))
    });
}

#[ui_kit::gpui::test]
fn the_empty_stash_tab_says_no_stashed_changes(cx: &mut TestAppContext) {
    let (_root, window, _state) = open(cx, "t0520-stash-empty");
    show_commit(cx, window);
    click(cx, window, "stash-tab");
    wait_for(cx, "the empty stash tab", |cx| {
        has_selector(cx, window, "stash-empty")
    });
    assert!(
        has_selector(cx, window, "stash-empty"),
        "the empty tab writes its words in the middle"
    );
    assert_eq!(
        commit_panel(cx).read_with(cx, |panel, _| panel.tab()),
        Tab::Stash
    );
}

#[ui_kit::gpui::test]
fn the_git_window_stash_tab_shows_the_same_list(cx: &mut TestAppContext) {
    let (root, window, _state) = open(cx, "t0520-stash-git-window");
    stash_work(&root);
    use_git_window_tabs(cx, window);
    open_log(cx, window);
    click(cx, window, "git-tab-stash");
    wait_for(cx, "the stash of the Git window", |cx| {
        log(cx, |panel| panel.tab()) == GitTab::Stash && has_selector(cx, window, "stash-row-0")
    });
    let panel = log(cx, |panel| {
        panel.commit_panel().expect("the embedded panel")
    });
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.tab()),
        Tab::Stash,
        "the tab of the Git window picks the tab of the commit panel"
    );
}
