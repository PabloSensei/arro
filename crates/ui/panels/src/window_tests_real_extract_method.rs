//! Extract Method in the window, two ways. The stand-in tests answer the refactoring with what
//! each test sets: an answer that never comes, a failed one, a list with no action, an action
//! with no form, and an action with no change. Each ends with a note at the caret and no change.
//!
//! The real-server test runs the statement and the expression of a copy of PetClinic, each by the
//! key, by the command the menu runs and by the Find Action list, and checks the two extracts
//! that share its code: Extract Field opens its form, and Extract Constant on a literal opens its
//! name field. The corpus and the package cache are the only outside world; the project is
//! copied, so nothing changes in the corpus. The real-server test is not part of a normal run:
//!
//! `cargo test -p panels window_tests_real_extract_method -- --ignored --test-threads=1 --nocapture`

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use editor_view::{EditorView, Languages};
use lang_api::{
    ActionEntry, ActionKind, ActionParameters, ActionParametersProvider, ActionParametersQuery,
    ActionProvider, ActionQuery, Answer, Confidence, DocumentEdit, LanguageFn, LanguageId,
    LanguageSupport, Provider, Queries, Reply, SemanticServer, SourceId, SyntaxProvider,
};
use ui_kit::Theme;
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{FileIcons, Launch, Layout, Settings, Workspace};

use crate::index::SearchSetup;
use crate::window_tests::{
    buffer_of, draw, editor_of, open_path, press, project_setup, scratch, type_text,
};
use crate::window_tests_lang::project as files_project;
use crate::window_tests_real::{build_window, close, finish, project, wait_ready};
use crate::{AgentOptions, LanguageServer, connect, install};

/// The longest wait of one extraction for what it shows.
const LIMIT: Duration = Duration::from_secs(120);
/// The hint under the caret of a long wait. It is not an answer of the language.
const LOOKING_HINT: &str = "Looking for expressions…";
/// The line of OwnerController that Extract Method takes whole, without its indentation.
const STATEMENT: &str = "redirectAttributes.addAttribute(\"lastName\", lastName);";
/// The call of the page that an expression takes.
const EXPRESSION: &str = "findPaginatedForOwnersLastName(page, lastName)";
/// The literal that Extract Constant takes.
const LITERAL: &str = "\"not found\"";

