//! T-0528: a project outside any Git repository has the VCS section in the main menu and an
//! empty Commit window with the link that makes a repository. The link runs the same command
//! as VCS > Create Git Repository..., and after it the Git section and the changes are back.

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{COMMIT_TOOL, Workspace};

use crate::git::GitState;
use crate::window_tests::{draw, open_sample_window};
use crate::window_tests_commit_tree::row_of;
use crate::window_tests_git::{git_state, has_selector, wait_for, wait_for_repository};
use crate::window_tests_menu_main::sections;

/// Waits until the look for the repository of the project has finished and found none.
fn wait_for_no_repository(cx: &mut TestAppContext, state: &gpui::Entity<GitState>) {
    wait_for(cx, "the look for a repository to finish", |cx| {
        state.read_with(cx, |state, _| state.repository_missing())
    });
}

/// The labels of the sections of the main menu, from the first one.
fn section_labels(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    sections(cx, window)
        .iter()
        .map(|entry| entry.label.to_string())
        .collect()
}

/// The labels of the rows of the section called `label`, empty when there is none.
fn row_labels(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    label: &str,
) -> Vec<String> {
    sections(cx, window)
        .iter()
        .find(|entry| entry.label.as_ref() == label)
        .map(|entry| {
            entry
                .submenu
                .iter()
                .map(|row| row.label.to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn show_commit(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(COMMIT_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[ui_kit::gpui::test]
fn a_project_outside_git_has_the_vcs_menu_and_an_empty_commit_window(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "t0528-outside-git");
    let state = git_state(cx);
    wait_for_no_repository(cx, &state);
    assert!(
        !root.join(".git").exists(),
        "the project folder is outside any repository"
    );

    let labels = section_labels(cx, window);
    assert!(
        labels.iter().any(|label| label == "VCS"),
        "the menu bar names the section VCS: {labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label == "Git"),
        "no Git section without a repository: {labels:?}"
    );
    let rows = row_labels(cx, window, "VCS");
    for row in [
        "Create Git Repository...",
        "Get from Version Control...",
        "Local History",
    ] {
        assert!(
            rows.iter().any(|label| label == row),
            "the VCS section offers {row}: {rows:?}"
        );
    }
    for row in [
        "Commit...",
        "Push...",
        "Update Project...",
        "Fetch",
        "Branches...",
        "Annotate with Git Blame",
        "Rebase...",
        "Cherry-pick",
        "Revert Commit",
        "Reset HEAD...",
        "Shelve Changes...",
        "Unshelve...",
    ] {
        assert!(
            !rows.iter().any(|label| label == row),
            "{row} needs a repository, so VCS does not list it: {rows:?}"
        );
    }

    show_commit(cx, window);
    assert!(
        has_selector(cx, window, "commit-create-repository"),
        "the empty Commit window offers the link"
    );
    assert!(
        !has_selector(cx, window, "commit-go"),
        "the empty Commit window has no Commit button"
    );
    assert!(
        !has_selector(cx, window, "commit-push"),
        "the empty Commit window has no Commit and Push button"
    );
}

#[ui_kit::gpui::test]
fn create_git_repository_brings_the_git_menu_and_the_changes_back(cx: &mut TestAppContext) {
    let (root, window) = open_sample_window(cx, "t0528-create-repository");
    let state = git_state(cx);
    wait_for_no_repository(cx, &state);

    window
        .update(cx, |workspace, window, cx| {
            workspace.run_command("git.init", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    wait_for_repository(cx, &state);
    draw(cx, window);

    assert!(
        root.join(".git").is_dir(),
        "Create Git Repository... wrote the metadata folder"
    );
    let labels = section_labels(cx, window);
    assert!(
        labels.iter().any(|label| label == "Git"),
        "the section is Git again: {labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label == "VCS"),
        "no VCS section with a repository: {labels:?}"
    );
    assert!(
        row_labels(cx, window, "Git")
            .iter()
            .any(|row| row == "Commit..."),
        "the Git section lists Commit... again"
    );

    show_commit(cx, window);
    wait_for(cx, "the files of the new repository", |cx| {
        state.read_with(cx, |state, _| !state.status().files.is_empty())
    });
    draw(cx, window);
    assert!(
        !has_selector(cx, window, "commit-create-repository"),
        "the link is gone with the repository"
    );
    assert!(
        has_selector(cx, window, "commit-go"),
        "the Commit button is back"
    );
    let row = row_of(cx, &state, "README.txt");
    assert!(
        has_selector(cx, window, row),
        "the Commit window lists the files of the project"
    );
}
