//! The tests in the Run tool window: a live tree of results, the failure of the selected
//! test with a link on every frame that is in the project, and starting and stopping them.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use editor_view::{Semantic, Spot};
use runner::{TestEvent, TestProvider, TestRequest, TestRun, TestState, TestTree, TreeNode};

use super::*;
use crate::console_links;
use crate::navigation;

/// How long the events of a test process may still arrive after it exited when its
/// stream does not close, as for a socket a grandchild keeps open.
const EVENT_DRAIN: Duration = Duration::from_secs(5);
const TREE_WIDTH: f32 = 360.;
/// The pause after the last save of a burst before the tests run again.
const AUTO_TEST_DELAY: Duration = Duration::from_secs(1);
/// The row of the whole run, named Test Results as IDEA names it. The engines of the tests
/// are its children in the model, so it has no node of its own in the tree.
const RESULTS_ROOT: &str = "#test-results";
/// The buttons of the bar of the test window that set how the tree shows its rows; the
/// icons of the bar tell each other apart.
const BAR_ICON_RERUN: &str = "run/restart";
const BAR_ICON_RERUN_FAILED: &str = "general/rollback";
const BAR_ICON_AUTO: &str = "general/refresh";
const BAR_ICON_STOP: &str = "run/stop";
const BAR_ICON_PASSED: &str = "status/success";
const BAR_ICON_IGNORED: &str = "general/minus";
const BAR_ICON_SORT_NAME: &str = "general/sortAlpha";
const BAR_ICON_SORT_DURATION: &str = "general/sortDuration";
const BAR_ICON_EXPAND: &str = "general/expandAll";
const BAR_ICON_COLLAPSE: &str = "general/collapseAll";
const BAR_ICON_PREVIOUS: &str = "general/arrowUp";
const BAR_ICON_NEXT: &str = "general/arrowDown";
const BAR_ICON_HISTORY: &str = "general/history";
const BAR_ICON_DEBUG: &str = "run/debug";
const BAR_ICON_PROFILER: &str = "run/profiler";

/// How the tree orders the rows of its suites and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum TestOrder {
    /// The order in which the tests reported.
    #[default]
    Reported,
    /// By name, without the case of the letters.
    Name,
    /// The slowest first.
    Duration,
}

/// Everything about the last test run that the window shows.
pub(super) struct TestView {
    /// What the tree is for; `None` before the first test run.
    pub request: Option<TestRequest>,
    pub run: Option<TestRun>,
    /// The test process ended, events may still be on their way.
    pub exited: Option<Instant>,
    pub finished: bool,
    pub tree: TestTree,
    pub selected: Option<String>,
    /// The passed tests are listed; off, they and the suites that only passed are hidden.
    pub show_passed: bool,
    /// The skipped tests are listed; off, they and the suites that only skipped are hidden.
    pub show_ignored: bool,
    pub order: TestOrder,
    /// The events the tree was built from, kept so the run can be shown again from the
    /// history.
    pub events: Vec<TestEvent>,
    /// The tree is a run from the history: it does not change and runs nothing.
    pub history: bool,
    /// The finished run is already in the history.
    pub recorded: bool,
    collapsed: HashSet<String>,
    scroll: UniformListScrollHandle,
    detail: Vec<Frame>,
    detail_scroll: UniformListScrollHandle,
}

/// A line of a failure, with where it points when that is a file of the project.
struct Frame {
    text: String,
    at: Option<(PathBuf, u32)>,
}

struct Row {
    id: String,
    depth: usize,
    name: String,
    state: TestState,
    duration_ms: u64,
    open: Option<bool>,
    /// The node itself failed, as a test does or a suite whose setup failed; a suite that
    /// is red only because of its tests does not.
    own_failure: bool,
}

impl TestView {
    pub fn new() -> Self {
        Self {
            request: None,
            run: None,
            exited: None,
            finished: false,
            tree: TestTree::default(),
            selected: None,
            show_passed: true,
            show_ignored: true,
            order: TestOrder::Reported,
            events: Vec::new(),
            history: false,
            recorded: false,
            collapsed: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
            detail: Vec::new(),
            detail_scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn active(&self) -> bool {
        self.request.is_some()
    }

    /// The test process is still going.
    pub fn running(&self) -> bool {
        self.run.is_some() && self.exited.is_none()
    }

    /// The run goes on, so a container that has not reported its end yet is running.
    fn live(&self) -> bool {
        !self.finished
    }

    /// Starts over for a request, the process comes later.
    pub fn begin(&mut self, request: TestRequest) {
        *self = Self {
            request: Some(request),
            show_passed: self.show_passed,
            show_ignored: self.show_ignored,
            order: self.order,
            ..Self::new()
        };
    }

    /// Whether the tree was ever shown; a plain run clears it.
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Applies what the tests reported. True when the tree changed.
    pub fn poll(&mut self, files: &[PathBuf]) -> bool {
        if self.history {
            return false;
        }
        let Some(run) = &self.run else {
            return false;
        };
        let mut changed = false;
        let mut closed = false;
        for _ in 0..EVENTS_PER_POLL {
            match run.events().try_recv() {
                Ok(event) => {
                    self.tree.apply(&event);
                    self.events.push(event);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // Every connection is done and the queue is empty: no event is late.
                    closed = true;
                    break;
                }
            }
        }
        if self.exited.is_some() {
            // The process is over, so the listener may stop taking connections. The
            // stream closes after the last one delivered its last line.
            run.end();
        }
        if closed || self.exited.is_some_and(|at| at.elapsed() >= EVENT_DRAIN) {
            self.run = None;
            self.finished = true;
            changed = true;
            if self.selected.is_none() {
                let failed = self.failed_ids().into_iter().next();
                if let Some(id) = failed {
                    self.select(&id, files);
                }
            }
        }
        changed
    }

    fn failed_ids(&self) -> Vec<String> {
        let failed = self.tree.cases().filter(|node| is_failed(node));
        failed.map(|node| node.node.id.clone()).collect()
    }

    /// The `(suite, case)` of every failed test, for running them again.
    pub fn failed_cases(&self) -> Vec<(String, String)> {
        let cases = self.tree.cases().filter(|node| is_failed(node));
        let named = cases.filter_map(|node| {
            let node = &node.node;
            Some((node.suite.clone()?, node.case.clone()?))
        });
        named.collect()
    }

    /// The suites of the classes that failed before any of their tests ran: such a class
    /// names no test to run again.
    pub fn failed_suites(&self) -> Vec<String> {
        let failed = self
            .tree
            .suites()
            .filter(|node| node.node.suite.is_some() && is_failed(node));
        failed.filter_map(|node| node.node.suite.clone()).collect()
    }

    /// Whether the last run has a failed test or a class that failed, so the window offers
    /// to run it again.
    pub fn has_failures(&self) -> bool {
        let live = self.live();
        self.tree
            .roots()
            .any(|root| verdict(&self.tree, root, live) == Verdict::Failed)
    }

    pub fn select(&mut self, id: &str, files: &[PathBuf]) {
        self.selected = Some(id.to_owned());
        self.detail = self
            .tree
            .get(id)
            .map(|node| failure_lines(node, files))
            .unwrap_or_default();
    }

    /// The suite and the case of the selected test, for Jump to Source.
    pub fn selected_test(&self) -> Option<(String, Option<String>)> {
        let node = self.tree.get(self.selected.as_deref()?)?;
        Some((node.node.suite.clone()?, node.node.case.clone()))
    }

    /// The row of the first test as the rows show them, for Enter without a selection.
    fn first_test_id(&self) -> Option<String> {
        self.rows()
            .into_iter()
            .find(|row| {
                self.tree
                    .get(&row.id)
                    .is_some_and(|node| node.node.case.is_some())
            })
            .map(|row| row.id)
    }

    /// The name, the message, the stack and the file of the failure of a test, for the
    /// message the window sends to the agent. `None` when the test did not fail.
    pub fn failure_for_ai(
        &self,
        id: &str,
        files: &[PathBuf],
    ) -> Option<(String, String, String, Option<PathBuf>)> {
        let node = self.tree.get(id)?;
        let (message, stack) = match &node.state {
            TestState::Failed { message, trace } => (
                message.clone().unwrap_or_default().to_string(),
                trace.clone().unwrap_or_default().to_string(),
            ),
            _ => return None,
        };
        let name = match (&node.node.suite, &node.node.case) {
            (Some(suite), Some(case)) => format!("{suite}#{case}"),
            _ => node.node.name.trim_end_matches("()").to_string(),
        };
        let file = stack
            .lines()
            .find_map(|line| frame_target(line, files).map(|(path, _)| path));
        Some((name, message, stack, file))
    }

    /// Moves the selection through the rows as they show, opening no source.
    pub fn select_relative(&mut self, delta: isize, files: &[PathBuf]) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let last = rows.len() as isize - 1;
        let current = self
            .selected
            .as_deref()
            .and_then(|id| rows.iter().position(|row| row.id == id));
        let next = match current {
            Some(index) => (index as isize + delta).clamp(0, last),
            None if delta < 0 => last,
            None => 0,
        };
        let id = rows[next as usize].id.clone();
        self.select(&id, files);
    }

    /// The line over the tree and its icon: the verdict of the run with its counts and its
    /// time, as IDEA writes them.
    pub fn summary(&self) -> (String, &'static str) {
        let counts = self.tree.counts();
        if !self.finished {
            return (
                format!(
                    "Running tests: {} passed, {} failed",
                    counts.passed, counts.failed
                ),
                "run/run",
            );
        }
        let total = counts.passed + counts.failed + counts.aborted + counts.skipped;
        if total == 0 {
            return ("No tests ran".to_owned(), "status/warning");
        }
        let duration: u64 = self.tree.roots().map(|root| root.duration_ms).sum();
        let took = match duration {
            0 => String::new(),
            _ => format!(" – {}", summary_duration(duration)),
        };
        // A test that a failed assumption aborted did not fail: IDEA counts it with the
        // skipped ones as ignored.
        let ignored = counts.aborted + counts.skipped;
        let ignored = match ignored {
            0 => String::new(),
            _ => format!(", ignored: {ignored}"),
        };
        match counts.failed {
            0 => (
                format!(
                    "Tests passed: {}{ignored} of {total} tests{took}",
                    counts.passed
                ),
                "status/success",
            ),
            failed => (
                format!(
                    "Tests failed: {failed}, passed: {}{ignored} of {total} tests{took}",
                    counts.passed
                ),
                "status/error",
            ),
        }
    }

    /// The text of the selected row, for Ctrl+C.
    pub fn selected_text(&self) -> Option<String> {
        let id = self.selected.as_deref()?;
        self.rows()
            .into_iter()
            .find(|row| row.id == id)
            .map(|row| row.name)
    }

    /// The lines of the failure of the selected test, for scripts.
    pub fn detail_text(&self) -> Vec<String> {
        self.detail.iter().map(|frame| frame.text.clone()).collect()
    }

    /// The rows the window shows: one row for the whole run, named Test Results, over the
    /// suites of the engines. The row of the run is open unless the user closed it.
    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let engines: Vec<&TreeNode> = self.tree.roots().collect();
        if engines.is_empty() {
            return rows;
        }
        let live = self.live();
        let states: Vec<TestState> = engines
            .iter()
            .map(|engine| shown_state(&self.tree, engine, live))
            .collect();
        let state = states
            .iter()
            .find(|state| matches!(state, TestState::Failed { .. }))
            .or(states.first())
            .cloned()
            .unwrap_or(TestState::Passed);
        let open = !self.collapsed.contains(RESULTS_ROOT);
        rows.push(Row {
            id: RESULTS_ROOT.to_owned(),
            depth: 0,
            name: "Test Results".to_owned(),
            state,
            duration_ms: engines.iter().map(|engine| engine.duration_ms).sum(),
            open: Some(open),
            own_failure: false,
        });
        if open {
            let mut suites: Vec<&TreeNode> = engines
                .iter()
                .flat_map(|engine| self.tree.children(engine))
                .collect();
            self.order_nodes(&mut suites);
            for suite in suites {
                self.push_rows(suite, 1, &mut rows);
            }
        }
        rows
    }

