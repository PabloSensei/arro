//! One debugging session: a connection to a debug adapter and the model the window reads.
//!
//! The session task owns the connection. The window sends [`Command`]s and receives
//! [`Snapshot`]s, so a slow adapter never holds a frame.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::client::{Client, Event};
use crate::model::{
    Breakpoint, BreakpointKind, BreakpointSpec, Capabilities, Command, ConsoleLine,
    DataBreakpointSpec, DebugState, Evaluation, ExceptionFilter, Frame, FunctionBreakpointSpec,
    IdentityAnswer, OutputLine, Scope, Snapshot, StepTarget, Thread, TypeRenderer, ValueShape,
    Variable, VariableError, VariableHint, WatchValue, boxed_shape, children_expression, line_of,
    object_expression, source_path,
};

/// How many answers to identity questions a snapshot keeps. The window asks for the
/// objects it shows at a stop, so the list only has to outlive a few polls.
const MAX_IDENTITIES: usize = 512;
/// How long a session waits for the adapter's `initialized` event after it asked to attach.
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long a stop of a session that still starts waits for the adapter to answer it.
const STOP_LIMIT: Duration = Duration::from_secs(2);

/// What starts a session. `attach_port` is the port the debuggee listens on.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    /// The address of the adapter itself, `host:port`.
    pub address: String,
    pub adapter_id: String,
    /// `projectName` and similar adapter fields, passed through on attach.
    pub project: Option<String>,
    /// The host of the debuggee, `127.0.0.1` when the caller did not say.
    pub attach_host: Option<String>,
    pub attach_port: Option<u16>,
    /// The process id of the debuggee, when the caller knows it.
    pub process_id: Option<u32>,
    /// Names the debuggee in the console and in the process list of the adapter.
    pub name: String,
    pub breakpoints: Vec<BreakpointSpec>,
    /// Method breakpoints, sent before the adapter resumes the program.
    pub function_breakpoints: Vec<FunctionBreakpointSpec>,
    /// Field watchpoints, sent before the adapter resumes the program.
    pub data_breakpoints: Vec<DataBreakpointSpec>,
    /// Filters of the adapter the session starts with.
    pub exception_filters: Vec<String>,
    pub watch: Vec<String>,
    /// The types the language keeps a value in an object, with the shape of that value:
    /// the adapter details such a value in its children, and the row of the variable
    /// shows the text of the value itself.
    pub boxed_values: Vec<(String, ValueShape)>,
}

/// Reads and runs events until the session ends. The channel closes then.
pub async fn run(
    launch: Launch,
    commands: UnboundedReceiver<Command>,
    snapshots: Sender<Arc<Snapshot>>,
) -> Result<(), crate::client::Error> {
    run_with_output(launch, commands, None, snapshots).await
}

/// Like [`run`], with the streams of the debuggee that its process gave to the caller.
///
/// An error ends the session: the last snapshot then has the state `Terminated` and the
/// error as its last console line, so the window never waits for a session that is gone.
pub async fn run_with_output(
    launch: Launch,
    mut commands: UnboundedReceiver<Command>,
    output: Option<UnboundedReceiver<OutputLine>>,
    snapshots: Sender<Arc<Snapshot>>,
) -> Result<(), crate::client::Error> {
    let (client, mut events) = match Client::connect(&launch.address).await {
        Ok(connected) => connected,
        Err(error) => {
            let _ = snapshots.send(Arc::new(Snapshot {
                state: DebugState::Terminated,
                console: vec![ConsoleLine::new(error.to_string(), true)],
                process_id: launch.process_id,
                ..Snapshot::default()
            }));
            return Err(error);
        }
    };
    let mut session = Session {
        client,
        state: Snapshot {
            state: DebugState::Starting,
            process_id: launch.process_id,
            watch: launch
                .watch
                .iter()
                .map(|expression| WatchValue {
                    expression: expression.clone(),
                    ..WatchValue::default()
                })
                .collect(),
            ..Snapshot::default()
        },
        watch: launch.watch.clone(),
        breakpoints: BTreeMap::new(),
        function_breakpoints: launch.function_breakpoints.clone(),
        data_breakpoints: launch.data_breakpoints.clone(),
        muted: false,
        step_over: None,
        step_pending: false,
        step_cancelled: false,
        inline_watch: Vec::new(),
        renderers: Vec::new(),
        rendered_children: HashMap::new(),
        subtype_cache: HashMap::new(),
        exception_filters: launch.exception_filters.iter().cloned().collect(),
        project: launch.project.clone(),
        attach_host: launch.attach_host.clone(),
        attach_port: launch.attach_port,
        owns_process: launch.process_id.is_some(),
        name: launch.name.clone(),
        adapter_id: launch.adapter_id.clone(),
        boxed_values: launch.boxed_values.clone(),
        output,
        publish: snapshots,
    };
    for spec in launch.breakpoints {
        if spec.line > 0 {
            session
                .breakpoints
                .entry(spec.file.clone())
                .or_default()
                .insert(spec.line, spec);
        }
    }
    session.publish();
    let result = session.run(&mut events, &mut commands).await;
    if let Err(error) = &result {
        session.fail(error);
    }
    result
}

/// Waits for the next line of the debuggee, forever when there is no stream.
async fn output_line(output: &mut Option<UnboundedReceiver<OutputLine>>) -> Option<OutputLine> {
    match output {
        Some(output) => output.recv().await,
        None => std::future::pending().await,
    }
}

/// A step over of the window that runs to the lines of the frames it may return to as
/// breakpoints of the session. A step request of the adapter would run the whole program
/// interpreted.
struct StepOver {
    /// The lines of each file of the frames the step may return to.
    lines: BTreeMap<PathBuf, BTreeSet<u32>>,
    /// The thread of the stop the step started at; a stop of another thread is not it.
    thread: Option<i64>,
    /// The depth of the stack of that thread when the step started, `None` when the
    /// adapter did not tell it. A stop of that thread in a deeper frame is the method
    /// called again, not the end of the step.
    depth: Option<usize>,
}

impl StepOver {
    /// Whether `frame` is the place of one of the lines of the step.
    fn covers(&self, frame: &Frame) -> bool {
        self.lines.iter().any(|(file, lines)| {
            frame.source.as_deref() == Some(file.as_path()) && lines.contains(&frame.line)
        })
    }

    /// Whether a stack of `depth` frames is deeper than the one the step started in.
    fn deeper_than_start(&self, depth: Option<usize>) -> bool {
        matches!((depth, self.depth), (Some(now), Some(start)) if now > start)
    }
}

struct Session {
    client: Client,
    state: Snapshot,
    watch: Vec<String>,
    /// Settings per file and line, as the window set them.
    breakpoints: BTreeMap<PathBuf, BTreeMap<u32, BreakpointSpec>>,
    /// Method breakpoints, as the window set them.
    function_breakpoints: Vec<FunctionBreakpointSpec>,
    /// Field watchpoints, as the window set them.
    data_breakpoints: Vec<DataBreakpointSpec>,
    /// The window muted the breakpoints: the settings stay, the adapter hears none.
    muted: bool,
    /// A step over that waits for one of its lines as a breakpoint.
    step_over: Option<StepOver>,
    /// A step request of the adapter is on its way.
    step_pending: bool,
    /// The window resumed while a step was on its way: its stop is not a stop for the
    /// user, and the program continues.
    step_cancelled: bool,
    /// Inline watch expressions, as the window set them.
    inline_watch: Vec<String>,
    /// How values of some types are shown.
    renderers: Vec<TypeRenderer>,
    /// The types the language boxes a value in, with the shape of the value in the box.
    boxed_values: Vec<(String, ValueShape)>,
    /// The expression that gives the children of a value whose children the renderer
    /// replaces, by the handle of the value.
    rendered_children: HashMap<i64, String>,
    /// Whether a type is of a renderer type or of a subtype, by the pair of the two.
    subtype_cache: HashMap<(String, String), bool>,
    exception_filters: BTreeSet<String>,
    project: Option<String>,
    attach_host: Option<String>,
    attach_port: Option<u16>,
    /// The program of this session was started by this process, so the session may end
    /// it. An attached program belongs to somebody else and stays.
    owns_process: bool,
    name: String,
    adapter_id: String,
    /// Lines of the debuggee that the adapter does not report.
    output: Option<UnboundedReceiver<OutputLine>>,
    publish: Sender<Arc<Snapshot>>,
}

