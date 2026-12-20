//! The chat of the AI panel without a window: the markdown of an agent reply is drawn as
//! its blocks, and Copy puts the source text of the reply on the clipboard.

use std::path::PathBuf;

use ui_kit::gpui;
use ui_kit::gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle};
use workspace::{AI_TOOL, Workspace};

use crate::agents::{ActiveAgents, AgentKind, AgentsPanel};
use crate::transcript::Item;
use crate::window_tests::{
    click, draw, open_window, sample_project, wait_for_settled_bounds, wait_for_signal,
};
use crate::window_tests_cached_views::show_tool;

const RESPONSE: &str =
    "## Заголовок\n\n- первый пункт\n- второй пункт\n\n```rust\nfn main() {}\n```";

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
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

#[gpui::test]
fn an_agent_reply_renders_markdown_blocks_and_copy_copies_the_source(cx: &mut TestAppContext) {
    let (window, _root) = open(cx, "ai-markdown");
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
                .push(Item::User("show the markdown".to_string()));
            entry
                .transcript
                .items
                .push(Item::Agent(RESPONSE.to_string()));
            cx.notify();
        });
    });
    draw(cx, window);
    wait_for_signal(cx, "the rendered markdown", |cx| {
        draw(cx, window);
        shown(cx, window, "chat-1-heading-0")
    });
    for selector in ["chat-1-list-0", "chat-1-code-0", "chat-1-code-lang-0"] {
        assert!(shown(cx, window, selector), "{selector} is on screen");
    }

    cx.update(|cx| cx.write_to_clipboard(ui_kit::ClipboardItem::new_string(String::new())));
    click(cx, window, "chat-copy-1");
    draw(cx, window);
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(RESPONSE));
    let notification = window
        .read_with(cx, |workspace, _| workspace.last_notification())
        .unwrap();
    assert_eq!(
        notification.map(|(title, _)| title.to_string()).as_deref(),
        Some("Copied")
    );
}
