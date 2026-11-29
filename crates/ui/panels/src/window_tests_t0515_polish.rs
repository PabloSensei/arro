//! T-0515, the polish of the window: the documentation of a completion row stands beside
//! the list, a pasted block takes the indent of its line, a new scratch file of the
//! application's language opens with the template of IDEA and its caret in `main`, the
//! status bar names a scratch file by its folder, and the rows of File > New carry icons.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_view::Languages;
use lang_api::CompletionEntry;
use ui_kit::Theme;
use ui_kit::gpui;
use ui_kit::gpui::{ClipboardItem, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{px, size};
use workspace::{FileIcons, Launch, Layout, Settings, Workspace};

use crate::index::SearchSetup;
use crate::tree_ops::{Creates, FileTemplate};
use crate::window_popups::{ScratchFileType, ScratchFileTypes, ScratchText};
use crate::window_tests::{
    active_path, bounds_of, buffer_of, draw, editor_of, open_path, open_sample_window, open_window,
    open_window_with, open_window_with_state, press, project_setup, sample_project, scratch,
    type_text, wait_for_parse_signal, wait_for_signal,
};
use crate::window_tests_speed::{SpeedLanguage, open_window as open_speed_window};
use crate::{AgentOptions, LanguageServer, connect, install};

/// The extension of a source file of the language of the application, from the test support
/// that is allowed to name it.
fn source_extension() -> &'static str {
    window_language::scratch_file_type().0
}

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = scratch(name);
    for (path, text) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }
    root
}

fn focus_editor(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.focus_editor(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

/// A window whose files are the real syntax of the language of the application, without a
/// server: the indent rules of the language are the ones Enter and a paste read.
fn open_source_window(cx: &mut TestAppContext, root: PathBuf) -> WindowHandle<Workspace> {
    cx.executor().allow_parking();
    let state_dir = scratch("t0515-source-state");
    let store = store::Store::open(&state_dir.join("state.sqlite"))
        .ok()
        .map(Arc::new);
    cx.update(|cx| {
        cx.set_global(Theme::dark());
        cx.set_global(Settings::default());
        cx.set_global(Languages {
            resolve: window_language::language_for,
            templates: |_| None,
        });
        workspace::bind_keys(cx);
    });
    let launch = Launch {
        root,
        open: None,
        state_dir: state_dir.clone(),
        settings_dir: state_dir,
        icons: FileIcons {
            by_name: Vec::new(),
            fallback: "fileTypes/text",
        },
        background: true,
        info: Default::default(),
    };
    let agents = AgentOptions {
        state_dir: launch.state_dir.clone(),
        mock: false,
    };
    let (status_sender, status) = futures_channel::mpsc::unbounded();
    status_sender
        .unbounded_send("Language server ready".to_string())
        .ok();
    let server = LanguageServer {
        support: Some(window_language::plain_source()),
        status,
    };
    let window = cx.add_window(move |window, cx| {
        let mut workspace =
            Workspace::new_for_test(launch, Layout::default(), store, Vec::new(), window, cx);
        install(
            &mut workspace,
            SearchSetup::default(),
            project_setup(scratch("t0515-source-cache")),
            agents,
            window,
            cx,
        );
        connect(&mut workspace, server, cx);
        workspace
    });
    cx.update(|cx| {
        cx.on_app_quit(|cx| {
            for handle in cx.windows() {
                let Some(handle) = handle.downcast::<Workspace>() else {
                    continue;
                };
                handle
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            }
            async {}
        })
        .detach();
    });
    window
}

#[ui_kit::gpui::test]
fn the_documentation_stands_beside_the_completion_list_and_stays_in_a_narrow_window(
    cx: &mut TestAppContext,
) {
    let root = project("t0515-doc-beside", &[("src/main.txt", "a\n")]);
    let language = SpeedLanguage::new();
    language.set_entries(vec![CompletionEntry {
        label: "alpha".to_owned(),
        insert_text: Some("alpha".to_owned()),
        documentation: Some(
            "Returns the first letter of the name, as the answer reads it.".to_owned(),
        ),
        ..CompletionEntry::default()
    }]);
    let window = open_speed_window(cx, root.clone(), language);
    cx.run_until_parked();
    draw(cx, window);
    // A wide window leaves room for the list and the documentation side by side; the
    // narrow one below shows what happens when it does not.
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.resize(size(px(1600.), px(900.)));
        window.bounds_changed(cx);
    });
    cx.run_until_parked();
    draw(cx, window);
    draw(cx, window);
    let path = root.join("src/main.txt");
    open_path(cx, window, &path);
    focus_editor(cx, window);
    let view = editor_of(cx, window, &path);
    type_text(cx, window, "a");
    wait_for_signal(cx, "the documentation of the row", |cx| {
        view.read_with(cx, |view, _| view.completion_documentation())
            .is_some()
    });
    draw(cx, window);

    let list = bounds_of(cx, window, "completion-popup");
    let doc = bounds_of(cx, window, "completion-doc");
    assert!(
        doc.left() >= list.right() - px(1.),
        "the documentation stands to the right of the list: {doc:?} and {list:?}"
    );
    assert!(
        (doc.top() - list.top()).abs() <= px(1.),
        "the documentation starts at the top of the list: {doc:?} and {list:?}"
    );

    // A window too narrow for the list and the documentation side by side moves the
    // documentation to its left or under it, and never past the edge.
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.resize(size(px(520.), px(600.)));
        window.bounds_changed(cx);
    });
    cx.run_until_parked();
    draw(cx, window);
    draw(cx, window);
    let list = bounds_of(cx, window, "completion-popup");
    let doc = bounds_of(cx, window, "completion-doc");
    let viewport = visual.update(|window, _| window.bounds());
    assert!(
        doc.right() <= list.left() + px(1.) || doc.top() >= list.bottom() - px(1.),
        "the documentation stands to the left of the list or under it: {doc:?} and {list:?}"
    );
    assert!(
        doc.left() >= viewport.left() - px(1.)
            && doc.right() <= viewport.right() + px(1.)
            && doc.top() >= viewport.top() - px(1.)
            && doc.bottom() <= viewport.bottom() + px(1.),
        "the documentation stays inside the window {viewport:?}: {doc:?}"
    );
}