    /// The rows of the engines and of their nodes as the tree reports them, for scripts.
    fn model_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for engine in self.tree.roots() {
            self.push_rows(engine, 0, &mut rows);
        }
        rows
    }

    /// Adds the row of a node, and the rows of its children when the node is open.
    fn push_rows(&self, node: &TreeNode, depth: usize, rows: &mut Vec<Row>) {
        let live = self.live();
        if !self.visible(node, live) {
            return;
        }
        let has_children = !node.children.is_empty();
        let open = has_children && !self.collapsed.contains(&node.node.id);
        rows.push(Row {
            id: node.node.id.clone(),
            depth,
            name: node.node.name.clone(),
            state: shown_state(&self.tree, node, live),
            duration_ms: node.duration_ms,
            open: has_children.then_some(open),
            own_failure: is_failed(node),
        });
        if open {
            let mut children: Vec<&TreeNode> = self.tree.children(node).collect();
            self.order_nodes(&mut children);
            for child in children {
                self.push_rows(child, depth + 1, rows);
            }
        }
    }

    /// Whether a node shows under the filters: the passed and the ignored. A suite shows
    /// when one of its tests does, or when it failed or runs itself.
    fn visible(&self, node: &TreeNode, live: bool) -> bool {
        let result = verdict(&self.tree, node, live);
        if node.children.is_empty() {
            return match result {
                Verdict::Passed => self.show_passed,
                Verdict::Skipped => self.show_ignored,
                Verdict::Failed | Verdict::Running => true,
            };
        }
        is_failed(node)
            || result == Verdict::Running
            || self
                .tree
                .children(node)
                .any(|child| self.visible(child, live))
    }

    /// Sorts the nodes of one level as the order asks; the reported order keeps them.
    fn order_nodes(&self, nodes: &mut [&TreeNode]) {
        match self.order {
            TestOrder::Reported => {}
            TestOrder::Name => nodes.sort_by_key(|node| node.node.name.to_lowercase()),
            TestOrder::Duration => nodes.sort_by_key(|node| std::cmp::Reverse(node.duration_ms)),
        }
    }

    /// Opens every suite of the tree.
    pub fn expand_all(&mut self) {
        self.collapsed.clear();
    }

    /// Closes every suite of the tree, so that only the suites and the row of the run show.
    pub fn collapse_all(&mut self) {
        let mut closed = Vec::new();
        for engine in self.tree.roots() {
            collect_containers(&self.tree, engine, &mut closed);
        }
        self.collapsed = closed.into_iter().collect();
    }

    /// Selects the failed row after the selected one, or before it when not `forward`. A
    /// failure inside a closed suite is not reached; nothing moves when none lies that way.
    pub fn select_failed(&mut self, forward: bool, files: &[PathBuf]) {
        let rows = self.rows();
        let failed: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.own_failure)
            .map(|(index, _)| index)
            .collect();
        let current = self
            .selected
            .as_deref()
            .and_then(|id| rows.iter().position(|row| row.id == id));
        let target = match (current, forward) {
            (Some(at), true) => failed.iter().copied().find(|&index| index > at),
            (Some(at), false) => failed.iter().rev().copied().find(|&index| index < at),
            (None, true) => failed.first().copied(),
            (None, false) => failed.last().copied(),
        };
        if let Some(index) = target {
            let id = rows[index].id.clone();
            self.select(&id, files);
        }
    }

    /// Text lines of the tree as it shows, for scripts.
    pub fn report(&self) -> Vec<String> {
        let counts = self.tree.counts();
        let mut lines = vec![format!(
            "tests passed {} failed {} aborted {} skipped {}",
            counts.passed, counts.failed, counts.aborted, counts.skipped
        )];
        for row in self.model_rows() {
            let state = match row.state {
                TestState::Running if self.finished => "interrupted",
                TestState::Running => "running",
                TestState::Passed => "passed",
                TestState::Failed { .. } => "failed",
                TestState::Aborted { .. } => "aborted",
                TestState::Skipped { .. } => "skipped",
            };
            let indent = "  ".repeat(row.depth);
            lines.push(format!("test {indent}{state} {}", row.name));
        }
        lines
    }
}

fn is_failed(node: &TreeNode) -> bool {
    matches!(node.state, TestState::Failed { .. })
}

/// The ids of the suites under a node, the node included, that have rows under them.
fn collect_containers(tree: &TestTree, node: &TreeNode, ids: &mut Vec<String>) {
    if node.children.is_empty() {
        return;
    }
    ids.push(node.node.id.clone());
    for child in tree.children(node) {
        collect_containers(tree, child, ids);
    }
}

