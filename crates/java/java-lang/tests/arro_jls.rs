//! The Java facade with arro-jls, the pure-Rust language server, on real projects.
//!
//! `cargo test -p java-lang --test arro_jls -- --ignored --test-threads=1`
//! Needs `ARRO_JLS_EXE` pointing at an arro-jls build and the corpus projects.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use java_lang::{ArroJlsConfig, JavaProject, Runtime, State};
use lang_api::{
    ActionKind, ActionQuery, CodeLensQuery, Confidence, DiagnosticsQuery, FormatQuery,
    LanguageSupport, NavigationKind, NavigationQuery, RenameQuery, SemanticTokensQuery, Severity,
    SymbolQuery, TextPoint, TextSpan, ask,
};
use lsp_client::lsp_types::Position;
use lsp_client::uri::file_uri;
use lsp_client::utf16::position_at;
use platform::CanonPath;
use sidecar::Trust;
use tokio::time::{sleep, timeout};

const READY: Duration = Duration::from_secs(120);
const ANSWER: Duration = Duration::from_secs(60);

const SKIPPED: &[&str] = &[
    ".git",
    "target",
    "build",
    "bin",
    ".gradle",
    "node_modules",
    "src-super",
];

fn corpus() -> PathBuf {
    if let Some(folder) = std::env::var_os("IDE_CORPUS") {
        return PathBuf::from(folder);
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .ancestors()
        .map(|folder| folder.join("corpus"))
        .find(|folder| folder.join("src").is_dir())
        .expect("the corpus folder of the checkout; set IDE_CORPUS to override")
}

fn executable() -> PathBuf {
    let exe = std::env::var_os("ARRO_JLS_EXE")
        .map(PathBuf::from)
        .expect("set ARRO_JLS_EXE to the arro-jls executable");
    assert!(exe.is_file(), "arro-jls is not there: {}", exe.display());
    exe
}

fn copy_tree(from: &Path, to: &Path, inside_sources: bool) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if !inside_sources && SKIPPED.contains(&text.as_ref()) {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            copy_tree(
                &entry.path(),
                &to.join(&name),
                inside_sources || text == "src",
            );
        } else {
            fs::copy(entry.path(), to.join(&name)).unwrap();
        }
    }
}

struct Fixture {
    root: PathBuf,
    config: ArroJlsConfig,
}

fn fixture(project: &str, name: &str) -> Fixture {
    let corpus = corpus();
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("arro-jls-tests")
        .join(name);
    let root = scratch.join("project");
    if !root.exists() {
        copy_tree(&corpus.join("src").join(project), &root, false);
    }
    let config = config_for(&corpus, &root, &scratch.join("state"));
    Fixture { root, config }
}

fn config_for(corpus: &Path, root: &Path, state_dir: &Path) -> ArroJlsConfig {
    let _ = fs::remove_dir_all(state_dir);
    fs::create_dir_all(state_dir).unwrap();
    let scratch = state_dir.parent().unwrap_or(state_dir);

    let repository = std::env::var_os("MAVEN_USER_HOME")
        .map(PathBuf::from)
        .map(|home| home.join("repository"))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_else(|| ".".into()))
                .join(".m2")
                .join("repository")
        });
    let settings = scratch.join("maven-settings.xml");
    let repository = repository.display().to_string().replace('\\', "/");
    fs::write(
        &settings,
        format!(
            "<settings><localRepository>{repository}</localRepository><offline>true</offline></settings>"
        ),
    )
    .unwrap();

    let runtime = |name: &str, version: &str, default| Runtime {
        name: name.to_owned(),
        home: fs::canonicalize(corpus.join("jdk").join(version)).unwrap(),
        default,
    };
    let gradle_user_home = std::env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".gradle"))
        });
    ArroJlsConfig {
        executable: executable(),
        project_root: root.to_path_buf(),
        state_dir: state_dir.to_path_buf(),
        java_home: fs::canonicalize(corpus.join("jdk").join("25")).unwrap(),
        runtimes: vec![
            runtime("JavaSE-17", "17", true),
            runtime("JavaSE-25", "25", false),
        ],
        maven_settings: Some(settings),
        gradle_user_home,
        offline: true,
        environment: Default::default(),
    }
}

