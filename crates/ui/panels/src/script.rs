//! `--script` drives the window with the same calls as the mouse and keyboard, so a
//! scenario runs without taking the real pointer or the focus of the user.
//!
//! Steps are separated by `;` or by a line end (`\;` keeps a semicolon in its step, and `type`
//! enters it as `;`), paths are relative to the project root:
//! `reveal:src/main`, `open:pom.xml`, `key:ctrl-s`, `type:text`, `theme`, `split`,
//! `close-tab`, `next-tab`, `dock:left|right|bottom`, `search`, `dismiss`, `wait:MS`,
//! `agent:claude|codex|acp-codex|acp-claude|mock`, `agent-input:MS`, `wait-agent:MS`,
//! `allow`, `allow-always`, `deny`, `agent-stop`, `changes`, `review:FILE`, `accept-hunk:N`,
//! `revert-hunk:N`, `accept-file`, `revert-file`, `accept-all`, `revert-all`, `agents-md`.
//! `agent-transcript:FILE` names the script a mock session plays, and `agent-prompt:TEXT`
//! sends a plain message to the active session, so a scenario runs a turn without a key
//! press. `agent-input` waits until the active session shows its input box and
//! closes the window when it does not, so a script never types into a login or permission
//! screen. `wait-agent` waits until a chat ends its turn or asks for permission. `type` and `key` go to whatever has the focus,
//! the terminal of a dock included.
//! `report:FILE`, `quit`. `shot:NAME` draws the window into `NAME.png` in the folder of
//! `ARRO_SHOT_DIR` (or `shots` under the current folder), after two frames, for the
//! pictures `xtask visual` compares; `window-size:1600x1000` gives the window that client
//! area first. `config:NAME` waits for a run configuration and selects it,
//! `show:TOOL` opens a tool window, `task:NAME` runs a task of the build tool, `until:TEXT`
//! waits for the run console to show the text. `goto:LINE` moves the caret of the active
//! editor, `mark:LINE` clicks the run mark on a line, `tests:CLASS[#METHOD]` runs tests,
//! `retry` runs the failed ones again, `select:TEST` shows the failure of a test,
//! `frame` opens the first line of that failure that is in the project, `stop` stops the
//! run and `tests-idle` waits until nothing runs.
//! `docker:ACTION:NAME` waits for an image (`run`) or a container (`start`, `stop`,
//! `restart`, `remove`, `logs`, `exec`) of that name in the Services panel and acts on it,
//! `docker-until:TEXT` waits for the panel to show the text. `wait-ready` waits until the
//! language server reports the ready state, so a scenario needs no guessed timeout.
//! `reopen-tab`, `pin`, `split-down`, `move-group`, `group:next|prev`, `previous-tab`, `save-all`,
//! `format:CRLF|LF|UTF-8...`, `caret:LINE:COLUMN` (from 1, as the status bar shows it) work on the
//! tabs; `new:LABEL:FOLDER:NAME`, `rename:PATH:NEW`, `delete:PATH` do what the project tree does.
//! `problem:PATH:LINE:COLUMN:error|warning:TEXT` gives the Problems window a diagnostic (line and
//! column from 1), `problem-clear:PATH` takes the file's diagnostics away, `todo-scan` reads the
//! project again.
//! `modifiers:shift` (or `ctrl`, `alt`, joined with `-`) holds those modifiers the way the platform
//! reports them and `modifiers:` lets them go, so `modifiers:shift;modifiers:;modifiers:shift;modifiers:`
//! is a double Shift.
//! `settings` opens the Settings window, `setting:NAME:VALUE` changes one setting
//! (`font_size`, `soft_wrap`, `show_whitespace`, `autosave`, `runtime_home`).
//! `history:PATH` opens Local History of a file or folder, `history-revert` reverts the file to
//! the version picked there, `label:TEXT` puts a label over the project.
//! active session shows its input box and closes the window when it does not, so a script never
//! types into a login or permission screen. `type` and `key` go to whatever has the focus,
//! the terminal of a dock included; `type` reads `\n`, `\t` and `\\` as the keys Enter,
//! Tab and a backslash.
//!
//! `click:SELECTOR` presses the left button in the middle of the element a spot names,
//! as the mouse does and without the real cursor. The stripe buttons (`stripe-s-project`,
//! `stripe-s-bookmarks`, ...), the places popup (`places-popup`, `places-empty`), the
//! notification balloon (`notification`, its buttons `notification-action` for the first and
//! `notification-action-<id>` for the others) and the tab of a markdown file (`markdown-mode-*`
//! for the buttons of the modes, `markdown-editor-text` and `markdown-preview-text` for
//! its two panels) have spots, which a release build records as
//! well as a debug one. `expect:SELECTOR` and `expect-not:SELECTOR` check that the spot
//! was drawn on the next frame, `expect-tool:TOOL` and `expect-no-tool:TOOL` check that a
//! tool window is open or closed. `close-notification` hides the balloon as its close
//! button does, so a scenario that checks the balloon does not depend on a notification
//! the window showed on its own. `hide-tools` closes every tool window and the balloon,
//! so a scenario starts from the same window whatever state the window saved.
//! `close-window` closes the window as its close button does. A check prints `ok ...` or `FAIL ...` and the run ends with
//! `summary: N ok, M failed`; the lines go to the file of `report:FILE` too. A run whose
//! last step is `quit` exits with code 1 when a check failed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_core::PermissionReply;
use ui_kit::*;
use workspace::{DockSide, Workspace};

use crate::agents::{ActiveAgents, AgentKind, AgentsPanel, Tab};
use crate::ai_review::Action;
use crate::build::BuildPanel;
use crate::commit::CommitPanel;
use crate::diff_view::DiffView;
use crate::docker::ActiveDocker;
use crate::git::ActiveGit;
use crate::marks;
use crate::plugins::ActivePlugins;
use crate::problems::ActiveProblems;
use crate::project::ActiveProjectPanel;
use crate::run::RunPanel;
use crate::structure::ActiveStructure;
use crate::terminal_panel::ActiveTerminal;
use crate::todo::ActiveTodo;

/// The run panel of the window, for scripts.
pub struct ActiveRunPanel(pub Entity<RunPanel>);

impl Global for ActiveRunPanel {}

/// The build panel of the window, for scripts.
pub struct ActiveBuildPanel(pub Entity<BuildPanel>);

impl Global for ActiveBuildPanel {}

/// The commit panel of the window, for scripts.
pub struct ActiveCommitPanel(pub Entity<CommitPanel>);

impl Global for ActiveCommitPanel {}

/// A build and a server start take a while; past this a step gives up.
const PATIENCE: Duration = Duration::from_secs(600);
const RECHECK: Duration = Duration::from_millis(250);
/// Console lines a report keeps from the end.
const REPORT_LINES: usize = 400;

const INPUT_POLL: Duration = Duration::from_millis(200);

