//! Ctrl+Alt+O with a language that answers from memory. An answer with its edit removes the
//! import in one undo step; an answer that changes nothing or cannot be applied says why at
//! the caret. The real server is in `window_tests_real`.

use std::path::PathBuf;

use editor_view::EditorView;
use lang_api::{ActionEntry, ActionKind, DocumentEdit, SourceEdit};
use ui_kit::gpui::{self, Entity, TestAppContext};

use crate::window_tests::{buffer_of, draw, editor_of, open_path, press};
use crate::window_tests_lang::{FakeLanguage, edit_in, open_window_with, project, uri_of};

const TEXT: &str = "import a;\nvalue\n";

/// A project whose `src/Imports.txt` starts with the import the organize action removes.
fn project_with_imports(name: &str) -> (PathBuf, PathBuf) {
    let root = project(name, &[("src/Imports.txt", TEXT)]);
    let path = root.join("src").join("Imports.txt");
    (root, path)
}

/// The organize action of the fake server with the edits it sends for the file.
fn organize(uri: &str, edits: Vec<DocumentEdit>) -> ActionEntry {
    ActionEntry {
        title: "Organize Imports".to_owned(),
        kind: Some(ActionKind::OrganizeImports),
        code: Some("source.organizeImports".to_owned()),
        preferred: true,
        edits: vec![SourceEdit {
            uri: uri.to_owned(),
            edits,
        }],
        renames: Vec::new(),
        handle: None,
        resolve: None,
        rename: None,
    }
}

/// The note under the caret, if one is on screen.
fn note_of(cx: &TestAppContext, view: &Entity<EditorView>) -> Option<String> {
    view.read_with(cx, |view, _| view.note_text())
}

#[ui_kit::gpui::test]
fn optimize_imports_without_an_action_says_why_at_the_caret(cx: &mut TestAppContext) {
    let (root, path) = project_with_imports("optimize-none");
    let window = open_window_with(cx, root, FakeLanguage::new());
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);

    press(cx, window, "ctrl-alt-o");

    assert_eq!(buffer_of(cx, &view), TEXT);
    assert_eq!(
        note_of(cx, &view).as_deref(),
        Some("No import changes offered for this file")
    );
}

#[ui_kit::gpui::test]
fn optimize_imports_with_nothing_to_change_says_already_optimized(cx: &mut TestAppContext) {
    let (root, path) = project_with_imports("optimize-same");
    let language = FakeLanguage::new();
    language.set_actions(vec![organize(&uri_of(&path), Vec::new())]);
    let window = open_window_with(cx, root, language);
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);

    press(cx, window, "ctrl-alt-o");

    assert_eq!(buffer_of(cx, &view), TEXT);
    assert_eq!(
        note_of(cx, &view).as_deref(),
        Some("Imports are already optimized")
    );
}

#[ui_kit::gpui::test]
fn optimize_imports_removes_the_import_and_one_undo_takes_it_back(cx: &mut TestAppContext) {
    let (root, path) = project_with_imports("optimize-remove");
    let language = FakeLanguage::new();
    // The first ten bytes are `import a;` and its line break.
    language.set_actions(vec![organize(
        &uri_of(&path),
        vec![edit_in(TEXT, 0, 10, "")],
    )]);
    let window = open_window_with(cx, root, language);
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);

    press(cx, window, "ctrl-alt-o");
    assert_eq!(buffer_of(cx, &view), "value\n");

    press(cx, window, "ctrl-z");
    assert_eq!(
        buffer_of(cx, &view),
        TEXT,
        "Ctrl+Z takes the organized imports back in one step"
    );
}

#[ui_kit::gpui::test]
fn optimize_imports_with_overlapping_edits_changes_nothing_and_says_so(cx: &mut TestAppContext) {
    let (root, path) = project_with_imports("optimize-overlap");
    let language = FakeLanguage::new();
    language.set_actions(vec![organize(
        &uri_of(&path),
        vec![edit_in(TEXT, 0, 6, "x"), edit_in(TEXT, 3, 9, "y")],
    )]);
    let window = open_window_with(cx, root, language);
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);

    press(cx, window, "ctrl-alt-o");

    assert_eq!(buffer_of(cx, &view), TEXT);
    assert_eq!(
        note_of(cx, &view).as_deref(),
        Some("The language server sent overlapping edits, nothing was changed")
    );
}