#[ui_kit::gpui::test]
fn a_paste_at_the_start_of_a_line_takes_the_indent_of_the_block(cx: &mut TestAppContext) {
    let root = project("t0515-paste-indent", &[]);
    let path = root.join(format!("src/Main.{}", source_extension()));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "class Main {\n    void run() {\n\n    }\n}\n").unwrap();
    let window = open_source_window(cx, root.clone());
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);
    wait_for_parse_signal(cx, window, &path);
    let view = editor_of(cx, window, &path);

    // The empty line of the body has no spaces of its own: the paste takes the indent the
    // line would get from Enter.
    view.update(cx, |view, cx| view.restore_caret(2, 0, cx));
    draw(cx, window);
    cx.write_to_clipboard(ClipboardItem::new_string(
        "int a = 1;\nint b = 2;".to_owned(),
    ));
    press(cx, window, "ctrl-v");
    assert_eq!(
        buffer_of(cx, &view),
        "class Main {\n    void run() {\n        int a = 1;\n        int b = 2;\n    }\n}\n",
        "both pasted lines stand in the body at its indent"
    );
}

#[ui_kit::gpui::test]
fn a_paste_after_text_of_a_line_gives_the_next_lines_the_indent_of_the_line(
    cx: &mut TestAppContext,
) {
    let root = project("t0515-paste-middle", &[]);
    let path = root.join(format!("src/Main.{}", source_extension()));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "class Main {\n    void run() {}\n}\n").unwrap();
    let window = open_source_window(cx, root.clone());
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);
    wait_for_parse_signal(cx, window, &path);
    let view = editor_of(cx, window, &path);

    view.update(cx, |view, cx| view.restore_caret(1, 8, cx));
    draw(cx, window);
    cx.write_to_clipboard(ClipboardItem::new_string("int x;\nint y;".to_owned()));
    press(cx, window, "ctrl-v");
    assert_eq!(
        buffer_of(cx, &view),
        "class Main {\n    voidint x;\n    int y; run() {}\n}\n",
        "a paste after text of the line gives the next lines the indent of the line"
    );
}