/// What a row says about its tests, as the icon and the filters read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Running,
    Passed,
    Failed,
    /// Skipped, or aborted by a failed assumption: neither passed nor failed.
    Skipped,
}

/// The verdict of a node. A container takes the verdict of its tests: it failed when one of
/// them failed, runs while one runs, is skipped when none passed, and passed otherwise. Its
/// own outcome counts when it failed itself, as a class does when its setup fails, and while
/// the run goes on and it has not reported its end yet.
fn verdict(tree: &TestTree, node: &TreeNode, live: bool) -> Verdict {
    if node.children.is_empty() {
        return match node.state {
            TestState::Running => Verdict::Running,
            TestState::Passed => Verdict::Passed,
            TestState::Failed { .. } => Verdict::Failed,
            TestState::Aborted { .. } | TestState::Skipped { .. } => Verdict::Skipped,
        };
    }
    if is_failed(node) {
        return Verdict::Failed;
    }
    let mut running = live && matches!(node.state, TestState::Running);
    let mut passed = false;
    for child in tree.children(node) {
        match verdict(tree, child, live) {
            Verdict::Failed => return Verdict::Failed,
            Verdict::Running => running = true,
            Verdict::Passed => passed = true,
            Verdict::Skipped => {}
        }
    }
    if running {
        Verdict::Running
    } else if passed {
        Verdict::Passed
    } else {
        Verdict::Skipped
    }
}

/// The state a row of the tree shows: a test as it ended, a container as its verdict.
fn shown_state(tree: &TestTree, node: &TreeNode, live: bool) -> TestState {
    if node.children.is_empty() {
        return node.state.clone();
    }
    match verdict(tree, node, live) {
        // A container that failed itself keeps the message of its own failure.
        Verdict::Failed if is_failed(node) => node.state.clone(),
        Verdict::Failed => TestState::Failed {
            message: None,
            trace: None,
        },
        Verdict::Running => TestState::Running,
        Verdict::Passed => TestState::Passed,
        Verdict::Skipped => TestState::Skipped { reason: None },
    }
}

/// The message and the stack of a failed test, one entry per line.
fn failure_lines(node: &TreeNode, files: &[PathBuf]) -> Vec<Frame> {
    let (message, trace) = match &node.state {
        TestState::Failed { message, trace } => (message.as_deref(), trace.as_deref()),
        TestState::Aborted { message } => (message.as_deref(), None),
        TestState::Skipped { reason } => (reason.as_deref(), None),
        _ => return Vec::new(),
    };
    let plain = |text: &str| Frame {
        text: text.replace('\t', "    "),
        at: None,
    };
    let mut lines = vec![plain(&node.node.name)];
    for line in message.unwrap_or_default().lines() {
        lines.push(plain(line));
    }
    if let Some(trace) = trace {
        lines.push(plain(""));
        for line in trace.lines() {
            lines.push(Frame {
                text: line.replace('\t', "    "),
                at: frame_target(line, files),
            });
        }
    }
    lines
}

/// Where a stack line like `at demo.owner.OwnerTests.find(OwnerTests.code:42)` points,
/// when that file is in the project.
fn frame_target(line: &str, files: &[PathBuf]) -> Option<(PathBuf, u32)> {
    let rest = line.trim().strip_prefix("at ")?;
    let (call, location) = rest.split_once('(')?;
    let (file, number) = location[..location.rfind(')')?].rsplit_once(':')?;
    let number: u32 = number.trim().parse().ok().filter(|&number| number > 0)?;
    // `code.base/code.util.List.get` carries the module before the slash.
    let call = call.rsplit('/').next()?;
    let (class, _method) = call.rsplit_once('.')?;
    let package = class.rsplit_once('.').map_or("", |(package, _)| package);
    let mut tail = PathBuf::new();
    for part in package.split('.').filter(|part| !part.is_empty()) {
        tail.push(part);
    }
    tail.push(file);
    let found = files.iter().find(|path| path.ends_with(&tail))?;
    Some((found.clone(), number))
}

/// Whether the language can open the source of a frame of a library: it answers the stack
/// traces, as the console asks it. Without that the frame is only text.
fn library_frames_open(cx: &App) -> bool {
    cx.try_global::<Semantic>()
        .is_some_and(|semantic| semantic.0.stack_traces().is_some())
}

fn state_icon(state: &TestState, finished: bool) -> &'static str {
    match state {
        TestState::Running if finished => "status/info",
        TestState::Running => "run/run",
        TestState::Passed => "status/success",
        TestState::Failed { .. } => "status/error",
        TestState::Aborted { .. } => "status/warning",
        TestState::Skipped { .. } => "status/info",
    }
}

fn duration_text(milliseconds: u64) -> String {
    if milliseconds >= 1000 {
        format!("{:.1} s", milliseconds as f64 / 1000.)
    } else {
        format!("{milliseconds} ms")
    }
}

/// A duration as the line over the tree writes it: `234 ms`, `1 sec 234 ms`.
fn summary_duration(milliseconds: u64) -> String {
    if milliseconds >= 1000 {
        format!("{} sec {} ms", milliseconds / 1000, milliseconds % 1000)
    } else {
        format!("{milliseconds} ms")
    }
}

impl EventEmitter<TestsChanged> for RunPanel {}

/// The tree or the marks of the tests changed.
pub struct TestsChanged;

impl RunPanel {
    /// Nothing runs, plans or waits, and the last events are in.
    pub fn idle(&self) -> bool {
        !(self.busy()
            || self.starting
            || self.waiting
            || self.waiting_tests.is_some()
            || self.tests.run.is_some())
    }

    /// A signal for a test: a program of this panel ended and every line of its console
    /// is read, or a test run ended and its results are all in. A wait for a real process
    /// ends here, not on a clock.
    #[cfg(test)]
    pub(crate) fn finished_generation(&self) -> u64 {
        self.finished
    }

    /// The title of the current run, for the window tests.
    // Only the window tests of Windows read it.
    #[cfg(all(test, windows))]
    pub(crate) fn run_title(&self) -> String {
        self.title.to_string()
    }

    /// The tree and the failure as text, for scripts.
    pub fn test_report(&self) -> Vec<String> {
        if !self.tests.active() {
            return Vec::new();
        }
        let mut lines = self.tests.report();
        for text in self.tests.detail_text() {
            lines.push(format!("detail {text}"));
        }
        lines
    }

    /// The project files, to find the sources named in a stack.
    pub fn set_files(&mut self, files: Entity<Arc<Vec<PathBuf>>>) {
        self.files = Some(files);
    }

    pub(super) fn file_list(&self, cx: &App) -> Arc<Vec<PathBuf>> {
        self.files
            .as_ref()
            .map_or_else(Default::default, |files| files.read(cx).clone())
    }

    /// Whether the build tool of the project runs tests at all.
    pub fn can_test(&self) -> bool {
        self.test_provider.is_some()
    }

    /// Whether the test provider collects coverage, so the menu of a test offers Run with
    /// Coverage.
    pub fn supports_test_coverage(&self) -> bool {
        self.test_provider
            .as_ref()
            .is_some_and(|provider| provider.supports_coverage())
    }

    /// Finds the sites of tests in a source, for the marks and for Run at caret.
    pub fn test_sites(&self) -> FindTests {
        self.find_tests
    }

    /// What the last test run says about a test or a class, for its mark in the gutter.
    pub fn test_state(&self, suite: &str, case: Option<&str>) -> Option<TestState> {
        let node = match case {
            Some(case) => self.tests.tree.case(suite, case),
            None => self.tests.tree.suite(suite),
        }?;
        let state = shown_state(&self.tests.tree, node, self.tests.live());
        match state {
            TestState::Running if self.tests.finished => None,
            _ => Some(state),
        }
    }