impl Session {
    fn publish(&self) {
        let _ = self.publish.send(Arc::new(self.state.clone()));
    }

    fn finish(&mut self) {
        self.state.state = DebugState::Terminated;
        self.publish();
    }

    /// The session ends with an error: the reason goes to the console, then the end.
    fn fail(&mut self, error: &crate::client::Error) {
        self.console(error.to_string(), true);
        self.finish();
    }

    /// Starts the session, then runs it until it ends.
    async fn run(
        &mut self,
        events: &mut UnboundedReceiver<Event>,
        commands: &mut UnboundedReceiver<Command>,
    ) -> Result<(), crate::client::Error> {
        let mut deferred = Vec::new();
        if !self.start(events, commands, &mut deferred).await? {
            return Ok(());
        }
        // The commands that came while the session started run now, in their order.
        for command in deferred {
            if self.command(command).await? {
                return Ok(());
            }
        }
        loop {
            let stepped = tokio::select! {
                event = events.recv() => {
                    let Some(event) = event else {
                        self.finish();
                        return Ok(());
                    };
                    self.event(event).await?
                }
                command = commands.recv() => {
                    let Some(command) = command else {
                        self.disconnect().await;
                        return Ok(());
                    };
                    self.command(command).await?
                }
                line = output_line(&mut self.output) => {
                    match line {
                        Some(line) => {
                            self.console(line.text, line.error);
                            self.publish();
                        }
                        None => self.output = None,
                    }
                    false
                }
            };
            if stepped {
                return Ok(());
            }
        }
    }

    /// Sends `initialize` and `attach`, then waits for the adapter's `initialized` event
    /// with a limit. A stop meanwhile ends the session, and the other commands wait in
    /// `deferred`. Returns `false` when the session ended before it started.
    async fn start(
        &mut self,
        events: &mut UnboundedReceiver<Event>,
        commands: &mut UnboundedReceiver<Command>,
        deferred: &mut Vec<Command>,
    ) -> Result<bool, crate::client::Error> {
        let arguments = json!({
            "clientID": "arro",
            "clientName": "Arro",
            "adapterID": self.adapter_id,
            "locale": "en-US",
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "pathFormat": "path",
            "supportsVariableType": true,
            "supportsVariablePaging": false,
            "supportsRunInTerminalRequest": false,
            "supportsMemoryReferences": false,
            "supportsProgressReporting": false,
        });
        let capabilities = self.client.request("initialize", arguments).await?;
        self.state.capabilities = capabilities_of(&capabilities);
        self.state.exception_filters = filters_of(&capabilities);
        let mut arguments = json!({"name": self.name});
        if let Some(port) = self.attach_port {
            arguments["hostName"] = json!(
                self.attach_host
                    .as_deref()
                    .filter(|host| !host.is_empty())
                    .unwrap_or("127.0.0.1")
            );
            arguments["port"] = json!(port);
        }
        if let Some(project) = &self.project {
            arguments["projectName"] = json!(project);
        }
        // Some adapters answer `attach` only after the configuration, so the wait does not
        // hold for the answer: `initialized` decides. A refusal that comes first ends the
        // session at once; an answer that never comes is no reason to stop.
        let client = self.client.clone();
        let mut attach = std::pin::pin!(async move {
            match client.request("attach", arguments).await {
                Err(crate::client::Error::TimedOut) => Ok(()),
                answer => answer.map(drop),
            }
        });
        let mut attached = false;
        let limit = tokio::time::sleep(START_LIMIT);
        tokio::pin!(limit);
        // The adapter sends `initialized` only after it knows what to attach to. The branches
        // are polled in this order (`biased`): `attach` first, so its request is sent before an
        // `initialized` that is already queued can end the wait; then the stop and the limit,
        // which a chatty adapter must not starve; the events and the output come last.
        loop {
            tokio::select! {
                biased;
                answer = &mut attach, if !attached => {
                    attached = true;
                    answer?;
                }
                command = commands.recv() => match command {
                    Some(Command::Disconnect) | None => {
                        self.stop_starting().await;
                        return Ok(false);
                    }
                    Some(command) => deferred.push(command),
                },
                () = &mut limit => return Err(crate::client::Error::TimedOut),
                event = events.recv() => match event {
                    Some(Event::Initialized) => break,
                    Some(Event::Terminated) => {
                        self.finish();
                        return Ok(false);
                    }
                    Some(Event::Closed) | None => return Err(crate::client::Error::Closed),
                    Some(event) => self.collect(event),
                },
                line = output_line(&mut self.output) => {
                    match line {
                        Some(line) => {
                            self.console(line.text, line.error);
                            self.publish();
                        }
                        None => self.output = None,
                    }
                }
            }
        }
        self.send_exception_filters().await;
        self.send_all_breakpoints().await;
        let _ = self.client.request("configurationDone", json!({})).await;
        self.state.state = DebugState::Running;
        self.console("Attached".to_owned(), false);
        self.publish();
        Ok(true)
    }

    /// A stop while the session starts. The adapter hears the disconnect for a short time
    /// only, since it may be the reason for the stop. The caller ends the debuggee when the
    /// session returns: it owns the process.
    async fn stop_starting(&mut self) {
        let arguments = json!({"terminateDebuggee": self.owns_process});
        let _ = self
            .client
            .request_with_timeout("disconnect", arguments, STOP_LIMIT)
            .await;
        self.finish();
    }