#[derive(Debug, PartialEq)]
pub enum Step {
    Reveal(PathBuf),
    Open(PathBuf),
    Key(String),
    /// The modifiers held from now on: shift, ctrl, alt; none lets them go.
    Modifiers(Modifiers),
    Type(String),
    Theme,
    Split,
    SplitDown,
    CloseTab,
    ReopenTab,
    NextTab,
    PreviousTab,
    Pin,
    MoveGroup,
    Group(isize),
    SaveAll,
    Format(String),
    Caret(usize, usize),
    New {
        label: String,
        folder: PathBuf,
        name: String,
    },
    Rename(PathBuf, String),
    Delete(PathBuf),
    Problem {
        path: PathBuf,
        problem: crate::problems::Problem,
    },
    ProblemClear(PathBuf),
    TodoScan,
    Settings,
    Setting(String, String),
    History(PathBuf),
    HistoryRevert,
    Label(String),
    Dock(DockSide),
    Search,
    Dismiss,
    Agent(AgentKind),
    AgentTranscript(PathBuf),
    AgentPrompt(String),
    AgentInput(u64),
    WaitAgent(u64),
    Answer(PermissionReply),
    AgentStop,
    Changes,
    ReviewFile(String),
    Act(Action),
    AgentsMd,
    Wait(u64),
    WaitReady,
    Config(String),
    Task(String),
    Show(String),
    Message(String),
    Commit(bool),
    Branch(String),
    NewBranch(String),
    Branches,
    Diff(PathBuf),
    Idle,
    Until(String),
    Goto(usize),
    Mark(usize),
    Tests(String),
    Retry,
    SelectTest(String),
    Frame,
    Stop,
    TestsIdle,
    Docker(String, String),
    DockerUntil(String),
    Click(String),
    Expect(String, bool),
    ExpectTool(String, bool),
    HideTools,
    CloseNotification,
    CloseWindow,
    Report(PathBuf),
    /// A picture of the window, `shot:NAME`, written as `NAME.png` into the folder of
    /// [`SHOT_DIR_ENV`] or `shots` under the current folder.
    Shot(String),
    /// The client area of the window, `window-size:1600x1000`, so the pictures of a
    /// scenario have one size.
    WindowSize(u32, u32),
    Quit,
}

/// The folder the pictures of `shot:NAME` go to; without it they go to `shots` under the
/// current folder.
pub const SHOT_DIR_ENV: &str = "ARRO_SHOT_DIR";

/// Draws the window into `NAME.png` and answers the path of the file.
fn save_shot(name: &str) -> Result<PathBuf, String> {
    let dir = std::env::var_os(SHOT_DIR_ENV).map_or_else(|| PathBuf::from("shots"), PathBuf::from);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let picture = ::platform::capture_own_window().map_err(|error| error.to_string())?;
    let path = dir.join(format!("{name}.png"));
    let file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
    let mut encoder =
        png::Encoder::new(std::io::BufWriter::new(file), picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(&picture.rgba)
        .map_err(|error| error.to_string())?;
    Ok(path)
}

pub fn parse_script(script: &str) -> Result<Vec<Step>, String> {
    let steps = split_steps(script);
    let steps = steps
        .iter()
        .map(|step| step.trim())
        .filter(|step| !step.is_empty() && !step.starts_with('#'));
    steps.map(parse_step).collect()
}

/// The steps of a script: split at `;` and at line ends. A `;` after a backslash stays in its
/// step, so `type` can enter the semicolons of code as `\;`.
fn split_steps(script: &str) -> Vec<String> {
    let mut steps = vec![String::new()];
    let mut characters = script.chars().peekable();
    while let Some(character) = characters.next() {
        let step = steps.last_mut().expect("one step at least");
        match character {
            '\\' if matches!(characters.peek(), Some(';' | '\\')) => {
                step.push('\\');
                step.extend(characters.next());
            }
            ';' | '\n' | '\r' => steps.push(String::new()),
            other => step.push(other),
        }
    }
    steps
}

fn parse_step(step: &str) -> Result<Step, String> {
    let (name, value) = step.split_once(':').unwrap_or((step, ""));
    Ok(match name {
        "reveal" => Step::Reveal(value.into()),
        "open" => Step::Open(value.into()),
        "key" => Step::Key(value.into()),
        "modifiers" => {
            let mut held = Modifiers::default();
            for name in value.split('-').filter(|name| !name.is_empty()) {
                match name {
                    "shift" => held.shift = true,
                    "ctrl" => held.control = true,
                    "alt" => held.alt = true,
                    other => return Err(format!("unknown modifier {other}")),
                }
            }
            Step::Modifiers(held)
        }
        "type" => Step::Type(unescape(value)),
        "theme" => Step::Theme,
        "split" => Step::Split,
        "split-down" => Step::SplitDown,
        "close-tab" => Step::CloseTab,
        "reopen-tab" => Step::ReopenTab,
        "next-tab" => Step::NextTab,
        "previous-tab" => Step::PreviousTab,
        "pin" => Step::Pin,
        "move-group" => Step::MoveGroup,
        "group" => Step::Group(match value {
            "next" => 1,
            "prev" => -1,
            other => return Err(format!("unknown group {other}")),
        }),
        "save-all" => Step::SaveAll,
        "format" => Step::Format(value.into()),
        "caret" => {
            let (line, column) = value.split_once(':').ok_or("caret needs LINE:COLUMN")?;
            let number = |text: &str| text.parse().map_err(|_| format!("bad number {text}"));
            Step::Caret(number(line)?, number(column)?)
        }
        "new" => {
            let mut parts = value.splitn(3, ':');
            let (label, folder, name) = (parts.next(), parts.next(), parts.next());
            let (Some(label), Some(folder), Some(name)) = (label, folder, name) else {
                return Err("new needs LABEL:FOLDER:NAME".into());
            };
            Step::New {
                label: label.into(),
                folder: folder.into(),
                name: name.into(),
            }
        }
        "rename" => {
            let (path, name) = value.split_once(':').ok_or("rename needs PATH:NEW")?;
            Step::Rename(path.into(), name.into())
        }
        "delete" => Step::Delete(value.into()),
        "todo-scan" => Step::TodoScan,
        "settings" => Step::Settings,
        "setting" => {
            let (name, value) = value.split_once(':').ok_or("setting needs NAME:VALUE")?;
            Step::Setting(name.into(), value.into())
        }
        "problem-clear" => Step::ProblemClear(value.into()),
        "problem" => {
            let mut parts = value.splitn(5, ':');
            let mut next = |what: &str| parts.next().ok_or(format!("problem needs {what}"));
            let path = next("PATH")?;
            let number = |text: &str| {
                text.parse::<usize>()
                    .map_err(|_| format!("bad number {text}"))
            };
            let line = number(next("LINE")?)?;
            let column = number(next("COLUMN")?)?;
            let severity = match next("SEVERITY")? {
                "error" => lang_api::Severity::Error,
                "warning" => lang_api::Severity::Warning,
                other => return Err(format!("unknown severity {other}")),
            };
            let message = next("TEXT")?.to_string();
            Step::Problem {
                path: path.into(),
                problem: crate::problems::Problem {
                    line: line.saturating_sub(1),
                    column: column.saturating_sub(1),
                    severity,
                    message,
                },
            }
        }
        "history" => Step::History(value.into()),
        "history-revert" => Step::HistoryRevert,
        "label" => Step::Label(value.into()),
        "dock" => Step::Dock(match value {
            "left" => DockSide::Left,
            "right" => DockSide::Right,
            "bottom" => DockSide::Bottom,
            other => return Err(format!("unknown dock {other}")),
        }),
        "search" => Step::Search,
        "dismiss" => Step::Dismiss,
        "agent" => Step::Agent(AgentKind::parse(value).ok_or(format!("unknown agent {value}"))?),
        "agent-transcript" => Step::AgentTranscript(named(value, "agent-transcript")?.into()),
        "agent-prompt" => Step::AgentPrompt(value.to_string()),
        "wait-agent" => Step::WaitAgent(value.parse().map_err(|_| format!("bad wait {value}"))?),
        "allow" => Step::Answer(PermissionReply::AllowOnce),
        "allow-always" => Step::Answer(PermissionReply::AllowAlways),
        "deny" => Step::Answer(PermissionReply::Deny),
        "agent-stop" => Step::AgentStop,
        "changes" => Step::Changes,
        "review" => Step::ReviewFile(value.to_string()),
        "accept-hunk" | "revert-hunk" => {
            let index = value.parse().map_err(|_| format!("bad hunk {value}"))?;
            Step::Act(match name {
                "accept-hunk" => Action::AcceptHunk(index),
                _ => Action::RevertHunk(index),
            })
        }
        "accept-file" => Step::Act(Action::AcceptFile),
        "revert-file" => Step::Act(Action::RevertFile),
        "accept-all" => Step::Act(Action::AcceptAll),
        "revert-all" => Step::Act(Action::RevertAll),
        "agents-md" => Step::AgentsMd,
        "wait" => Step::Wait(value.parse().map_err(|_| format!("bad wait {value}"))?),
        "wait-ready" => Step::WaitReady,
        "config" => Step::Config(value.into()),
        "show" => Step::Show(value.into()),
        "message" => Step::Message(value.into()),
        "commit" => Step::Commit(false),
        "commit-push" => Step::Commit(true),
        "branch" => Step::Branch(value.into()),
        "new-branch" => Step::NewBranch(value.into()),
        "branches" => Step::Branches,
        "diff" => Step::Diff(value.into()),
        "git-idle" => Step::Idle,
        "task" => Step::Task(value.into()),
        "until" => Step::Until(value.into()),
        "docker" => {
            let (action, name) = value.split_once(':').ok_or(format!("bad docker {value}"))?;
            Step::Docker(action.into(), name.into())
        }
        "docker-until" => Step::DockerUntil(value.into()),
        "click" => Step::Click(named(value, "click")?),
        "expect" => Step::Expect(named(value, "expect")?, true),
        "expect-not" => Step::Expect(named(value, "expect-not")?, false),
        "expect-tool" => Step::ExpectTool(named(value, "expect-tool")?, true),
        "expect-no-tool" => Step::ExpectTool(named(value, "expect-no-tool")?, false),
        "hide-tools" => Step::HideTools,
        "close-notification" => Step::CloseNotification,
        "close-window" => Step::CloseWindow,
        "agent-input" => Step::AgentInput(value.parse().map_err(|_| format!("bad wait {value}"))?),
        "goto" => Step::Goto(value.parse().map_err(|_| format!("bad line {value}"))?),
        "mark" => Step::Mark(value.parse().map_err(|_| format!("bad line {value}"))?),
        "tests" => Step::Tests(value.into()),
        "retry" => Step::Retry,
        "select" => Step::SelectTest(value.into()),
        "frame" => Step::Frame,
        "stop" => Step::Stop,
        "tests-idle" => Step::TestsIdle,
        "report" => Step::Report(value.into()),
        "shot" => Step::Shot(named(value, "shot")?),
        "window-size" => {
            let size = value
                .split_once('x')
                .and_then(|(width, height)| {
                    Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
                })
                .filter(|&(width, height): &(u32, u32)| width > 0 && height > 0)
                .ok_or_else(|| format!("window-size takes WIDTHxHEIGHT, not `{value}`"))?;
            Step::WindowSize(size.0, size.1)
        }
        "quit" => Step::Quit,
        other => return Err(format!("unknown step {other}")),
    })
}

/// The name a check or a click works on: a selector or a tool window, never empty.
fn named(value: &str, step: &str) -> Result<String, String> {
    if value.is_empty() {
        Err(format!("{step} needs a name"))
    } else {
        Ok(value.to_owned())
    }
}

/// The text of a `type` step with the escapes a scenario file can write on one line.
fn unescape(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            result.push(character);
            continue;
        }
        match characters.next() {
            Some('n') => result.push('\n'),
            Some('t') => result.push('\t'),
            Some('\\') => result.push('\\'),
            Some(';') => result.push(';'),
            Some(other) => {
                result.push('\\');
                result.push(other);
            }
            None => result.push('\\'),
        }
    }
    result
}

