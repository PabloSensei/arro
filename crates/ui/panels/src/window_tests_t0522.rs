//! T-0522: the lines of the Shelf and Stash previews carry the syntax colours of the editor, the
//! words that differ keep their marks over the colours, and a file without a grammar keeps one
//! colour. The syntax is read in the background, so the window tests wait for it. The language
//! is the one of the application, named through `window_language` as the neutral crates do.

use std::fs;

use editor_view::Languages;
use ui_kit::Theme;
use ui_kit::gpui;
use ui_kit::gpui::{Hsla, TestAppContext, hsla};

use crate::diff_view::{ColouredRange, line_pieces};
use crate::window_tests::{click, draw, wait_for_signal};
use crate::window_tests_git::{git, wait_for};
use crate::window_tests_shelf::{commit_panel, show_commit};
use crate::window_tests_shelf_idea::{open_shelf_tab, project_with, shelve_changes};

/// The grammar of the application for the test files. The window of a test opens with a
/// resolver for another format, so this is set after the window and before a diff is read.
fn use_source_grammar(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Languages {
            resolve: window_language::language_for,
            templates: |_| None,
        });
    });
}

/// The path of a source file of the project, with the extension the grammar of the tests reads.
fn source_file() -> String {
    let (extension, _) = window_language::scratch_file_type();
    format!("src/app/Main.{extension}")
}

/// The colour of the first piece of the lines that is `word`.
fn colour_of(runs: &[(String, Hsla)], word: &str) -> Option<Hsla> {
    runs.iter()
        .find(|(text, _)| text == word)
        .map(|(_, colour)| *colour)
}

#[gpui::test]
fn the_shelf_preview_of_a_source_file_paints_its_keyword_in_the_keyword_colour(
    cx: &mut TestAppContext,
) {
    let path = source_file();
    let (root, window) = project_with(cx, "t0522-shelf-keyword", &[path.as_str()]);
    use_source_grammar(cx);
    shelve_changes(cx, window, &root, &[path.as_str()]);
    open_shelf_tab(cx, window);
    let panel = commit_panel(cx);
    let theme = cx.update(|cx| *cx.global::<Theme>());
    assert_ne!(
        theme.keyword, theme.text,
        "the keyword colour differs from the text colour of the theme"
    );
    wait_for_signal(cx, "the syntax colours of the shelf preview", |cx| {
        let runs = panel.read_with(cx, |panel, cx| panel.shelf_preview_runs(cx));
        colour_of(&runs, "class") == Some(theme.keyword)
    });
    let runs = panel.read_with(cx, |panel, cx| panel.shelf_preview_runs(cx));
    assert_eq!(
        colour_of(&runs, "class"),
        Some(theme.keyword),
        "the keyword of the shelf preview takes the keyword colour: {runs:?}"
    );
}

#[gpui::test]
fn the_stash_preview_of_a_source_file_paints_its_keyword_in_the_keyword_colour(
    cx: &mut TestAppContext,
) {
    let path = source_file();
    let (root, window) = project_with(cx, "t0522-stash-keyword", &[path.as_str()]);
    use_source_grammar(cx);
    fs::write(root.join(&path), "class Changed {\n}\n").unwrap();
    git()
        .run(&root, ["stash", "push", "-m", "my work"])
        .unwrap();
    show_commit(cx, window);
    click(cx, window, "stash-tab");
    wait_for(cx, "the stash list", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| !panel.stashes().is_empty())
    });
    wait_for(cx, "the files of the stash", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| !panel.stash_files(0).is_empty())
    });
    draw(cx, window);
    click(cx, window, "stash-file-0-0");
    wait_for(cx, "the diff of the stash file", |cx| {
        commit_panel(cx).read_with(cx, |panel, _| panel.stash_preview_hunks() > 0)
    });
    let panel = commit_panel(cx);
    let theme = cx.update(|cx| *cx.global::<Theme>());
    wait_for_signal(cx, "the syntax colours of the stash preview", |cx| {
        let runs = panel.read_with(cx, |panel, cx| panel.stash_preview_runs(cx));
        colour_of(&runs, "class") == Some(theme.keyword)
    });
    let runs = panel.read_with(cx, |panel, cx| panel.stash_preview_runs(cx));
    assert_eq!(
        colour_of(&runs, "class"),
        Some(theme.keyword),
        "the keyword of the stash preview takes the keyword colour: {runs:?}"
    );
}

#[gpui::test]
fn the_shelf_preview_of_a_file_without_a_grammar_keeps_one_colour(cx: &mut TestAppContext) {
    let path = "src/app/Notes.txt";
    let (root, window) = project_with(cx, "t0522-shelf-plain", &[path]);
    use_source_grammar(cx);
    shelve_changes(cx, window, &root, &[path]);
    open_shelf_tab(cx, window);
    let panel = commit_panel(cx);
    wait_for(cx, "the diff of the shelf file", |cx| {
        panel.read_with(cx, |panel, _| panel.shelf_preview_hunks() == 1)
    });
    let theme = cx.update(|cx| *cx.global::<Theme>());
    let runs = panel.read_with(cx, |panel, cx| panel.shelf_preview_runs(cx));
    assert!(!runs.is_empty(), "the preview paints the changed lines");
    assert!(
        runs.iter().all(|(_, colour)| *colour == theme.text),
        "a file without a grammar is painted in one colour: {runs:?}"
    );
}

#[test]
fn a_changed_word_keeps_its_mark_over_the_syntax_colour() {
    let keyword = hsla(0.6, 0.5, 0.5, 1.0);
    let colours = [ColouredRange {
        range: 0..5,
        colour: keyword,
    }];
    let mark = 6..10;
    let pieces = line_pieces("class Main", std::slice::from_ref(&mark), &colours);
    let parts: Vec<(&str, Option<Hsla>, bool)> = pieces
        .iter()
        .map(|piece| (piece.text.as_str(), piece.colour, piece.marked))
        .collect();
    assert_eq!(
        parts,
        vec![
            ("class", Some(keyword), false),
            (" ", None, false),
            ("Main", None, true),
        ],
        "the mark of the changed word is over the text without a colour"
    );
}
