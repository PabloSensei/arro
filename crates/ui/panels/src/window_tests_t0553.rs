//! T-0553: the requests of the HTTP Response window run on a thread of their own. A slow
//! server holds nothing but that thread, so the jobs of the background executor of the
//! window keep running while an answer is missing, and Stop still ends the request.

#![cfg(all(test, windows))]

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::Workspace;

use crate::http::ActiveHttp;
use crate::window_tests::{click, draw, open_path, open_window, scratch};

const LIMIT: Duration = Duration::from_secs(20);

/// How the server answers the requests it receives.
#[derive(Clone, Copy)]
enum Reply {
    /// A short answer with the path in the body.
    Answer,
    /// The head of a long body and then one byte at a time: the client keeps reading, so
    /// Stop reaches it between two pieces, while the answer never ends on its own.
    Trickle,
}

/// A server on `127.0.0.1` with a port of its own.
struct Server {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    accepted: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(reply: Reply) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let accepted = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stopped = stop.clone();
        let seen = accepted.clone();
        let log = requests.clone();
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        seen.store(true, Ordering::SeqCst);
                        answer(stream, reply, &log, &stopped);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            address,
            stop,
            accepted,
            thread: Some(thread),
            requests,
        }
    }

    fn host(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Whether a connection reached the server at all.
    fn accepted(&self) -> bool {
        self.accepted.load(Ordering::SeqCst)
    }

    fn requests(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

fn answer(mut stream: TcpStream, reply: Reply, log: &Mutex<Vec<String>>, stop: &AtomicBool) {
    stream.set_nonblocking(false).ok();
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let path = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    loop {
        let mut header = String::new();
        match reader.read_line(&mut header) {
            Ok(0) => break,
            Ok(_) if header.trim().is_empty() => break,
            Ok(_) => {}
            Err(_) => return,
        }
    }
    log.lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(path.clone());
    match reply {
        Reply::Answer => {
            let body = format!("answer {path}");
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).ok();
            stream.write_all(body.as_bytes()).ok();
            stream.flush().ok();
        }
        Reply::Trickle => {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 1000000\r\nConnection: close\r\n\r\n";
            stream.write_all(head.as_bytes()).ok();
            stream.flush().ok();
            for _ in 0..5000 {
                if stop.load(Ordering::Relaxed) || stream.write_all(b"x").is_err() {
                    break;
                }
                stream.flush().ok();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    stream.shutdown(std::net::Shutdown::Both).ok();
}

/// A folder of its own with one request file holding `text`.
fn project(name: &str, text: &str) -> (PathBuf, PathBuf, String) {
    let root = scratch(name);
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("api.http");
    std::fs::write(&file, text).unwrap();
    (root, file, text.to_owned())
}

fn panel(cx: &TestAppContext) -> gpui::Entity<crate::http::HttpPanel> {
    cx.read(|cx| cx.global::<ActiveHttp>().0.clone())
}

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
        assert!(started.elapsed() < LIMIT, "waited for {what} in vain");
        std::thread::sleep(Duration::from_millis(10));
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
}

/// Draws frames until the element with a debug selector is on screen. A tool window
/// slides into its dock over a few frames of the real clock.
fn wait_for_element(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) {
    let started = Instant::now();
    loop {
        draw(cx, window);
        let found = VisualTestContext::from_window(window.into(), cx)
            .debug_bounds(selector)
            .is_some();
        if found {
            return;
        }
        assert!(started.elapsed() < LIMIT, "no element {selector} on screen");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

#[ui_kit::gpui::test]
fn a_slow_request_holds_no_job_of_the_background_executor_and_stops(cx: &mut TestAppContext) {
    let server = Server::start(Reply::Trickle);
    let text = format!("### Slow\nGET {}/slow\n", server.host());
    let (root, file, text) = project("http-slow-t0553", &text);
    let window = open_window(cx, root.clone());
    open_path(cx, window, &file);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| {
        panel.run(file.clone(), text.clone(), Some(1), cx)
    });

    // The request is on a thread of its own: it reaches the server before the window runs
    // a single task.
    let started = Instant::now();
    while !server.accepted() {
        assert!(
            started.elapsed() < LIMIT,
            "the request never left the window without a turn of the executor"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // A job of the background executor runs while the answer is still missing.
    let flag = Arc::new(AtomicBool::new(false));
    let set = flag.clone();
    let _job = cx
        .background_executor
        .spawn(async move { set.store(true, Ordering::SeqCst) });
    let started = Instant::now();
    while !flag.load(Ordering::SeqCst) {
        assert!(
            started.elapsed() < LIMIT,
            "the slow request holds the background executor"
        );
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert!(
        panel.read_with(cx, |panel, _| panel.is_running()),
        "the slow request is still in flight"
    );

    wait_for(cx, "the server to read the request", |_| {
        server.requests().len() == 1
    });

    // Stop from the toolbar of the open window.
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(workspace::HTTP_TOOL, window, cx);
        })
        .unwrap();
    draw(cx, window);
    wait_for_element(cx, window, "http-stop");
    click(cx, window, "http-stop");
    wait_for(cx, "the stopped request", |cx| {
        !panel.read_with(cx, |panel, _| panel.is_running())
    });
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.error_text().map(str::to_owned)),
        Some("The request was stopped".to_owned())
    );
    assert!(
        panel
            .read_with(cx, |panel, _| panel.status_text())
            .is_none()
    );
}

#[ui_kit::gpui::test]
fn a_request_reaches_a_local_server(cx: &mut TestAppContext) {
    let server = Server::start(Reply::Answer);
    let text = format!("### One\nGET {}/one\n", server.host());
    let (root, file, text) = project("http-answer-t0553", &text);
    open_window(cx, root);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| panel.run(file, text, Some(1), cx));

    wait_for(cx, "the answer", |cx| {
        panel.read_with(cx, |panel, _| panel.status_text().is_some())
    });
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.status_text()),
        Some("200 OK".to_owned())
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.body_text().map(str::to_owned)),
        Some("answer /one".to_owned())
    );
    assert_eq!(server.requests(), ["/one"]);
    assert!(panel.read_with(cx, |panel, _| panel.history().len()) >= 1);
}

#[ui_kit::gpui::test]
fn run_all_requests_reaches_the_server_one_by_one(cx: &mut TestAppContext) {
    let server = Server::start(Reply::Answer);
    let text = format!(
        "### One\nGET {0}/one\n\n### Two\nGET {0}/two\n",
        server.host()
    );
    let (root, file, text) = project("http-all-t0553", &text);
    open_window(cx, root);
    let panel = panel(cx);
    panel.update(cx, |panel, cx| panel.run(file, text, None, cx));

    wait_for(cx, "both answers", |cx| {
        server.requests().len() == 2 && panel.read_with(cx, |panel, _| !panel.is_running())
    });
    assert_eq!(server.requests(), ["/one", "/two"]);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.body_text().map(str::to_owned)),
        Some("answer /two".to_owned())
    );
    assert!(panel.read_with(cx, |panel, _| panel.history().len()) >= 2);
}
