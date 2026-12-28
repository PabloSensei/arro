//! Copy buttons of the chat without a window: a message of the user puts its source text on
//! the clipboard, and a tool row copies its output, or its input while it has no output. A
//! click on the Copy button of a tool row leaves the row as it was.

use std::path::PathBuf;

use agent_core::ToolStatus;
use ui_kit::gpui;
use ui_kit::gpui::{Entity, TestAppContext, WindowHandle};
use workspace::{AI_TOOL, Workspace};

use crate::agents::{ActiveAgents, AgentKind, AgentsPanel};
use crate::transcript::Item;
use crate::window_tests::{
    click, draw, open_window, sample_project, wait_for_settled_bounds, wait_for_signal,
};
use crate::window_tests_cached_views::show_tool;

const USER_TEXT: &str = "where is Main?\nand its callers";

fn panel(cx: &TestAppContext) -> Entity<AgentsPanel> {
    cx.read(|cx| cx.global::<ActiveAgents>().0.clone())
}

/// A window of the sample project that trusts the folder, so a session starts at once.
fn open(cx: &mut TestAppContext, name: &str) -> (WindowHandle<Workspace>, PathBuf) {
    let root = sample_project(name);
    let window = open_window(cx, root.clone());
    draw(cx, window);
    let state_dir = window
        .read_with(cx, |workspace, _| workspace.state_dir().to_path_buf())
        .unwrap();
    store::TrustList::new(&state_dir).trust(&root).unwrap();
    (window, root)
}

fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>, selector: &'static str) -> bool {
    let mut visual = ui_kit::gpui::VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

fn expanded(cx: &TestAppContext, id: &str) -> bool {
    panel(cx).read_with(cx, |panel, _| panel.expanded.contains(id))
}

fn set_expanded(cx: &mut TestAppContext, id: &str, open: bool) {
    let panel = panel(cx);
    cx.update(|cx| {
        panel.update(cx, |panel, cx| {
            if open {
                panel.expanded.insert(id.to_string());
            } else {
                panel.expanded.remove(id);
            }
            cx.notify();
        });
    });
}

fn clear_clipboard(cx: &mut TestAppContext) {
    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(String::new())));
}

fn clipboard(cx: &TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

fn notification(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Option<(String, String)> {
    window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap()
        .map(|(title, note)| (title.to_string(), note.to_string()))
}

#[gpui::test]
fn copy_buttons_of_a_user_message_and_tool_rows_put_their_text_on_the_clipboard(
    cx: &mut TestAppContext,
) {
    let (window, _root) = open(cx, "ai-copy");
    let panel = panel(cx);
    window
        .update(cx, |_, window, cx| {
            panel.update(cx, |panel, cx| panel.request(AgentKind::Mock, window, cx))
        })
        .unwrap();
    draw(cx, window);
    wait_for_signal(cx, "the mock session", |cx| {
        panel.read_with(cx, |panel, _| panel.entries.len() == 1)
    });
    show_tool(cx, window, AI_TOOL);
    wait_for_settled_bounds(cx, window, "agents-md");

    cx.update(|cx| {
        panel.update(cx, |panel, cx| {
            let entry = panel
                .active_entry_mut()
                .expect("the mock session is active");
            entry
                .transcript
                .items
                .push(Item::User(USER_TEXT.to_string()));
            entry.transcript.items.push(Item::Tool {
                id: "with-output".to_string(),
                title: "find_symbol".to_string(),
                input: "{\"query\":\"Main\"}".to_string(),
                status: ToolStatus::Done,
                output: Some("src/Main.txt:1:5".to_string()),
            });
            entry.transcript.items.push(Item::Tool {
                id: "without-output".to_string(),
                title: "read_file".to_string(),
                input: "src/Main.txt".to_string(),
                status: ToolStatus::Pending,
                output: None,
            });
            entry.transcript.items.push(Item::Tool {
                id: "empty-output".to_string(),
                title: "run_tests".to_string(),
                input: "cargo test".to_string(),
                status: ToolStatus::Done,
                output: Some(String::new()),
            });
            cx.notify();
        });
    });
    draw(cx, window);
    wait_for_signal(cx, "the copy buttons of the chat", |cx| {
        draw(cx, window);
        shown(cx, window, "chat-copy-user-0")
    });
    for selector in ["chat-tool-copy-1", "chat-tool-copy-2", "chat-tool-copy-3"] {
        assert!(shown(cx, window, selector), "{selector} is on screen");
    }

    // The Copy of a user message puts the message text on the clipboard.
    clear_clipboard(cx);
    click(cx, window, "chat-copy-user-0");
    draw(cx, window);
    assert_eq!(clipboard(cx).as_deref(), Some(USER_TEXT));
    let (title, _) = notification(cx, window).expect("a notification after copying a message");
    assert_eq!(title, "Copied");

    // A tool with output copies the output and stays closed.
    assert!(!expanded(cx, "with-output"));
    clear_clipboard(cx);
    click(cx, window, "chat-tool-copy-1");
    draw(cx, window);
    assert_eq!(clipboard(cx).as_deref(), Some("src/Main.txt:1:5"));
    let (title, _) = notification(cx, window).expect("a notification after copying a tool output");
    assert_eq!(title, "Copied");
    assert!(
        !expanded(cx, "with-output"),
        "Copy of a tool row does not expand it"
    );

    // A tool without output copies its input.
    clear_clipboard(cx);
    click(cx, window, "chat-tool-copy-2");
    draw(cx, window);
    assert_eq!(clipboard(cx).as_deref(), Some("src/Main.txt"));
    let (title, _) = notification(cx, window).expect("a notification after copying a tool input");
    assert_eq!(title, "Copied");
    assert!(
        !expanded(cx, "without-output"),
        "Copy of a tool row does not expand it"
    );

    // An empty output is not a copy of nothing: the input goes on the clipboard instead.
    clear_clipboard(cx);
    click(cx, window, "chat-tool-copy-3");
    draw(cx, window);
    assert_eq!(clipboard(cx).as_deref(), Some("cargo test"));
    assert!(
        !expanded(cx, "empty-output"),
        "Copy of a tool row does not expand it"
    );

    // An open tool row stays open when its Copy is clicked.
    set_expanded(cx, "with-output", true);
    draw(cx, window);
    clear_clipboard(cx);
    click(cx, window, "chat-tool-copy-1");
    draw(cx, window);
    assert_eq!(clipboard(cx).as_deref(), Some("src/Main.txt:1:5"));
    assert!(
        expanded(cx, "with-output"),
        "Copy of an open tool row keeps it open"
    );
}