#[ui_kit::gpui::test]
fn a_new_scratch_file_holds_the_template_and_waits_in_the_body_of_main(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "t0515-scratch-template");
    let (extension, label) = window_language::scratch_file_type();
    cx.update(|cx| {
        cx.set_global(ScratchFileTypes(vec![ScratchFileType { extension, label }]));
        cx.set_global(ScratchText(window_language::scratch_text));
    });
    press(cx, window, "ctrl-alt-shift-insert");
    draw(cx, window);
    type_text(cx, window, label);
    draw(cx, window);
    press(cx, window, "enter");

    let state_dir = window
        .read_with(cx, |workspace, _| workspace.state_dir().to_path_buf())
        .unwrap();
    let scratches = state_dir.join("scratches");
    wait_for_signal(cx, "the scratch file of the language", |cx| {
        active_path(cx, window).is_some_and(|path| {
            path.starts_with(&scratches)
                && path.extension().and_then(|extension| extension.to_str()) == Some(extension)
        })
    });
    let path = active_path(cx, window).expect("the scratch file is open");
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(
        text, "class Scratch {\n    public static void main(String[] args) {\n        \n    }\n}\n",
        "the scratch file of the language opens with the template of IDEA"
    );
    let view = editor_of(cx, window, &path);
    wait_for_signal(cx, "the caret in the body of main", |cx| {
        view.read_with(cx, |view, _| view.caret() == (2, 8))
    });
}

#[ui_kit::gpui::test]
fn the_status_bar_names_a_scratch_file_by_its_folder(cx: &mut TestAppContext) {
    let root = sample_project("t0515-scratch-crumbs");
    let state_dir = scratch("t0515-scratch-crumbs-state");
    let window = open_window_with_state(
        cx,
        root.clone(),
        project_setup(scratch("t0515-scratch-crumbs-cache")),
        state_dir.clone(),
    );
    cx.run_until_parked();
    draw(cx, window);

    let scratch_file = state_dir.join("scratches").join("scratch_1.txt");
    fs::create_dir_all(scratch_file.parent().unwrap()).unwrap();
    fs::write(&scratch_file, "alpha\n").unwrap();
    open_path(cx, window, &scratch_file);
    let labels = window
        .read_with(cx, |workspace, _| workspace.status_path_labels())
        .unwrap();
    assert_eq!(
        labels,
        ["Scratches and Consoles", "scratch_1.txt"],
        "a scratch file is named by its folder and its name, as IDEA does"
    );
}

#[ui_kit::gpui::test]
fn a_console_of_the_state_folder_is_named_as_a_console_not_by_its_disk_path(
    cx: &mut TestAppContext,
) {
    let root = sample_project("t0515-console-crumbs");
    let state_dir = scratch("t0515-console-crumbs-state");
    let window = open_window_with_state(
        cx,
        root.clone(),
        project_setup(scratch("t0515-console-crumbs-cache")),
        state_dir.clone(),
    );
    cx.run_until_parked();
    draw(cx, window);

    let console = state_dir
        .join("database")
        .join("console")
        .join("local")
        .join("console.sql");
    fs::create_dir_all(console.parent().unwrap()).unwrap();
    fs::write(&console, "select 1;\n").unwrap();
    open_path(cx, window, &console);
    let labels = window
        .read_with(cx, |workspace, _| workspace.status_path_labels())
        .unwrap();
    assert_eq!(
        labels.len(),
        2,
        "a console is named by Scratches and Consoles and its tab: {labels:?}"
    );
    assert_eq!(labels[0], "Scratches and Consoles", "{labels:?}");
}

#[ui_kit::gpui::test]
fn a_file_of_no_project_names_its_disk_as_one_segment(cx: &mut TestAppContext) {
    let root = sample_project("t0515-outside-crumbs");
    let window = open_window(cx, root.clone());
    cx.run_until_parked();
    draw(cx, window);

    let outside = scratch("t0515-outside-crumbs-file").join("Main.txt");
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::write(&outside, "alpha\n").unwrap();
    open_path(cx, window, &outside);
    let labels = window
        .read_with(cx, |workspace, _| workspace.status_path_labels())
        .unwrap();
    assert_eq!(
        labels.last().map(String::as_str),
        Some("Main.txt"),
        "the path ends with the file: {labels:?}"
    );
    // On Windows the disk and its slash are one segment of the path, not two; a system
    // without disks has the root alone.
    #[cfg(windows)]
    let merged = 1;
    #[cfg(not(windows))]
    let merged = 0;
    assert_eq!(
        labels.len(),
        outside.components().count() - merged,
        "the disk and its slash are one segment, not two: {labels:?}"
    );
    assert!(
        labels
            .first()
            .is_some_and(|disk| disk.ends_with(std::path::MAIN_SEPARATOR)),
        "the first segment is the disk itself: {labels:?}"
    );
}