/// A text snapshot of the window state, for checks from outside.
fn report(workspace: &Workspace, cx: &App) -> String {
    let theme = cx.global::<Theme>();
    let mut lines = vec![
        format!("theme {}", if theme.dark { "dark" } else { "light" }),
        format!("dock left {}", workspace.dock_open(DockSide::Left)),
        format!("dock right {}", workspace.dock_open(DockSide::Right)),
        format!("dock bottom {}", workspace.dock_open(DockSide::Bottom)),
        format!(
            "tool project {}",
            workspace.tool_open(workspace::PROJECT_TOOL)
        ),
        format!(
            "tool commit {}",
            workspace.tool_open(workspace::COMMIT_TOOL)
        ),
    ];
    if let Some(language) = workspace.language_status() {
        lines.push(format!("language {language}"));
    }
    let active = workspace.active_path();
    let active = active
        .as_deref()
        .map_or("none".to_owned(), |path| relative(workspace.root(), path));
    lines.push(format!("active {active}"));
    let view = workspace.active_view();
    if let Some(view) = view.and_then(|view| view.downcast::<editor_view::EditorView>().ok()) {
        let bytes = view.read(cx).text().map_or(0, |text| text.len());
        lines.push(format!("bytes {bytes}"));
    }
    if let Some(status) = workspace.editor_status(cx) {
        lines.push(format!("caret {} dirty {}", status.caret, status.dirty));
    }
    lines.push(format!(
        "group active {} down {}",
        workspace.active_group(),
        workspace.split_is_down()
    ));
    let named = |paths: Vec<PathBuf>| {
        let names: Vec<String> = paths
            .iter()
            .map(|path| relative(workspace.root(), path))
            .collect();
        names.join(" ")
    };
    let list = |label: &str, panel: &Entity<crate::items::ItemsPanel>, lines: &mut Vec<String>| {
        for item in panel.read(cx).items() {
            lines.push(format!("{label} {} @ {}", item.label, item.hint));
        }
    };
    if let Some(problems) = cx.try_global::<ActiveProblems>() {
        let problems = problems.0.read(cx);
        list("problem", problems.panel(), &mut lines);
    }
    if let Some(todo) = cx.try_global::<ActiveTodo>() {
        list("todo", &todo.0, &mut lines);
    }
    if let Some(settings) = cx.try_global::<workspace::Settings>() {
        lines.push(format!(
            "setting font_size {} autosave {} soft_wrap {} show_whitespace {} runtime_home {}",
            settings.font_size,
            settings.autosave,
            settings.soft_wrap,
            settings.show_whitespace,
            settings.runtime_home
        ));
    }
    lines.push(format!("pinned {}", named(workspace.pinned_tabs())));
    lines.push(format!(
        "closed {}",
        named(workspace.closed_tabs().to_vec())
    ));
    lines.push(format!("recent {}", workspace.recent_projects().len()));
    for (index, tabs) in workspace.open_tabs().iter().enumerate() {
        let tabs = tabs.iter().map(|path| relative(workspace.root(), path));
        lines.push(format!(
            "pane {index} {}",
            tabs.collect::<Vec<_>>().join(" ")
        ));
    }
    if let Some(panel) = cx.try_global::<ActiveProjectPanel>() {
        for row in panel.0.read(cx).tree().rows() {
            lines.push(format!("row {} {}", row.depth, row.name));
        }
    }
    let first_line = workspace.active_editor().and_then(|(_, view)| {
        let view = view.downcast::<editor_view::EditorView>().ok()?;
        let text = view.read(cx).text()?;
        text.lines().next().map(str::to_string)
    });
    if let Some(line) = first_line {
        lines.push(format!("editor first {line}"));
    }
    if let Some(view) = workspace
        .active_view()
        .and_then(|view| view.downcast::<editor_view::EditorView>().ok())
    {
        let view = view.read(cx);
        lines.push(format!(
            "editor wrap {} whitespace {}",
            view.soft_wrap(),
            view.show_whitespace()
        ));
        let crumbs: Vec<_> = view
            .enclosing()
            .into_iter()
            .map(|item| item.name.as_str())
            .collect();
        lines.push(format!("editor crumbs {}", crumbs.join(" > ")));
        lines.push(format!("editor outline {}", view.outline().len()));
        let sticky: Vec<_> = view.sticky_lines().iter().map(|line| line + 1).collect();
        lines.push(format!("editor sticky {sticky:?}"));
    }
    for mark in editor_view::bookmarks(cx) {
        lines.push(format!(
            "bookmark {} {} {}",
            relative(workspace.root(), &mark.path),
            mark.line + 1,
            mark.mnemonic.map_or("-".to_owned(), String::from)
        ));
    }
    lines.push(format!(
        "tool structure {}",
        workspace.tool_open(workspace::STRUCTURE_TOOL)
    ));
    if let Some(structure) = cx.try_global::<ActiveStructure>() {
        for row in structure.0.read(cx).lines(cx) {
            lines.push(format!("structure {row}"));
        }
    }
    if let Some(git) = cx.try_global::<ActiveGit>() {
        let git = git.0.read(cx);
        if let Some(branch) = &git.status().branch {
            lines.push(format!("git branch {branch}"));
        }
        lines.push(format!("git busy {}", git.busy().unwrap_or("no")));
        if let Some(error) = git.last_error() {
            lines.push(format!("git error {}", error.replace('\n', " | ")));
        }
        for file in &git.status().files {
            let side = |change: vcs::Change| format!("{change:?}");
            lines.push(format!(
                "git file {} index {} worktree {}",
                file.path,
                side(file.index),
                side(file.worktree)
            ));
        }
    }
    if let Some(commit) = cx.try_global::<ActiveCommitPanel>() {
        let commit = commit.0.read(cx);
        lines.push(format!(
            "commit message {}",
            commit.message().replace('\n', " | ")
        ));
    }
    if let Some(run) = cx.try_global::<ActiveRunPanel>() {
        let run = run.0.read(cx);
        let state = run.state();
        lines.push(format!("run {} running {}", state.label(), state.running));
        for config in &state.configs {
            lines.push(format!("config {config}"));
        }
        for problem in run.problems() {
            lines.push(format!("problem {}", problem.replace('\n', " | ")));
        }
        lines.extend(run.test_report());
        let view = workspace.active_view();
        if let Some(view) = view.and_then(|view| view.downcast::<editor_view::EditorView>().ok()) {
            for mark in view.read(cx).run_marks() {
                lines.push(format!("mark {} {:?}", mark.line + 1, mark.state));
            }
        }
        let text = run.text();
        let skip = text.len().saturating_sub(REPORT_LINES);
        for line in &text[skip..] {
            lines.push(format!("console {line}"));
        }
    }
    if let Some(terminal) = cx.try_global::<ActiveTerminal>() {
        let terminal = terminal.0.read(cx);
        if let Some(session) = terminal.session() {
            let screen = session.screen();
            let shown = screen.lines().into_iter().filter(|line| !line.is_empty());
            lines.extend(shown.map(|line| format!("terminal {line}")));
        }
    }
    if let Some(agents) = cx.try_global::<ActiveAgents>() {
        lines.extend(agents.0.read(cx).report(cx));
    }
    if let Some(plugins) = cx.try_global::<ActivePlugins>() {
        lines.extend(plugins.0.read(cx).report());
    }
    if let Some(docker) = cx.try_global::<ActiveDocker>() {
        lines.extend(docker.0.read(cx).report());
    }
    lines.extend(crate::history_view::report(cx));
    lines.join("\n") + "\n"
}

