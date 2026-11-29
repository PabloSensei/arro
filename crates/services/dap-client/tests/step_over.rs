//! The step over of the window against a scripted adapter. A stop of another thread on a line of
//! the step, and a stop of the stepping thread in a deeper frame, pass the step: their thread goes
//! on and the window sees nothing. A stop at the own depth ends the step, and a breakpoint of the
//! user ends it too. Every snapshot of the session is read, so a stop the window must not see is
//! caught even when a later snapshot hides it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use dap_client::{BreakpointSpec, Command, DebugState, Launch, Snapshot};
use lang_fixture::{MockDap, ScriptedStop};
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(10);
const FILE: &str = "C:/fixture/demo.sample";

/// Reads snapshots until `done` accepts one. Returns every snapshot read, the accepted one last.
fn read_until(
    snapshots: &Receiver<Arc<Snapshot>>,
    mut done: impl FnMut(&Snapshot) -> bool,
) -> Vec<Arc<Snapshot>> {
    let started = Instant::now();
    let mut seen = Vec::new();
    loop {
        let left = LIMIT.checked_sub(started.elapsed()).unwrap_or_default();
        match snapshots.recv_timeout(left) {
            Ok(snapshot) => {
                let finished = done(&snapshot);
                seen.push(snapshot);
                if finished {
                    return seen;
                }
            }
            Err(RecvTimeoutError::Timeout) => panic!("the session did not get there in time"),
            Err(RecvTimeoutError::Disconnected) => panic!("the session ended too early"),
        }
    }
}

fn stopped(snapshot: &Snapshot, reason: &str) -> bool {
    matches!(&snapshot.state, DebugState::Stopped { reason: found } if found == reason)
}

/// The arguments of every request of `command` the adapter received, in order.
fn arguments_of(server: &MockDap, command: &str) -> Vec<Value> {
    server
        .requests()
        .into_iter()
        .filter(|request| request["command"] == command)
        .map(|request| request["arguments"].clone())
        .collect()
}

