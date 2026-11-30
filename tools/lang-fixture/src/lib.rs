//! A toy debug adapter for the tests of the client boundary.
//!
//! One scenario, the same on every connection: the debuggee stops on a breakpoint,
//! has two threads, a stack of two frames and variables with one expandable child,
//! takes steps, then continues and ends. The first frame deliberately has no source
//! and line zero, which a client must tolerate.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use serde_json::{Value, json};

/// A running mock adapter.
pub struct MockDap {
    address: String,
    thread: Option<JoinHandle<()>>,
    seen: Arc<Mutex<Vec<Value>>>,
}

impl MockDap {
    /// Binds a free port and starts serving. The first connection gets the scenario.
    pub fn start() -> std::io::Result<Self> {
        Self::start_with_threads(0, None, false, false, false, false, false)
    }

    /// The same scenario with `virtual_threads` extra threads, named the way the JDK
    /// names a virtual thread. A test reads a large thread list without a real JVM.
    pub fn start_with_virtual_threads(virtual_threads: usize) -> std::io::Result<Self> {
        Self::start_with_threads(virtual_threads, None, false, false, false, false, false)
    }

    /// The scenario with the stack frame of a real file, for the window actions that open
    /// the place of a frame.
    pub fn start_with_stack_source(source: impl Into<String>) -> std::io::Result<Self> {
        Self::start_with_threads(0, Some(source.into()), false, false, false, false, false)
    }

    /// The scenario of an adapter that lists the requests for method breakpoints, field
    /// watchpoints and frame restarts among its capabilities.
    pub fn start_with_breakpoint_kinds() -> std::io::Result<Self> {
        Self::start_with_threads(0, None, true, false, false, false, false)
    }

    /// The same, on a real file, for the window tests of the gutter.
    pub fn start_with_breakpoint_kinds_for(source: impl Into<String>) -> std::io::Result<Self> {
        Self::start_with_threads(0, Some(source.into()), true, false, false, false, false)
    }

    /// The scenario of an adapter that supports logpoints: a breakpoint with a message
    /// prints the message and does not stop the program.
    pub fn start_with_log_points(source: impl Into<String>) -> std::io::Result<Self> {
        Self::start_with_threads(0, Some(source.into()), false, true, false, false, false)
    }

    /// The scenario with frames of libraries between two frames of the project, for the
    /// filter of the stack.
    pub fn start_with_library_frames(source: impl Into<String>) -> std::io::Result<Self> {
        Self::start_with_threads(0, Some(source.into()), false, false, true, false, false)
    }

    /// The scenario of two stops with values of one type: at the second stop the handle
    /// of a value is given to another value, and the marked value has a new handle.
    pub fn start_with_identity_objects(source: impl Into<String>) -> std::io::Result<Self> {
        Self::start_with_threads(0, Some(source.into()), false, false, false, true, false)
    }

    /// The scenario whose stack moves one line down at every step, as a real debuggee
    /// does between two statements.
    pub fn start_with_moving_line(source: impl Into<String>) -> std::io::Result<Self> {
        Self::start_with_threads(0, Some(source.into()), false, false, false, false, true)
    }