fn relative(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.display().to_string().replace('\\', "/")
}

fn apply(step: &Step, workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let root = workspace.root().to_path_buf();
    match step {
        Step::Open(path) => workspace.open_file(root.join(path), window, cx),
        Step::History(path) => {
            crate::history_view::HistoryView::show(root.join(path), workspace, window, cx)
        }
        Step::HistoryRevert => crate::history_view::revert_shown(cx),
        Step::Label(text) => crate::history::put_label(&root, text.clone(), cx),
        Step::Theme => workspace.toggle_theme(cx),
        Step::Split => workspace.split_right(window, cx),
        Step::SplitDown => workspace.split_down(window, cx),
        Step::CloseTab => window.dispatch_action(Box::new(workspace::CloseTab), cx),
        Step::ReopenTab => workspace.reopen_closed_tab(window, cx),
        Step::NextTab => workspace.next_tab(window, cx),
        Step::PreviousTab => workspace.previous_tab(window, cx),
        Step::Pin => workspace.pin_active_tab(window, cx),
        Step::MoveGroup => workspace.move_to_other_group(window, cx),
        Step::Group(step) => workspace.focus_group(*step, window, cx),
        Step::SaveAll => workspace.save_all(cx),
        Step::Modifiers(held) => workspace.modifiers_changed(*held, window, cx),
        Step::Format(name) => workspace.set_active_format(name, cx),
        Step::Caret(line, column) => {
            let view = workspace
                .active_editor()
                .and_then(|(_, view)| view.downcast::<editor_view::EditorView>().ok());
            if let Some(view) = view {
                let (line, column) = (line.saturating_sub(1), column.saturating_sub(1));
                view.update(cx, |view, cx| view.restore_caret(line, column, cx));
            }
        }
        Step::Dock(side) => workspace.toggle_panel(*side, window, cx),
        Step::Search => workspace.show_search(window, cx),
        Step::Dismiss => workspace.dismiss(window, cx),
        Step::Show(tool) => workspace.show_tool(tool, window, cx),
        Step::Branches => workspace.show_branches_under_title(window, cx),
        // A saved window may keep a tool window or a balloon open, so a scenario that
        // starts with this step always begins from the same window.
        Step::HideTools => {
            for side in [DockSide::Left, DockSide::Right, DockSide::Bottom] {
                if workspace.dock_open(side) {
                    workspace.toggle_panel(side, window, cx);
                }
            }
            workspace.close_notification(cx);
        }
        // The loop writes the report with the lines of the checks it has run so far.
        Step::Report(_) | Step::Shot(_) | Step::WindowSize(..) => {}
        Step::CloseWindow | Step::Quit => workspace.close_window(window, cx),
        Step::Goto(line) => {
            let view = workspace.active_view();
            if let Some(view) =
                view.and_then(|view| view.downcast::<editor_view::EditorView>().ok())
            {
                let spot = editor_view::Spot::Line {
                    line: line.saturating_sub(1),
                    column: 0,
                };
                view.update(cx, |view, cx| view.go_to(spot, cx));
            }
        }
        Step::Mark(line) => {
            let view = workspace.active_view();
            let view = view.and_then(|view| view.downcast::<editor_view::EditorView>().ok());
            let request = view.and_then(|view| marks::request_at_line(view.read(cx), line - 1, cx));
            match request {
                Some(request) => marks::run_request(request, workspace, window, cx),
                None => eprintln!("no run mark on line {line}"),
            }
        }
        Step::Tests(spec) => {
            let (suite, case) = match spec.split_once('#') {
                Some((suite, case)) => (suite, Some(case.to_owned())),
                None => (spec.as_str(), None),
            };
            let request = runner::TestRequest {
                suite: Some(suite.to_owned()),
                case,
                ..runner::TestRequest::default()
            };
            marks::run_request(request, workspace, window, cx);
        }
        Step::Retry => marks::rerun_failed(workspace, window, cx),
        Step::SelectTest(name) => {
            let panel = cx.global::<ActiveRunPanel>().0.clone();
            if !panel.update(cx, |panel, cx| panel.select_test(name, cx)) {
                eprintln!("no test {name}");
            }
        }
        Step::Frame => {
            let panel = cx.global::<ActiveRunPanel>().0.clone();
            panel.update(cx, |panel, cx| match panel.first_frame() {
                Some(index) => panel.open_frame(index, window, cx),
                None => eprintln!("the failure has no line in the project"),
            });
        }
        Step::Stop => {
            let panel = cx.global::<ActiveRunPanel>().0.clone();
            panel.update(cx, |panel, cx| panel.stop(cx));
        }
        Step::TestsIdle => {}
        Step::Reveal(_)
        | Step::Key(_)
        | Step::Type(_)
        | Step::Wait(_)
        | Step::WaitReady
        | Step::Config(_)
        | Step::Task(_)
        | Step::Message(_)
        | Step::Commit(_)
        | Step::Branch(_)
        | Step::NewBranch(_)
        | Step::Diff(_)
        | Step::New { .. }
        | Step::Rename(..)
        | Step::Delete(_)
        | Step::Idle
        | Step::Until(_)
        | Step::Docker(..)
        | Step::DockerUntil(_)
        | Step::Agent(_)
        | Step::AgentTranscript(_)
        | Step::AgentPrompt(_)
        | Step::AgentInput(_)
        | Step::WaitAgent(_)
        | Step::Answer(_)
        | Step::AgentStop
        | Step::Changes
        | Step::ReviewFile(_)
        | Step::Act(_)
        | Step::AgentsMd
        | Step::Click(_)
        | Step::Expect(..)
        | Step::ExpectTool(..)
        | Step::CloseNotification => {}
        Step::Problem { path, problem } => {
            let path = root.join(path);
            let hub = cx.global::<ActiveProblems>().0.clone();
            let mut all = hub.read(cx).state().of_file(&path).to_vec();
            all.push(problem.clone());
            hub.update(cx, |hub, cx| hub.set_file_problems(path, all, cx));
        }
        Step::ProblemClear(path) => {
            let path = root.join(path);
            let hub = cx.global::<ActiveProblems>().0.clone();
            hub.update(cx, |hub, cx| hub.set_file_problems(path, Vec::new(), cx));
        }
        Step::Settings => crate::settings::SettingsView::show(workspace, window, cx),
        Step::Setting(name, value) => {
            let (name, value) = (name.clone(), value.clone());
            workspace.update_settings(|settings| apply_setting(settings, &name, &value), cx);
        }
        Step::TodoScan => {
            let panel = cx.global::<ActiveTodo>().0.clone();
            crate::todo::rescan(&panel, root, cx);
        }
    }
}