fn class_text(_: &Path, _: &Path, name: &str) -> String {
    format!("package demo;\n\npublic class {name} {{\n    \n}}\n")
}

fn empty_text(_: &Path, _: &Path, _: &str) -> String {
    String::new()
}

/// The templates of the source language for the rows of File > New.
fn source_templates() -> Vec<FileTemplate> {
    vec![
        FileTemplate {
            label: "Source Class",
            icon: "nodes/class",
            extension: source_extension(),
            creates: Creates::File,
            content: class_text,
        },
        FileTemplate {
            label: "File",
            icon: "fileTypes/text",
            extension: "",
            creates: Creates::File,
            content: empty_text,
        },
        FileTemplate {
            label: "Directory",
            icon: "nodes/folder",
            extension: "",
            creates: Creates::Folder { dotted: false },
            content: empty_text,
        },
        FileTemplate {
            label: "Package",
            icon: "nodes/package",
            extension: "",
            creates: Creates::Folder { dotted: true },
            content: empty_text,
        },
    ]
}

#[ui_kit::gpui::test]
fn the_rows_of_file_new_carry_the_icons_of_their_kinds(cx: &mut TestAppContext) {
    let root = sample_project("t0515-new-icons");
    let mut setup = project_setup(scratch("t0515-new-icons-cache"));
    setup.templates = source_templates();
    let window = open_window_with(cx, root, setup);
    cx.run_until_parked();
    draw(cx, window);
    let rows = window
        .update(cx, |workspace, _, cx| {
            workspace
                .main_menu(cx)
                .iter()
                .find(|entry| entry.label.as_ref() == "File")
                .and_then(|file| {
                    file.submenu
                        .iter()
                        .find(|entry| entry.label.as_ref() == "New")
                        .map(|new| new.submenu.clone())
                })
                .unwrap_or_default()
        })
        .unwrap();
    for label in [
        "Source Class",
        "File",
        "Scratch File",
        "Directory",
        "Package",
    ] {
        let row = rows
            .iter()
            .find(|row| row.label.as_ref() == label)
            .unwrap_or_else(|| panic!("File > New has no row {label}"));
        assert!(
            row.icon.is_some(),
            "the row {label} carries the icon of its kind"
        );
    }
}

#[ui_kit::gpui::test]
fn a_jump_from_a_list_to_a_line_above_the_editor_puts_it_in_the_middle(cx: &mut TestAppContext) {
    let root = sample_project("t0515-list-jump");
    let window = crate::window_tests::open_window(cx, root.clone());
    cx.run_until_parked();
    draw(cx, window);
    let file = root.join("Long.txt");
    let text: String = (1..=300).map(|line| format!("line {line}\n")).collect();
    fs::write(&file, text).unwrap();
    let jump = |cx: &mut TestAppContext, line: usize| {
        let path = file.clone();
        window
            .update(cx, |workspace, window, cx| {
                crate::items::open_at(workspace, path, line, 0, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        draw(cx, window);
    };
    jump(cx, 250);
    jump(cx, 120);
    let view = crate::window_tests::editor_of(cx, window, &file);
    let top = view.read_with(cx, |view, _| view.scroll_top());
    let height = crate::window_tests::line_height(cx);
    // As a row of Problems does in IDEA: the line is not left at the top edge, where a
    // pinned declaration or a comment opening above it would hide it.
    assert!(
        top <= (120. - 3.) * height,
        "line 120 sits in the middle, not at the top edge: top {top}, line {}",
        120. * height
    );
    assert!(top > 0., "the editor scrolled to the line: {top}");
}
