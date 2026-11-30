//! The value of a boxed type in the Variables list, on a scripted adapter: the text of the
//! value stands in the row of the variable itself, a child the adapter names keeps its
//! name, and the events the adapter sends on its way to the stop leave no empty line in the
//! console of the program.
//!
//! `cargo test -p panels window_tests_debug_values_boxed`

#![cfg(windows)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dap_client::{DebugService, DebugState, Debugger, Launch, ValueShape};
use proc_sup::ProcessSpec;
use serde_json::{Value, json};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::Workspace;

use crate::debug::DebugPanel;
use crate::window_tests::{draw, open_window, sample_project};
use crate::window_tests_debug_actions::{debug_panel, shown};

/// How long a test waits for the panel, the adapter or the program.
const LIMIT: Duration = Duration::from_secs(20);
/// One turn of the simulated clock: the panels poll every 50 ms.
const TICK: Duration = Duration::from_millis(50);

fn wait_for(
    cx: &mut TestAppContext,
    what: &str,
    mut check: impl FnMut(&mut TestAppContext) -> bool,
) {
    let started = Instant::now();
    loop {
        if check(cx) {
            return;
        }
        assert!(
            started.elapsed() < LIMIT,
            "the test waited for {what} in vain"
        );
        std::thread::sleep(Duration::from_millis(10));
        cx.executor().advance_clock(TICK);
        cx.run_until_parked();
    }
}

/// A debug adapter with one stop: a frame on `source` with a boxed `ownerId` whose value
/// the adapter details in a child without a name, a boxed `count` whose value is the field
/// `value`, and the events the debug plugin sends before a class is loaded.
struct Adapter {
    address: String,
    thread: Option<JoinHandle<()>>,
}

impl Adapter {
    fn start(source: PathBuf) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?.to_string();
        let thread = thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                let _ = serve(stream, &source);
            }
        });
        Ok(Self {
            address,
            thread: Some(thread),
        })
    }

    fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        // A dropped adapter leaves its thread waiting for the next request; joining here
        // would hang a test that failed early.
        drop(self.thread.take());
    }
}

fn read_message(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(text) = line.strip_prefix("Content-Length:") {
            length = text.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = length else {
        return Ok(None);
    };
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body).ok())
}

fn send(writer: &mut TcpStream, message: &Value) -> std::io::Result<()> {
    let body = message.to_string();
    write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    writer.flush()
}

struct Wire {
    writer: TcpStream,
    seq: i64,
}

impl Wire {
    fn respond(&mut self, request: i64, command: &str, body: Value) {
        self.seq += 1;
        let message = json!({
            "seq": self.seq,
            "type": "response",
            "request_seq": request,
            "success": true,
            "command": command,
            "body": body,
        });
        let _ = send(&mut self.writer, &message);
    }

    fn event(&mut self, name: &str, body: Value) {
        self.seq += 1;
        let message = json!({"seq": self.seq, "type": "event", "event": name, "body": body});
        let _ = send(&mut self.writer, &message);
    }
}