fn typed(character: char) -> Keystroke {
    Keystroke {
        key: character.to_string(),
        key_char: Some(character.to_string()),
        ..Keystroke::default()
    }
}

/// The panel updates the workspace, so this step runs outside of it.
fn reveal(path: &Path, cx: &mut App) {
    let panel = cx.global::<ActiveProjectPanel>().0.clone();
    panel.update(cx, |panel, cx| {
        let path = panel.tree().rows()[0].path.join(path);
        panel.reveal(&path, cx);
    });
}

/// Steps that only touch the panel.
fn panel_step(step: &Step, panel: &mut AgentsPanel, cx: &mut Context<AgentsPanel>) {
    match step {
        Step::Answer(reply) => panel.answer_script(*reply, cx),
        Step::AgentStop => panel.stop(cx),
        Step::AgentTranscript(path) => panel.set_mock_transcript(path.clone()),
        Step::Changes => panel.show_tab(Tab::Changes, cx),
        Step::ReviewFile(path) => {
            panel.show_tab(Tab::Changes, cx);
            panel.select_change(path.clone(), cx);
        }
        Step::Act(action) => panel.act(*action, cx),
        Step::AgentsMd => panel.add_agents_md(cx),
        _ => {}
    }
}

/// Whether a waiting step is through. The run panel updates the workspace, so this runs
/// outside of it.
/// The steps that talk to the git windows. They run outside of the workspace update because
/// the panels update the workspace themselves.
fn git_step(step: &Step, window: &mut Window, cx: &mut App) {
    let git = cx.global::<ActiveGit>().0.clone();
    let commit = cx.global::<ActiveCommitPanel>().0.clone();
    match step {
        Step::Message(text) => commit.update(cx, |panel, cx| panel.set_message(text, cx)),
        Step::Commit(push) => commit.update(cx, |panel, cx| panel.commit(*push, cx)),
        Step::Branch(name) => git.update(cx, |git, cx| git.switch(name.clone(), cx)),
        Step::NewBranch(name) => git.update(cx, |git, cx| git.create_branch(name.clone(), cx)),
        Step::Diff(relative) => {
            let (workspace, path) = {
                let panel = cx.global::<ActiveProjectPanel>().0.clone();
                let root = panel.read(cx).tree().rows()[0].path.clone();
                (commit.read(cx).workspace(), root.join(relative))
            };
            DiffView::open(git, workspace, path, window, cx);
        }
        _ => {}
    }
}

/// Waits for `ready` on the panel up to `ms`; false when the time is out or the window gone.
/// How long `allow` and `deny` wait for the question they answer.
const ANSWER_PATIENCE_MS: u64 = 60_000;

async fn wait_for(cx: &mut AsyncWindowContext, ms: u64, ready: fn(&AgentsPanel) -> bool) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_millis(ms);
    loop {
        let now = cx.update(|_, cx| ready(cx.global::<ActiveAgents>().0.read(cx)));
        match now {
            Ok(true) => return true,
            Ok(false) if std::time::Instant::now() < deadline => {}
            _ => return false,
        }
        cx.background_executor().timer(INPUT_POLL).await;
    }
}

/// Sends the text of `agent-prompt` to the active session, waiting for `agent:mock` or
/// another start step to make one. It runs outside the workspace update because the panel
/// updates the workspace itself.
async fn prompt_agent(cx: &mut AsyncWindowContext, text: &str) -> bool {
    let deadline = std::time::Instant::now() + PATIENCE;
    loop {
        let sent = cx.update(|_, cx| {
            let panel = cx.global::<ActiveAgents>().0.clone();
            panel.update(cx, |panel, cx| panel.prompt(text, cx))
        });
        match sent {
            Ok(Ok(true)) => return true,
            Ok(Ok(false)) if std::time::Instant::now() < deadline => {}
            _ => return false,
        }
        cx.background_executor().timer(INPUT_POLL).await;
    }
}

