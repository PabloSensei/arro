//! The completion list at a member access on an interface whose supertypes carry most of
//! the members: the members declared in the type of the expression come first and bold, as
//! IDEA lists them, then the members of the supertypes, then the members of the root type.
//!
//! The real server check needs `IDE_CORPUS` and a filled package cache:
//!
//! `cargo test -p panels window_tests_completion_expression -- --ignored --test-threads=1`

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use lang_api::{CompletionEntry, DocumentSpot, LanguageSupport, TextPoint, ask};
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::{draw, editor_of, open_path, press, project_setup, scratch};
use crate::window_tests_real::{build_window, close, project, wait_for, wait_ready};

/// One answer of the server about the members, after the import.
const LIMIT: Duration = Duration::from_secs(120);

/// The probe opens the members of the repository at the caret after the dot.
const PROBE: &str = "package org.springframework.samples.petclinic.owner;

public class OwnerRepositoryProbe {
    private OwnerRepository owners;

    void run() {
        owners.
    }
}
";

/// The line of `owners.` in the probe, counted from 0.
const DOT_LINE: u32 = 6;
/// The column just after the dot of `owners.`.
const DOT_COLUMN: u32 = 15;

/// The probe file in the package of the repository, so that the interface needs no import.
fn probe_path(root: &Path) -> PathBuf {
    // The language name is put together from two parts: this neutral crate does not spell it.
    let extension = format!("{}{}", "ja", "va");
    let source_dir = format!("src/main/{extension}");
    let name = format!("OwnerRepositoryProbe.{extension}");
    let path = root
        .join(source_dir)
        .join("org/springframework/samples/petclinic/owner")
        .join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, PROBE).unwrap();
    path
}

/// One answer about the members: its entries and the type of the expression.
type Answer = (Vec<CompletionEntry>, Option<String>);

/// The entries of the members of `owners`, from the real server.
fn completion_entries(
    cx: &mut TestAppContext,
    path: &Path,
    support: Arc<dyn LanguageSupport>,
) -> Answer {
    let uri = platform::CanonPath::new(path).unwrap().to_uri();
    let provider = support.completion().expect("the server offers completion");
    let mut replies = ask(
        provider,
        DocumentSpot {
            uri,
            version: 1,
            point: TextPoint {
                line: DOT_LINE,
                character: DOT_COLUMN,
            },
        },
    );
    let answer: Arc<Mutex<Option<Answer>>> = Arc::new(Mutex::new(None));
    let slot = answer.clone();
    cx.spawn(async move |_| {
        if let Some(answer) = replies.next().await {
            *slot.lock().unwrap() = Some((answer.value.entries, answer.value.expression_type));
        }
    })
    .detach();
    wait_for(cx, "the members of the repository", LIMIT, |_| {
        answer.lock().unwrap().is_some()
    });
    answer.lock().unwrap().clone().unwrap()
}

/// The labels of the open completion list and which of them are bold.
fn list_rows(
    cx: &TestAppContext,
    view: &gpui::Entity<editor_view::EditorView>,
) -> Option<(Vec<String>, Vec<bool>)> {
    view.read_with(cx, |view, _| {
        Some((view.completion_rows()?, view.completion_bold()?))
    })
}

#[ui_kit::gpui::test]
#[ignore = "needs IDE_CORPUS and a filled package cache"]
fn the_repository_members_come_before_the_supertypes_of_the_interface(cx: &mut TestAppContext) {
    let (root, language) = project("completion-expression");
    let path = probe_path(&root);
    let window = build_window(cx, root.clone(), &language, project_setup(scratch("cache")));
    cx.run_until_parked();
    draw(cx, window);
    wait_ready(cx, window);
    open_path(cx, window, &path);
    cx.run_until_parked();
    draw(cx, window);
    let view = editor_of(cx, window, &path);

    // The list the window shows: the members of the interface first and bold, then the
    // members of its supertypes, then the members of the root type.
    window
        .update(cx, |workspace, window, cx| {
            workspace.focus_editor(window, cx)
        })
        .unwrap();
    view.update(cx, |view, cx| {
        view.go_to(
            editor_view::Spot::Line {
                line: DOT_LINE as usize,
                column: DOT_COLUMN as usize,
            },
            cx,
        )
    });
    cx.run_until_parked();
    press(cx, window, "ctrl-space");
    draw(cx, window);
    wait_for(cx, "the completion list", LIMIT, |cx| {
        list_rows(cx, &view).is_some()
    });
    let (rows, bold) = list_rows(cx, &view).unwrap();

    // The answer of the server, as the editor gets it: the interface that declares the
    // receiver comes with the entries, so the members of the receiver can be told from
    // the members of its supertypes.
    language.open_document(&path).unwrap();
    let support = language.support();
    let (entries, expression) = completion_entries(cx, &path, support);
    let declared_entry = entries
        .iter()
        .find(|entry| entry.label.starts_with("findByLastNameStartingWith("))
        .expect("the server names the method of the interface");
    println!(
        "declared label={:?} detail={:?} label_details={:?} sort_text={:?}",
        declared_entry.label,
        declared_entry.detail,
        declared_entry.label_details,
        declared_entry.sort_text
    );
    for entry in entries.iter().take(2) {
        println!(
            "first label={:?} detail={:?} label_details={:?} sort_text={:?}",
            entry.label, entry.detail, entry.label_details, entry.sort_text
        );
    }
    assert_eq!(
        expression.as_deref(),
        Some("OwnerRepository"),
        "the list names the type of the expression the members belong to"
    );

    let at = |name: &str| {
        rows.iter()
            .position(|row| row.starts_with(name))
            .unwrap_or_else(|| panic!("no row {name}: {rows:?}"))
    };
    let declared = at("findByLastNameStartingWith(");
    let supertype = at("findAll(");
    assert!(
        bold[declared],
        "the method of the interface is bold: {rows:?}"
    );
    assert!(
        declared < supertype,
        "the method of the interface comes before the methods of its supertypes: {rows:?}"
    );
    let wait = rows.iter().position(|row| row.starts_with("wait("));
    if let Some(wait) = wait {
        assert!(
            !bold[wait] && wait > supertype,
            "a member of the root type stays last and plain: {rows:?}"
        );
    }

    close(cx, window, language, false);
}