#[cfg(windows)]
fn memory_kb(pid: u32) -> Option<u64> {
    use std::process::Command;
    let output = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().find(|line| line.contains(&pid.to_string()))?;
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    for character in line.chars() {
        match character {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                fields.push(std::mem::take(&mut field));
            }
            _ => field.push(character),
        }
    }
    fields.push(field);
    let column = fields.get(4)?;
    let digits: String = column.chars().filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(not(windows))]
fn memory_kb(_pid: u32) -> Option<u64> {
    None
}

async fn first<T>(replies: lang_api::Replies<T>) -> Option<T> {
    let mut replies = replies;
    let answer = timeout(ANSWER, replies.next())
        .await
        .expect("no answer in time");
    answer.map(|answer| answer.value)
}

async fn workspace_symbols(project: &JavaProject, class: &str) -> Vec<lang_api::SymbolEntry> {
    let provider = project.workspace_symbols().unwrap();
    for attempt in 1..=5 {
        let mut replies = ask(provider, SymbolQuery(class.to_owned()));
        let answer = timeout(ANSWER, replies.next())
            .await
            .expect("no answer in time")
            .expect("the search stayed silent");
        if answer.confidence != Confidence::Unknown {
            return answer.value;
        }
        eprintln!("{class}: no answer yet, attempt {attempt}");
        sleep(Duration::from_millis(200)).await;
    }
    panic!("no answer for {class}");
}

struct Open<'a> {
    project: &'a JavaProject,
    uri: String,
    text: String,
    version: i32,
}

impl Open<'_> {
    fn point(&self, offset: usize) -> TextPoint {
        let position = position_at(&self.text, offset);
        TextPoint {
            line: position.line,
            character: position.character,
        }
    }

    fn spot(&self, needle: &str, shift: usize) -> lang_api::DocumentSpot {
        let offset = self.text.find(needle).unwrap() + shift;
        lang_api::DocumentSpot {
            uri: self.uri.clone(),
            version: self.version,
            point: self.point(offset),
        }
    }

    fn span(&self, needle: &str) -> TextSpan {
        let start = self.text.find(needle).unwrap();
        TextSpan {
            start: self.point(start),
            end: self.point(start + needle.len()),
        }
    }

    fn offset(&self, point: TextPoint) -> usize {
        lsp_client::utf16::offset_at(&self.text, Position::new(point.line, point.character))
    }

    fn replace(&mut self, start: usize, end: usize, new_text: &str) {
        let span = TextSpan {
            start: self.point(start),
            end: self.point(end),
        };
        self.text.replace_range(start..end, new_text);
        self.version += 1;
        self.project.server().unwrap().change(
            &self.uri,
            self.version,
            self.text.as_str().into(),
            vec![lang_api::DocumentEdit {
                span,
                text: new_text.to_owned(),
            }],
        );
    }

    fn apply(&mut self, edits: Vec<lang_api::DocumentEdit>) {
        let mut ranges: Vec<(usize, usize, String)> = edits
            .into_iter()
            .map(|edit| {
                (
                    self.offset(edit.span.start),
                    self.offset(edit.span.end),
                    edit.text,
                )
            })
            .collect();
        ranges.sort_by_key(|range| range.0);
        for (start, end, text) in ranges.into_iter().rev() {
            self.replace(start, end, &text);
        }
    }
}

async fn wait_error(project: &JavaProject, uri: &str, wanted: bool) {
    let diagnostics = project.diagnostics().unwrap();
    let mut lists = ask(diagnostics, DiagnosticsQuery(uri.to_owned()));
    timeout(ANSWER, async {
        while let Some(list) = lists.next().await {
            let has_error = list
                .value
                .iter()
                .any(|entry| entry.severity == Severity::Error);
            if has_error == wanted {
                return;
            }
        }
        panic!("diagnostics ended");
    })
    .await
    .expect("diagnostics did not arrive");
}