    /// Sends the breakpoints of one file and records what the adapter made of them.
    async fn send_breakpoints(&mut self, file: &Path) {
        let mut settings: Vec<BreakpointSpec> = if self.muted {
            Vec::new()
        } else {
            self.breakpoints
                .get(file)
                .map(|lines| {
                    lines
                        .values()
                        .filter(|spec| spec.enabled && spec.line > 0)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        };
        // A step over runs to its lines as breakpoints. They stay out of the settings of
        // the window and out of its snapshot, and go away with the step.
        let step_lines: BTreeSet<u32> = self
            .step_over
            .as_ref()
            .and_then(|step| step.lines.get(file))
            .cloned()
            .unwrap_or_default();
        for line in &step_lines {
            if !settings.iter().any(|spec| spec.line == *line) {
                settings.push(BreakpointSpec {
                    file: file.to_path_buf(),
                    line: *line,
                    enabled: true,
                    ..BreakpointSpec::default()
                });
            }
        }
        let requested = settings
            .iter()
            .map(|spec| {
                let mut entry = json!({"line": spec.line});
                if let Some(condition) = spec.condition.as_deref().filter(|text| !text.is_empty()) {
                    entry["condition"] = json!(condition);
                }
                if let Some(hit) = spec
                    .hit_condition
                    .as_deref()
                    .filter(|text| !text.is_empty())
                {
                    entry["hitCondition"] = json!(hit);
                }
                if let Some(message) = spec.log_message.as_deref().filter(|text| !text.is_empty()) {
                    entry["logMessage"] = json!(message);
                }
                entry
            })
            .collect::<Vec<_>>();
        let lines: Vec<u32> = settings.iter().map(|spec| spec.line).collect();
        let user_lines: BTreeSet<u32> = self
            .breakpoints
            .get(file)
            .map(|lines| {
                lines
                    .values()
                    .filter(|spec| spec.enabled && spec.line > 0)
                    .map(|spec| spec.line)
                    .collect()
            })
            .unwrap_or_default();
        // A step line the user also marked keeps the breakpoint of the user, unless the
        // window muted the breakpoints.
        let muted = self.muted;
        let temporary =
            move |line: u32| step_lines.contains(&line) && (muted || !user_lines.contains(&line));
        let arguments = json!({
            "source": {"path": file.to_string_lossy()},
            "breakpoints": requested,
            "lines": lines,
            "sourceModified": false,
        });
        let answer = self.client.request("setBreakpoints", arguments).await;
        self.state
            .breakpoints
            .retain(|breakpoint| breakpoint.file != file);
        match answer {
            Ok(body) => {
                let listed = body
                    .get("breakpoints")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for (index, item) in listed.iter().enumerate() {
                    let requested_line = lines.get(index).copied().unwrap_or(0);
                    if temporary(requested_line) {
                        continue;
                    }
                    let line = line_of(item);
                    let line = if line == 0 { requested_line } else { line };
                    let message = breakpoint_message(item);
                    if let Some(message) = &message {
                        self.console(format!("{}:{line}: {message}", file.display()), true);
                    }
                    self.state.breakpoints.push(Breakpoint {
                        file: file.to_path_buf(),
                        line,
                        kind: BreakpointKind::Line,
                        id: item.get("id").and_then(Value::as_i64),
                        verified: item
                            .get("verified")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        message,
                    });
                }
                // An adapter that answers with nothing still has the breakpoints set.
                if listed.is_empty() {
                    for line in lines {
                        if temporary(line) {
                            continue;
                        }
                        self.state.breakpoints.push(Breakpoint {
                            file: file.to_path_buf(),
                            line,
                            kind: BreakpointKind::Line,
                            id: None,
                            verified: true,
                            message: None,
                        });
                    }
                }
            }
            Err(error) => {
                let message = format!("{}: {error}", file.display());
                self.console(message, true);
                for line in lines {
                    if temporary(line) {
                        continue;
                    }
                    self.state.breakpoints.push(Breakpoint {
                        file: file.to_path_buf(),
                        line,
                        kind: BreakpointKind::Line,
                        id: None,
                        verified: false,
                        message: Some("not accepted".into()),
                    });
                }
            }
        }
    }

    async fn send_all_breakpoints(&mut self) {
        let mut files: BTreeSet<PathBuf> = self.breakpoints.keys().cloned().collect();
        if let Some(step) = &self.step_over {
            files.extend(step.lines.keys().cloned());
        }
        for file in files {
            self.send_breakpoints(&file).await;
        }
        self.send_function_breakpoints().await;
        self.send_data_breakpoints().await;
    }

    /// Sends every enabled method breakpoint and keeps what the adapter made of them.
    async fn send_function_breakpoints(&mut self) {
        if self.muted {
            // A muted session keeps its settings and tells the adapter nothing.
            if self.state.capabilities.function_breakpoints {
                let _ = self
                    .client
                    .request("setFunctionBreakpoints", json!({"breakpoints": []}))
                    .await;
            }
            return;
        }
        let requested: Vec<Value> = self
            .function_breakpoints
            .iter()
            .filter(|spec| spec.enabled && !spec.name.trim().is_empty())
            .map(|spec| {
                let mut entry = json!({"name": spec.name});
                if let Some(condition) = spec.condition.as_deref().filter(|text| !text.is_empty()) {
                    entry["condition"] = json!(condition);
                }
                if let Some(hit) = spec
                    .hit_condition
                    .as_deref()
                    .filter(|text| !text.is_empty())
                {
                    entry["hitCondition"] = json!(hit);
                }
                entry
            })
            .collect();
        if !self.state.capabilities.function_breakpoints {
            if !requested.is_empty() {
                self.console(
                    "method breakpoints: the adapter does not support them".to_owned(),
                    true,
                );
            }
            return;
        }
        let answer = self
            .client
            .request("setFunctionBreakpoints", json!({"breakpoints": requested}))
            .await;
        self.state.function_breakpoints.clear();
        match answer {
            Ok(body) => {
                self.state.function_breakpoints =
                    breakpoint_answers(&body, BreakpointKind::Function)
            }
            Err(error) => self.console(format!("method breakpoints: {error}"), true),
        }
    }

    /// Sends every enabled field watchpoint and keeps what the adapter made of them.
    async fn send_data_breakpoints(&mut self) {
        if self.muted {
            // A muted session keeps its settings and tells the adapter nothing.
            if self.state.capabilities.data_breakpoints {
                let _ = self
                    .client
                    .request("setDataBreakpoints", json!({"breakpoints": []}))
                    .await;
            }
            return;
        }
        let requested: Vec<Value> = self
            .data_breakpoints
            .iter()
            .filter(|spec| spec.enabled && !spec.data_id.trim().is_empty())
            .map(|spec| {
                let mut entry = json!({
                    "dataId": spec.data_id,
                    "accessType": spec.access_type.as_dap(),
                });
                if let Some(condition) = spec.condition.as_deref().filter(|text| !text.is_empty()) {
                    entry["condition"] = json!(condition);
                }
                if let Some(hit) = spec
                    .hit_condition
                    .as_deref()
                    .filter(|text| !text.is_empty())
                {
                    entry["hitCondition"] = json!(hit);
                }
                entry
            })
            .collect();
        if !self.state.capabilities.data_breakpoints {
            if !requested.is_empty() {
                self.console(
                    "field watchpoints: the adapter does not support them".to_owned(),
                    true,
                );
            }
            return;
        }
        let answer = self
            .client
            .request("setDataBreakpoints", json!({"breakpoints": requested}))
            .await;
        self.state.data_breakpoints.clear();
        match answer {
            Ok(body) => {
                self.state.data_breakpoints = breakpoint_answers(&body, BreakpointKind::Data)
            }
            Err(error) => self.console(format!("field watchpoints: {error}"), true),
        }
    }

    async fn send_exception_filters(&mut self) {
        let filters: Vec<String> = self.exception_filters.iter().cloned().collect();
        let arguments = json!({ "filters": filters });
        if let Err(error) = self
            .client
            .request("setExceptionBreakpoints", arguments)
            .await
        {
            self.console(format!("exception breakpoints: {error}"), true);
        }
    }

    /// Collects an event that arrived before the launch finished.
    fn collect(&mut self, event: Event) {
        if let Event::Output { category, text } = event {
            let error = category == "stderr";
            self.console(text, error);
        }
    }

    fn console(&mut self, text: String, error: bool) {
        for line in text.lines() {
            if !line.is_empty() {
                self.state
                    .console
                    .push(ConsoleLine::new(line.to_owned(), error));
            }
        }
        // The console is a view of the session, not a log that grows forever.
        const MAX: usize = 5_000;
        let extra = self.state.console.len().saturating_sub(MAX);
        if extra > 0 {
            self.state.console.drain(..extra);
        }
    }

    /// Returns `true` when the session is over.
    async fn event(&mut self, event: Event) -> Result<bool, crate::client::Error> {
        match event {
            Event::Stopped {
                reason,
                thread_id,
                all_threads,
            } => {
                // Resume cancels a step request that the adapter did not cancel: its stop
                // is not a stop of the window, and the program runs on.
                if reason == "step" && self.step_cancelled {
                    self.step_pending = false;
                    self.step_cancelled = false;
                    let arguments =
                        json!({"threadId": thread_id.or(self.state.current_thread).unwrap_or(0)});
                    let _ = self.client.request("continue", arguments).await;
                    self.state.state = DebugState::Running;
                    self.publish();
                    return Ok(false);
                }
                // A stop on a line of the step over can pass the step: a stop of another
                // thread, or of the stepping thread in a deeper frame. The thread goes on and
                // the window sees nothing, so the stop is read before the state changes.
                let thread = thread_id.or(self.state.current_thread);
                let probe = match thread {
                    Some(thread) if self.step_over.is_some() => {
                        Some(self.stack_probe(thread).await)
                    }
                    _ => None,
                };
                if let (Some(thread), Some((top, depth))) = (thread, probe.as_ref())
                    && self.step_over_passes(thread, top.as_ref(), *depth, &reason)
                {
                    self.resume_passed_stop(thread, all_threads).await;
                    return Ok(false);
                }
                // A pause leaves a step request of the adapter in place; every other stop
                // ends it.
                if reason != "pause" {
                    self.step_pending = false;
                    self.step_cancelled = false;
                }
                self.state.state = DebugState::Stopped {
                    reason: reason.clone(),
                };
                self.state.stops += 1;
                self.state.step_targets = None;
                self.state.evaluation = None;
                self.rendered_children.clear();
                self.refresh_threads().await;
                let thread = thread_id.or(self.state.current_thread);
                self.state.current_thread = thread;
                if let Some(thread) = thread {
                    self.stack(thread).await;
                }
                let (top, depth) = match probe.as_ref() {
                    Some((top, depth)) => (top.as_ref(), *depth),
                    None => (None, None),
                };
                let stepped = self.take_step_over_stop(thread, top, depth).await;
                let reason = if stepped {
                    "step".to_owned()
                } else {
                    reason.clone()
                };
                if stepped {
                    self.state.state = DebugState::Stopped {
                        reason: reason.clone(),
                    };
                }
                self.console(format!("Stopped: {reason}"), false);
                self.evaluate_watch().await;
                self.evaluate_inline_watch().await;
            }
            Event::Continued { .. } => {
                self.state.state = DebugState::Running;
                self.clear_stop();
            }
            Event::Thread { .. } => {
                // A debuggee may start thousands of virtual threads. Asking for the whole
                // list on every start event would flood the adapter and the window; the
                // list is read when the session stops.
                if !matches!(self.state.state, DebugState::Stopped { .. }) {
                    return Ok(false);
                }
                self.refresh_threads().await;
            }
            Event::Output { category, text } => {
                let error = category == "stderr";
                self.console(text, error);
            }
            Event::Breakpoint { body, .. } => self.apply_breakpoint_event(&body),
            Event::Exited { code } => {
                let error = code != 0;
                self.state.exit_code = i32::try_from(code).ok();
                self.console(format!("The debuggee exited with code {code}"), error);
            }
            Event::Process {
                name,
                system_process_id,
            } => {
                self.state.process_id = system_process_id.or(self.state.process_id);
                let id = system_process_id.map_or_else(String::new, |id| format!(" ({id})"));
                self.console(format!("{name}{id}"), false);
            }
            Event::Terminated => {
                self.finish();
                return Ok(true);
            }
            Event::Initialized | Event::Other { .. } => {}
            Event::Closed => {
                self.finish();
                return Ok(true);
            }
        }
        self.publish();
        Ok(false)
    }

    /// An adapter may change a breakpoint later, a condition that does not compile for one.
    fn apply_breakpoint_event(&mut self, body: &Value) {
        let Some(item) = body.get("breakpoint") else {
            return;
        };
        let message = breakpoint_message(item);
        let verified = item
            .get("verified")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let id = item.get("id").and_then(Value::as_i64);
        let mut answered = false;
        if let Some(id) = id
            && let Some(breakpoint) = self
                .state
                .breakpoints
                .iter_mut()
                .chain(self.state.function_breakpoints.iter_mut())
                .chain(self.state.data_breakpoints.iter_mut())
                .find(|breakpoint| breakpoint.id == Some(id))
        {
            breakpoint.verified = verified;
            breakpoint.message = message.clone();
            answered = true;
        }
        let file = source_path(item.get("source")).or_else(|| {
            self.state
                .breakpoints
                .first()
                .map(|breakpoint| breakpoint.file.clone())
        });
        let Some(file) = file else {
            return;
        };
        let line = line_of(item);
        if !answered
            && let Some(breakpoint) = self
                .state
                .breakpoints
                .iter_mut()
                .find(|breakpoint| breakpoint.file == file && breakpoint.line == line)
        {
            breakpoint.verified = verified;
            breakpoint.message = message.clone();
        }
        if let Some(message) = message {
            self.console(format!("{}:{line}: {message}", file.display()), true);
        }
    }

    /// Whether the stop of `thread` reached one of the lines of the step over of the
    /// window in the frame the step started in. The step and its breakpoints go away with
    /// this stop, whether it reached them or something else stopped the program first.
    async fn take_step_over_stop(
        &mut self,
        thread: Option<i64>,
        top: Option<&Frame>,
        depth: Option<usize>,
    ) -> bool {
        let Some(step) = &self.step_over else {
            return false;
        };
        let same_thread = step.thread.is_none_or(|own| thread == Some(own));
        let reached = same_thread
            && !step.deeper_than_start(depth)
            && top.is_some_and(|frame| step.covers(frame));
        let files: Vec<PathBuf> = step.lines.keys().cloned().collect();
        self.step_over = None;
        for file in files {
            self.send_breakpoints(&file).await;
        }
        reached
    }

    /// Whether a stop of `thread` passes the step over: a breakpoint stop on a line of the
    /// step, which belongs to another thread or to a deeper frame of the stepping thread.
    fn step_over_passes(
        &self,
        thread: i64,
        top: Option<&Frame>,
        depth: Option<usize>,
        reason: &str,
    ) -> bool {
        let Some(step) = &self.step_over else {
            return false;
        };
        reason == "breakpoint"
            && self.on_step_line(top)
            && (step.thread.is_some_and(|own| own != thread) || step.deeper_than_start(depth))
    }

    /// Whether the top frame of a stop is on a line of the step over, and no breakpoint of
    /// the user is on that line: the stop is the step's own, not one the user asked for.
    fn on_step_line(&self, top: Option<&Frame>) -> bool {
        let (Some(step), Some(frame)) = (&self.step_over, top) else {
            return false;
        };
        step.covers(frame) && !self.user_breakpoint_at(frame)
    }

    /// Whether an enabled breakpoint of the user is set on the line of `frame`. A muted
    /// session has its breakpoints kept but not sent, so none of them stops the program.
    fn user_breakpoint_at(&self, frame: &Frame) -> bool {
        !self.muted
            && frame
                .source
                .as_ref()
                .and_then(|file| self.breakpoints.get(file))
                .and_then(|lines| lines.get(&frame.line))
                .is_some_and(|spec| spec.enabled)
    }

    /// The top frame of `thread` and the depth of its stack. The probe asks for one frame
    /// and takes the total the adapter gives with it; only an adapter that gives no total
    /// makes it count the whole stack. It changes nothing the window reads.
    async fn stack_probe(&self, thread: i64) -> (Option<Frame>, Option<usize>) {
        let Ok(body) = self
            .client
            .request(
                "stackTrace",
                json!({"threadId": thread, "startFrame": 0, "levels": 1}),
            )
            .await
        else {
            return (None, None);
        };
        let top = frames_of(&body).into_iter().next();
        if let Some(total) = total_frames_of(&body) {
            return (top, Some(total));
        }
        let Ok(body) = self
            .client
            .request("stackTrace", json!({"threadId": thread, "startFrame": 0}))
            .await
        else {
            return (top, None);
        };
        (top, Some(frames_of(&body).len()))
    }

    /// Resumes the thread of a stop that passes the step over. The step keeps its lines,
    /// so the stepping thread still stops on them. A stop that stopped every thread
    /// resumes every thread; any other stop resumes its own thread only.
    async fn resume_passed_stop(&self, thread: i64, all_threads: bool) {
        let arguments = if all_threads {
            json!({"threadId": thread})
        } else {
            json!({"threadId": thread, "singleThread": true})
        };
        let _ = self.client.request("continue", arguments).await;
    }

    /// Takes the step over of the window away with its breakpoints.
    async fn clear_step_over(&mut self) {
        if let Some(step) = self.step_over.take() {
            for file in step.lines.keys() {
                self.send_breakpoints(file).await;
            }
        }
    }

    fn clear_stop(&mut self) {
        self.state.frames.clear();
        self.state.scopes.clear();
        self.state.selected_frame = None;
        self.state.variables.clear();
        self.state.step_targets = None;
        self.state.evaluation = None;
        self.rendered_children.clear();
        for watch in &mut self.state.watch {
            watch.value.clear();
            watch.error = None;
        }
        for watch in &mut self.state.inline_watch {
            watch.value.clear();
            watch.error = None;
        }
    }

    /// Returns `true` when the session is over.
    async fn command(&mut self, command: Command) -> Result<bool, crate::client::Error> {
        match command {
            Command::Continue => {
                // Resume cancels the step over of the window and the step request the
                // adapter may still have on its way.
                self.clear_step_over().await;
                if self.step_pending {
                    self.step_cancelled = true;
                }
                let arguments = json!({"threadId": self.thread_or_zero()});
                let _ = self.client.request("continue", arguments).await;
                self.state.state = DebugState::Running;
                self.clear_stop();
            }
            Command::StepOver { groups } => {
                self.clear_step_over().await;
                let mut lines: BTreeMap<PathBuf, BTreeSet<u32>> = BTreeMap::new();
                for (file, wanted) in groups {
                    let found: BTreeSet<u32> =
                        wanted.into_iter().filter(|line| *line > 0).collect();
                    if !found.is_empty() {
                        lines.entry(file).or_default().extend(found);
                    }
                }
                if lines.is_empty() {
                    let arguments = json!({"threadId": self.thread_or_zero()});
                    let _ = self.client.request("next", arguments).await;
                    self.step_pending = true;
                    self.step_cancelled = false;
                } else {
                    let files: Vec<PathBuf> = lines.keys().cloned().collect();
                    // The depth the step starts in is read the way every stop reads it.
                    let depth = match self.state.current_thread {
                        Some(thread) => self.stack_probe(thread).await.1,
                        None => None,
                    };
                    self.step_over = Some(StepOver {
                        lines,
                        thread: self.state.current_thread,
                        depth,
                    });
                    for file in files {
                        self.send_breakpoints(&file).await;
                    }
                    let arguments = json!({"threadId": self.thread_or_zero()});
                    let _ = self.client.request("continue", arguments).await;
                }
                self.state.state = DebugState::Running;
                self.clear_stop();
            }
            Command::Pause => {
                let arguments = json!({"threadId": self.thread_or_zero()});
                let _ = self.client.request("pause", arguments).await;
            }
            Command::Next | Command::StepIn | Command::ForceStepIn | Command::StepOut => {
                self.clear_step_over().await;
                let command = match command {
                    Command::Next => "next",
                    Command::StepIn | Command::ForceStepIn => "stepIn",
                    _ => "stepOut",
                };
                let arguments = json!({"threadId": self.thread_or_zero()});
                let _ = self.client.request(command, arguments).await;
                self.step_pending = true;
                self.step_cancelled = false;
                self.state.state = DebugState::Running;
                self.clear_stop();
            }
            Command::StepInTargets => {
                let frame = self.state.selected_frame.unwrap_or(0);
                let arguments = json!({"frameId": frame});
                let targets = match self.client.request("stepInTargets", arguments).await {
                    Ok(body) => step_targets_of(&body),
                    // An adapter without the request, or with nothing to offer: a plain
                    // step is the answer.
                    Err(_) => Vec::new(),
                };
                self.state.step_targets = Some(targets);
            }
            Command::StepInTarget(target) => {
                let arguments = json!({
                    "threadId": self.thread_or_zero(),
                    "targetId": target,
                });
                let _ = self.client.request("stepIn", arguments).await;
                self.step_pending = true;
                self.step_cancelled = false;
                self.state.state = DebugState::Running;
                self.state.step_targets = None;
                self.clear_stop();
            }
            Command::Disconnect => {
                self.disconnect().await;
                return Ok(true);
            }
            Command::SelectThread(thread) => {
                self.state.current_thread = Some(thread);
                self.stack(thread).await;
            }
            Command::SelectFrame(frame) => {
                self.state.selected_frame = Some(frame);
                self.scopes(frame).await;
            }
            Command::Expand(reference) => {
                if let Some(expression) = self.rendered_children.get(&reference).cloned()
                    && let Ok(body) = self.evaluate_body(&expression, "watch").await
                {
                    let child = body
                        .get("variablesReference")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    if child != 0 {
                        let variables = self.variables(child).await;
                        self.state.variables.insert(reference, variables);
                        self.publish();
                        return Ok(false);
                    }
                }
                let variables = self.variables(reference).await;
                self.state.variables.insert(reference, variables);
            }
            Command::SetBreakpoint(spec) => {
                if spec.line > 0 {
                    self.breakpoints
                        .entry(spec.file.clone())
                        .or_default()
                        .insert(spec.line, spec.clone());
                    self.send_breakpoints(&spec.file).await;
                }
            }
            Command::RemoveBreakpoint { file, line } => {
                if let Some(lines) = self.breakpoints.get_mut(&file) {
                    lines.remove(&line);
                }
                self.send_breakpoints(&file).await;
            }
            Command::SetExceptionBreakpoints(filters) => {
                self.exception_filters = filters.into_iter().collect();
                self.send_exception_filters().await;
            }
            Command::SetMuteBreakpoints(muted) => {
                self.muted = muted;
                self.send_all_breakpoints().await;
            }
            Command::SetFunctionBreakpoints(specs) => {
                self.function_breakpoints = specs;
                self.send_function_breakpoints().await;
            }
            Command::SetDataBreakpoints(specs) => {
                self.data_breakpoints = specs;
                self.send_data_breakpoints().await;
            }
            Command::RestartFrame(frame) => {
                if let Err(error) = self
                    .client
                    .request("restartFrame", json!({"frameId": frame}))
                    .await
                {
                    self.console(format!("restart frame: {error}"), true);
                }
            }
            Command::AddWatch(expression) => {
                let expression = expression.trim().to_owned();
                if !expression.is_empty() && !self.watch.contains(&expression) {
                    self.watch.push(expression.clone());
                    self.state.watch.push(WatchValue {
                        expression,
                        ..WatchValue::default()
                    });
                    self.evaluate_watch().await;
                }
            }
            Command::RemoveWatch(expression) => {
                self.watch.retain(|item| item != &expression);
                self.state
                    .watch
                    .retain(|item| item.expression != expression);
            }
            Command::SetInlineWatches(expressions) => {
                self.inline_watch = expressions;
                self.state.inline_watch = self
                    .inline_watch
                    .iter()
                    .map(|expression| WatchValue {
                        expression: expression.clone(),
                        ..WatchValue::default()
                    })
                    .collect();
                if matches!(self.state.state, DebugState::Stopped { .. }) {
                    self.evaluate_inline_watch().await;
                }
            }
            Command::SetTypeRenderers(renderers) => {
                self.renderers = renderers;
            }
            Command::Evaluate(expression) => {
                let answer = self.evaluate(&expression, "repl").await;
                match answer {
                    Ok(value) => self.console(format!("> {expression}\n{value}"), false),
                    Err(error) => self.console(format!("> {expression}\n{error}"), true),
                }
            }
            Command::EvaluateWindow(expression) => {
                let answer = self.evaluate_quick(&expression).await;
                let failed = answer.error.is_some();
                let text = match &answer.error {
                    Some(error) => format!("> {expression}\n{error}"),
                    None => format!("> {expression}\n{}", answer.value),
                };
                self.console(text, failed);
                self.state.evaluation = Some(answer);
            }
            Command::EvaluateLog(expression) => {
                let answer = self.evaluate(&expression, "repl").await;
                match answer {
                    Ok(value) => self.console(value, false),
                    Err(error) => self.console(format!("{expression}: {error}"), true),
                }
            }
            Command::EvaluateQuick(expression) => {
                self.state.evaluation = Some(self.evaluate_quick(&expression).await);
            }
            Command::EvaluateIdentity {
                request,
                expression,
            } => {
                let answer = match self.evaluate_body(&expression, "watch").await {
                    Ok(body) => IdentityAnswer {
                        request,
                        identity: body
                            .get("result")
                            .and_then(Value::as_str)
                            .and_then(|result| result.trim().parse::<i64>().ok()),
                        error: None,
                    },
                    Err(error) => IdentityAnswer {
                        request,
                        identity: None,
                        error: Some(error),
                    },
                };
                self.state.identities.insert(request, answer);
                while self.state.identities.len() > MAX_IDENTITIES {
                    let Some(oldest) = self.state.identities.keys().min().copied() else {
                        break;
                    };
                    self.state.identities.remove(&oldest);
                }
            }
            Command::SetVariable {
                reference,
                name,
                value,
            } => {
                let arguments = json!({
                    "variablesReference": reference,
                    "name": name,
                    "value": value,
                });
                match self.client.request("setVariable", arguments).await {
                    Ok(body) => {
                        self.state.variable_error = None;
                        let variables = self.variables(reference).await;
                        self.state.variables.insert(reference, variables);
                        // An adapter may answer with the value it stored; the tree reads
                        // the list again anyway, so the body is only a fallback.
                        let _ = body;
                    }
                    Err(error) => {
                        self.state.variable_error = Some(VariableError {
                            reference,
                            name,
                            message: error.to_string(),
                        });
                    }
                }
            }
            Command::Refresh => self.send_all_breakpoints().await,
            Command::Extension {
                command,
                arguments,
                reply,
            } => {
                let answer = self
                    .client
                    .request(&command, arguments)
                    .await
                    .map_err(|error| error.to_string());
                let _ = reply.send(answer);
            }
        }
        self.publish();
        Ok(false)
    }

    async fn disconnect(&mut self) {
        let arguments = json!({"terminateDebuggee": self.owns_process});
        let _ = self.client.request("disconnect", arguments).await;
        self.finish();
    }

    /// Sends a thread command; without a selected thread the adapter takes thread 0.
    fn thread_or_zero(&self) -> i64 {
        self.state.current_thread.unwrap_or(0)
    }

    async fn refresh_threads(&mut self) {
        if let Ok(body) = self.client.request("threads", json!({})).await {
            // The answer of a debuggee with ten thousand threads is large; it is parsed
            // off the thread that drives the session, and off the window in any case.
            let threads = tokio::task::spawn_blocking(move || threads_of(&body))
                .await
                .unwrap_or_default();
            self.state.threads = Arc::new(threads);
            if self.state.current_thread.is_none() {
                self.state.current_thread = self.state.threads.first().map(|thread| thread.id);
            }
        }
    }

    /// The stack of one thread. The window asks for it for the selected thread only;
    /// there is deliberately no request for every thread of the debuggee.
    async fn stack(&mut self, thread: i64) {
        let arguments = json!({"threadId": thread, "startFrame": 0, "levels": 40});
        let Ok(body) = self.client.request("stackTrace", arguments).await else {
            self.state.frames.clear();
            self.state.scopes.clear();
            return;
        };
        self.state.frames = frames_of(&body);
        let Some(first) = self.state.frames.first() else {
            self.state.scopes.clear();
            return;
        };
        self.state.selected_frame = Some(first.id);
        self.scopes(first.id).await;
    }

    async fn scopes(&mut self, frame: i64) {
        let Ok(body) = self
            .client
            .request("scopes", json!({"frameId": frame}))
            .await
        else {
            self.state.scopes.clear();
            return;
        };
        self.state.scopes = scopes_of(&body);
        let references: Vec<i64> = self
            .state
            .scopes
            .iter()
            .map(|scope| scope.reference)
            .collect();
        for reference in references {
            let variables = self.variables(reference).await;
            self.state.variables.insert(reference, variables);
        }
    }

    async fn variables(&mut self, reference: i64) -> Vec<Variable> {
        let mut variables = self.plain_variables(reference).await;
        // A scope holds few variables, so the boxes of a frame are asked for their values
        // straight away. The boxes inside an object wait until the user opens them.
        if self
            .state
            .scopes
            .iter()
            .any(|scope| scope.reference == reference)
        {
            self.fill_boxed_values(&mut variables).await;
        }
        variables
    }

    /// The variables of a group as the adapter gives them, with the shape of the language
    /// and the value of a renderer.
    async fn plain_variables(&mut self, reference: i64) -> Vec<Variable> {
        let arguments = json!({"variablesReference": reference, "start": 0, "count": 0});
        let Ok(body) = self.client.request("variables", arguments).await else {
            return Vec::new();
        };
        let mut variables = variables_of(&body);
        for variable in &mut variables {
            variable.shape = boxed_shape(&self.boxed_values, &variable.type_name);
        }
        self.render_variables(&mut variables).await;
        variables
    }

    /// Puts the value of a box in the row of the variable. The adapter details a boxed
    /// value in its only child, which has no name of its own: the text of that child is
    /// the value of the box, and the box has no children then. A child with a name, such
    /// as the field of a box, gives the text of the row and stays a child.
    async fn fill_boxed_values(&mut self, variables: &mut [Variable]) {
        for variable in variables.iter_mut() {
            if variable.shape == ValueShape::Plain || variable.reference == 0 {
                continue;
            }
            let children = self.plain_variables(variable.reference).await;
            let [child] = children.as_slice() else {
                continue;
            };
            if child.name.trim().is_empty() {
                // The text of the details repeats the identity of the box.
                variable.value = child.value.clone();
                variable.reference = 0;
            } else {
                let mut value = variable.value.trim_end().to_owned();
                value.push(' ');
                value.push_str(child.value.trim());
                variable.value = value;
            }
        }
    }

    /// Replaces the value of each variable a renderer is for with the value its display
    /// expression gives, and remembers the expression of its children.
    async fn render_variables(&mut self, variables: &mut [Variable]) {
        for variable in variables.iter_mut() {
            let Some(name) = variable.evaluate_name.clone() else {
                continue;
            };
            let Some(renderer) = self.renderer_for(&variable.type_name, &name).await else {
                continue;
            };
            let expression = object_expression(&renderer.display, &name);
            if let Ok(body) = self.evaluate_body(&expression, "watch").await
                && let Some(value) = body.get("result").and_then(Value::as_str)
            {
                variable.value = value.to_owned();
            }
            if variable.reference != 0
                && let Some(children) = children_expression(&renderer, &name)
            {
                self.rendered_children.insert(variable.reference, children);
            }
        }
    }

    /// The renderer of a value: its exact type first, then the renderer types it is a
    /// subtype of. The answer for a pair of types is kept, so a scope full of values of
    /// one type costs one question.
    async fn renderer_for(&mut self, type_name: &str, evaluate_name: &str) -> Option<TypeRenderer> {
        if let Some(renderer) = self
            .renderers
            .iter()
            .find(|renderer| renderer.matches(type_name))
        {
            return Some(renderer.clone());
        }
        let candidates: Vec<TypeRenderer> = self
            .renderers
            .iter()
            .filter(|renderer| renderer.subtype_probe.is_some())
            .cloned()
            .collect();
        for renderer in candidates {
            let key = (type_name.to_owned(), renderer.type_name.clone());
            let applies = match self.subtype_cache.get(&key) {
                Some(applies) => *applies,
                None => {
                    let applies = match renderer.subtype_expression(evaluate_name) {
                        Some(expression) => self
                            .evaluate_body(&expression, "watch")
                            .await
                            .ok()
                            .and_then(|body| {
                                body.get("result")
                                    .and_then(Value::as_str)
                                    .map(|result| result.trim() == "true")
                            })
                            .unwrap_or(false),
                        None => false,
                    };
                    self.subtype_cache.insert(key, applies);
                    applies
                }
            };
            if applies {
                return Some(renderer);
            }
        }
        None
    }

    async fn evaluate_body(&self, expression: &str, context: &str) -> Result<Value, String> {
        let arguments = json!({
            "expression": expression,
            "frameId": self.state.selected_frame.unwrap_or(0),
            "context": context,
        });
        self.client
            .request("evaluate", arguments)
            .await
            .map_err(|error| error.to_string())
    }

    async fn evaluate(&self, expression: &str, context: &str) -> Result<String, String> {
        let body = self.evaluate_body(expression, context).await?;
        Ok(body
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned())
    }

    /// Evaluates for the popup at the caret, keeping what it takes to show the fields of
    /// an object.
    async fn evaluate_quick(&self, expression: &str) -> Evaluation {
        let arguments = json!({
            "expression": expression,
            "frameId": self.state.selected_frame.unwrap_or(0),
            "context": "repl",
        });
        match self.client.request("evaluate", arguments).await {
            Ok(body) => Evaluation {
                expression: expression.to_owned(),
                value: body
                    .get("result")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                type_name: body
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                reference: body
                    .get("variablesReference")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                error: None,
            },
            Err(error) => Evaluation {
                expression: expression.to_owned(),
                error: Some(error.to_string()),
                ..Evaluation::default()
            },
        }
    }

    async fn evaluate_watch(&mut self) {
        let expressions: Vec<String> = self
            .state
            .watch
            .iter()
            .map(|w| w.expression.clone())
            .collect();
        for expression in expressions {
            let value = self.watch_value(&expression).await;
            if let Some(watch) = self
                .state
                .watch
                .iter_mut()
                .find(|watch| watch.expression == expression)
            {
                *watch = value;
            }
        }
    }

    async fn evaluate_inline_watch(&mut self) {
        let expressions: Vec<String> = self.inline_watch.clone();
        let mut values = Vec::with_capacity(expressions.len());
        for expression in expressions {
            values.push(self.watch_value(&expression).await);
        }
        self.state.inline_watch = values;
    }

    async fn watch_value(&self, expression: &str) -> WatchValue {
        match self.evaluate_body(expression, "watch").await {
            Ok(body) => WatchValue {
                expression: expression.to_owned(),
                value: body
                    .get("result")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                type_name: body
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                reference: body
                    .get("variablesReference")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                error: None,
            },
            Err(error) => WatchValue {
                expression: expression.to_owned(),
                error: Some(error),
                ..WatchValue::default()
            },
        }
    }
}

fn threads_of(body: &Value) -> Vec<Thread> {
    body.get("threads")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    Some(Thread {
                        id: item.get("id")?.as_i64()?,
                        name: item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The number of frames of a stack the adapter gives in total, when it gives one.
fn total_frames_of(body: &Value) -> Option<usize> {
    body.get("totalFrames")
        .and_then(Value::as_u64)
        .and_then(|total| usize::try_from(total).ok())
}

fn frames_of(body: &Value) -> Vec<Frame> {
    body.get("stackFrames")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|item| Frame {
                    id: item.get("id").and_then(Value::as_i64).unwrap_or(0),
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    source: source_path(item.get("source")),
                    line: line_of(item),
                    column: item
                        .get("column")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        .max(0) as u32,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn step_targets_of(body: &Value) -> Vec<StepTarget> {
    body.get("targets")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    Some(StepTarget {
                        id: item.get("id")?.as_i64()?,
                        label: item
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn scopes_of(body: &Value) -> Vec<Scope> {
    body.get("scopes")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|item| Scope {
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    reference: item
                        .get("variablesReference")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    expensive: item
                        .get("expensive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    hint: item
                        .get("presentationHint")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The message an adapter gives about a breakpoint, when it says something: an empty
/// message is what the debug plugin sends for a breakpoint it accepted, and it prints
/// nothing.
fn breakpoint_message(item: &Value) -> Option<String> {
    item.get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map(str::to_owned)
}

/// The `presentationHint` of a variable: its kind and its attributes.
fn presentation_hint_of(item: &Value) -> VariableHint {
    let Some(hint) = item.get("presentationHint") else {
        return VariableHint::default();
    };
    VariableHint {
        kind: hint
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        attributes: hint
            .get("attributes")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn variables_of(body: &Value) -> Vec<Variable> {
    body.get("variables")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|item| Variable {
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    value: item
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    type_name: item
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    reference: item
                        .get("variablesReference")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    evaluate_name: item
                        .get("evaluateName")
                        .and_then(Value::as_str)
                        .filter(|name| !name.trim().is_empty())
                        .map(str::to_owned),
                    hint: presentation_hint_of(item),
                    shape: ValueShape::Plain,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The requests an adapter offers in its capabilities.
fn capabilities_of(capabilities: &Value) -> Capabilities {
    let flag = |key: &str| {
        capabilities
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    Capabilities {
        function_breakpoints: flag("supportsFunctionBreakpoints"),
        data_breakpoints: flag("supportsDataBreakpoints"),
        restart_frame: flag("supportsRestartFrame"),
        hit_condition: flag("supportsHitConditionalBreakpoints"),
    }
}

/// The answers to `setFunctionBreakpoints` or `setDataBreakpoints`, which carry no place.
fn breakpoint_answers(body: &Value, kind: BreakpointKind) -> Vec<Breakpoint> {
    body.get("breakpoints")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|item| Breakpoint {
                    kind,
                    id: item.get("id").and_then(Value::as_i64),
                    verified: item
                        .get("verified")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    message: item
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    ..Breakpoint::default()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The exception filters an adapter offers in its capabilities.
fn filters_of(capabilities: &Value) -> Vec<ExceptionFilter> {
    capabilities
        .get("exceptionBreakpointFilters")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    let filter = item.get("filter")?.as_str()?.to_owned();
                    if filter.is_empty() {
                        return None;
                    }
                    Some(ExceptionFilter {
                        label: item
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or(&filter)
                            .to_owned(),
                        filter,
                        default: item
                            .get("default")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        description: item
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Keeps one entry per file and line, in a stable order.
pub fn normalise(breakpoints: Vec<(PathBuf, u32)>) -> Vec<(PathBuf, u32)> {
    let mut map: HashMap<PathBuf, BTreeSet<u32>> = HashMap::new();
    for (file, line) in breakpoints {
        map.entry(file).or_default().insert(line);
    }
    let mut all: Vec<(PathBuf, u32)> = map
        .into_iter()
        .flat_map(|(file, lines)| lines.into_iter().map(move |line| (file.clone(), line)))
        .collect();
    all.sort();
    all
}

/// Sending to a stream reader that is gone is not an error: the session has ended.
pub fn output_sender() -> (UnboundedSender<OutputLine>, UnboundedReceiver<OutputLine>) {
    tokio::sync::mpsc::unbounded_channel()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model::DataAccessType;

    #[test]
    fn filters_come_from_the_capabilities() {
        let filters = filters_of(&json!({
            "exceptionBreakpointFilters": [
                {"filter": "caught", "label": "Caught Exceptions"},
                {"filter": "uncaught", "label": "Uncaught Exceptions", "default": true},
                {"label": "no id"}
            ]
        }));

        assert_eq!(filters.len(), 2);
        assert_eq!(filters[0].filter, "caught");
        assert!(filters[1].default);
        assert!(!filters[0].default);
    }

    #[test]
    fn an_empty_breakpoint_message_says_nothing() {
        assert_eq!(breakpoint_message(&json!({"message": ""})), None);
        assert_eq!(breakpoint_message(&json!({"message": "  "})), None);
        assert_eq!(breakpoint_message(&json!({})), None);
        assert_eq!(
            breakpoint_message(&json!({"message": "Cannot compile condition"})).as_deref(),
            Some("Cannot compile condition")
        );
    }

    #[test]
    fn the_presentation_hints_of_variables_and_scopes_are_read() {
        let body = json!({
            "scopes": [
                {"name": "Local", "presentationHint": "locals", "variablesReference": 1000},
                {"name": "Static", "variablesReference": 2000}
            ],
            "variables": [
                {
                    "name": "mockMvc",
                    "value": "MockMvc@71",
                    "type": "MockMvc",
                    "variablesReference": 71,
                    "presentationHint": {"kind": "property", "attributes": ["static", "constant"]}
                },
                {"name": "count", "value": "3", "type": "int", "variablesReference": 0}
            ]
        });

        let scopes = scopes_of(&body);
        assert_eq!(scopes[0].hint, "locals");
        assert_eq!(scopes[1].hint, "");

        let variables = variables_of(&body);
        assert_eq!(variables[0].hint.kind, "property");
        assert!(variables[0].hint.is_static());
        assert_eq!(variables[1].hint, VariableHint::default());
    }

    #[test]
    fn the_capabilities_name_the_requests_of_methods_and_fields() {
        let capabilities = capabilities_of(&json!({
            "supportsFunctionBreakpoints": true,
            "supportsDataBreakpoints": true,
            "supportsRestartFrame": true
        }));
        assert_eq!(
            capabilities,
            Capabilities {
                function_breakpoints: true,
                data_breakpoints: true,
                restart_frame: true,
                hit_condition: false,
            }
        );
        assert_eq!(capabilities_of(&json!({})), Capabilities::default());
    }

    #[test]
    fn an_answer_about_a_method_or_field_breakpoint_keeps_its_id() {
        let answers = breakpoint_answers(
            &json!({
                "breakpoints": [
                    {"id": 7, "verified": true},
                    {"id": 8, "verified": false, "message": "no such field"},
                ]
            }),
            BreakpointKind::Data,
        );
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0].id, Some(7));
        assert_eq!(answers[0].kind, BreakpointKind::Data);
        assert!(!answers[1].verified);
        assert_eq!(answers[1].message.as_deref(), Some("no such field"));
    }

    #[test]
    fn every_access_type_has_its_dap_name() {
        assert_eq!(DataAccessType::Read.as_dap(), "read");
        assert_eq!(DataAccessType::Write.as_dap(), "write");
        assert_eq!(DataAccessType::ReadWrite.as_dap(), "readWrite");
    }

    fn launch_at(address: String) -> Launch {
        Launch {
            address,
            adapter_id: "fixture".into(),
            name: "fixture".into(),
            function_breakpoints: vec![FunctionBreakpointSpec {
                name: "demo.Probe#work".into(),
                condition: Some("flag".into()),
                hit_condition: Some("2".into()),
                enabled: true,
            }],
            data_breakpoints: vec![DataBreakpointSpec {
                data_id: "demo.Probe#value".into(),
                access_type: DataAccessType::ReadWrite,
                condition: None,
                hit_condition: None,
                enabled: true,
            }],
            ..Launch::default()
        }
    }

    async fn wait_stopped(debugger: &crate::model::Debugger) -> Arc<Snapshot> {
        for _ in 0..400 {
            if let Some(snapshot) = debugger.poll()
                && matches!(snapshot.state, DebugState::Stopped { .. })
            {
                return snapshot;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the session did not stop");
    }

    async fn wait_reason(debugger: &crate::model::Debugger, reason: &str) -> Arc<Snapshot> {
        for _ in 0..400 {
            if let Some(snapshot) = debugger.poll()
                && matches!(&snapshot.state, DebugState::Stopped { reason: found } if found == reason)
            {
                return snapshot;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the session did not stop with the reason {reason}");
    }

    async fn wait_stops(debugger: &crate::model::Debugger, stops: u64) -> Arc<Snapshot> {
        for _ in 0..400 {
            if let Some(snapshot) = debugger.poll()
                && snapshot.stops >= stops
                && matches!(snapshot.state, DebugState::Stopped { .. })
            {
                return snapshot;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the session did not make {stops} stops");
    }

    async fn wait_running(debugger: &crate::model::Debugger) {
        for _ in 0..400 {
            if let Some(snapshot) = debugger.poll()
                && snapshot.state == DebugState::Running
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the session did not run");
    }

    /// Resume cancels a step the adapter keeps on its way: its delayed stop is not a
    /// stop of the window, and the program runs on to the next real stop.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn resume_cancels_a_pending_step() {
        let server = lang_fixture::MockDap::start_with_pending_step().unwrap();
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        let (snapshots, incoming) = std::sync::mpsc::channel();
        let launch = launch_at(server.address().to_owned());
        let running = tokio::spawn(run(launch, receiver, snapshots));
        let debugger = crate::model::Debugger::new(commands, incoming);

        let stopped = wait_stopped(&debugger).await;
        assert_eq!(stopped.stops, 1);
        debugger.send(Command::Next);
        wait_running(&debugger).await;
        // Pause leaves the step of the adapter on its way.
        debugger.send(Command::Pause);
        let paused = wait_stops(&debugger, 2).await;
        assert_eq!(
            paused.state,
            DebugState::Stopped {
                reason: "pause".into()
            }
        );
        debugger.send(Command::Continue);
        let resumed = wait_reason(&debugger, "breakpoint").await;
        assert_eq!(
            resumed.stops, 3,
            "the delayed step stop is not a stop of the window"
        );
        let requests = server.requests();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request["command"] == "continue")
                .count(),
            2,
            "the cancelled step is continued once more by the session"
        );

        debugger.send(Command::Disconnect);
        running.await.unwrap().unwrap();
        server.join();
    }

    /// The three requests of this kind reach the adapter, with the fields it reads.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn inline_watches_and_renderers_reach_the_adapter() {
        let server = lang_fixture::MockDap::start().unwrap();
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        let (snapshots, incoming) = std::sync::mpsc::channel();
        let launch = launch_at(server.address().to_owned());
        let running = tokio::spawn(run(launch, receiver, snapshots));
        let debugger = crate::model::Debugger::new(commands, incoming);

        wait_stopped(&debugger).await;
        debugger.send(Command::SetInlineWatches(vec!["text".into()]));
        let watched = loop {
            if let Some(snapshot) = debugger.poll()
                && snapshot
                    .inline_watch
                    .iter()
                    .any(|watch| watch.expression == "text" && watch.value == "\"hello\"")
            {
                break snapshot;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };
        assert_eq!(watched.inline_watch[0].reference, 0);

        debugger.send(Command::SetTypeRenderers(vec![
            crate::model::TypeRenderer {
                type_name: "pkg.Collection".into(),
                display: "size()".into(),
                children: None,
                subtype_probe: Some("({name} instanceof pkg.Collection)".into()),
            },
        ]));
        debugger.send(Command::Expand(100));
        let rendered = loop {
            if let Some(snapshot) = debugger.poll()
                && snapshot.variables.get(&100).is_some_and(|variables| {
                    variables
                        .iter()
                        .any(|variable| variable.name == "items" && variable.value == "2")
                })
            {
                break snapshot;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };
        assert!(
            rendered
                .variables
                .get(&100)
                .expect("the locals")
                .iter()
                .any(|variable| variable.name == "items" && variable.value == "2")
        );

        debugger.send(Command::Disconnect);
        running.await.unwrap().unwrap();
        server.join();
    }

    /// The three requests of this kind reach the adapter, with the fields it reads.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn method_field_and_frame_requests_reach_the_adapter() {
        let server = lang_fixture::MockDap::start_with_breakpoint_kinds().unwrap();
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        let (snapshots, incoming) = std::sync::mpsc::channel();
        let launch = launch_at(server.address().to_owned());
        let running = tokio::spawn(run(launch, receiver, snapshots));
        let debugger = crate::model::Debugger::new(commands, incoming);

        let stopped = wait_stopped(&debugger).await;
        assert!(stopped.capabilities.function_breakpoints);
        assert!(stopped.capabilities.data_breakpoints);
        assert!(stopped.capabilities.restart_frame);
        assert_eq!(stopped.function_breakpoints.len(), 1, "the answer is kept");

        debugger.send(Command::RestartFrame(12));
        let restarted = loop {
            if let Some(snapshot) = debugger.poll()
                && matches!(&snapshot.state, DebugState::Stopped { reason } if reason == "restartframe")
            {
                break snapshot;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };
        assert_eq!(
            restarted.state,
            DebugState::Stopped {
                reason: "restartframe".into()
            }
        );

        let requests = server.requests();
        let functions = requests
            .iter()
            .find(|request| request["command"] == "setFunctionBreakpoints")
            .expect("the method breakpoints were sent");
        assert_eq!(
            functions["arguments"]["breakpoints"][0]["name"],
            "demo.Probe#work"
        );
        assert_eq!(
            functions["arguments"]["breakpoints"][0]["condition"],
            "flag"
        );
        assert_eq!(
            functions["arguments"]["breakpoints"][0]["hitCondition"],
            "2"
        );
        let fields = requests
            .iter()
            .find(|request| request["command"] == "setDataBreakpoints")
            .expect("the field watchpoints were sent");
        assert_eq!(
            fields["arguments"]["breakpoints"][0]["dataId"],
            "demo.Probe#value"
        );
        assert_eq!(
            fields["arguments"]["breakpoints"][0]["accessType"],
            "readWrite"
        );
        let restart = requests
            .iter()
            .find(|request| request["command"] == "restartFrame")
            .expect("the frame restart was sent");
        assert_eq!(restart["arguments"]["frameId"], 12);

        debugger.send(Command::Disconnect);
        running.await.unwrap().unwrap();
        server.join();
    }
}