    /// The scenario whose step answer comes only with the next `continue`: the adapter
    /// keeps a step on its way after the program resumes, as an adapter that does not
    /// cancel a step does. A `pause` stops the program meanwhile.
    pub fn start_with_pending_step() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?.to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let scenario = Scenario {
            source: None,
            breakpoint_kinds: false,
            log_points: false,
            library_frames: false,
            identity_objects: false,
            moving_line: false,
            fresh_scopes: false,
            pending_step: true,
        };
        let thread = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = serve(stream, &recorded, 0, &scenario);
            }
        });
        Ok(Self {
            address,
            thread: Some(thread),
            seen,
        })
    }

    /// The scenario of an adapter that gives every `scopes` request new references: the
    /// stop names its source as `source` gives it, the locals sit in a scope called `Local`,
    /// and the variables come by their own request, after the frames. The stack moves one
    /// line down at every step.
    pub fn start_with_fresh_scopes(source: impl Into<String>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?.to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let scenario = Scenario {
            source: Some(source.into()),
            breakpoint_kinds: false,
            log_points: false,
            library_frames: false,
            identity_objects: false,
            moving_line: true,
            fresh_scopes: true,
            pending_step: false,
        };
        let thread = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = serve(stream, &recorded, 0, &scenario);
            }
        });
        Ok(Self {
            address,
            thread: Some(thread),
            seen,
        })
    }

    /// The scenario of a scripted program: the stops of `stops` come in order. The first
    /// stop comes with the end of the configuration, and every request that resumes the
    /// program makes the next one. The frames lie in `source`; `total_frames` says whether
    /// the adapter gives the total number of frames of a stack.
    pub fn start_with_script(
        source: impl Into<String>,
        total_frames: bool,
        stops: Vec<ScriptedStop>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?.to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let script = Script {
            source: source.into(),
            total_frames,
            stops,
        };
        let thread = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = serve_script(stream, &recorded, &script);
            }
        });
        Ok(Self {
            address,
            thread: Some(thread),
            seen,
        })
    }

    fn start_with_threads(
        virtual_threads: usize,
        source: Option<String>,
        breakpoint_kinds: bool,
        log_points: bool,
        library_frames: bool,
        identity_objects: bool,
        moving_line: bool,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?.to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let scenario = Scenario {
            source,
            breakpoint_kinds,
            log_points,
            library_frames,
            identity_objects,
            moving_line,
            fresh_scopes: false,
            pending_step: false,
        };
        let thread = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = serve(stream, &recorded, virtual_threads, &scenario);
            }
        });
        Ok(Self {
            address,
            thread: Some(thread),
            seen,
        })
    }

    /// The requests the adapter received, in order.
    pub fn requests(&self) -> Vec<Value> {
        self.seen
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// `host:port` of the adapter.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Waits for the connection to end. A client that already disconnected must be
    /// joined by this, so a test leaves no thread behind.
    pub fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The answers one mock adapter gives: which stack, which requests and which values.
struct Scenario {
    source: Option<String>,
    breakpoint_kinds: bool,
    log_points: bool,
    library_frames: bool,
    identity_objects: bool,
    /// The stack moves one line down at every step.
    moving_line: bool,
    /// The answers of the scenario of fresh scopes: every `scopes` request gets references
    /// of its own, and the locals of the top frame are in a scope called `Local`.
    fresh_scopes: bool,
    /// The step stop comes only with the next `continue`, as an adapter that does not
    /// cancel a step answers.
    pending_step: bool,
}

impl Drop for MockDap {
    fn drop(&mut self) {
        // A dropped adapter leaves its thread waiting for the next request. Joining here
        // would hang a test that failed early; `join` is for the clean end of a scenario.
        drop(self.thread.take());
    }
}

fn serve(
    stream: TcpStream,
    seen: &Mutex<Vec<Value>>,
    virtual_threads: usize,
    scenario: &Scenario,
) -> std::io::Result<()> {
    let source = scenario
        .source
        .as_deref()
        .unwrap_or("C:/fixture/demo.sample");
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let mut seq = 0;
    let mut stopped = false;
    let mut step_on_its_way = false;
    let mut exception_filters: Vec<String> = Vec::new();
    let mut exception_stopped = false;
    let mut has_log_points = false;
    let mut text_value = "\"hello\"".to_owned();
    let mut identity_stop = 1;
    let mut line: i64 = 42;
    // The fresh-scopes scenario gives every `scopes` request references of its own.
    let mut scope_serial: i64 = 0;
    while let Some(message) = read_message(&mut reader)? {
        if message.get("type").and_then(Value::as_str) != Some("request") {
            continue;
        }
        seen.lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(message.clone());
        let command = message
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let arguments = message.get("arguments").cloned().unwrap_or(Value::Null);
        let request_seq = message.get("seq").and_then(Value::as_i64).unwrap_or(0);
        seq += 1;
        match command {
            "initialize" => {
                let mut body = json!({
                    "supportsConfigurationDoneRequest": true,
                    "supportsExceptionInfoRequest": true,
                    "supportsStepInTargetsRequest": true,
                    "supportsSetVariable": true,
                    "exceptionBreakpointFilters": [
                        {"filter": "caught", "label": "Caught Exceptions", "default": false},
                        {"filter": "uncaught", "label": "Uncaught Exceptions", "default": true}
                    ]
                });
                if scenario.breakpoint_kinds {
                    body["supportsFunctionBreakpoints"] = json!(true);
                    body["supportsDataBreakpoints"] = json!(true);
                    body["supportsRestartFrame"] = json!(true);
                }
                if scenario.log_points {
                    body["supportsLogPoints"] = json!(true);
                }
                respond(&mut writer, seq, request_seq, command, body)?;
                seq += 1;
                event(&mut writer, seq, "initialized", json!({}))?;
            }
            "attach" => {
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                seq += 1;
                event(
                    &mut writer,
                    seq,
                    "process",
                    json!({"name": "fixture", "systemProcessId": 4242}),
                )?;
            }
            "setBreakpoints" => {
                let breakpoints = arguments
                    .get("breakpoints")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let messages: Vec<String> = breakpoints
                    .iter()
                    .filter_map(|breakpoint| breakpoint.get("logMessage"))
                    .filter_map(Value::as_str)
                    .filter(|message| !message.is_empty())
                    .map(str::to_owned)
                    .collect();
                let entries: Vec<Value> = breakpoints
                    .iter()
                    .enumerate()
                    .map(|(index, breakpoint)| {
                        let condition = breakpoint
                            .get("condition")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if condition == "broken" {
                            // The adapter compiles a condition and reports a bad one here.
                            return json!({
                                "verified": false,
                                "line": breakpoint.get("line").cloned().unwrap_or(json!(0)),
                                "message": "Cannot compile condition: broken"
                            });
                        }
                        // The first answer hides the line, as a real adapter may do.
                        if index == 0 {
                            json!({"verified": true, "line": 0})
                        } else {
                            json!({"verified": true})
                        }
                    })
                    .collect();
                let entries = if entries.is_empty() {
                    vec![json!({"verified": true, "line": 0})]
                } else {
                    entries
                };
                respond(
                    &mut writer,
                    seq,
                    request_seq,
                    command,
                    json!({"breakpoints": entries}),
                )?;
                // A logpoint prints its message on a hit and leaves the program running.
                if scenario.log_points {
                    has_log_points = !messages.is_empty();
                    for message in messages {
                        seq += 1;
                        let text = log_text(&message);
                        event(
                            &mut writer,
                            seq,
                            "output",
                            json!({"category": "stdout", "output": text}),
                        )?;
                    }
                }
            }
            "setFunctionBreakpoints" => {
                let breakpoints = arguments
                    .get("breakpoints")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let entries: Vec<Value> = breakpoints
                    .iter()
                    .enumerate()
                    .map(|(index, breakpoint)| {
                        let name = breakpoint
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if name == "missing.Type#method" {
                            return json!({"verified": false, "message": "no such type"});
                        }
                        json!({"id": 300 + index as i64, "verified": true})
                    })
                    .collect();
                respond(
                    &mut writer,
                    seq,
                    request_seq,
                    command,
                    json!({"breakpoints": entries}),
                )?;
            }
            "dataBreakpointInfo" => {
                let name = arguments
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                respond(
                    &mut writer,
                    seq,
                    request_seq,
                    command,
                    json!({
                        "dataId": format!("demo.Probe#{name}"),
                        "description": format!("Probe.{name} : int"),
                        "accessTypes": ["read", "write", "readWrite"],
                        "canPersist": true
                    }),
                )?;
            }
            "setDataBreakpoints" => {
                let breakpoints = arguments
                    .get("breakpoints")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let entries: Vec<Value> = breakpoints
                    .iter()
                    .enumerate()
                    .map(|(index, breakpoint)| {
                        let data_id = breakpoint
                            .get("dataId")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if data_id == "demo.Probe#missing" {
                            return json!({"verified": false, "message": "no such field"});
                        }
                        json!({"id": 400 + index as i64, "verified": true})
                    })
                    .collect();
                respond(
                    &mut writer,
                    seq,
                    request_seq,
                    command,
                    json!({"breakpoints": entries}),
                )?;
            }
            "restartFrame" => {
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                seq += 1;
                event(
                    &mut writer,
                    seq,
                    "stopped",
                    json!({
                        "reason": "restartframe",
                        "threadId": 1,
                        "allThreadsStopped": true,
                    }),
                )?;
            }
            "setExceptionBreakpoints" => {
                exception_filters = arguments
                    .get("filters")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                respond(&mut writer, seq, request_seq, command, json!({}))?;
            }
            "configurationDone" => {
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                seq += 1;
                event(
                    &mut writer,
                    seq,
                    "output",
                    json!({"category": "stdout", "output": "hello from fixture\n"}),
                )?;
                seq += 1;
                event(
                    &mut writer,
                    seq,
                    "output",
                    json!({"category": "stderr", "output": "oops from fixture\n"}),
                )?;
                if !stopped {
                    stopped = true;
                    if !has_log_points {
                        seq += 1;
                        event(
                            &mut writer,
                            seq,
                            "stopped",
                            json!({
                                "reason": "breakpoint",
                                "threadId": 1,
                                "allThreadsStopped": true,
                            }),
                        )?;
                    }
                }
            }
            "threads" => {
                let mut threads = vec![
                    json!({"id": 1, "name": "main"}),
                    json!({"id": 2, "name": "worker"}),
                ];
                for index in 0..virtual_threads {
                    let id = 1_000 + index as i64;
                    threads.push(json!({
                        "id": id,
                        "name": format!(
                            "VirtualThread[#{id}]/runnable@ForkJoinPool-1-worker-1"
                        ),
                    }));
                }
                respond(
                    &mut writer,
                    seq,
                    request_seq,
                    command,
                    json!({"threads": threads}),
                )?
            }
            "stackTrace" => {
                let stack_frames = if scenario.fresh_scopes {
                    json!([
                        {"id": 12, "name": "demo.Main.start", "source": {"name": "main.txt", "path": source, "sourceReference": 0}, "line": line, "column": 1},
                        {"id": 11, "name": "run", "source": {}, "line": 0, "column": 0},
                    ])
                } else if scenario.library_frames {
                    json!([
                        {"id": 21, "name": "demo.Main.main", "source": {"path": source}, "line": 42, "column": 1},
                        {"id": 22, "name": "org.example.Lib.run", "source": {"path": "C:/libs/spring-core-6.1.0.jar"}, "line": 10, "column": 1},
                        {"id": 23, "name": "java.util.ArrayList.add", "source": {"path": "jrt:/java.base/java/util/ArrayList.java"}, "line": 500, "column": 1},
                        {"id": 24, "name": "demo.Main.work", "source": {"path": source}, "line": 7, "column": 1}
                    ])
                } else {
                    json!([
                        // No source and line zero on purpose.
                        {"id": 11, "name": "run", "source": {}, "line": 0, "column": 0},
                        {"id": 12, "name": "start", "source": {"path": source}, "line": if scenario.moving_line { line } else { 42 }, "column": 1},
                    ])
                };
                respond(
                    &mut writer,
                    seq,
                    request_seq,
                    command,
                    json!({"stackFrames": stack_frames}),
                )?
            }
            "scopes" => {
                let body = if scenario.fresh_scopes {
                    scope_serial += 1;
                    json!({"scopes": [
                        {"name": "Local", "presentationHint": "locals", "variablesReference": 1000 + scope_serial, "expensive": false},
                        {"name": "Static", "variablesReference": 2000 + scope_serial, "expensive": true},
                    ]})
                } else {
                    json!({"scopes": [
                        {"name": "Locals", "variablesReference": 100, "expensive": false},
                        {"name": "Statics", "variablesReference": 200, "expensive": true},
                    ]})
                };
                respond(&mut writer, seq, request_seq, command, body)?
            }
            "variables" => {
                let reference = arguments
                    .get("variablesReference")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                if scenario.fresh_scopes {
                    let body = fresh_scope_variables(reference, &text_value);
                    respond(&mut writer, seq, request_seq, command, body)?;
                    continue;
                }
                if scenario.identity_objects && reference == 100 {
                    let variables = if identity_stop == 1 {
                        json!([
                            {"name": "a", "value": "Thing@1", "type": "Thing", "variablesReference": 101, "evaluateName": "a"},
                            {"name": "b", "value": "Thing@2", "type": "Thing", "variablesReference": 102, "evaluateName": "b"},
                        ])
                    } else {
                        // The old handle of `a` now names `other`, a different object of
                        // the same type; `a` lives on under a new handle.
                        json!([
                            {"name": "other", "value": "Thing@3", "type": "Thing", "variablesReference": 101, "evaluateName": "other"},
                            {"name": "same", "value": "Thing@1", "type": "Thing", "variablesReference": 103, "evaluateName": "same"},
                        ])
                    };
                    respond(
                        &mut writer,
                        seq,
                        request_seq,
                        command,
                        json!({"variables": variables}),
                    )?;
                    continue;
                }
                let body = match reference {
                    100 => json!({"variables": [
                        {"name": "text", "value": text_value, "type": "String", "variablesReference": 0, "evaluateName": "text"},
                        {"name": "items", "value": "ArrayList (2)", "type": "ArrayList", "variablesReference": 101, "evaluateName": "items"},
                    ]}),
                    101 => json!({"variables": [
                        {"name": "0", "value": "\"a\"", "type": "String", "variablesReference": 0, "evaluateName": "items.get(0)"},
                        {"name": "1", "value": "\"b\"", "type": "String", "variablesReference": 0, "evaluateName": "items.get(1)"},
                    ]}),
                    _ => json!({"variables": []}),
                };
                respond(&mut writer, seq, request_seq, command, body)?;
            }
            "evaluate" => {
                let expression = arguments
                    .get("expression")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                // A field of an object costs one more request, so a test can expand it.
                let body = if let Some(identity) = identity_of(expression) {
                    json!({"result": identity.to_string(), "type": "int", "variablesReference": 0})
                } else if expression.contains("instanceof") {
                    json!({"result": "true", "type": "boolean", "variablesReference": 0})
                } else if expression.contains(".getName()") {
                    json!({"result": "rendered", "type": "String", "variablesReference": 0})
                } else if expression.contains(".size()") {
                    json!({"result": "2", "type": "int", "variablesReference": 0})
                } else if expression.contains("items") {
                    json!({"result": "ArrayList (2)", "type": "ArrayList", "variablesReference": 101})
                } else if expression.contains("text") {
                    json!({"result": text_value, "type": "String", "variablesReference": 0})
                } else {
                    json!({"result": "42", "type": "int", "variablesReference": 0})
                };
                respond(&mut writer, seq, request_seq, command, body)?
            }
            "setVariable" => {
                let name = arguments
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let value = arguments
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if name == "items" {
                    // An adapter may refuse a field it cannot set.
                    respond_error(
                        &mut writer,
                        seq,
                        request_seq,
                        command,
                        "cannot set a field of ArrayList",
                    )?;
                    continue;
                }
                if name == "text" {
                    text_value = value.to_owned();
                }
                respond(
                    &mut writer,
                    seq,
                    request_seq,
                    command,
                    json!({"value": value}),
                )?
            }
            "stepInTargets" => respond(
                &mut writer,
                seq,
                request_seq,
                command,
                json!({"targets": [
                    {"id": 1, "label": "first()"},
                    {"id": 2, "label": "second()"},
                ]}),
            )?,
            "redefineClasses" => respond(
                &mut writer,
                seq,
                request_seq,
                command,
                json!({"changedClasses": ["demo.Probe", "demo.Probe$1"]}),
            )?,
            "pause" => {
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                if scenario.pending_step {
                    seq += 1;
                    event(
                        &mut writer,
                        seq,
                        "stopped",
                        json!({
                            "reason": "pause",
                            "threadId": 1,
                            "allThreadsStopped": true,
                        }),
                    )?;
                }
            }
            "continue" | "next" | "stepIn" | "stepOut" => {
                if scenario.pending_step && command != "continue" {
                    step_on_its_way = true;
                    respond(&mut writer, seq, request_seq, command, json!({}))?;
                    continue;
                }
                if scenario.pending_step && command == "continue" && step_on_its_way {
                    step_on_its_way = false;
                    // The step the adapter did not cancel stops here, before the answer
                    // to the continue, the way a slow adapter reports it.
                    seq += 1;
                    event(
                        &mut writer,
                        seq,
                        "stopped",
                        json!({
                            "reason": "step",
                            "threadId": 1,
                            "allThreadsStopped": true,
                        }),
                    )?;
                    seq += 1;
                    respond(&mut writer, seq, request_seq, command, json!({}))?;
                    seq += 1;
                    continue;
                }
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                seq += 1;
                if scenario.identity_objects && command == "next" {
                    identity_stop = 2;
                }
                if scenario.moving_line && command != "continue" {
                    line += 1;
                }
                let exception = command == "continue"
                    && !exception_stopped
                    && exception_filters.iter().any(|filter| filter == "uncaught");
                if exception {
                    exception_stopped = true;
                }
                event(
                    &mut writer,
                    seq,
                    "stopped",
                    json!({
                        "reason": if exception {
                            "exception"
                        } else if command == "continue" {
                            "breakpoint"
                        } else {
                            "step"
                        },
                        "threadId": 1,
                        "allThreadsStopped": true,
                    }),
                )?;
            }
            "disconnect" => {
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                seq += 1;
                event(&mut writer, seq, "terminated", json!({}))?;
                return Ok(());
            }
            _ => respond(&mut writer, seq, request_seq, command, json!({}))?,
        }
    }
    Ok(())
}

/// One stop of a scripted program: the thread that stops, the reason the adapter gives, whether
/// the adapter stopped every thread, and the lines of the frames of the stop from the top. The
/// frames lie in the source of the scenario.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptedStop {
    pub thread: i64,
    pub reason: String,
    pub all_threads: bool,
    pub lines: Vec<i64>,
}

