//! File > New without a real window: the rows it carries, the folder it creates in, and
//! the caret of a new class in the body of the class.

use std::path::{Path, PathBuf};

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{PROJECT_TOOL, Workspace};

use crate::tree_ops::{Creates, FileTemplate};
use crate::window_tests::{
    draw, editor_of, open_path, open_window_with, press, project_setup, sample_project, scratch,
    type_text, wait_for_signal,
};

fn class_text(_: &Path, _: &Path, name: &str) -> String {
    format!("package demo;\n\npublic class {name} {{\n    \n}}\n")
}

fn interface_text(_: &Path, _: &Path, name: &str) -> String {
    format!("package demo;\n\npublic interface {name} {{\n    \n}}\n")
}

fn enum_text(_: &Path, _: &Path, name: &str) -> String {
    format!("package demo;\n\npublic enum {name} {{\n    \n}}\n")
}

fn record_text(_: &Path, _: &Path, name: &str) -> String {
    format!("package demo;\n\npublic record {name}() {{\n    \n}}\n")
}

fn empty_text(_: &Path, _: &Path, _: &str) -> String {
    String::new()
}

fn source_templates() -> Vec<FileTemplate> {
    let mut templates = Vec::new();
    for (label, icon, content) in [
        (
            "Source Class",
            "nodes/class",
            class_text as fn(&Path, &Path, &str) -> String,
        ),
        ("Interface", "nodes/interface", interface_text),
        ("Enum", "nodes/enum", enum_text),
        ("Record", "nodes/record", record_text),
    ] {
        templates.push(FileTemplate {
            label,
            icon,
            extension: "txt",
            creates: Creates::File,
            content,
        });
    }
    templates.push(FileTemplate {
        label: "Package",
        icon: "nodes/package",
        extension: "",
        creates: Creates::Folder { dotted: true },
        content: |_, _, _| String::new(),
    });
    templates.push(FileTemplate {
        label: "File",
        icon: "fileTypes/text",
        extension: "",
        creates: Creates::File,
        content: empty_text,
    });
    templates.push(FileTemplate {
        label: "Directory",
        icon: "nodes/folder",
        extension: "",
        creates: Creates::Folder { dotted: false },
        content: |_, _, _| String::new(),
    });
    templates
}

fn open_project(cx: &mut TestAppContext, name: &str) -> (PathBuf, WindowHandle<Workspace>) {
    let root = sample_project(name);
    let mut setup = project_setup(scratch("file-new-cache"));
    setup.templates = source_templates();
    let window = open_window_with(cx, root.clone(), setup);
    cx.run_until_parked();
    draw(cx, window);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(PROJECT_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    (root, window)
}

/// The rows of File > New, as the menu bar builds them.
fn new_menu_labels(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Vec<String> {
    window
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
                .iter()
                .map(|entry| entry.label.to_string())
                .collect()
        })
        .unwrap()
}

fn run_new(cx: &mut TestAppContext, window: WindowHandle<Workspace>, command: &str) {
    window
        .update(cx, |workspace, window, cx| {
            assert!(
                workspace.run_command(command, window, cx),
                "the command {command} is registered"
            );
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

#[gpui::test]
fn file_new_has_the_rows_of_the_tree_and_creates_a_class_beside_the_active_file(
    cx: &mut TestAppContext,
) {
    let (root, window) = open_project(cx, "file-new-menu");
    let labels = new_menu_labels(cx, window);
    assert_eq!(labels.first().map(String::as_str), Some("Project..."));
    assert!(
        labels.iter().any(|label| label == "Source Class"),
        "File > New has Source Class: {labels:?}"
    );
    for label in ["File", "Scratch File", "Directory", "Package"] {
        assert!(
            labels.iter().any(|row| row == label),
            "File > New has {label}: {labels:?}"
        );
    }
    assert!(
        labels[1].is_empty(),
        "a separator stands after Project...: {labels:?}"
    );

    let source = root.join("src").join("main.txt");
    open_path(cx, window, &source);
    run_new(cx, window, workspace::NEW_CLASS_COMMAND);
    type_text(cx, window, "Payment");
    press(cx, window, "enter");
    draw(cx, window);

    let made = root.join("src").join("Payment.txt");
    wait_for_signal(cx, "the new class beside the active file", |_| {
        made.is_file()
    });
    let text = std::fs::read_to_string(&made).unwrap();
    assert!(
        text.contains("class Payment"),
        "the class is created: {text}"
    );
}

#[gpui::test]
fn a_new_class_puts_the_caret_in_the_indented_body(cx: &mut TestAppContext) {
    let (root, window) = open_project(cx, "file-new-caret");
    let source = root.join("src").join("main.txt");
    open_path(cx, window, &source);

    run_new(cx, window, workspace::NEW_CLASS_COMMAND);
    type_text(cx, window, "Owner");
    press(cx, window, "enter");
    draw(cx, window);

    let made = root.join("src").join("Owner.txt");
    wait_for_signal(cx, "the new class", |_| made.is_file());
    let view = editor_of(cx, window, &made);
    wait_for_signal(cx, "the caret of the class body", |cx| {
        view.read_with(cx, |view, _| view.caret()) == (3, 4)
    });
    assert_eq!(view.read_with(cx, |view, _| view.caret()), (3, 4));
}
