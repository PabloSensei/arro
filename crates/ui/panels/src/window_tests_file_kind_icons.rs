//! The icon of a source file is the icon of the type it declares: a file of an interface
//! shows the interface icon on its tab and in the project tree, a file of an enum the enum
//! one. The application reads the type from the text in the background; the language and
//! its reader live behind `window_language`, as the neutral crates do not name it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{ContentIcons, FileIcons, Launch, Layout, Settings, Workspace};

use crate::index::SearchSetup;
use crate::project::ActiveProjectPanel;
use crate::window_tests::{
    bounds_of, draw, open_path, project_setup, scratch, wait_for_file_index, wait_for_project_tree,
    wait_for_signal,
};
use crate::window_tests_icons::icon_path;
use crate::window_tests_menus::show_project;
use crate::{AgentOptions, LanguageServer, connect, install};

/// A debug selector built at run time: the file names of the test name the language.
fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

/// A window with the icons the application gives a source file and the background reader
/// of the language of the test support.
fn open_window(
    cx: &mut TestAppContext,
    root: PathBuf,
    content: ContentIcons,
) -> WindowHandle<Workspace> {
    cx.executor().allow_parking();
    let state_dir = scratch("file-kind-icons-state");
    let store = store::Store::open(&state_dir.join("state.sqlite"))
        .ok()
        .map(Arc::new);
    cx.update(|cx| {
        cx.set_global(ui_kit::Theme::dark());
        cx.set_global(Settings::default());
        cx.set_global(editor_view::Languages {
            resolve: |path| dockerfile_syntax::is_dockerfile(path).then(dockerfile_syntax::config),
            templates: |_| None,
        });
        workspace::bind_keys(cx);
    });
    let (extension, _) = window_language::scratch_file_type();
    let launch = Launch {
        root,
        open: None,
        state_dir: state_dir.clone(),
        settings_dir: state_dir,
        icons: FileIcons {
            by_name: vec![(extension, "nodes/class")],
            fallback: "fileTypes/text",
        }
        .with_languages(),
        background: true,
        info: Default::default(),
    };
    let setup = project_setup(scratch("file-kind-icons-cache"));
    let agents = AgentOptions {
        state_dir: launch.state_dir.clone(),
        mock: false,
    };
    let (status_sender, status) = futures_channel::mpsc::unbounded();
    status_sender
        .unbounded_send("No language server in the test".to_string())
        .ok();
    let server = LanguageServer {
        support: None,
        status,
    };
    let search = SearchSetup {
        content_icons: Some(content),
        ..SearchSetup::default()
    };
    cx.add_window(move |window, cx| {
        let mut workspace =
            Workspace::new_for_test(launch, Layout::default(), store, Vec::new(), window, cx);
        install(&mut workspace, search, setup, agents, window, cx);
        connect(&mut workspace, server, cx);
        workspace
    })
}

/// The icon of the row of `path` in the project tree, for a test that checks the icon of a
/// file type.
fn row_icon(cx: &mut TestAppContext, path: &Path) -> Option<&'static str> {
    let panel = cx.update(|cx| cx.global::<ActiveProjectPanel>().0.clone());
    panel.read_with(cx, |panel, _| panel.row_icon_of(path))
}

/// The icon is drawn inside the row.
fn icon_in_row(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    row: &'static str,
    icon: &'static str,
) {
    let bounds = bounds_of(cx, window, row);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let drawn = visual
        .debug_bounds(icon)
        .unwrap_or_else(|| panic!("the window draws no {icon}"));
    assert!(
        bounds.contains(&drawn.center()),
        "the icon {icon} is outside the row {row}: {drawn:?} and {bounds:?}"
    );
}

#[ui_kit::gpui::test]
fn the_tab_and_the_project_tree_show_the_icon_of_the_type(cx: &mut TestAppContext) {
    let (extension, _) = window_language::scratch_file_type();
    let root = scratch("file-kind-icons");
    let repo = root.join(format!("Repo.{extension}"));
    let kind = root.join(format!("Kind.{extension}"));
    fs::write(&repo, "package demo;\n\npublic interface Repo {}\n").unwrap();
    fs::write(&kind, "package demo;\n\npublic enum Kind { CAT, DOG }\n").unwrap();
    // The process shows one set of file icons: this test gives the one its window reads.
    let content = ContentIcons::new(extension, window_language::file_icon);
    workspace::set_content_icons(content.clone());
    let window = open_window(cx, root, content);
    open_path(cx, window, &repo);
    open_path(cx, window, &kind);
    show_project(cx, window);
    wait_for_file_index(cx);
    wait_for_project_tree(cx);

    // The tabs opened before the index read the text: the window takes the icons of the
    // types once the index knows them.
    wait_for_signal(cx, "the icons of the tabs", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace.tab_icon(&repo) == Some("nodes/interface")
                    && workspace.tab_icon(&kind) == Some("nodes/enum")
            })
            .unwrap_or(false)
    });
    assert_eq!(
        row_icon(cx, &repo),
        Some("nodes/interface"),
        "the row of the interface file has the interface icon"
    );
    assert_eq!(
        row_icon(cx, &kind),
        Some("nodes/enum"),
        "the row of the enum file has the enum icon"
    );

    // A save that makes the file declare another type changes the icon of its tab and of
    // its row.
    fs::write(&repo, "package demo;\n\npublic class Repo {}\n").unwrap();
    wait_for_signal(cx, "the icon of the saved file", |cx| {
        let tab = window
            .read_with(cx, |workspace, _| {
                workspace.tab_icon(&repo) == Some("nodes/class")
            })
            .unwrap_or(false);
        tab && row_icon(cx, &repo) == Some("nodes/class")
    });
    assert_eq!(
        row_icon(cx, &kind),
        Some("nodes/enum"),
        "the other file keeps its icon"
    );

    // The tabs go, so the icons drawn below belong to the tree rows alone.
    window
        .update(cx, |workspace, window, cx| {
            workspace.close_tab_of(&repo, window, cx);
            workspace.close_tab_of(&kind, window, cx);
        })
        .unwrap();
    draw(cx, window);
    icon_in_row(
        cx,
        window,
        selector(format!("tree-row-Repo.{extension}")),
        icon_path(cx, "nodes/class"),
    );
    icon_in_row(
        cx,
        window,
        selector(format!("tree-row-Kind.{extension}")),
        icon_path(cx, "nodes/enum"),
    );
}