/// A step sets one named setting; a value that does not fit leaves it as it was.
fn apply_setting(settings: &mut workspace::Settings, name: &str, value: &str) {
    let flag = value == "true" || value == "on";
    match name {
        "font_size" => {
            if let Ok(size) = value.parse::<f32>() {
                settings.font_size = size;
                *settings = settings.with_font_step(0.);
            }
        }
        "soft_wrap" => settings.soft_wrap = flag,
        "show_whitespace" => settings.show_whitespace = flag,
        "autosave" => settings.autosave = flag,
        "runtime_home" => settings.runtime_home = value.into(),
        other => eprintln!("unknown setting {other}"),
    }
}

/// The steps that do what the project tree does. The tree updates the workspace itself.
fn tree_step(step: &Step, window: &mut Window, cx: &mut App) {
    let panel = cx.global::<ActiveProjectPanel>().0.clone();
    panel.update(cx, |panel, cx| match step {
        Step::New {
            label,
            folder,
            name,
        } => panel.script_new(label, folder, name.clone(), window, cx),
        Step::Rename(path, name) => panel.script_rename(path, name.clone(), window, cx),
        Step::Delete(path) => panel.script_delete(path, window, cx),
        _ => {}
    });
}

/// Whether a status line of the language says that its server is ready.
fn language_ready(status: Option<&str>) -> bool {
    // The line reads `Name: state` or `Name: state: error`, and the state is its last
    // word before any error, so an error that mentions the word does not pass for it.
    status.is_some_and(|text| {
        let head = text.splitn(3, ':').take(2).collect::<Vec<_>>().join(":");
        head.split(|character: char| !character.is_alphanumeric())
            .rfind(|word| !word.is_empty())
            .is_some_and(|word| word.eq_ignore_ascii_case("ready"))
    })
}

/// A step that works on the text of the open file. The file is read in the background, so
/// the step waits until the tab shows it: a key sent before that would go nowhere.
fn waits_for_the_text(step: &Step) -> bool {
    matches!(
        step,
        Step::Goto(_)
            | Step::Caret(..)
            | Step::Mark(_)
            | Step::Key(_)
            | Step::Type(_)
            | Step::Format(_)
    )
}

/// Whether the tab in front holds its text, or is a view that takes no text at all.
fn editor_ready(workspace: &Workspace, cx: &App) -> bool {
    workspace
        .active_view()
        .and_then(|view| view.downcast::<editor_view::EditorView>().ok())
        .is_none_or(|view| view.read(cx).is_ready())
}

fn check(step: &Step, cx: &mut App) -> bool {
    let panel = cx.global::<ActiveRunPanel>().0.clone();
    match step {
        Step::Config(name) => panel.update(cx, |panel, cx| panel.select_named(name, cx)),
        Step::Task(name) => {
            let panel = cx.global::<ActiveBuildPanel>().0.clone();
            panel.update(cx, |panel, cx| panel.run_named(name, cx))
        }
        // Git settles when nothing is running and the status was read after the last action.
        Step::Idle => {
            let git = cx.global::<ActiveGit>().0.read(cx);
            git.busy().is_none()
        }
        Step::Until(text) => panel.read(cx).text().iter().any(|line| line.contains(text)),
        Step::TestsIdle => panel.read(cx).idle(),
        Step::Docker(action, name) => {
            let docker = cx.global::<ActiveDocker>().0.clone();
            docker.update(cx, |docker, cx| docker.act_named(action, name, cx))
        }
        Step::DockerUntil(text) => {
            let docker = cx.global::<ActiveDocker>().0.read(cx);
            docker.report().iter().any(|line| line.contains(text))
        }
        _ => true,
    }
}

/// How long a check waits for the window to draw the frame it looks at.
const FRAME_PATIENCE: Duration = Duration::from_secs(5);
/// One turn of the wait for a frame.
const FRAME_POLL: Duration = Duration::from_millis(50);

/// What the checks of a run found: the lines of the report and their count.
#[derive(Default)]
struct Outcome {
    lines: Vec<String>,
    ok: usize,
    failed: usize,
}

impl Outcome {
    /// Keeps one line of the report and prints it, so a run in a terminal shows it too.
    fn record(&mut self, passed: bool, line: String) {
        println!("{line}");
        if passed {
            self.ok += 1;
        } else {
            self.failed += 1;
        }
        self.lines.push(line);
    }

    fn summary(&self) -> String {
        format!("summary: {} ok, {} failed", self.ok, self.failed)
    }

    fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&self.summary());
        text.push('\n');
        text
    }
}

/// The line of one step of the report, `ok expect places-empty` or `FAIL click places-popup`.
fn check_line(passed: bool, kind: &str, name: &str) -> String {
    let verdict = if passed { "ok" } else { "FAIL" };
    if name.is_empty() {
        format!("{verdict} {kind}")
    } else {
        format!("{verdict} {kind} {name}")
    }
}

/// Writes the state of the window and then the lines of the checks, the summary last.
fn write_report(file: &Path, snapshot: &str, outcome: &Outcome) {
    // A run started in another folder asks for `target/smoke-report.txt` before the
    // folder exists, so the report makes the folders it needs.
    if let Some(folder) = file.parent()
        && !folder.as_os_str().is_empty()
        && let Err(error) = std::fs::create_dir_all(folder)
    {
        eprintln!("the folder of the report is not made: {error}");
    }
    if let Err(error) = std::fs::write(file, format!("{snapshot}{}", outcome.text())) {
        eprintln!("report is not written: {error}");
    }
}

/// Asks the window for a frame and returns the number of the frame drawn last.
fn frame_now(cx: &mut AsyncWindowContext) -> u64 {
    cx.update(|window, cx| {
        window.refresh();
        cx.try_global::<ScriptSpots>()
            .map_or(0, |spots| spots.frame())
    })
    .unwrap_or(0)
}

/// Waits until the window draws a frame after this call: a check sees what a press has
/// changed only once the next frame is on screen.
async fn next_frame(cx: &mut AsyncWindowContext) -> bool {
    let before = frame_now(cx);
    let started = Instant::now();
    loop {
        if frame_now(cx) > before {
            return true;
        }
        if started.elapsed() > FRAME_PATIENCE {
            return false;
        }
        cx.background_executor().timer(FRAME_POLL).await;
    }
}

/// Presses the middle of the spot `selector` names, as the left button of the mouse does
/// and without the real cursor. An element no spot names is an error of the step.
async fn click_spot(cx: &mut AsyncWindowContext, selector: &str) -> Result<(), String> {
    let started = Instant::now();
    let bounds = loop {
        let found = cx
            .update(|window, cx| {
                window.refresh();
                cx.try_global::<ScriptSpots>()
                    .and_then(|spots| spots.find(selector))
            })
            .unwrap_or(None);
        if let Some(bounds) = found {
            break bounds;
        }
        if started.elapsed() > FRAME_PATIENCE {
            return Err(format!("no element named {selector}"));
        }
        cx.background_executor().timer(FRAME_POLL).await;
    };
    let position = bounds.center();
    let pressed = cx.update(|window, cx| {
        let down = PlatformInput::MouseDown(MouseDownEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        });
        let up = PlatformInput::MouseUp(MouseUpEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 1,
        });
        window.dispatch_event(down, cx);
        window.dispatch_event(up, cx);
    });
    pressed.map_err(|_| "the window is gone".to_owned())
}