    /// Runs tests, stopping what runs now first. Planning can run a tool, so it happens in
    /// the background.
    pub fn run_tests(&mut self, request: TestRequest, cx: &mut Context<Self>) {
        if !self.may_run_project_code("Tests", cx) {
            return;
        }
        if self.starting {
            return;
        }
        if self.busy() {
            self.queued_tests = Some(request);
            self.stop_running();
            return;
        }
        let Some(provider) = self.test_provider.clone() else {
            self.tell("Cannot run tests", "The project has no build tool", cx);
            return;
        };
        let model = self.session.as_ref().and_then(ProjectSession::model);
        let Some(model) = model.filter(|model| model.resolved || !self.loading) else {
            self.waiting_tests = Some(request);
            self.lines.clear();
            self.note("Waiting for the project to load", false);
            self.changed(cx);
            return;
        };
        self.waiting_tests = None;
        self.queued_tests = None;
        self.rerun = false;
        self.archive_console();
        self.title = title_of(&request).into();
        self.lines.clear();
        self.output = OutputBuffers::default();
        self.console_process = None;
        self.tests.begin(request.clone());
        self.starting = true;
        let plan = cx.background_executor().spawn(async move {
            let request = request_in_module(&*provider, &model, request);
            TestRun::start(&*provider, &model, &request).map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let started = plan.await;
            this.update(cx, |this, cx| {
                this.starting = false;
                match started {
                    Ok(run) => this.tests.run = Some(run),
                    Err(message) => {
                        this.note(&message, true);
                        this.tell("Cannot run tests", message, cx);
                        this.tests.finished = true;
                    }
                }
                cx.emit(TestsChanged);
                this.changed(cx);
            })
            .ok();
        })
        .detach();
        cx.emit(TestsChanged);
        self.changed(cx);
    }

    /// A finished run with one failed case, for the window tests of the Tests menu.
    #[cfg(test)]
    pub(crate) fn seed_test_failure(
        &mut self,
        suite: &str,
        case: &str,
        message: &str,
        trace: &str,
    ) {
        use runner::{TestKind, TestNode, TestOutcome};

        self.tests.request = Some(TestRequest::default());
        let node =
            |id: &str, parent: Option<&str>, name: &str, kind: TestKind, case: Option<&str>| {
                TestNode {
                    id: id.to_owned(),
                    parent: parent.map(ToOwned::to_owned),
                    name: name.to_owned(),
                    kind,
                    suite: (id != "seed").then(|| suite.to_owned()),
                    case: case.map(ToOwned::to_owned),
                }
            };
        let events = [
            TestEvent::Started(node("seed", None, "Engine", TestKind::Suite, None)),
            TestEvent::Started(node("seed/c", Some("seed"), suite, TestKind::Suite, None)),
            TestEvent::Started(node(
                "seed/c/f",
                Some("seed/c"),
                &format!("{case}()"),
                TestKind::Case,
                Some(case),
            )),
            TestEvent::Finished {
                id: "seed/c/f".to_owned(),
                outcome: TestOutcome::Failed,
                message: Some(message.to_owned()),
                error_type: None,
                trace: Some(trace.to_owned()),
                duration_ms: 3,
            },
        ];
        for event in &events {
            self.tests.tree.apply(event);
        }
    }

    /// Lines of the console, for the window tests of its menu.
    #[cfg(test)]
    pub(crate) fn seed_console_lines(&mut self, lines: &[&str]) {
        self.lines.clear();
        for line in lines {
            self.lines.push_back(crate::ansi::Line::plain(
                *line,
                crate::ansi::Style::default(),
            ));
        }
    }

    /// A finished run of `name` with its lines, for the window tests of the run tabs: the
    /// tab of the run is in the header and the console is over, without a process.
    #[cfg(test)]
    pub(crate) fn seed_run(&mut self, name: &str, lines: &[&str]) {
        self.title = name.into();
        self.run_config = Some(name.to_owned());
        self.seed_console_lines(lines);
    }

    /// An earlier run of `name` kept as a tab beside the run of the window, for the window
    /// tests of the tabs: its console is over and no process runs.
    #[cfg(test)]
    pub(crate) fn seed_drained_run(&mut self, name: &str) {
        self.draining.push(DrainingConsole {
            title: name.into(),
            console: None,
            lines: vec![crate::ansi::Line::plain(
                name,
                crate::ansi::Style::default(),
            )],
            process: None,
            output: OutputBuffers::default(),
            config: Some(name.to_owned()),
            service: ServiceRun::default(),
            running: false,
            pinned: false,
        });
    }

    /// The counter of the search bar of the console.
    #[cfg(test)]
    pub(crate) fn console_search_status(&self) -> String {
        self.console_search.status().0
    }

    /// The lines the filter keeps, for the window test of the funnel.
    #[cfg(test)]
    pub(crate) fn visible_console_lines(&self) -> Vec<String> {
        let total = self.console_line_count();
        (0..self.console_search.kept_count(total))
            .filter_map(|row| {
                let index = self.console_search.line_of_row(total, row);
                self.console_line(index).map(str::to_owned)
            })
            .collect()
    }

    /// The request of the test selected in the tree, or of its class when the class is
    /// selected. `None` says in the window why there is nothing to run.
    fn selected_test_request(&mut self, verb: &str, cx: &mut Context<Self>) -> Option<TestRequest> {
        let Some(id) = self.tests.selected.clone() else {
            self.tell(
                &format!("Cannot {verb} tests"),
                "Select a test in the tree first",
                cx,
            );
            return None;
        };
        let node = self.tests.tree.get(&id)?;
        let suite = node.node.suite.clone().or_else(|| {
            self.tests
                .request
                .as_ref()
                .and_then(|request| request.suite.clone())
        });
        let case = node.node.case.clone();
        let module = self
            .tests
            .request
            .as_ref()
            .and_then(|request| request.module.clone());
        let Some(suite) = suite else {
            self.tell(
                &format!("Cannot {verb} tests"),
                "The selected node is not a test",
                cx,
            );
            return None;
        };
        Some(TestRequest {
            module,
            suite: Some(suite),
            case,
            ..TestRequest::default()
        })
    }

    /// Runs the test selected in the tree, or its class when the class is selected.
    pub(crate) fn run_selected_test(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.selected_test_request("run", cx) {
            self.run_tests(request, cx);
        }
    }