impl ScriptedStop {
    /// A stop on a breakpoint of `thread`, with its frames on `lines` from the top.
    pub fn breakpoint(thread: i64, all_threads: bool, lines: &[i64]) -> Self {
        Self {
            thread,
            reason: "breakpoint".to_owned(),
            all_threads,
            lines: lines.to_vec(),
        }
    }
}

/// The stops of a scripted scenario, and where the frames of its stops lie.
struct Script {
    source: String,
    total_frames: bool,
    stops: Vec<ScriptedStop>,
}

/// How far a scripted program has got: the stops made so far, the latest stop of each
/// thread by its index in the script, and the index of the latest stop of all.
#[derive(Default)]
struct Made {
    count: usize,
    latest: HashMap<i64, usize>,
    last: usize,
}

impl Made {
    /// Sends the next stop of the script, when one is left.
    fn stop(
        &mut self,
        writer: &mut TcpStream,
        seq: &mut i64,
        script: &Script,
    ) -> std::io::Result<()> {
        let Some(stop) = script.stops.get(self.count) else {
            return Ok(());
        };
        self.latest.insert(stop.thread, self.count);
        self.last = self.count;
        self.count += 1;
        *seq += 1;
        event(
            writer,
            *seq,
            "stopped",
            json!({
                "reason": stop.reason,
                "threadId": stop.thread,
                "allThreadsStopped": stop.all_threads,
            }),
        )
    }
}