pub fn start(script: &str, window: &mut Window, cx: &mut Context<Workspace>) {
    let steps = match parse_script(script) {
        Ok(steps) => steps,
        Err(error) => {
            // A script that cannot run would leave the window open until whatever started it
            // gives up, so the run ends at once with the code of a failed run.
            eprintln!("bad script: {error}");
            cx.spawn_in(window, async move |this, cx| {
                this.update_in(cx, |workspace, window, cx| {
                    workspace.close_window(window, cx)
                })
                .ok();
                exit_failed();
            })
            .detach();
            return;
        }
    };
    // The table of spots lives only while a script runs: every other window draws and
    // records nothing.
    *cx.default_global::<ScriptSpots>() = ScriptSpots::default();
    let count = steps.len();
    cx.spawn_in(window, async move |this, cx| {
        let mut outcome = Outcome::default();
        let mut report_file: Option<PathBuf> = None;
        for (index, step) in steps.into_iter().enumerate() {
            let last = index + 1 == count;
            // A tab shows its text a moment after it opens: a key or a jump sent before
            // that would go nowhere, and the caret would stay where the file starts.
            if waits_for_the_text(&step) {
                let started = Instant::now();
                loop {
                    let ready = this
                        .update_in(cx, |workspace, _, cx| editor_ready(workspace, cx))
                        .unwrap_or(false);
                    if ready || started.elapsed() > PATIENCE {
                        break;
                    }
                    cx.background_executor().timer(RECHECK).await;
                }
            }
            match &step {
                // The report is written again with the lines of every check run so far,
                // and once more when the script ends.
                Step::Report(file) => {
                    report_file = Some(file.clone());
                    this.update_in(cx, |workspace, _, cx| {
                        let snapshot = report(workspace, cx);
                        write_report(file, &snapshot, &outcome);
                    })
                    .ok();
                    continue;
                }
                // Two frames pass first, so the picture holds what the steps before it drew.
                Step::Shot(name) => {
                    for _ in 0..2 {
                        next_frame(cx).await;
                    }
                    let saved = save_shot(name);
                    let passed = saved.is_ok();
                    let line = match &saved {
                        Ok(path) => path.display().to_string(),
                        Err(reason) => format!("{name}: {reason}"),
                    };
                    outcome.record(passed, check_line(passed, "shot", &line));
                    continue;
                }
                Step::WindowSize(width, height) => {
                    let sized = ::platform::resize_own_window(*width, *height);
                    for _ in 0..3 {
                        next_frame(cx).await;
                    }
                    let passed = sized.is_ok();
                    let line = match &sized {
                        Ok(()) => format!("{width}x{height}"),
                        Err(reason) => format!("{width}x{height}: {reason}"),
                    };
                    outcome.record(passed, check_line(passed, "window-size", &line));
                    continue;
                }
                Step::Click(selector) => {
                    let pressed = click_spot(cx, selector).await;
                    let passed = pressed.is_ok();
                    let name = match &pressed {
                        Ok(()) => selector.clone(),
                        Err(reason) => format!("{selector}: {reason}"),
                    };
                    outcome.record(passed, check_line(passed, "click", &name));
                    continue;
                }
                // The balloon is hidden at once; the next step waits for a frame as a
                // check does, so a press after this one starts from a closed balloon.
                Step::CloseNotification => {
                    this.update_in(cx, |workspace, _, cx| workspace.close_notification(cx))
                        .ok();
                    outcome.record(true, check_line(true, "close-notification", ""));
                    continue;
                }
                Step::Expect(selector, wanted) => {
                    if !next_frame(cx).await {
                        eprintln!("the window draws no frame, the check reads the last one");
                    }
                    let shown = cx
                        .update(|_, cx| {
                            cx.try_global::<ScriptSpots>()
                                .is_some_and(|spots| spots.holds(selector))
                        })
                        .unwrap_or(false);
                    let kind = if *wanted { "expect" } else { "expect-not" };
                    outcome.record(
                        shown == *wanted,
                        check_line(shown == *wanted, kind, selector),
                    );
                    continue;
                }
                Step::ExpectTool(tool, wanted) => {
                    let open = this
                        .update_in(cx, |workspace, _, _| workspace.tool_open(tool))
                        .unwrap_or(false);
                    let kind = if *wanted {
                        "expect-tool"
                    } else {
                        "expect-no-tool"
                    };
                    outcome.record(open == *wanted, check_line(open == *wanted, kind, tool));
                    continue;
                }
                // The close button of the window saves what is unsaved and then takes the
                // window away; `quit` is the same close with a code for a failed run.
                Step::CloseWindow | Step::Quit => {
                    if matches!(&step, Step::CloseWindow) {
                        outcome.record(true, check_line(true, "close-window", ""));
                    }
                    let snapshot = this
                        .update_in(cx, |workspace, _, cx| report(workspace, cx))
                        .unwrap_or_default();
                    if let Some(file) = &report_file {
                        write_report(file, &snapshot, &outcome);
                    }
                    this.update_in(cx, |workspace, window, cx| {
                        workspace.close_window(window, cx)
                    })
                    .ok();
                    println!("{}", outcome.summary());
                    if matches!(&step, Step::Quit) && last && outcome.failed > 0 {
                        exit_failed();
                    }
                    return;
                }
                Step::Wait(ms) => {
                    let delay = Duration::from_millis(*ms);
                    cx.background_executor().timer(delay).await;
                    continue;
                }
                Step::WaitReady => {
                    let started = Instant::now();
                    loop {
                        let ready = this
                            .update_in(cx, |workspace, _, _| {
                                language_ready(
                                    workspace.language_status().map(|text| text.as_ref()),
                                )
                            })
                            .unwrap_or(false);
                        if ready || started.elapsed() > PATIENCE {
                            break;
                        }
                        cx.background_executor().timer(RECHECK).await;
                    }
                    continue;
                }
                Step::Config(_)
                | Step::Task(_)
                | Step::Until(_)
                | Step::Idle
                | Step::TestsIdle
                | Step::Docker(..)
                | Step::DockerUntil(_) => {
                    let started = Instant::now();
                    loop {
                        let Ok(done) = cx.update(|_, cx| check(&step, cx)) else {
                            return;
                        };
                        if done || started.elapsed() > PATIENCE {
                            break;
                        }
                        cx.background_executor().timer(RECHECK).await;
                    }
                    continue;
                }
                Step::Message(_)
                | Step::Commit(_)
                | Step::Branch(_)
                | Step::NewBranch(_)
                | Step::Diff(_) => {
                    let work = cx.update(|window, cx| git_step(&step, window, cx));
                    if work.is_err() {
                        break;
                    }
                    continue;
                }
                Step::New { .. } | Step::Rename(..) | Step::Delete(_) => {
                    let work = cx.update(|window, cx| tree_step(&step, window, cx));
                    if work.is_err() {
                        break;
                    }
                    continue;
                }
                Step::Reveal(path) => {
                    if cx.update(|_, cx| reveal(path, cx)).is_err() {
                        break;
                    }
                    continue;
                }
                Step::WaitAgent(ms) => {
                    // A turn that does not settle in time is reported as it is, not stopped.
                    if !wait_for(cx, *ms, AgentsPanel::agent_settled).await {
                        eprintln!("the agent did not settle in {ms} ms");
                    }
                    continue;
                }
                Step::Answer(_)
                | Step::AgentStop
                | Step::AgentTranscript(_)
                | Step::Changes
                | Step::ReviewFile(_)
                | Step::Act(_)
                | Step::AgentsMd => {
                    // An answer waits for its question: a tool asks once the agent reaches
                    // it, which a fixed wait of a demo cannot know.
                    if matches!(step, Step::Answer(_))
                        && !wait_for(cx, ANSWER_PATIENCE_MS, AgentsPanel::asks).await
                    {
                        eprintln!("no question to answer in {ANSWER_PATIENCE_MS} ms");
                    }
                    let done = cx.update(|_, cx| {
                        let panel = cx.global::<ActiveAgents>().0.clone();
                        panel.update(cx, |panel, cx| panel_step(&step, panel, cx));
                    });
                    if done.is_err() {
                        break;
                    }
                    continue;
                }
                // The text goes to the active session as a plain message, so a scenario
                // runs a turn of a session that is already up without a key press.
                Step::AgentPrompt(text) => {
                    if !prompt_agent(cx, text).await {
                        eprintln!("the agent takes no message, the script stops here");
                        this.update_in(cx, |workspace, window, cx| {
                            workspace.close_window(window, cx)
                        })
                        .ok();
                        break;
                    }
                    continue;
                }
                Step::AgentInput(ms) => {
                    let ready = wait_for(cx, *ms, AgentsPanel::input_ready).await;
                    if !ready {
                        eprintln!("the agent shows no input box, the script stops here");
                        this.update_in(cx, |workspace, window, cx| {
                            workspace.close_window(window, cx)
                        })
                        .ok();
                        break;
                    }
                    continue;
                }
                // The panel may open the trust dialog, which updates the workspace.
                Step::Agent(kind) => {
                    let kind = kind.clone();
                    let started = cx.update(|window, cx| {
                        let panel = cx.global::<ActiveAgents>().0.clone();
                        panel.update(cx, |panel, cx| panel.request(kind, window, cx));
                    });
                    if started.is_err() {
                        break;
                    }
                    continue;
                }
                // Key handlers update the workspace themselves.
                Step::Key(key) => {
                    let parsed = Keystroke::parse_with_os(key, OperatingSystem::Windows);
                    let Ok(stroke) = parsed else {
                        eprintln!("bad key {key}");
                        break;
                    };
                    cx.update(|window, cx| window.dispatch_keystroke(stroke, cx))
                        .ok();
                    continue;
                }
                Step::Type(text) => {
                    for character in text.chars() {
                        let stroke = match character {
                            '\n' | '\r' => Keystroke {
                                key: "enter".into(),
                                ..Keystroke::default()
                            },
                            '\t' => Keystroke {
                                key: "tab".into(),
                                ..Keystroke::default()
                            },
                            character => typed(character),
                        };
                        cx.update(|window, cx| window.dispatch_keystroke(stroke, cx))
                            .ok();
                    }
                    continue;
                }
                _ => {}
            }
            let applied = this.update_in(cx, |workspace, window, cx| {
                apply(&step, workspace, window, cx)
            });
            if applied.is_err() {
                break;
            }
        }
        if let Some(file) = &report_file {
            this.update_in(cx, |workspace, _, cx| {
                let snapshot = report(workspace, cx);
                write_report(file, &snapshot, &outcome);
            })
            .ok();
        }
        println!("{}", outcome.summary());
    })
    .detach();
}