    /// The context menu of a row of the test tree: Run, Debug and Fix with AI on a
    /// failure.
    fn test_row_menu(&mut self, id: &str, position: Point<Pixels>, cx: &mut Context<Self>) {
        let files = self.file_list(cx);
        self.tests.select(id, &files);
        cx.notify();
        let Some(node) = self.tests.tree.get(id) else {
            return;
        };
        let name = node.node.name.clone();
        let is_test = node.node.suite.is_some();
        let failure = self.tests.failure_for_ai(id, &files);
        let mut entries = Vec::new();
        if is_test {
            let panel = cx.weak_entity();
            entries.push(
                MenuEntry::new(format!("Run '{name}'"), move |_, cx| {
                    panel
                        .update(cx, |panel, cx| panel.run_selected_test(cx))
                        .ok();
                })
                .icon("run/run")
                .colored_icon(),
            );
            let panel = cx.weak_entity();
            entries.push(
                MenuEntry::new(format!("Debug '{name}'"), move |window, cx| {
                    panel
                        .update(cx, |panel, cx| panel.debug_selected_test(window, cx))
                        .ok();
                })
                .icon("run/debug")
                .colored_icon(),
            );
        }
        if crate::fix_with_ai::enabled(cx)
            && let Some((name, message, stack, file)) = failure
        {
            if !entries.is_empty() {
                entries.push(MenuEntry::separator());
            }
            let message = crate::fix_with_ai::test_failure(
                &self.root,
                &name,
                file.as_deref(),
                &message,
                &stack,
            );
            let workspace = self.workspace.clone();
            entries.push(MenuEntry::new("Fix with AI", move |window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        crate::fix_with_ai::ask(workspace, message.clone(), window, cx)
                    })
                    .ok();
            }));
        }
        if entries.is_empty() {
            return;
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
    }

    /// Debugs the test selected in the tree, or its class when the class is selected.
    pub(crate) fn debug_selected_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.selected_test_request("debug", cx) {
            self.debug_tests(request, window, cx);
        }
    }

    /// Runs the failed tests of the last run again. A class that failed before its tests
    /// ran names no test, so that class runs again; the whole last run runs again only
    /// when several classes failed that way.
    pub fn rerun_failed(&mut self, cx: &mut Context<Self>) {
        if !self.tests.has_failures() {
            self.tell("Nothing to rerun", "No test failed in the last run", cx);
            return;
        }
        let last = self.tests.request.clone().unwrap_or_default();
        let cases = self.tests.failed_cases();
        let suites = self.tests.failed_suites();
        let request = if !cases.is_empty() {
            TestRequest { cases, ..last }
        } else if suites.len() == 1 {
            TestRequest {
                suite: suites.into_iter().next(),
                case: None,
                cases: Vec::new(),
                ..last
            }
        } else {
            last
        };
        self.run_tests(request, cx);
    }

    /// The Rerun button: the tests when they ran last, else the selected configuration.
    /// A program that runs is stopped at once, as Ctrl+F5 reruns it; only Run asks.
    pub fn rerun_last(&mut self, cx: &mut Context<Self>) {
        match self.tests.request.clone() {
            Some(request) => self.run_tests(request, cx),
            None if self.starting => {}
            None if self.busy() => {
                self.confirm_rerun = None;
                self.rerun = true;
                self.stop_running();
                self.changed(cx);
            }
            None => self.start(cx),
        }
    }

    /// The Auto chip of the test window: the last tests run again after a save.
    pub fn auto_test(&self) -> bool {
        self.auto_test
    }

    pub fn toggle_auto_test(&mut self, cx: &mut Context<Self>) {
        self.auto_test = !self.auto_test;
        if !self.auto_test {
            self.auto_pending = false;
        }
        self.changed(cx);
    }

    /// A file of the project was saved. The last tests run again after the saves of a
    /// burst settle, as the Auto toggle of the test window asks.
    pub fn project_file_saved(&mut self, path: &StdPath, cx: &mut Context<Self>) {
        if !self.auto_test
            || self.tests.history
            || self.tests.request.is_none()
            || !path.starts_with(&self.root)
        {
            return;
        }
        self.auto_saves = self.auto_saves.wrapping_add(1);
        let mine = self.auto_saves;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTO_TEST_DELAY).await;
            this.update(cx, |this, cx| {
                if this.auto_saves != mine {
                    return;
                }
                this.auto_pending = true;
                this.run_auto_tests(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Runs the tests a save asked for once nothing runs: a run that is going is never
    /// stopped for it.
    fn run_auto_tests(&mut self, cx: &mut Context<Self>) {
        if !self.auto_pending {
            return;
        }
        if self.starting
            || self.busy()
            || self.queued_tests.is_some()
            || self.waiting_tests.is_some()
        {
            return;
        }
        let Some(request) = self.tests.request.clone() else {
            self.auto_pending = false;
            return;
        };
        self.auto_pending = false;
        self.run_tests(request, cx);
    }

    /// The runs of the history, the newest first.
    pub fn test_history(&self) -> &[runner::TestHistoryRun] {
        &self.test_history
    }

    pub fn history_open(&self) -> bool {
        self.history_open
    }

    pub fn toggle_history(&mut self, cx: &mut Context<Self>) {
        self.history_open = !self.history_open;
        cx.notify();
    }

    /// Shows the tree of an earlier run, read only. The tree of the run that is going
    /// stays in the history and is not touched.
    pub fn show_history_run(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(run) = self.test_history.get(index).cloned() else {
            return false;
        };
        let mut view = TestView::new();
        view.request = Some(run.request);
        view.finished = true;
        view.history = true;
        view.events = run.events.clone();
        for event in &run.events {
            view.tree.apply(event);
        }
        let files = self.file_list(cx);
        if let Some(id) = view.failed_ids().into_iter().next() {
            view.select(&id, &files);
        }
        self.tests = view;
        self.history_open = false;
        self.title = format!("History: {}", run.name).into();
        self.lines.clear();
        cx.emit(TestsChanged);
        self.changed(cx);
        true
    }

    /// Writes the finished run into the history of the state folder.
    fn record_history(&mut self, cx: &mut Context<Self>) {
        self.tests.recorded = true;
        let Some(request) = self.tests.request.clone() else {
            return;
        };
        let counts = self.tests.tree.counts();
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |age| age.as_secs());
        let run = runner::TestHistoryRun {
            at,
            name: title_of(&request),
            passed: counts.passed,
            failed: counts.failed,
            aborted: counts.aborted,
            skipped: counts.skipped,
            request,
            events: self.tests.events.clone(),
        };
        self.test_history.insert(0, run);
        self.test_history.truncate(runner::HISTORY_LIMIT);
        let file = runner::test_history_file(&self.cache_root);
        let runs = self.test_history.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = runner::save_test_history(&file, &runs);
            })
            .detach();
    }

    /// Why a finished run has no test, when the output of its build says so. The provider of
    /// the tests reads the output; the window names the request the run was for.
    pub(crate) fn no_tests_reason(&self) -> Option<String> {
        if !self.tests.finished || self.tests.history || self.tests.tree.roots().next().is_some() {
            return None;
        }
        let output: String = self
            .lines
            .iter()
            .map(|line| format!("{}\n", line.text))
            .collect();
        let failure = self.test_provider.as_ref()?.start_failure(&output)?;
        let request = self.tests.request.clone().unwrap_or_default();
        Some(failure.describe(&request))
    }

    /// Called every poll with the console already read.
    pub(super) fn poll_tests(&mut self, cx: &mut Context<Self>) -> bool {
        let files = self.file_list(cx);
        let changed = self.tests.poll(&files);
        if changed {
            cx.emit(TestsChanged);
        }
        if self.tests.finished && !self.tests.recorded && !self.tests.history {
            self.record_history(cx);
        }
        if self.auto_pending {
            self.run_auto_tests(cx);
        }
        changed
    }

    fn toggle_show_passed(&mut self, cx: &mut Context<Self>) {
        self.tests.show_passed = !self.tests.show_passed;
        cx.notify();
    }

    fn toggle_show_ignored(&mut self, cx: &mut Context<Self>) {
        self.tests.show_ignored = !self.tests.show_ignored;
        cx.notify();
    }

    /// Sorts the tree by the order, or back to the order of the reports when it sorts so
    /// already.
    fn set_test_order(&mut self, order: TestOrder, cx: &mut Context<Self>) {
        self.tests.order = match self.tests.order == order {
            true => TestOrder::Reported,
            false => order,
        };
        cx.notify();
    }

    fn expand_all_tests(&mut self, cx: &mut Context<Self>) {
        self.tests.expand_all();
        cx.notify();
    }

    fn collapse_all_tests(&mut self, cx: &mut Context<Self>) {
        self.tests.collapse_all();
        cx.notify();
    }

    /// Selects the next or the previous failed row of the tree.
    fn select_failed_test(&mut self, forward: bool, cx: &mut Context<Self>) {
        let files = self.file_list(cx);
        self.tests.select_failed(forward, &files);
        cx.notify();
    }

    fn click_test(&mut self, id: &str, cx: &mut Context<Self>) {
        let has_children = id == RESULTS_ROOT
            || self
                .tests
                .tree
                .get(id)
                .is_some_and(|n| !n.children.is_empty());
        if has_children && !self.tests.collapsed.remove(id) {
            self.tests.collapsed.insert(id.to_owned());
        }
        let files = self.file_list(cx);
        self.tests.select(id, &files);
        cx.notify();
    }

    /// Selects a test by its name, for scripts.
    pub fn select_test(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let found = self.tests.tree.cases().find(|node| {
            node.node.case.as_deref() == Some(name) || node.node.name.trim_end_matches("()") == name
        });
        let Some(id) = found.map(|node| node.node.id.clone()) else {
            return false;
        };
        let files = self.file_list(cx);
        self.tests.select(&id, &files);
        cx.notify();
        true
    }

    /// Enter opens the selected test. With no row selected it selects the first test of the
    /// tree and opens that one; a tree without a test opens nothing.
    fn open_test_on_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tests.selected.is_none() {
            let Some(id) = self.tests.first_test_id() else {
                return;
            };
            let files = self.file_list(cx);
            self.tests.select(&id, &files);
        }
        self.open_selected_test(window, cx);
    }

    /// A double click on a row selects it and opens its source as F4 does. A row with no
    /// class, such as the engine, has no source and opens nothing.
    fn open_test_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.file_list(cx);
        self.tests.select(id, &files);
        if self.tests.selected_test().is_some() {
            self.open_selected_test(window, cx);
        }
        cx.notify();
    }

    /// Opens the source of the test selected in the tree, as F4 does in IDEA.
    pub fn open_selected_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((suite, case)) = self.tests.selected_test() else {
            self.tell(
                "Cannot open the test",
                "Select a test in the tree first",
                cx,
            );
            return;
        };
        let files = self.file_list(cx);
        let find = self.find_tests;
        // The file of a suite carries its name: reading every source of a big project on
        // a key press would freeze the window.
        let name = suite.rsplit('.').next().unwrap_or(&suite);
        let found = files
            .iter()
            .filter(|path| {
                path.file_stem()
                    .is_some_and(|stem| stem.to_string_lossy() == name)
            })
            .find_map(|path| {
                let text = std::fs::read_to_string(path).ok()?;
                let site = find(&text, path).into_iter().find(|site| {
                    site.suite == suite
                        && case
                            .as_deref()
                            .is_none_or(|case| site.case.as_deref() == Some(case))
                })?;
                Some((path.clone(), site.line))
            });
        let Some((path, line)) = found else {
            self.tell(
                "Cannot open the test",
                "The source of the test was not found",
                cx,
            );
            return;
        };
        let workspace = self.workspace.clone();
        let spot = Spot::Line {
            line: line.saturating_sub(1) as usize,
            column: 0,
        };
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    navigation::go_to(workspace, path, Some(spot), true, window, cx)
                })
                .ok();
        });
    }

    /// The keys of the test tree: arrows walk it, Enter and F4 open the source, Ctrl+C
    /// copies the row.
    pub(super) fn test_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tests.active() {
            return;
        }
        let key = &event.keystroke;
        let files = self.file_list(cx);
        if key.modifiers.control && !key.modifiers.alt && key.key == "c" {
            if let Some(text) = self.tests.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            cx.stop_propagation();
            return;
        }
        match key.key.as_str() {
            "up" => {
                self.tests.select_relative(-1, &files);
                cx.stop_propagation();
                cx.notify();
            }
            "down" => {
                self.tests.select_relative(1, &files);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                cx.stop_propagation();
                self.open_test_on_enter(window, cx);
            }
            "f4" => {
                cx.stop_propagation();
                self.open_selected_test(window, cx);
            }
            _ => {}
        }
    }

    /// Opens the source behind a line of the failure: a frame of the project at its line, a
    /// frame of a library through the language, as the console does.
    pub fn open_frame(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = self.tests.detail.get(index) else {
            return;
        };
        let (at, text) = (frame.at.clone(), frame.text.clone());
        let Some((path, line)) = at else {
            if let Some(site) = console_links::frame_site(&text) {
                console_links::open_frame(
                    &text,
                    site.extension(),
                    self.workspace.clone(),
                    window,
                    cx,
                );
            }
            return;
        };
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let spot = Spot::Line {
                line: line as usize - 1,
                column: 0,
            };
            workspace
                .update(cx, |workspace, cx| {
                    navigation::go_to(workspace, path, Some(spot), true, window, cx)
                })
                .ok();
        });
    }

    /// The first line of the failure that points into the project, for scripts.
    pub fn first_frame(&self) -> Option<usize> {
        self.tests
            .detail
            .iter()
            .position(|frame| frame.at.is_some())
    }

    /// The buttons over the tree, as IDEA's Run window shows them for tests: what the tree
    /// shows, how it sorts, the walk through the tree, and the way to the next failure. The
    /// bar on the left is short, so these sit here.
    pub(super) fn tests_toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let theme = *theme;
        let passed = bar_button(
            "tests-show-passed",
            "Show Passed",
            BAR_ICON_PASSED,
            self.tests.show_passed,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_show_passed(cx)));
        let ignored = bar_button(
            "tests-show-ignored",
            "Show Ignored",
            BAR_ICON_IGNORED,
            self.tests.show_ignored,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_show_ignored(cx)));
        let order = self.tests.order;
        let by_name = bar_button(
            "tests-sort-name",
            "Sort Alphabetically",
            BAR_ICON_SORT_NAME,
            order == TestOrder::Name,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.set_test_order(TestOrder::Name, cx)));
        let by_duration = bar_button(
            "tests-sort-duration",
            "Sort by Duration",
            BAR_ICON_SORT_DURATION,
            order == TestOrder::Duration,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.set_test_order(TestOrder::Duration, cx)));
        let expand = bar_button(
            "tests-expand-all",
            "Expand All",
            BAR_ICON_EXPAND,
            false,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.expand_all_tests(cx)));
        let collapse = bar_button(
            "tests-collapse-all",
            "Collapse All",
            BAR_ICON_COLLAPSE,
            false,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.collapse_all_tests(cx)));
        let previous = bar_button(
            "tests-previous-failed",
            "Previous Failed Test",
            BAR_ICON_PREVIOUS,
            false,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.select_failed_test(false, cx)));
        let next = bar_button(
            "tests-next-failed",
            "Next Failed Test",
            BAR_ICON_NEXT,
            false,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.select_failed_test(true, cx)));
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .flex_none()
            .child(passed)
            .child(ignored)
            .child(toolbar_separator(&theme))
            .child(by_name)
            .child(by_duration)
            .child(toolbar_separator(&theme))
            .child(expand)
            .child(collapse)
            .child(toolbar_separator(&theme))
            .child(previous)
            .child(next)
    }

    /// The bar on the left of the test window, as IDEA's Run window shows it for tests: Rerun,
    /// Rerun Failed Tests, the auto run and Stop, then Debug and the history of the runs. What
    /// the tree shows is over the tree in `tests_toolbar`, because the bar must keep its
    /// buttons whole in the height of the panel. A program's Dump Threads and memory snapshot
    /// have no place here.
    pub(super) fn tests_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let theme = *theme;
        let running = self.busy() || self.starting || self.waiting || self.waiting_tests.is_some();
        let stop_icon = icon(BAR_ICON_STOP, &theme);
        let stop_icon = match running {
            true => stop_icon,
            false => stop_icon.grayscale(true).opacity(0.4),
        };
        let rerun = button_frame("run-rerun", "Rerun", Some("Ctrl+F5".into()), &theme)
            .flex_none()
            .debug_selector(|| "run-rerun".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.rerun_last(cx)))
            .child(icon(BAR_ICON_RERUN, &theme));
        let rerun_failed = bar_button(
            "tests-rerun-failed",
            "Rerun Failed Tests",
            BAR_ICON_RERUN_FAILED,
            false,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.rerun_failed(cx)));
        let auto = bar_button(
            "tests-auto",
            "Toggle auto-test",
            BAR_ICON_AUTO,
            self.auto_test,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_auto_test(cx)));
        let stop = button_frame("run-stop", "Stop", Some("Ctrl+F2".into()), &theme)
            .flex_none()
            .debug_selector(|| "run-stop".to_owned())
            .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
            .child(stop_icon);
        let profile = self.profile_running().then(|| {
            button_frame("run-stop-snapshot", "Stop and Show Snapshot", None, &theme)
                .flex_none()
                .debug_selector(|| "run-stop-snapshot".to_owned())
                .on_click(cx.listener(|this, _, window, cx| this.stop_and_show_profile(window, cx)))
                .child(icon(BAR_ICON_PROFILER, &theme))
        });
        let debug = bar_button(
            "tests-debug-selected",
            "Debug",
            BAR_ICON_DEBUG,
            false,
            &theme,
        )
        .on_click(cx.listener(|this, _, window, cx| this.debug_selected_test(window, cx)));
        let history = bar_button(
            "tests-history",
            "Test History",
            BAR_ICON_HISTORY,
            self.history_open,
            &theme,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_history(cx)));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(SPACE_XS))
            .flex_none()
            .w(px(STRIPE_WIDTH))
            .child(rerun)
            .child(rerun_failed)
            .child(auto)
            .child(stop)
            .children(profile)
            .child(bar_separator(&theme))
            .child(debug)
            .child(history)
    }

    /// The tree of results with the failure or the console next to it.
    pub(super) fn tests_body(
        &mut self,
        console: AnyElement,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *theme;
        let (summary, icon_name) = self.tests.summary();
        // The line over the tree says how the run went; the buttons of the tree sit under it.
        let header = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(2.))
            .py(px(2.))
            .px(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .h(px(ROW_HEIGHT))
                    .min_w_0()
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "tests-summary-icon".to_owned())
                            .child(icon(icon_name, &theme)),
                    )
                    .child(div().min_w_0().truncate().child(summary)),
            )
            .child(self.tests_toolbar(&theme, cx));
        let history = self.history_open.then(|| {
            let rows = self.test_history.iter().enumerate().map(|(index, run)| {
                let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(run.at);
                let label: SharedString =
                    format!("{}: {} passed, {} failed", run.name, run.passed, run.failed).into();
                let age: SharedString = ui_kit::time::ago_now(at).into();
                let hover = theme.hover;
                div()
                    .id(("test-history-row", index))
                    .debug_selector(move || format!("tests-history-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .h(px(ROW_HEIGHT))
                    .px(px(SPACE_M))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(div().flex_none().text_color(theme.text_muted).child(age))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_history_run(index, cx);
                    }))
            });
            div()
                .flex()
                .flex_col()
                .flex_none()
                .border_b_1()
                .border_color(theme.border)
                .children(rows)
                .into_any_element()
        });
        let rows = self.tests.rows();
        let empty = rows.is_empty();
        let hint: Option<SharedString> = if !empty {
            None
        } else if self.tests.finished {
            let reason = self
                .no_tests_reason()
                .unwrap_or_else(|| "No tests ran, see the console".to_owned());
            Some(reason.into())
        } else {
            Some("Starting the tests".into())
        };
        let left = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(TREE_WIDTH))
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .child(header)
            .children(history)
            .children(hint.map(|hint| {
                div()
                    .px(px(12.))
                    .text_color(theme.text_secondary)
                    .child(hint)
            }))
            .child(
                scrollable(
                    "test-tree",
                    &self.tests.scroll,
                    div().size_full().child(
                        uniform_list(
                            "test-tree",
                            rows.len(),
                            cx.processor(move |this, range: Range<usize>, _, cx| {
                                let rows = this.tests.rows();
                                let rows = range.filter_map(|index| rows.get(index));
                                rows.map(|row| this.test_row(row, &theme, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.tests.scroll)
                        .px(px(4.))
                        .size_full(),
                    ),
                    &theme,
                    window,
                    cx,
                )
                .flex_1()
                .min_h_0(),
            );
        let right = if self.tests.detail.is_empty() {
            console
        } else {
            scrollable(
                "test-detail",
                &self.tests.detail_scroll,
                div()
                    .size_full()
                    .font_family(MONO_FONT)
                    .text_size(px(CODE_SIZE))
                    .text_color(theme.code)
                    .child(
                        uniform_list(
                            "test-detail",
                            self.tests.detail.len(),
                            cx.processor(move |this, range: Range<usize>, _, cx| {
                                range
                                    .map(|index| this.detail_line(index, &theme, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.tests.detail_scroll)
                        .size_full(),
                    ),
                &theme,
                window,
                cx,
            )
            .size_full()
            .into_any_element()
        };
        div()
            .flex()
            .size_full()
            .child(left)
            .child(div().flex_1().min_w_0().h_full().child(right))
            .into_any_element()
    }

    fn test_row(&self, row: &Row, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        // Every row has its time at the right edge, the suites and the run too.
        let hint = (row.duration_ms > 0).then(|| duration_text(row.duration_ms));
        let id = row.id.clone();
        let shown = TreeRow {
            id: SharedString::from(row.id.clone()).into(),
            depth: row.depth,
            label: row.name.clone().into(),
            hint: hint.map(Into::into),
            icon: state_icon(&row.state, self.tests.finished),
            expandable: row.open.is_some(),
            open: row.open == Some(true),
            selected: self.tests.selected.as_deref() == Some(row.id.as_str()),
        };
        let row_id = id.clone();
        let menu_id = id.clone();
        tree_row_hint_at_end(shown, theme)
            .debug_selector(move || format!("test-row-{row_id}"))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // The first click of a double click selects the row, the second opens it.
                if event.click_count() >= 2 {
                    this.open_test_row(&id, window, cx);
                } else {
                    this.click_test(&id, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.test_row_menu(&menu_id, event.position, cx)
                }),
            )
    }

    fn detail_line(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let frame = &self.tests.detail[index];
        // A frame of the project opens its line; a frame of a library is a link only when the
        // language can open its source, and plain text otherwise.
        let linked = frame.at.is_some()
            || (console_links::frame_site(&frame.text).is_some() && library_frames_open(cx));
        let line = div()
            .id(("test-frame", index))
            .debug_selector(move || format!("test-frame-{index}"))
            .h(px(CODE_LINE_HEIGHT))
            .px(px(LINE_PAD))
            .whitespace_nowrap()
            .child(frame.text.clone());
        if linked {
            line.text_color(theme.link)
                .cursor_pointer()
                .hover(|style| style.underline())
                .on_click(
                    cx.listener(move |this, _, window, cx| this.open_frame(index, window, cx)),
                )
        } else if index == 0 {
            line.text_color(theme.text)
        } else {
            line
        }
    }
}

pub(super) fn title_of(request: &TestRequest) -> String {
    let short = |suite: &str| super::class_display(suite.rsplit('.').next().unwrap_or(suite));
    match (&request.suite, &request.case) {
        _ if !request.cases.is_empty() => "Tests: failed".to_owned(),
        (Some(suite), Some(case)) => format!("Tests: {}.{case}", short(suite)),
        (Some(suite), None) => format!("Tests: {}", short(suite)),
        _ => "Tests".to_owned(),
    }
}

/// The request with the module of its tests, when it names none, so that the build tool runs
/// that module alone. The lookup reads the folders of the project, so the worker that plans
/// the run calls it; the request the window keeps stays as the window started it.
pub(super) fn request_in_module(
    provider: &dyn TestProvider,
    model: &ProjectModel,
    mut request: TestRequest,
) -> TestRequest {
    if request.module.is_none() {
        request.module = provider.request_module(model, &request);
    }
    request
}

/// A button of the bar of the test window: its icon, and its name for the tooltip. A toggle
/// that is on keeps the selection colour.
fn bar_button(
    id: &'static str,
    label: &'static str,
    icon_name: &'static str,
    on: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let selected = theme.selection_inactive;
    button_frame(id, label, None, theme)
        .flex_none()
        .debug_selector(move || id.to_owned())
        .when(on, |this| this.bg(selected))
        .child(icon(icon_name, theme))
}

/// The line between the groups of the bar of the test window.
fn bar_separator(theme: &Theme) -> Div {
    div()
        .flex_none()
        .w(px(STRIPE_WIDTH - SPACE_S))
        .h(px(1.))
        .bg(theme.border)
}

/// The line between the groups of the buttons over the tree.
fn toolbar_separator(theme: &Theme) -> Div {
    div().flex_none().w(px(1.)).h(px(16.)).bg(theme.border)
}

/// The icons of the buttons of the test window, the bar and the buttons over the tree, one
/// per button.
#[cfg(test)]
const BAR_ICONS: [&str; 15] = [
    BAR_ICON_RERUN,
    BAR_ICON_RERUN_FAILED,
    BAR_ICON_AUTO,
    BAR_ICON_STOP,
    BAR_ICON_PASSED,
    BAR_ICON_IGNORED,
    BAR_ICON_SORT_NAME,
    BAR_ICON_SORT_DURATION,
    BAR_ICON_EXPAND,
    BAR_ICON_COLLAPSE,
    BAR_ICON_PREVIOUS,
    BAR_ICON_NEXT,
    BAR_ICON_HISTORY,
    BAR_ICON_DEBUG,
    BAR_ICON_PROFILER,
];

#[cfg(test)]
mod checks {
    use std::path::PathBuf;

    use runner::{TestEvent, TestKind, TestNode, TestOutcome, TestRequest};

    use super::{
        BAR_ICONS, RESULTS_ROOT, TestOrder, TestView, duration_text, frame_target, title_of,
    };

    fn files() -> Vec<PathBuf> {
        vec![
            PathBuf::from("C:/p/src/main/code/demo/owner/Owner.code"),
            PathBuf::from("C:/p/src/test/code/demo/owner/OwnerTests.code"),
        ]
    }

    #[test]
    fn a_frame_points_to_the_file_of_its_package() {
        let line = "\tat demo.owner.OwnerTests$Nested.find(OwnerTests.code:42)";

        let target = frame_target(line, &files()).unwrap();

        assert_eq!(target.1, 42);
        assert!(target.0.ends_with("test/code/demo/owner/OwnerTests.code"));
    }

    #[test]
    fn frames_outside_the_project_point_nowhere() {
        let list = files();
        assert_eq!(
            frame_target("at code.base/code.util.List.get(List.code:5)", &list),
            None
        );
        assert_eq!(
            frame_target("at demo.owner.Owner.name(Owner.code)", &list),
            None
        );
        assert_eq!(frame_target("Caused by: boom", &list), None);
        assert_eq!(
            frame_target("at other.Owner.name(Owner.code:3)", &list),
            None
        );
    }

    #[test]
    fn durations_read_short() {
        assert_eq!(duration_text(12), "12 ms");
        assert_eq!(duration_text(1500), "1.5 s");
    }

    fn node(id: &str, parent: Option<&str>, name: &str, case: Option<&str>) -> TestNode {
        TestNode {
            id: id.into(),
            parent: parent.map(Into::into),
            name: name.into(),
            kind: if case.is_some() {
                TestKind::Case
            } else {
                TestKind::Suite
            },
            suite: (id != "e").then(|| "demo.VetTests".into()),
            case: case.map(Into::into),
        }
    }

    fn finished(id: &str, outcome: TestOutcome) -> TestEvent {
        TestEvent::Finished {
            id: id.into(),
            outcome,
            message: Some("expected: <1> but was: <2>".into()),
            error_type: None,
            trace: Some(
                "AssertionFailedError: expected
	at demo.VetTests.b(VetTests.code:9)
	at code.base/code.lang.Thread.run(Thread.code:1)"
                    .into(),
            ),
            duration_ms: 3,
        }
    }

    fn view_with_results() -> TestView {
        let mut view = TestView::new();
        let events = [
            TestEvent::Started(node("e", None, "Engine", None)),
            TestEvent::Started(node("e/c", Some("e"), "VetTests", None)),
            TestEvent::Started(node("e/c/a", Some("e/c"), "a()", Some("a"))),
            finished("e/c/a", TestOutcome::Passed),
            TestEvent::Started(node("e/c/b", Some("e/c"), "b()", Some("b"))),
            finished("e/c/b", TestOutcome::Failed),
        ];
        for event in &events {
            view.tree.apply(event);
        }
        view
    }

    #[test]
    fn the_tree_lists_containers_before_their_tests() {
        let view = view_with_results();

        let names: Vec<_> = view
            .rows()
            .iter()
            .map(|row| (row.depth, row.name.clone()))
            .collect();

        assert_eq!(
            names,
            [
                (0, "Test Results".into()),
                (1, "VetTests".into()),
                (2, "a()".into()),
                (2, "b()".into())
            ]
        );
    }

    #[test]
    fn hiding_the_passed_keeps_a_suite_with_its_failure() {
        let mut view = view_with_results();
        view.show_passed = false;

        let names: Vec<_> = view.rows().into_iter().map(|row| row.name).collect();

        assert_eq!(names, ["Test Results", "VetTests", "b()"]);
    }

    #[test]
    fn the_root_row_of_the_run_carries_the_time_of_the_engine() {
        let mut view = view_with_results();
        view.tree.apply(&TestEvent::Finished {
            id: "e".into(),
            outcome: TestOutcome::Failed,
            message: None,
            error_type: None,
            trace: None,
            duration_ms: 42,
        });

        let rows = view.rows();

        assert_eq!(rows[0].id, RESULTS_ROOT);
        assert_eq!(rows[0].name, "Test Results");
        assert_eq!(rows[0].duration_ms, 42);
        assert_eq!(
            rows[1].duration_ms, 0,
            "the suite has not ended in this run"
        );
    }

    #[test]
    fn the_tree_sorts_by_name_and_by_the_slowest_test() {
        let mut view = TestView::new();
        view.tree
            .apply(&TestEvent::Started(node("e", None, "Engine", None)));
        view.tree.apply(&TestEvent::Started(node(
            "e/c",
            Some("e"),
            "VetTests",
            None,
        )));
        for (case, duration) in [("a", 5), ("b", 9)] {
            let id = format!("e/c/{case}");
            view.tree.apply(&TestEvent::Started(node(
                &id,
                Some("e/c"),
                &format!("{case}()"),
                Some(case),
            )));
            view.tree.apply(&TestEvent::Finished {
                id,
                outcome: TestOutcome::Passed,
                message: None,
                error_type: None,
                trace: None,
                duration_ms: duration,
            });
        }
        let names = |view: &TestView| -> Vec<String> {
            view.rows().into_iter().map(|row| row.name).collect()
        };

        view.order = TestOrder::Duration;
        assert_eq!(names(&view), ["Test Results", "VetTests", "b()", "a()"]);

        view.order = TestOrder::Name;
        assert_eq!(names(&view), ["Test Results", "VetTests", "a()", "b()"]);

        view.order = TestOrder::Reported;
        assert_eq!(names(&view), ["Test Results", "VetTests", "a()", "b()"]);
    }

    #[test]
    fn collapse_all_closes_the_suites_and_expand_all_opens_them() {
        let mut view = view_with_results();

        view.collapse_all();
        assert_eq!(view.rows().len(), 2);

        view.expand_all();
        assert_eq!(view.rows().len(), 4);
    }

    #[test]
    fn the_failures_are_reached_in_both_directions() {
        let mut view = view_with_results();
        let files: Vec<PathBuf> = Vec::new();

        view.select_failed(true, &files);
        assert_eq!(view.selected.as_deref(), Some("e/c/b"));

        view.select_failed(true, &files);
        assert_eq!(
            view.selected.as_deref(),
            Some("e/c/b"),
            "no failure after it"
        );

        view.select_failed(false, &files);
        assert_eq!(
            view.selected.as_deref(),
            Some("e/c/b"),
            "no failure before it"
        );
    }

    #[test]
    fn the_line_over_the_tree_says_how_the_run_went() {
        let mut view = view_with_results();
        view.finished = true;

        let (text, icon) = view.summary();

        assert_eq!(text, "Tests failed: 1, passed: 1 of 2 tests");
        assert_eq!(icon, "status/error");
    }

    #[test]
    fn a_test_a_failed_assumption_aborted_is_ignored_not_failed() {
        let mut view = TestView::new();
        let events = [
            TestEvent::Started(node("e", None, "Engine", None)),
            TestEvent::Started(node("e/c", Some("e"), "UtilTest", None)),
            TestEvent::Started(node("e/c/a", Some("e/c"), "a()", Some("a"))),
            finished("e/c/a", TestOutcome::Passed),
            TestEvent::Started(node("e/c/b", Some("e/c"), "b()", Some("b"))),
            finished("e/c/b", TestOutcome::Aborted),
        ];
        for event in &events {
            view.tree.apply(event);
        }
        view.finished = true;

        let (text, icon) = view.summary();

        assert_eq!(text, "Tests passed: 1, ignored: 1 of 2 tests");
        assert_eq!(icon, "status/success");
    }

    #[test]
    fn a_nested_class_is_named_with_dots_and_runs_with_the_binary_name() {
        let request = TestRequest {
            suite: Some("demo.PetControllerTests$ProcessCreationFormHasErrors".into()),
            case: Some("works".into()),
            ..TestRequest::default()
        };

        assert_eq!(
            title_of(&request),
            "Tests: PetControllerTests.ProcessCreationFormHasErrors.works",
            "the title joins the classes with a dot, as IDEA writes them"
        );
        assert_eq!(
            request.suite.as_deref(),
            Some("demo.PetControllerTests$ProcessCreationFormHasErrors"),
            "the request keeps the binary name for the build tool"
        );
        let class = TestRequest {
            case: None,
            ..request
        };
        assert_eq!(
            title_of(&class),
            "Tests: PetControllerTests.ProcessCreationFormHasErrors"
        );
    }

    #[test]
    fn the_bar_has_an_icon_of_its_own_for_every_button() {
        let unique: std::collections::HashSet<&str> = BAR_ICONS.iter().copied().collect();

        assert_eq!(unique.len(), BAR_ICONS.len(), "{BAR_ICONS:?}");
    }

    #[test]
    fn the_summary_writes_the_time_in_seconds_and_milliseconds() {
        assert_eq!(super::summary_duration(1234), "1 sec 234 ms");
        assert_eq!(super::summary_duration(12), "12 ms");
    }

    #[test]
    fn a_collapsed_container_hides_its_children() {
        let mut view = view_with_results();
        view.collapsed.insert("e/c".into());

        let rows = view.rows();

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].open, Some(false));
    }

    #[test]
    fn failed_tests_are_named_for_a_rerun() {
        let view = view_with_results();

        assert_eq!(
            view.failed_cases(),
            [("demo.VetTests".to_owned(), "b".to_owned())]
        );
    }

    #[test]
    fn the_failure_shows_the_message_and_links_the_frames_of_the_project() {
        let mut view = view_with_results();
        let files = [PathBuf::from("C:/p/src/test/code/demo/VetTests.code")];

        view.select("e/c/b", &files);

        let text = view.detail_text();
        assert_eq!(text[0], "b()");
        assert_eq!(text[1], "expected: <1> but was: <2>");
        let linked: Vec<_> = view
            .detail
            .iter()
            .filter(|frame| frame.at.is_some())
            .collect();
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].at.as_ref().unwrap().1, 9);
    }
}