/// Serves one debug session. The breakpoint events and the output event of the startup copy
/// what the plugin sends for a class it loads: a verified breakpoint with an empty message,
/// and an output with a place but no text.
fn serve(stream: TcpStream, source: &Path) -> std::io::Result<()> {
    let writer = stream.try_clone()?;
    let mut wire = Wire { writer, seq: 0 };
    let mut reader = BufReader::new(stream);
    while let Some(message) = read_message(&mut reader)? {
        let command = message["command"].as_str().unwrap_or_default().to_owned();
        let request = message["seq"].as_i64().unwrap_or(0);
        let place = json!({"name": "main.txt", "path": source.to_string_lossy()});
        match command.as_str() {
            "initialize" => {
                wire.respond(
                    request,
                    "initialize",
                    json!({"supportsConfigurationDoneRequest": true}),
                );
                wire.event("initialized", json!({}));
            }
            "attach" | "launch" => {
                wire.respond(request, &command, json!({}));
                wire.event(
                    "process",
                    json!({"name": "fixture", "systemProcessId": 4242}),
                );
            }
            "setBreakpoints" => {
                wire.respond(
                    request,
                    "setBreakpoints",
                    json!({"breakpoints": [{"verified": true}]}),
                );
                wire.event(
                    "breakpoint",
                    json!({
                        "reason": "changed",
                        "breakpoint": {
                            "id": 1,
                            "verified": true,
                            "line": 67,
                            "message": "",
                            "source": place,
                        },
                    }),
                );
                wire.event(
                    "output",
                    json!({
                        "category": "stdout",
                        "output": "",
                        "source": place,
                        "line": 67,
                    }),
                );
            }
            "configurationDone" => {
                wire.respond(request, "configurationDone", json!({}));
                wire.event(
                    "output",
                    json!({"category": "stdout", "output": "hello from the program\n"}),
                );
                wire.event(
                    "stopped",
                    json!({"reason": "breakpoint", "threadId": 1, "allThreadsStopped": true}),
                );
            }
            "threads" => {
                wire.respond(
                    request,
                    "threads",
                    json!({"threads": [{"id": 1, "name": "main"}]}),
                );
            }
            "stackTrace" => {
                wire.respond(
                    request,
                    "stackTrace",
                    json!({"stackFrames": [{
                        "id": 11,
                        "name": "demo.Main.find",
                        "source": place,
                        "line": 67,
                        "column": 1,
                    }]}),
                );
            }
            "scopes" => {
                wire.respond(
                    request,
                    "scopes",
                    json!({"scopes": [
                        {"name": "Local", "variablesReference": 100, "expensive": false},
                    ]}),
                );
            }
            "variables" => {
                let reference = message["arguments"]["variablesReference"]
                    .as_i64()
                    .unwrap_or(0);
                let body = match reference {
                    100 => json!({"variables": [
                        {
                            "name": "ownerId",
                            "value": "Integer@56",
                            "type": "Integer",
                            "variablesReference": 56,
                            "evaluateName": "ownerId",
                        },
                        {
                            "name": "count",
                            "value": "Integer@57",
                            "type": "Integer",
                            "variablesReference": 57,
                            "evaluateName": "count",
                        },
                    ]}),
                    // The details of a boxed value: a child with no name of its own.
                    56 => json!({"variables": [
                        {"name": "", "value": "Integer@56 \"1\"", "type": "", "variablesReference": 0},
                    ]}),
                    // The field of the box, named by the adapter.
                    57 => json!({"variables": [
                        {
                            "name": "value",
                            "value": "1",
                            "type": "int",
                            "variablesReference": 0,
                            "evaluateName": "count.value",
                        },
                    ]}),
                    _ => json!({"variables": []}),
                };
                wire.respond(request, "variables", body);
            }
            "disconnect" => {
                wire.respond(request, "disconnect", json!({}));
                wire.event("terminated", json!({}));
                break;
            }
            _ => wire.respond(request, &command, json!({})),
        }
    }
    Ok(())
}

/// The session of one adapter, with the boxed type the scripted adapter sends.
struct ScriptedService {
    runtime: tokio::runtime::Runtime,
    server: Mutex<Option<Adapter>>,
    source: PathBuf,
}

impl ScriptedService {
    fn new(source: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("the test runtime starts"),
            server: Mutex::new(None),
            source,
        })
    }

    fn session(&self) -> Result<Debugger, String> {
        let adapter = Adapter::start(self.source.clone()).map_err(|error| error.to_string())?;
        let address = adapter.address.clone();
        *self
            .server
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(adapter);
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        let (snapshots, incoming) = std::sync::mpsc::channel();
        let launch = Launch {
            address,
            adapter_id: "fixture".into(),
            name: "DebugProbe".into(),
            boxed_values: vec![("Integer".to_owned(), ValueShape::Number)],
            ..Launch::default()
        };
        self.runtime.spawn(async move {
            let _ = dap_client::run(launch, receiver, snapshots).await;
        });
        Ok(Debugger::new(commands, incoming))
    }

    fn join(&self) {
        if let Some(adapter) = self
            .server
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            adapter.join();
        }
    }
}

impl DebugService for ScriptedService {
    fn start(
        &self,
        _program: ProcessSpec,
        _name: String,
        _entry: Option<PathBuf>,
        _breakpoints: Vec<dap_client::BreakpointSpec>,
        _watch: Vec<String>,
        _exception_filters: Vec<String>,
    ) -> Result<Debugger, String> {
        self.session()
    }

    fn attach(
        &self,
        _host: String,
        _port: u16,
        _name: String,
        _project: Option<String>,
        _breakpoints: Vec<dap_client::BreakpointSpec>,
        _watch: Vec<String>,
        _exception_filters: Vec<String>,
    ) -> Result<Debugger, String> {
        self.session()
    }
}