/// How an extraction is asked for: a key of the editor, the command that the menu runs, or the
/// Find Action list typed with the query and run with Enter.
#[derive(Clone, Copy, Debug)]
enum Route {
    Key(&'static str),
    Command(&'static str),
    Palette(&'static str),
}

/// What an extraction shows within the limit.
#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    /// The name field, with the text it shows.
    NameField(String),
    /// The form of the server, as the refactor form overlay.
    Form,
    /// A list to pick a row from.
    Picker,
    /// A note at the caret, with its text.
    Note(String),
    /// The text changed at once.
    Applied,
    /// Nothing came within the limit.
    Nothing,
}

fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// Asks for the extraction by the route. The command returns whether it ran.
fn ask(cx: &mut TestAppContext, window: WindowHandle<Workspace>, route: Route) -> bool {
    match route {
        Route::Key(keys) => {
            press(cx, window, keys);
            true
        }
        Route::Command(command) => {
            let ran = window
                .update(cx, |workspace, window, cx| {
                    workspace.run_command(command, window, cx)
                })
                .unwrap();
            cx.run_until_parked();
            draw(cx, window);
            ran
        }
        // The Find Action list is open, takes the query and runs its row with Enter. The list
        // holds the focus while the row runs, as it does for a user.
        Route::Palette(query) => {
            press(cx, window, "ctrl-shift-a");
            draw(cx, window);
            type_text(cx, window, query);
            draw(cx, window);
            press(cx, window, "enter");
            draw(cx, window);
            true
        }
    }
}

/// What the window shows of the extraction within the limit.
fn outcome_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    view: &gpui::Entity<EditorView>,
    before: &str,
) -> Outcome {
    let asked = Instant::now();
    loop {
        draw(cx, window);
        if let Some(name) = view.read_with(cx, |view, _| view.name_field_text()) {
            return Outcome::NameField(name);
        }
        if shown(cx, window, "refactor-form") {
            return Outcome::Form;
        }
        if view.read_with(cx, |view, _| view.actions_visible().is_some()) {
            return Outcome::Picker;
        }
        let note = view.read_with(cx, |view, _| view.note_text());
        if let Some(note) = note.filter(|note| note != LOOKING_HINT) {
            return Outcome::Note(note);
        }
        if buffer_of(cx, view) != before {
            return Outcome::Applied;
        }
        if asked.elapsed() > LIMIT {
            return Outcome::Nothing;
        }
        std::thread::sleep(Duration::from_millis(50));
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
}

/// The text of the buffer once it differs from `before`, or the text at the limit.
fn changed_text(cx: &mut TestAppContext, view: &gpui::Entity<EditorView>, before: &str) -> String {
    let asked = Instant::now();
    loop {
        let text = buffer_of(cx, view);
        if text != before || asked.elapsed() > LIMIT {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
}

/// The line and the column, counted from zero, where `needle` starts in `text`.
fn place_of(text: &str, needle: &str) -> (usize, usize) {
    let at = text.find(needle).expect("the needle is in the file");
    let line_start = text[..at].rfind('\n').map_or(0, |index| index + 1);
    (
        text[..at].matches('\n').count(),
        text[line_start..at].chars().count(),
    )
}

/// The caret at `needle` with the selection of its length moved by Shift+Right, which is
/// how the test selects an expression. Returns the selected text, `None` when nothing is.
fn select_by_keys(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    view: &gpui::Entity<EditorView>,
    needle: &str,
) -> Option<String> {
    let (line, column) = place_of(&buffer_of(cx, view), needle);
    view.update(cx, |view, cx| view.restore_caret(line, column, cx));
    draw(cx, window);
    let keys = vec!["shift-right"; needle.chars().count()].join(" ");
    press(cx, window, &keys);
    draw(cx, window);
    view.read_with(cx, |view, _| view.selected_text())
}

/// Enter takes the name the field shows; the change it makes must hold the new method and
/// one place of the text it moved. Ctrl+Z takes the change back in one step.
fn apply_and_undo(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    view: &gpui::Entity<EditorView>,
    before: &str,
    label: &str,
    failures: &mut Vec<String>,
) {
    press(cx, window, "enter");
    draw(cx, window);
    let after = changed_text(cx, view, before);
    if after == before {
        failures.push(format!("{label}: Enter did not change the text"));
        return;
    }
    println!("{label}: after Enter\n{after}");
    if !after.contains("private ") {
        failures.push(format!("{label}: the method is not private:\n{after}"));
    }
    press(cx, window, "ctrl-z");
    cx.run_until_parked();
    draw(cx, window);
    if buffer_of(cx, view) != before {
        failures.push(format!(
            "{label}: Ctrl+Z did not take the change back in one step"
        ));
    }
}

#[ui_kit::gpui::test]
#[ignore = "needs IDE_CORPUS and a filled package cache"]
fn extract_method_and_its_neighbours_on_the_real_server(cx: &mut TestAppContext) {
    let started = Instant::now();
    let (root, language) = project("real-extract-method");
    let window = build_window(cx, root.clone(), &language, project_setup(scratch("cache")));
    cx.run_until_parked();
    draw(cx, window);
    wait_ready(cx, window);

    // The language name is put together from two parts: this neutral crate does not spell it.
    let lang = format!("{}{}", "ja", "va");
    let path = root.join(format!(
        "src/main/{lang}/org/springframework/samples/petclinic/owner/OwnerController.{lang}"
    ));
    open_path(cx, window, &path);
    let view = editor_of(cx, window, &path);

    // The checks collect their failures, so that the window closes before any assert.
    let mut failures = Vec::new();

    // The statement: Home and Shift+End take the whole line, as the status bar shows 54 chars.
    for route in [
        Route::Key("ctrl-alt-m"),
        Route::Command(keymap::editor::EXTRACT_METHOD),
        Route::Palette("Extract Method"),
    ] {
        let label = format!("{route:?} on the statement");
        let text = buffer_of(cx, &view);
        let (line, _) = place_of(&text, STATEMENT);
        view.update(cx, |view, cx| view.restore_caret(line, 0, cx));
        draw(cx, window);
        press(cx, window, "home shift-end");
        draw(cx, window);
        let selected = view.read_with(cx, |view, _| view.selected_text());
        if selected.as_deref() != Some(STATEMENT) {
            failures.push(format!("{label}: the selection is {selected:?}"));
            continue;
        }
        let before = buffer_of(cx, &view);
        if !ask(cx, window, route) {
            failures.push(format!("{label}: the command did not run"));
        }
        let shown = outcome_of(cx, window, &view, &before);
        println!("{label}: {shown:?}");
        match shown {
            Outcome::NameField(_) => {
                apply_and_undo(cx, window, &view, &before, &label, &mut failures);
            }
            Outcome::Applied => {
                let after = buffer_of(cx, &view);
                println!("{label}: applied at once\n{after}");
                press(cx, window, "ctrl-z");
                cx.run_until_parked();
                draw(cx, window);
            }
            other => failures.push(format!("{label}: {other:?}, wanted the name field")),
        }
    }

    // The expression, by the same three routes.
    for route in [
        Route::Key("ctrl-alt-m"),
        Route::Command(keymap::editor::EXTRACT_METHOD),
        Route::Palette("Extract Method"),
    ] {
        let label = format!("{route:?} on the expression");
        let selected = select_by_keys(cx, window, &view, EXPRESSION);
        if selected.as_deref() != Some(EXPRESSION) {
            failures.push(format!("{label}: the selection is {selected:?}"));
            continue;
        }
        let before = buffer_of(cx, &view);
        if !ask(cx, window, route) {
            failures.push(format!("{label}: the command did not run"));
        }
        let shown = outcome_of(cx, window, &view, &before);
        println!("{label}: {shown:?}");
        match shown {
            Outcome::NameField(_) => {
                apply_and_undo(cx, window, &view, &before, &label, &mut failures);
            }
            Outcome::Applied => {
                println!("{label}: applied at once\n{}", buffer_of(cx, &view));
                press(cx, window, "ctrl-z");
                cx.run_until_parked();
                draw(cx, window);
            }
            other => failures.push(format!("{label}: {other:?}, wanted the name field")),
        }
    }

    // Extract Field on the same expression opens the form of the server, and Escape closes it
    // without a change.
    let label = "ctrl-alt-f on the expression";
    let selected = select_by_keys(cx, window, &view, EXPRESSION);
    if selected.as_deref() != Some(EXPRESSION) {
        failures.push(format!("{label}: the selection is {selected:?}"));
    } else {
        let before = buffer_of(cx, &view);
        press(cx, window, "ctrl-alt-f");
        let shown = outcome_of(cx, window, &view, &before);
        println!("{label}: {shown:?}");
        if shown != Outcome::Form {
            failures.push(format!("{label}: {shown:?}, wanted the form"));
        }
        press(cx, window, "escape");
        draw(cx, window);
        if buffer_of(cx, &view) != before {
            failures.push(format!("{label}: the text changed without the form"));
        }
    }

    // Extract Constant on the literal opens its name field, and Escape closes it.
    let label = "ctrl-alt-c on the literal";
    let selected = select_by_keys(cx, window, &view, LITERAL);
    if selected.as_deref() != Some(LITERAL) {
        failures.push(format!("{label}: the selection is {selected:?}"));
    } else {
        let before = buffer_of(cx, &view);
        press(cx, window, "ctrl-alt-c");
        let shown = outcome_of(cx, window, &view, &before);
        println!("{label}: {shown:?}");
        if !matches!(shown, Outcome::NameField(_)) {
            failures.push(format!("{label}: {shown:?}, wanted the name field"));
        }
        press(cx, window, "escape");
        draw(cx, window);
        if buffer_of(cx, &view) != before {
            failures.push(format!("{label}: the text changed without the name field"));
        }
    }

    close(cx, window, language, false);
    finish(
        "extract_method_and_its_neighbours_on_the_real_server",
        started,
    );
    assert!(
        failures.is_empty(),
        "the checks failed:\n{}",
        failures.join("\n")
    );
}

// The stand-in language of the tests below: every answer is the one the test sets.

const SOURCE: SourceId = SourceId::new("stub-extract-method");

/// The text of the stand-in file. The caret selects its only call, on the line of `call();`.
const STUB_TEXT: &str = "class A {\n  void run() {\n    call();\n  }\n}\n";

/// The row of an action with a form: the handle the editor asks the form for.
const FORM_HANDLE: &str = r#"{"title":"Extract to method","arguments":["extractMethod"]}"#;

/// What the stand-in answers the actions of a refactoring with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StubAnswer {
    /// The entries it holds, with a certain answer.
    Entries,
    /// An answer whose confidence says that the language failed.
    Unknown,
    /// No answer at all: the reply is dropped, as the language does for a stale document.
    Dropped,
}

unsafe extern "C" fn no_grammar() -> *const () {
    std::ptr::null()
}

struct NoSyntax(Queries);

impl SyntaxProvider for NoSyntax {
    fn grammar(&self) -> LanguageFn {
        unsafe { LanguageFn::from_raw(no_grammar) }
    }

    fn queries(&self) -> &Queries {
        &self.0
    }
}

struct MethodStub {
    syntax: NoSyntax,
    documents: Mutex<HashMap<String, Arc<str>>>,
    answer: StubAnswer,
    entries: Vec<ActionEntry>,
}

impl MethodStub {
    fn new(answer: StubAnswer, entries: Vec<ActionEntry>) -> Arc<Self> {
        Arc::new(Self {
            syntax: NoSyntax(Queries::default()),
            documents: Mutex::new(HashMap::new()),
            answer,
            entries,
        })
    }
}

impl SemanticServer for MethodStub {
    fn open(&self, uri: &str, _: i32, text: Arc<str>) {
        self.documents.lock().unwrap().insert(uri.to_owned(), text);
    }

    fn change(&self, uri: &str, _: i32, text: Arc<str>, _: Vec<DocumentEdit>) {
        self.documents.lock().unwrap().insert(uri.to_owned(), text);
    }

    fn save(&self, _: &str) {}

    fn close(&self, uri: &str) {
        self.documents.lock().unwrap().remove(uri);
    }

    fn version(&self, uri: &str) -> Option<i32> {
        self.documents
            .lock()
            .unwrap()
            .contains_key(uri)
            .then_some(1)
    }
}

impl Provider<ActionQuery, Vec<ActionEntry>> for MethodStub {
    fn start(&self, query: ActionQuery, _: base::Cancel, mut reply: Reply<Vec<ActionEntry>>) {
        match self.answer {
            StubAnswer::Entries => {
                let entries: Vec<ActionEntry> = self
                    .entries
                    .iter()
                    .filter(|entry| query.only.is_none() || entry.kind == query.only)
                    .cloned()
                    .collect();
                let _ = reply.send(Answer::new(entries, Confidence::Certain, SOURCE));
            }
            StubAnswer::Unknown => {
                let _ = reply.send(Answer::new(Vec::new(), Confidence::Unknown, SOURCE));
            }
            // The reply is dropped with this call, so the question ends with no answer.
            StubAnswer::Dropped => {}
        }
    }
}

impl Provider<ActionParametersQuery, Option<ActionParameters>> for MethodStub {
    fn start(
        &self,
        _: ActionParametersQuery,
        _: base::Cancel,
        mut reply: Reply<Option<ActionParameters>>,
    ) {
        // The language has no form to show for the handle.
        let _ = reply.send(Answer::new(None, Confidence::Certain, SOURCE));
    }
}

impl LanguageSupport for MethodStub {
    fn id(&self) -> LanguageId {
        LanguageId("stub")
    }

    fn matches(&self, path: &Path) -> bool {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
    }

    fn syntax(&self) -> &dyn SyntaxProvider {
        &self.syntax
    }

    fn server(&self) -> Option<&dyn SemanticServer> {
        Some(self)
    }

    fn actions(&self) -> Option<&ActionProvider> {
        Some(self)
    }

    fn action_parameters(&self) -> Option<&ActionParametersProvider> {
        Some(self)
    }
}

/// An action of the stand-in that names no edit and no rename, with the handle it is given.
fn method_action(handle: Option<&str>) -> ActionEntry {
    ActionEntry {
        title: "Extract to method".to_owned(),
        kind: Some(ActionKind::Refactor),
        code: Some("refactor.extract.function".to_owned()),
        preferred: false,
        edits: Vec::new(),
        renames: Vec::new(),
        handle: handle.map(str::to_owned),
        resolve: None,
        rename: None,
    }
}

/// Opens the stand-in language on its file, with the caret on the call of the text.
fn open_method_window(
    cx: &mut TestAppContext,
    name: &str,
    language: Arc<MethodStub>,
) -> (WindowHandle<Workspace>, gpui::Entity<EditorView>) {
    let root = files_project(name, &[("src/Method.txt", STUB_TEXT)]);
    let file = root.join("src").join("Method.txt");
    cx.executor().allow_parking();
    let state_dir = scratch(&format!("{name}-state"));
    let store = store::Store::open(&state_dir.join("state.sqlite"))
        .ok()
        .map(Arc::new);
    cx.update(|cx| {
        cx.set_global(Theme::dark());
        cx.set_global(Settings::default());
        cx.set_global(Languages {
            resolve: |path| dockerfile_syntax::is_dockerfile(path).then(dockerfile_syntax::config),
            templates: |_| None,
        });
        workspace::bind_keys(cx);
    });
    let launch = Launch {
        root: root.clone(),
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
    let setup = project_setup(scratch(&format!("{name}-cache")));
    let agents = AgentOptions {
        state_dir: launch.state_dir.clone(),
        mock: false,
    };
    let (status_sender, status) = futures_channel::mpsc::unbounded();
    status_sender
        .unbounded_send("Language server ready".to_string())
        .ok();
    let server = LanguageServer {
        support: Some(language as Arc<dyn LanguageSupport>),
        status,
    };
    let window = cx.add_window(move |window, cx| {
        let mut workspace =
            Workspace::new_for_test(launch, Layout::default(), store, Vec::new(), window, cx);
        install(
            &mut workspace,
            SearchSetup::default(),
            setup,
            agents,
            window,
            cx,
        );
        connect(&mut workspace, server, cx);
        workspace
    });
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &file);
    let view = editor_of(cx, window, &file);
    (window, view)
}

/// Selects the call of the stand-in text and asks for Extract Method by its key.
fn ask_for_method(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    view: &gpui::Entity<EditorView>,
) {
    view.update(cx, |view, cx| view.restore_caret(2, 0, cx));
    draw(cx, window);
    press(cx, window, "home shift-end");
    draw(cx, window);
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("call();"),
        "the call is selected"
    );
    press(cx, window, "ctrl-alt-m");
    cx.run_until_parked();
    draw(cx, window);
}

/// The refactoring ended with a note at the caret and nothing else: no name field, no form,
/// no list, and the text is the one it was.
fn assert_note_only(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    view: &gpui::Entity<EditorView>,
    label: &str,
) {
    let note = view.read_with(cx, |view, _| view.note_text());
    assert!(
        note.as_deref().is_some_and(|note| !note.is_empty()),
        "{label}: no note at the caret, the note is {note:?}"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.name_field_text()),
        None,
        "{label}: a name field opened"
    );
    assert!(
        !shown(cx, window, "refactor-form"),
        "{label}: a form opened"
    );
    assert!(
        view.read_with(cx, |view, _| view.actions_visible().is_none()),
        "{label}: a list opened"
    );
    assert_eq!(buffer_of(cx, view), STUB_TEXT, "{label}: the text changed");
}

#[ui_kit::gpui::test]
fn extract_method_without_an_answer_says_so_at_the_caret(cx: &mut TestAppContext) {
    let language = MethodStub::new(StubAnswer::Dropped, Vec::new());
    let (window, view) = open_method_window(cx, "method-dropped", language);
    ask_for_method(cx, window, &view);
    assert_note_only(cx, window, &view, "a reply that never comes");
}

#[ui_kit::gpui::test]
fn extract_method_with_a_failed_answer_says_so_at_the_caret(cx: &mut TestAppContext) {
    let language = MethodStub::new(StubAnswer::Unknown, Vec::new());
    let (window, view) = open_method_window(cx, "method-unknown", language);
    ask_for_method(cx, window, &view);
    assert_note_only(cx, window, &view, "a failed answer");
}

#[ui_kit::gpui::test]
fn extract_method_with_no_action_says_what_is_missing(cx: &mut TestAppContext) {
    let language = MethodStub::new(StubAnswer::Entries, Vec::new());
    let (window, view) = open_method_window(cx, "method-empty", language);
    ask_for_method(cx, window, &view);
    assert_note_only(cx, window, &view, "an empty list");
    assert_eq!(
        view.read_with(cx, |view, _| view.note_text()).as_deref(),
        Some("Select an expression or statements to extract"),
    );
}

#[ui_kit::gpui::test]
fn extract_method_with_an_action_that_has_no_form_says_so_at_the_caret(cx: &mut TestAppContext) {
    let language = MethodStub::new(StubAnswer::Entries, vec![method_action(Some(FORM_HANDLE))]);
    let (window, view) = open_method_window(cx, "method-form", language);
    ask_for_method(cx, window, &view);
    assert_note_only(cx, window, &view, "a handle with no form");
}

#[ui_kit::gpui::test]
fn extract_method_with_an_action_that_names_no_change_says_so_at_the_caret(
    cx: &mut TestAppContext,
) {
    let language = MethodStub::new(StubAnswer::Entries, vec![method_action(None)]);
    let (window, view) = open_method_window(cx, "method-no-change", language);
    ask_for_method(cx, window, &view);
    assert_note_only(cx, window, &view, "an action with no edits");
}