/// A run whose checks failed exits with a code the caller can read. A test never ends
/// the whole process, so the lines of its report are all it checks.
fn exit_failed() {
    #[cfg(not(test))]
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::{Action, AgentKind, DockSide, Step, parse_script};
    use agent_core::Harness;
    use ui_kit::Modifiers;

    #[test]
    fn parses_every_kind_of_step() {
        let steps = parse_script(
            "reveal:src; open:a b.txt;theme;dock:bottom;wait:50;key:ctrl-s;modifiers:shift;modifiers:;type:x;config:App;task:package;until:Started;docker:stop:web;docker-until:tick;agent:codex;settings;setting:font_size:15;problem:a.txt:3:7:error:bad thing;problem-clear:a.txt;todo-scan;caret:3:7;group:prev;new:Class:src/a:Foo;rename:a.txt:b.txt;delete:b.txt;format:CRLF;hide-tools;quit;",
        )
        .unwrap();
        assert_eq!(
            steps,
            [
                Step::Reveal("src".into()),
                Step::Open("a b.txt".into()),
                Step::Theme,
                Step::Dock(DockSide::Bottom),
                Step::Wait(50),
                Step::Key("ctrl-s".into()),
                Step::Modifiers(Modifiers {
                    shift: true,
                    ..Modifiers::default()
                }),
                Step::Modifiers(Modifiers::default()),
                Step::Type("x".into()),
                Step::Config("App".into()),
                Step::Task("package".into()),
                Step::Until("Started".into()),
                Step::Docker("stop".into(), "web".into()),
                Step::DockerUntil("tick".into()),
                Step::Agent(AgentKind::Tui(Harness::Codex)),
                Step::Settings,
                Step::Setting("font_size".into(), "15".into()),
                Step::Problem {
                    path: "a.txt".into(),
                    problem: crate::problems::Problem {
                        line: 2,
                        column: 6,
                        severity: lang_api::Severity::Error,
                        message: "bad thing".into()
                    }
                },
                Step::ProblemClear("a.txt".into()),
                Step::TodoScan,
                Step::Caret(3, 7),
                Step::Group(-1),
                Step::New {
                    label: "Class".into(),
                    folder: "src/a".into(),
                    name: "Foo".into()
                },
                Step::Rename("a.txt".into(), "b.txt".into()),
                Step::Delete("b.txt".into()),
                Step::Format("CRLF".into()),
                Step::HideTools,
                Step::Quit,
            ]
        );
        let review = parse_script("agent:mock;wait-agent:10;deny;review:a.txt;revert-hunk:1");
        let review = review.unwrap();
        assert_eq!(review[0], Step::Agent(AgentKind::Mock));
        assert_eq!(review[4], Step::Act(Action::RevertHunk(1)));
    }

    #[test]
    fn settings_steps_set_what_fits_and_clamp_the_size() {
        let mut settings = workspace::Settings::default();
        super::apply_setting(&mut settings, "font_size", "99");
        assert_eq!(settings.font_size, workspace::MAX_FONT_SIZE);
        super::apply_setting(&mut settings, "font_size", "big");
        assert_eq!(
            settings.font_size,
            workspace::MAX_FONT_SIZE,
            "a bad value changes nothing"
        );
        super::apply_setting(&mut settings, "autosave", "off");
        assert!(!settings.autosave);
        super::apply_setting(&mut settings, "runtime_home", "C:/rt");
        assert_eq!(settings.runtime_home, "C:/rt");
    }

    #[test]
    fn an_escaped_semicolon_stays_in_its_step_and_is_typed() {
        let steps = parse_script("type:a()\\;\\n  b\\;;key:enter\ntype:c\\\\;wait:5").unwrap();
        assert!(matches!(&steps[0], Step::Type(text) if text == "a();\n  b;"));
        assert!(matches!(&steps[1], Step::Key(key) if key == "enter"));
        assert!(matches!(&steps[2], Step::Type(text) if text == "c\\"));
        assert!(matches!(&steps[3], Step::Wait(_)));
        assert_eq!(steps.len(), 4);
    }

    #[test]
    fn refuses_unknown_steps() {
        assert!(parse_script("fly").is_err());
        assert!(parse_script("wait:soon").is_err());
        assert!(parse_script("dock:top").is_err());
        assert!(parse_script("agent:vim").is_err());
        assert!(parse_script("caret:3").is_err());
        assert!(parse_script("new:Class:src").is_err());
        assert!(parse_script("group:up").is_err());
        assert!(parse_script("setting:font_size").is_err());
        assert!(parse_script("problem:a.txt:1:1:fatal:x").is_err());
        assert!(parse_script("problem:a.txt:1").is_err());
    }
}