/// Opens the project and starts the scripted session, then waits for its stop.
fn stop_at_start(
    cx: &mut TestAppContext,
    name: &str,
) -> (WindowHandle<Workspace>, Arc<ScriptedService>) {
    let root = sample_project(name);
    let source = root.join("src").join("main.txt");
    let window = open_window(cx, root);
    cx.run_until_parked();
    draw(cx, window);
    let service = ScriptedService::new(source);
    let debug = debug_panel(cx);
    debug
        .update(cx, |panel, cx| {
            panel.start_attach(
                service.clone(),
                "127.0.0.1".to_owned(),
                0,
                "DebugProbe".to_owned(),
                None,
                cx,
            )
        })
        .expect("the scripted session starts");
    wait_for(cx, "the first stop", |cx| {
        matches!(
            debug.read_with(cx, |panel, _| panel.snapshot().state.clone()),
            DebugState::Stopped { .. }
        )
    });
    wait_for(cx, "the variables of the stop", |cx| {
        let snapshot = debug.read_with(cx, |panel, _| panel.snapshot().clone());
        snapshot
            .variables
            .get(&100)
            .is_some_and(|variables| variables.len() == 2)
    });
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(workspace::DEBUG_TOOL, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    (window, service)
}

fn shown_text(panel: &DebugPanel, name: &str) -> String {
    let pieces = panel
        .variable_pieces_for_test(100, name)
        .unwrap_or_default();
    pieces.into_iter().map(|piece| piece.text).collect()
}

/// Stops the session and waits until the scripted adapter is free again.
fn end_session(
    cx: &mut TestAppContext,
    debug: &gpui::Entity<DebugPanel>,
    service: &ScriptedService,
) {
    debug.update(cx, |panel, cx| panel.stop(cx));
    wait_for(cx, "the end of the session", |cx| {
        debug.read_with(cx, |panel, _| panel.snapshot().state.clone()) == DebugState::Terminated
    });
    service.join();
}

#[ui_kit::gpui::test]
fn a_boxed_value_stands_in_the_row_of_the_variable_and_leaves_no_nameless_child(
    cx: &mut TestAppContext,
) {
    let (window, service) = stop_at_start(cx, "debug-boxed-value");
    let debug = debug_panel(cx);
    let snapshot = debug.read_with(cx, |panel, _| panel.snapshot().clone());
    let owner = snapshot
        .variables
        .get(&100)
        .and_then(|variables| variables.iter().find(|variable| variable.name == "ownerId"))
        .cloned()
        .expect("the boxed parameter of the frame");
    assert_eq!(
        owner.value, "Integer@56 \"1\"",
        "the text of the box is in the row of the variable"
    );
    assert_eq!(
        owner.reference, 0,
        "the details child is not a variable of its own"
    );
    let text = debug.read_with(cx, |panel, _| shown_text(panel, "ownerId"));
    assert_eq!(text, "{Integer@56} 1", "the value follows the identity");
    assert!(shown(cx, window, "var-ownerId"));
    assert!(
        !shown(cx, window, "var-"),
        "a child without a name is not drawn"
    );
    end_session(cx, &debug, &service);
}

#[ui_kit::gpui::test]
fn a_child_of_a_box_that_the_adapter_names_keeps_its_name(cx: &mut TestAppContext) {
    let (window, service) = stop_at_start(cx, "debug-boxed-child");
    let debug = debug_panel(cx);
    let snapshot = debug.read_with(cx, |panel, _| panel.snapshot().clone());
    let count = snapshot
        .variables
        .get(&100)
        .and_then(|variables| variables.iter().find(|variable| variable.name == "count"))
        .cloned()
        .expect("the second boxed value of the frame");
    assert_eq!(count.value, "Integer@57 1", "the field gives the value");
    assert_eq!(count.reference, 57, "the named child stays a child");

    debug.update(cx, |panel, cx| panel.expand(57, cx));
    wait_for(cx, "the field of the box", |cx| {
        debug
            .read_with(cx, |panel, _| panel.snapshot().variables.get(&57).cloned())
            .is_some_and(|variables| variables.iter().any(|variable| variable.name == "value"))
    });
    draw(cx, window);
    assert!(
        shown(cx, window, "var-value"),
        "the child row has the name the adapter gave"
    );
    end_session(cx, &debug, &service);
}

#[ui_kit::gpui::test]
fn an_empty_output_and_an_empty_breakpoint_message_write_no_line(cx: &mut TestAppContext) {
    let (_window, service) = stop_at_start(cx, "debug-empty-events");
    let debug = debug_panel(cx);
    let lines = debug.read_with(cx, |panel, _| panel.console_lines());
    assert!(
        lines
            .iter()
            .any(|line| line.contains("hello from the program")),
        "the output of the program is there: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("main.txt")),
        "the place of a breakpoint or of an empty output writes no line: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.ends_with(':')),
        "no line ends with the empty message of a breakpoint: {lines:?}"
    );
    end_session(cx, &debug, &service);
}
