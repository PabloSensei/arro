//! A collection in the Variables list on a scripted adapter: the row of a map shows its
//! size the way IDEA does, after the identity in braces, `{HashMap@36}  size = 6`, and the
//! value after the line of the editor reads `m = HashMap@36  size = 6`.
//!
//! `cargo test -p panels window_tests_t0547`

#![cfg(windows)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dap_client::{DebugService, DebugState, Debugger, Launch};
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

/// A debug adapter with one stop whose local `m` is a map of six entries, as the debug
/// plugin of the language sends it: the identity and the size after it, `HashMap@36 size=6`.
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

/// Serves one debug session that stops on the first line of `source`.
fn serve(stream: TcpStream, source: &Path) -> std::io::Result<()> {
    let writer = stream.try_clone()?;
    let mut wire = Wire { writer, seq: 0 };
    let mut reader = BufReader::new(stream);
    while let Some(message) = read_message(&mut reader)? {
        let command = message["command"].as_str().unwrap_or_default().to_owned();
        let request = message["seq"].as_i64().unwrap_or(0);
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
            "configurationDone" => {
                wire.respond(request, "configurationDone", json!({}));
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
                        "source": {"name": "main.txt", "path": source.to_string_lossy()},
                        "line": 1,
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
                            "name": "m",
                            "value": "HashMap@36 size=6",
                            "type": "HashMap",
                            "variablesReference": 36,
                            "evaluateName": "m",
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

/// The session of one scripted adapter.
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
    wait_for(cx, "the local of the stop", |cx| {
        let snapshot = debug.read_with(cx, |panel, _| panel.snapshot().clone());
        snapshot
            .variables
            .get(&100)
            .is_some_and(|variables| variables.iter().any(|variable| variable.name == "m"))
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

fn value_text(panel: &DebugPanel, name: &str) -> String {
    panel
        .variable_pieces_for_test(100, name)
        .unwrap_or_default()
        .into_iter()
        .map(|piece| piece.text)
        .collect()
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
fn the_row_of_a_map_shows_its_size_and_so_does_the_line_of_the_editor(cx: &mut TestAppContext) {
    let (window, service) = stop_at_start(cx, "t0547-map-size");
    let debug = debug_panel(cx);
    assert!(shown(cx, window, "var-m"), "the row of the map is drawn");
    let text = debug.read_with(cx, |panel, _| value_text(panel, "m"));
    assert_eq!(text, "{HashMap@36}  size = 6");
    let inline = debug.read_with(cx, |panel, _| panel.stopped_values());
    let value = inline
        .iter()
        .find(|value| value.name == "m")
        .map(|value| value.value.clone());
    assert_eq!(value.as_deref(), Some("HashMap@36  size = 6"));
    end_session(cx, &debug, &service);
}