/// Serves a scripted program. A stack answers with the frames of the latest stop of its
/// thread, and the stops come as the script has them.
fn serve_script(
    stream: TcpStream,
    seen: &Mutex<Vec<Value>>,
    script: &Script,
) -> std::io::Result<()> {
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let mut seq: i64 = 0;
    let mut made = Made::default();
    while let Some(message) = read_message(&mut reader)? {
        if message.get("type").and_then(Value::as_str) != Some("request") {
            continue;
        }
        seen.lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(message.clone());
        let command = message
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let arguments = message.get("arguments").cloned().unwrap_or(Value::Null);
        let request_seq = message.get("seq").and_then(Value::as_i64).unwrap_or(0);
        seq += 1;
        match command {
            "initialize" => {
                let body = json!({"supportsConfigurationDoneRequest": true});
                respond(&mut writer, seq, request_seq, command, body)?;
                seq += 1;
                event(&mut writer, seq, "initialized", json!({}))?;
            }
            "configurationDone" => {
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                made.stop(&mut writer, &mut seq, script)?;
            }
            "setBreakpoints" => {
                let entries: Vec<Value> = arguments
                    .get("breakpoints")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .map(|item| {
                                let line = item.get("line").cloned().unwrap_or(json!(0));
                                json!({"verified": true, "line": line})
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let body = json!({"breakpoints": entries});
                respond(&mut writer, seq, request_seq, command, body)?;
            }
            "threads" => {
                let body = json!({"threads": [
                    {"id": 1, "name": "main"},
                    {"id": 2, "name": "worker"},
                ]});
                respond(&mut writer, seq, request_seq, command, body)?;
            }
            "stackTrace" => {
                let thread = arguments
                    .get("threadId")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let index = made.latest.get(&thread).copied().unwrap_or(made.last);
                let lines: &[i64] = script
                    .stops
                    .get(index)
                    .map_or(&[][..], |stop| stop.lines.as_slice());
                let argument = |name: &str| {
                    arguments
                        .get(name)
                        .and_then(Value::as_u64)
                        .and_then(|value| usize::try_from(value).ok())
                };
                let start = argument("startFrame").unwrap_or(0);
                let levels = argument("levels").unwrap_or(usize::MAX);
                let frames: Vec<Value> = lines
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(levels)
                    .map(|(depth, line)| {
                        json!({
                            "id": thread * 100 + depth as i64,
                            "name": format!("frame{depth}"),
                            "source": {"path": script.source},
                            "line": line,
                            "column": 1,
                        })
                    })
                    .collect();
                let mut body = json!({"stackFrames": frames});
                if script.total_frames {
                    body["totalFrames"] = json!(lines.len());
                }
                respond(&mut writer, seq, request_seq, command, body)?;
            }
            "scopes" => {
                let body = json!({"scopes": []});
                respond(&mut writer, seq, request_seq, command, body)?;
            }
            "continue" | "next" | "stepIn" | "stepOut" => {
                let body = json!({"allThreadsContinued": true});
                respond(&mut writer, seq, request_seq, command, body)?;
                made.stop(&mut writer, &mut seq, script)?;
            }
            "disconnect" => {
                respond(&mut writer, seq, request_seq, command, json!({}))?;
                seq += 1;
                event(&mut writer, seq, "terminated", json!({}))?;
                return Ok(());
            }
            _ => respond(&mut writer, seq, request_seq, command, json!({}))?,
        }
    }
    Ok(())
}

/// The variables of the fresh-scopes scenario: the locals of a `Local` scope, whose reference
/// comes from one `scopes` request, and the elements of the list among them. The list has
/// a reference of its own, numbered from the scope's, so a request for it gets its elements.
fn fresh_scope_variables(reference: i64, text: &str) -> Value {
    match reference {
        1000..=1999 => json!({"variables": [
            {"name": "text", "value": text, "type": "String", "variablesReference": 0, "evaluateName": "text"},
            {"name": "items", "value": "ArrayList (2)", "type": "ArrayList", "variablesReference": reference + 2000, "evaluateName": "items"},
        ]}),
        3000..=3999 => json!({"variables": [
            {"name": "0", "value": "\"a\"", "type": "String", "variablesReference": 0, "evaluateName": "items.get(0)"},
            {"name": "1", "value": "\"b\"", "type": "String", "variablesReference": 0, "evaluateName": "items.get(1)"},
        ]}),
        _ => json!({"variables": []}),
    }
}

/// The number the fixture keeps for the object a name denotes, when the expression is an
/// identity question of the scenario of reused handles.
fn identity_of(expression: &str) -> Option<i64> {
    let name = expression
        .strip_prefix("identityHashCode(")?
        .strip_suffix(')')?
        .trim();
    match name {
        "a" | "same" => Some(1001),
        "b" => Some(1002),
        "other" => Some(1003),
        _ => Some(42),
    }
}

/// The console text of a log message: an expression in braces becomes the value of the
/// fixture, as an adapter that supports logpoints substitutes it.
fn log_text(message: &str) -> String {
    let mut text = String::new();
    let mut rest = message;
    while let Some(start) = rest.find('{') {
        text.push_str(&rest[..start]);
        let Some(end) = rest[start + 1..].find('}') else {
            text.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let expression = &rest[start + 1..start + 1 + end];
        text.push_str(fixture_value(expression));
        rest = &rest[start + 1 + end + 1..];
    }
    text.push_str(rest);
    text.push('\n');
    text
}

/// The value the fixture gives an expression of a log message.
fn fixture_value(expression: &str) -> &'static str {
    if expression.contains("text") {
        "\"hello\""
    } else if expression.contains("items") {
        "ArrayList (2)"
    } else {
        "42"
    }
}

fn respond(
    writer: &mut TcpStream,
    seq: i64,
    request_seq: i64,
    command: &str,
    body: Value,
) -> std::io::Result<()> {
    write_message(
        writer,
        &json!({
            "seq": seq,
            "type": "response",
            "request_seq": request_seq,
            "success": true,
            "command": command,
            "body": body,
        }),
    )
}

fn respond_error(
    writer: &mut TcpStream,
    seq: i64,
    request_seq: i64,
    command: &str,
    message: &str,
) -> std::io::Result<()> {
    write_message(
        writer,
        &json!({
            "seq": seq,
            "type": "response",
            "request_seq": request_seq,
            "success": false,
            "command": command,
            "message": message,
        }),
    )
}

fn event(writer: &mut TcpStream, seq: i64, name: &str, body: Value) -> std::io::Result<()> {
    write_message(
        writer,
        &json!({"seq": seq, "type": "event", "event": name, "body": body}),
    )
}

fn write_message(writer: &mut TcpStream, message: &Value) -> std::io::Result<()> {
    let body = message.to_string();
    write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    writer.flush()
}

fn read_message(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Value>> {
    let mut length = 0;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line.trim().is_empty() {
            break;
        }
        if let Some(value) = line
            .trim()
            .strip_prefix("Content-Length:")
            .and_then(|value| value.trim().parse().ok())
        {
            length = value;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scenario_answers_the_opening_requests() {
        let server = MockDap::start().unwrap();
        let stream = TcpStream::connect(server.address()).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        write_message(
            &mut writer,
            &json!({"seq": 1, "type": "request", "command": "initialize"}),
        )
        .unwrap();
        let response = read_message(&mut reader).unwrap().unwrap();
        assert_eq!(response["request_seq"], 1);
        let event = read_message(&mut reader).unwrap().unwrap();
        assert_eq!(event["event"], "initialized");

        write_message(
            &mut writer,
            &json!({"seq": 2, "type": "request", "command": "threads"}),
        )
        .unwrap();
        let response = read_message(&mut reader).unwrap().unwrap();
        assert_eq!(response["request_seq"], 2);
        assert_eq!(response["success"], true);
        assert_eq!(response["body"]["threads"][0]["name"], "main");

        drop(writer);
        drop(reader);
        server.join();
    }
}