async fn wait_message(project: &JavaProject, uri: &str, needle: &str, wanted: bool) {
    let diagnostics = project.diagnostics().unwrap();
    let mut lists = ask(diagnostics, DiagnosticsQuery(uri.to_owned()));
    timeout(ANSWER, async {
        while let Some(list) = lists.next().await {
            let has_message = list
                .value
                .iter()
                .any(|entry| entry.severity == Severity::Error && entry.message.contains(needle));
            if has_message == wanted {
                return;
            }
        }
        panic!("diagnostics ended");
    })
    .await
    .expect("diagnostics did not arrive");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs ARRO_JLS_EXE and the corpus projects"]
async fn petclinic_runs_on_arro_jls() {
    let started = Instant::now();
    let Fixture { root, config } = fixture("petclinic", "petclinic");
    let project = JavaProject::open(config, Trust::Trusted).unwrap();
    let mut status = project.status();
    timeout(READY, async {
        loop {
            if status.borrow_and_update().state == State::Ready {
                return;
            }
            status.changed().await.unwrap();
        }
    })
    .await
    .expect("ready");
    eprintln!("ready in {:.2} s", started.elapsed().as_secs_f64());

    let path =
        root.join("src/main/java/org/springframework/samples/petclinic/owner/OwnerController.java");
    let uri = file_uri(&CanonPath::new(&path).unwrap())
        .unwrap()
        .as_str()
        .to_owned();
    let text = fs::read_to_string(&path).unwrap();
    project
        .server()
        .unwrap()
        .open(&uri, 1, text.as_str().into());
    let mut open = Open {
        project: &project,
        uri: uri.clone(),
        text,
        version: 1,
    };

    // Workspace symbols bring in the index.
    let scan_started = Instant::now();
    let symbols = workspace_symbols(&project, "OwnerRepository").await;
    eprintln!(
        "first workspace query {:.2} s, {} symbols",
        scan_started.elapsed().as_secs_f64(),
        symbols.len()
    );
    assert!(
        symbols
            .iter()
            .any(|symbol| symbol.name == "OwnerRepository"),
        "{symbols:?}"
    );

    // Diagnostics of the opened file.
    let diagnostics = first(ask(
        project.diagnostics().unwrap(),
        DiagnosticsQuery(uri.clone()),
    ))
    .await
    .unwrap_or_default();
    for entry in &diagnostics {
        eprintln!(
            "diagnostic: {:?} {} {:?}",
            entry.severity, entry.message, entry.span
        );
    }

    // Hover, definition and completion.
    let hover = first(ask(
        project.hover().unwrap(),
        open.spot("OwnerRepository", 2),
    ))
    .await
    .unwrap_or_else(|| panic!("no hover"));
    assert!(!hover.0.is_empty());
    eprintln!("hover: {}", hover.0.lines().next().unwrap_or_default());

    let owners = open.text.find("owners.findByLastName").unwrap() + "owners.".len();
    let spot = lang_api::DocumentSpot {
        uri: uri.clone(),
        version: 1,
        point: open.point(owners),
    };
    let list = first(ask(project.completion().unwrap(), spot))
        .await
        .unwrap_or_else(|| panic!("no completion"));
    eprintln!("completion entries: {}", list.entries.len());
    assert!(
        list.entries
            .iter()
            .any(|entry| entry.label.contains("findByLastName")),
        "{:?}",
        list.entries.iter().map(|e| &e.label).collect::<Vec<_>>()
    );

    let navigation = project.navigation().unwrap();
    let defs = first(ask(
        navigation,
        NavigationQuery {
            kind: NavigationKind::Definition,
            spot: open.spot("OwnerRepository", 2),
        },
    ))
    .await
    .unwrap_or_default();
    assert!(
        defs.iter()
            .any(|def| def.uri.ends_with("OwnerRepository.java")),
        "{defs:?}"
    );
    let member_defs = first(ask(
        navigation,
        NavigationQuery {
            kind: NavigationKind::Definition,
            spot: open.spot("getLastName()", 1),
        },
    ))
    .await
    .unwrap_or_default();
    assert!(
        member_defs
            .iter()
            .any(|def| def.uri.ends_with("Person.java")),
        "{member_defs:?}"
    );
    let jdk_defs = first(ask(
        navigation,
        NavigationQuery {
            kind: NavigationKind::Definition,
            spot: open.spot("List<Owner>", 1),
        },
    ))
    .await
    .unwrap_or_default();
    eprintln!(
        "JDK definition: {:?}",
        jdk_defs.iter().map(|def| &def.uri).collect::<Vec<_>>()
    );

    // A broken type appears and clears.
    let insert = open.text.find("this.owners.save(owner);").unwrap();
    let bad = "int bad = \"x\"; ";
    open.replace(insert, insert, bad);
    wait_error(&project, &uri, true).await;
    open.replace(insert, insert + bad.len(), "");
    wait_error(&project, &uri, false).await;

    // Formatting returns edits.
    let query = FormatQuery {
        uri: uri.clone(),
        version: open.version,
        tab_size: 4,
        insert_spaces: true,
    };
    let edits = first(ask(project.format().unwrap(), query))
        .await
        .unwrap_or_default();
    eprintln!("format edits: {}", edits.len());

    // Quick fix for an import is offered.
    let line = open.text.find("this.owners.save(owner);").unwrap();
    open.replace(line, line, "LinkedList<String> more = null; ");
    wait_error(&project, &uri, true).await;
    let actions = project.actions().unwrap();
    let mut found = Vec::new();
    for _ in 0..40 {
        let entries = first(ask(
            actions,
            ActionQuery {
                uri: uri.clone(),
                version: open.version,
                span: open.span("LinkedList"),
                only: Some(ActionKind::QuickFix),
            },
        ))
        .await
        .unwrap_or_default();
        if !entries.is_empty() {
            found = entries;
            break;
        }
        sleep(Duration::from_millis(200)).await;
    }
    eprintln!(
        "quick fixes: {:?}",
        found.iter().map(|a| &a.title).collect::<Vec<_>>()
    );
    let import = found
        .iter()
        .find(|entry| entry.title.contains("Add import") && entry.title.contains("LinkedList"))
        .unwrap_or_else(|| {
            panic!(
                "no LinkedList fix: {:?}",
                found.iter().map(|a| &a.title).collect::<Vec<_>>()
            )
        });
    let edits: Vec<lang_api::DocumentEdit> = import
        .edits
        .iter()
        .filter(|source| source.uri == uri)
        .flat_map(|source| source.edits.clone())
        .collect();
    open.apply(edits);
    assert!(
        open.text.contains("import java.util.LinkedList;"),
        "{}",
        open.text
    );
    wait_error(&project, &uri, false).await;

    // References and rename of a method in the open file.
    let references = first(ask(
        project.references().unwrap(),
        open.spot("findPaginatedForOwnersLastName", 1),
    ))
    .await
    .unwrap_or_default();
    assert!(references.len() >= 2, "{references:?}");
    let change = first(ask(
        project.rename().unwrap(),
        RenameQuery {
            spot: open.spot("findPaginatedForOwnersLastName", 1),
            new_name: "findOwnersByLastName".to_owned(),
        },
    ))
    .await
    .expect("rename answer");
    assert!(
        change.edits.iter().any(|source| source
            .edits
            .iter()
            .any(|edit| edit.text == "findOwnersByLastName")),
        "{:?}",
        change.edits
    );

    // Code lenses and semantic tokens arrive through the Arro providers.
    let lenses = first(ask(
        project.code_lens().unwrap(),
        CodeLensQuery {
            uri: uri.clone(),
            version: open.version,
        },
    ))
    .await
    .unwrap_or_default();
    eprintln!(
        "code lenses: {:?}",
        lenses.iter().map(|lens| &lens.title).collect::<Vec<_>>()
    );
    assert!(!lenses.is_empty(), "no code lenses");
    let tokens = first(ask(
        project.semantic_tokens().unwrap(),
        SemanticTokensQuery {
            uri: uri.clone(),
            version: open.version,
            range: None,
        },
    ))
    .await
    .unwrap_or_default();
    assert!(!tokens.is_empty(), "no semantic tokens");

    // Killing the server brings a new one, which receives the open document again.
    let old_pid = project.status().borrow().process_id.unwrap();
    let killed = Command::new("taskkill")
        .args(["/F", "/PID", &old_pid.to_string()])
        .output()
        .unwrap();
    assert!(killed.status.success());
    let mut restarted = project.status();
    timeout(READY, async {
        loop {
            let status = restarted.borrow_and_update().clone();
            if status.state == State::Ready && status.generation >= 2 {
                return;
            }
            restarted.changed().await.unwrap();
        }
    })
    .await
    .expect("the server restarts after a crash");
    let new_pid = restarted.borrow().process_id.unwrap();
    assert_ne!(new_pid, old_pid);
    let mut hover_after_restart = false;
    for _ in 0..40 {
        if first(ask(
            project.hover().unwrap(),
            open.spot("OwnerRepository", 2),
        ))
        .await
        .is_some()
        {
            hover_after_restart = true;
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    assert!(
        hover_after_restart,
        "the replayed document answers after restart"
    );

    project.stop().await;
    eprintln!(
        "petclinic test finished in {:.2} s",
        started.elapsed().as_secs_f64()
    );
}

async fn run_large_project(project_name: &str, symbol: &str) {
    if let Ok(only) = std::env::var("ARRO_JLS_ONLY")
        && only != project_name
    {
        return;
    }
    let corpus = corpus();
    let root = corpus.join("src").join(project_name);
    if !root.join("pom.xml").is_file()
        && !root.join("build.gradle").is_file()
        && !root.join("build.gradle.kts").is_file()
    {
        eprintln!("{project_name}: skipped, not in the corpus");
        return;
    }
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("arro-jls-corpus")
        .join(project_name);
    let config = config_for(&corpus, &root, &scratch.join("state"));
    let started = Instant::now();
    let project = JavaProject::open(config, Trust::Trusted).unwrap();
    let mut status = project.status();
    timeout(READY, async {
        loop {
            if status.borrow_and_update().state == State::Ready {
                return;
            }
            status.changed().await.unwrap();
        }
    })
    .await
    .expect("ready");
    let process_id = status.borrow().process_id.unwrap();
    eprintln!(
        "{project_name}: ready in {:.2} s, pid {process_id}, rss {} KB",
        started.elapsed().as_secs_f64(),
        memory_kb(process_id).unwrap_or(0)
    );

    let scan_started = Instant::now();
    let symbols = workspace_symbols(&project, symbol).await;
    eprintln!(
        "{project_name}: workspace/symbol '{symbol}' {:.2} s, {} found, rss {} KB",
        scan_started.elapsed().as_secs_f64(),
        symbols.len(),
        memory_kb(process_id).unwrap_or(0)
    );
    assert!(
        !symbols.is_empty(),
        "{project_name}: no workspace symbol for {symbol}"
    );
    let found_symbol = symbols
        .iter()
        .find(|entry| entry.place.is_some())
        .unwrap_or(&symbols[0]);
    let place = found_symbol.place.as_ref().expect("the symbol has a place");
    let uri = place.uri.clone();
    let path = lsp_client::uri::file_path(&lsp_client::lsp_types::Uri::from_str(&uri).unwrap())
        .expect("a file URI");
    let text = fs::read_to_string(&path).unwrap();
    project
        .server()
        .unwrap()
        .open(&uri, 1, text.as_str().into());

    let diagnostics = first(ask(
        project.diagnostics().unwrap(),
        DiagnosticsQuery(uri.clone()),
    ))
    .await
    .unwrap_or_default();
    let errors = diagnostics
        .iter()
        .filter(|entry| entry.severity == Severity::Error)
        .count();
    eprintln!(
        "{project_name}: opened {} ({} diagnostics, {errors} errors), rss {} KB",
        path.file_name().unwrap().to_string_lossy(),
        diagnostics.len(),
        memory_kb(process_id).unwrap_or(0)
    );
    for entry in diagnostics.iter().take(5) {
        eprintln!("  {:?}: {}", entry.severity, entry.message);
    }

    let hover_started = Instant::now();
    let hover = first(ask(
        project.hover().unwrap(),
        lang_api::DocumentSpot {
            uri: uri.clone(),
            version: 1,
            point: place.span.start,
        },
    ))
    .await;
    eprintln!(
        "{project_name}: hover {:.3} s, {}",
        hover_started.elapsed().as_secs_f64(),
        hover.is_some_and(|hover| !hover.0.is_empty())
    );

    let refs_started = Instant::now();
    let references = first(ask(
        project.references().unwrap(),
        lang_api::DocumentSpot {
            uri: uri.clone(),
            version: 1,
            point: place.span.start,
        },
    ))
    .await
    .unwrap_or_default();
    eprintln!(
        "{project_name}: references {:.3} s, {} found",
        refs_started.elapsed().as_secs_f64(),
        references.len()
    );

    let mut open = Open {
        project: &project,
        uri: uri.clone(),
        text,
        version: 1,
    };
    let end = open.text.len();
    let injected = "\nclass ArroJlsInjected { int value = \"wrong\"; }\n";
    let changed = Instant::now();
    open.replace(end, end, injected);
    wait_message(&project, &uri, "String cannot be converted to int", true).await;
    eprintln!(
        "{project_name}: injected error diagnosed in {:.3} s",
        changed.elapsed().as_secs_f64()
    );
    open.replace(end, end + injected.len(), "");
    sleep(Duration::from_millis(300)).await;
    let after = first(ask(
        project.diagnostics().unwrap(),
        DiagnosticsQuery(uri.clone()),
    ))
    .await
    .unwrap_or_default();
    eprintln!(
        "{project_name}: after removal {} diagnostics: {:?}",
        after.len(),
        after
            .iter()
            .map(|entry| (&entry.message, entry.span))
            .collect::<Vec<_>>()
    );
    wait_message(&project, &uri, "String cannot be converted to int", false).await;
    eprintln!(
        "{project_name}: cleared in {:.3} s, rss {} KB",
        changed.elapsed().as_secs_f64(),
        memory_kb(process_id).unwrap_or(0)
    );

    project.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs ARRO_JLS_EXE and the corpus projects"]
async fn large_corpus_projects_work_on_arro_jls() {
    for (project, symbol) in [
        ("petclinic", "OwnerController"),
        ("guava", "ImmutableList"),
        ("apollo", "ApolloConfig"),
        ("dgs-framework", "DgsQuery"),
    ] {
        run_large_project(project, symbol).await;
    }
}

fn java_files(root: &Path, out: &mut Vec<PathBuf>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= limit {
            return;
        }
        if path.is_dir() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if SKIPPED.contains(&name.as_str()) || name == "test" || name == "tests" {
                continue;
            }
            java_files(&path, out, limit);
        } else if path.extension().is_some_and(|ext| ext == "java") {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name == "module-info.java" {
                continue;
            }
            out.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs ARRO_JLS_EXE and the corpus projects"]
async fn corpus_files_have_no_false_errors_on_arro_jls() {
    let corpus = corpus();
    let limit: usize = std::env::var("ARRO_JLS_SAMPLE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(40);
    let mut total_errors = 0usize;
    for project_name in ["petclinic", "guava", "apollo", "dgs-framework"] {
        if let Ok(only) = std::env::var("ARRO_JLS_ONLY")
            && only != project_name
        {
            continue;
        }
        let root = corpus.join("src").join(project_name);
        if !root.is_dir() {
            continue;
        }
        let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("arro-jls-corpus")
            .join(project_name);
        let config = config_for(&corpus, &root, &scratch.join("state"));
        let project = JavaProject::open(config, Trust::Trusted).unwrap();
        let mut status = project.status();
        timeout(READY, async {
            loop {
                if status.borrow_and_update().state == State::Ready {
                    return;
                }
                status.changed().await.unwrap();
            }
        })
        .await
        .expect("ready");
        let scan = Instant::now();
        let _ = workspace_symbols(&project, "a").await;
        eprintln!(
            "{project_name}: indexed in {:.2} s",
            scan.elapsed().as_secs_f64()
        );
        // Take files from the indexed symbols so every one is a real project source.
        let mut uris = Vec::new();
        let symbols = project.workspace_symbols().unwrap();
        let mut replies = ask(symbols, SymbolQuery("a".to_owned()));
        if let Some(answer) = timeout(ANSWER, replies.next()).await.ok().flatten() {
            for symbol in answer.value {
                if uris.len() >= limit {
                    break;
                }
                if let Some(place) = symbol.place
                    && !uris.contains(&place.uri)
                {
                    uris.push(place.uri);
                }
            }
        }
        if uris.len() < limit {
            let mut paths = Vec::new();
            java_files(&root, &mut paths, limit);
            for path in paths {
                let uri = file_uri(&CanonPath::new(&path).unwrap())
                    .unwrap()
                    .as_str()
                    .to_owned();
                if !uris.contains(&uri) {
                    uris.push(uri);
                }
            }
        }
        let opened = uris.len();
        for uri in &uris {
            let path =
                lsp_client::uri::file_path(&lsp_client::lsp_types::Uri::from_str(uri).unwrap())
                    .unwrap();
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            project.server().unwrap().open(uri, 1, text.as_str().into());
        }
        // Drain the notifications with one request, then read each file's diagnostics.
        let _ = first(ask(
            project.workspace_symbols().unwrap(),
            SymbolQuery("zzzz".to_owned()),
        ))
        .await;
        let mut with_errors = 0usize;
        let mut errors = 0usize;
        let mut real_errors = 0usize;
        for uri in &uris {
            let list = first(ask(
                project.diagnostics().unwrap(),
                DiagnosticsQuery(uri.clone()),
            ))
            .await
            .unwrap_or_default();
            let file_errors: Vec<_> = list
                .iter()
                .filter(|entry| entry.severity == Severity::Error)
                .collect();
            if !file_errors.is_empty() {
                with_errors += 1;
                errors += file_errors.len();
                let name = uri.rsplit('/').next().unwrap_or(uri);
                eprintln!("{project_name}: {name}: {} errors", file_errors.len());
                for entry in file_errors.iter().take(20) {
                    eprintln!(
                        "    {}:{} {}",
                        entry.span.start.line + 1,
                        entry.span.start.character,
                        entry.message
                    );
                }
            }
            // An offline machine may lack a dependency jar in its local repository;
            // that import and types it would have supplied are genuinely absent there.
            let missing_import = file_errors
                .iter()
                .any(|entry| entry.message.starts_with("cannot resolve import"));
            for entry in &file_errors {
                let cascade = missing_import
                    && (entry.message.starts_with("cannot resolve import")
                        || entry.message.starts_with("cannot resolve type"));
                if !cascade {
                    real_errors += 1;
                }
            }
        }
        eprintln!(
            "{project_name}: opened {opened} files, {with_errors} with errors, {errors} errors total ({real_errors} besides missing offline imports)"
        );
        total_errors += real_errors;
        project.stop().await;
    }
    assert_eq!(total_errors, 0, "false errors on corpus files");
}