/// The step over of the window that runs to `lines` of the demo file.
fn step_over(lines: &[u32]) -> Command {
    Command::StepOver {
        groups: vec![(PathBuf::from(FILE), lines.to_vec())],
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn step_over_passes_a_stop_of_another_thread_on_a_line_of_the_step() {
    let server = MockDap::start_with_script(
        FILE,
        true,
        vec![
            ScriptedStop::breakpoint(1, true, &[10, 20]),
            // The worker thread reaches a line of the step first.
            ScriptedStop::breakpoint(2, true, &[12, 30]),
            // The stepping thread reaches its line in its own frame.
            ScriptedStop::breakpoint(1, true, &[12, 20]),
        ],
    )
    .unwrap();
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (snapshots, incoming) = channel();
    let launch = Launch {
        address: server.address().to_owned(),
        adapter_id: "fixture".into(),
        name: "fixture".into(),
        ..Launch::default()
    };
    let running = tokio::spawn(dap_client::run(launch, receiver, snapshots));

    read_until(&incoming, |snapshot| stopped(snapshot, "breakpoint"));
    commands.send(step_over(&[12, 20])).unwrap();
    let seen = read_until(&incoming, |snapshot| stopped(snapshot, "step"));

    let end = seen.last().unwrap();
    assert_eq!(
        end.stops, 2,
        "the passed stop of the worker is no stop of the window"
    );
    assert_eq!(end.current_thread, Some(1));
    assert!(
        seen.iter()
            .all(|snapshot| snapshot.frames.iter().all(|frame| frame.line != 30)),
        "the window never shows the worker stopped on a line of the step"
    );
    let resumed = arguments_of(&server, "continue");
    assert_eq!(
        resumed.len(),
        2,
        "the step and the passed stop resume the program"
    );
    assert_eq!(
        resumed[1],
        json!({"threadId": 2}),
        "the adapter stopped every thread, so the worker resumes with all of them"
    );

    commands.send(Command::Disconnect).unwrap();
    running.await.unwrap().unwrap();
    server.join();
}

/// The method calls itself: the stepping thread stops on a line of the step one frame deeper
/// than the step started, and the step ends at its own depth.
async fn a_deeper_frame_of_the_stepping_thread_is_passed(total_frames: bool) {
    let server = MockDap::start_with_script(
        FILE,
        total_frames,
        vec![
            ScriptedStop::breakpoint(1, false, &[10, 20]),
            ScriptedStop::breakpoint(1, false, &[12, 12, 20]),
            ScriptedStop::breakpoint(1, false, &[12, 20]),
        ],
    )
    .unwrap();
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (snapshots, incoming) = channel();
    let launch = Launch {
        address: server.address().to_owned(),
        adapter_id: "fixture".into(),
        name: "fixture".into(),
        ..Launch::default()
    };
    let running = tokio::spawn(dap_client::run(launch, receiver, snapshots));

    read_until(&incoming, |snapshot| stopped(snapshot, "breakpoint"));
    commands.send(step_over(&[12, 20])).unwrap();
    let seen = read_until(&incoming, |snapshot| stopped(snapshot, "step"));

    let end = seen.last().unwrap();
    assert_eq!(end.stops, 2, "the deeper stop is no stop of the window");
    assert!(
        seen.iter().all(|snapshot| snapshot.frames.len() != 3),
        "the window never shows the stack of the deeper call"
    );
    let resumed = arguments_of(&server, "continue");
    assert_eq!(
        resumed.len(),
        2,
        "the step and the deeper stop resume the program"
    );
    assert_eq!(
        resumed[1],
        json!({"threadId": 1, "singleThread": true}),
        "the adapter stopped only the stepping thread, so only it resumes"
    );

    commands.send(Command::Disconnect).unwrap();
    running.await.unwrap().unwrap();
    server.join();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn step_over_passes_a_deeper_frame_of_the_stepping_thread() {
    a_deeper_frame_of_the_stepping_thread_is_passed(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn step_over_passes_a_deeper_frame_when_the_adapter_gives_no_total() {
    a_deeper_frame_of_the_stepping_thread_is_passed(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn step_over_ends_at_the_own_depth_with_the_reason_step() {
    let server = MockDap::start_with_script(
        FILE,
        true,
        vec![
            ScriptedStop::breakpoint(1, false, &[10, 20]),
            ScriptedStop::breakpoint(1, false, &[12, 20]),
        ],
    )
    .unwrap();
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (snapshots, incoming) = channel();
    let launch = Launch {
        address: server.address().to_owned(),
        adapter_id: "fixture".into(),
        name: "fixture".into(),
        ..Launch::default()
    };
    let running = tokio::spawn(dap_client::run(launch, receiver, snapshots));

    read_until(&incoming, |snapshot| stopped(snapshot, "breakpoint"));
    commands.send(step_over(&[12, 20])).unwrap();
    let seen = read_until(&incoming, |snapshot| stopped(snapshot, "step"));

    let end = seen.last().unwrap();
    assert_eq!(end.stops, 2);
    assert_eq!(end.current_thread, Some(1));
    assert_eq!(
        arguments_of(&server, "continue").len(),
        1,
        "the step ends at its own stop, so nothing resumes"
    );

    commands.send(Command::Disconnect).unwrap();
    running.await.unwrap().unwrap();
    server.join();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn step_over_shows_a_breakpoint_of_the_user_on_another_thread() {
    let server = MockDap::start_with_script(
        FILE,
        true,
        vec![
            ScriptedStop::breakpoint(1, false, &[10, 20]),
            // The worker thread stops on a line of the step where the user has a breakpoint.
            ScriptedStop::breakpoint(2, true, &[12, 30]),
        ],
    )
    .unwrap();
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (snapshots, incoming) = channel();
    let launch = Launch {
        address: server.address().to_owned(),
        adapter_id: "fixture".into(),
        name: "fixture".into(),
        breakpoints: vec![BreakpointSpec {
            file: PathBuf::from(FILE),
            line: 12,
            ..BreakpointSpec::default()
        }],
        ..Launch::default()
    };
    let running = tokio::spawn(dap_client::run(launch, receiver, snapshots));

    read_until(&incoming, |snapshot| stopped(snapshot, "breakpoint"));
    commands.send(step_over(&[12, 20])).unwrap();
    let seen = read_until(&incoming, |snapshot| {
        stopped(snapshot, "breakpoint") && snapshot.stops == 2
    });

    let end = seen.last().unwrap();
    assert_eq!(end.current_thread, Some(2), "the stop of the user is shown");
    assert_eq!(
        arguments_of(&server, "continue").len(),
        1,
        "the worker is not resumed: its stop is the window's"
    );

    commands.send(Command::Disconnect).unwrap();
    running.await.unwrap().unwrap();
    server.join();
}

/// A breakpoint of the user on a line of the step does not change the end of the step at its own
/// depth: the stepping thread stops there in the frame the step started in, and the reason is
/// `step`, as without the breakpoint.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn step_over_ends_on_a_user_breakpoint_at_the_own_depth() {
    let server = MockDap::start_with_script(
        FILE,
        true,
        vec![
            ScriptedStop::breakpoint(1, false, &[10, 20]),
            ScriptedStop::breakpoint(1, false, &[12, 20]),
        ],
    )
    .unwrap();
    let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (snapshots, incoming) = channel();
    let launch = Launch {
        address: server.address().to_owned(),
        adapter_id: "fixture".into(),
        name: "fixture".into(),
        breakpoints: vec![BreakpointSpec {
            file: PathBuf::from(FILE),
            line: 12,
            ..BreakpointSpec::default()
        }],
        ..Launch::default()
    };
    let running = tokio::spawn(dap_client::run(launch, receiver, snapshots));

    read_until(&incoming, |snapshot| stopped(snapshot, "breakpoint"));
    commands.send(step_over(&[12, 20])).unwrap();
    let seen = read_until(&incoming, |snapshot| stopped(snapshot, "step"));

    let end = seen.last().unwrap();
    assert_eq!(end.stops, 2, "the step ends at its own stop");
    assert_eq!(end.current_thread, Some(1));
    assert_eq!(
        arguments_of(&server, "continue").len(),
        1,
        "the step ends at its own stop, so nothing resumes"
    );

    commands.send(Command::Disconnect).unwrap();
    running.await.unwrap().unwrap();
    server.join();
}
