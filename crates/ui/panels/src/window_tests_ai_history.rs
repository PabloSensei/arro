//! Sent-message history of the message box of the AI panel in a drawn window: the arrows
//! walk the messages the mock session took and return the draft, while an open mention list
//! keeps the arrows for its candidates.

use std::path::PathBuf;

use ui_kit::gpui;
use ui_kit::gpui::{Entity, TestAppContext, WindowHandle};
use workspace::{AI_TOOL, Workspace};

use crate::agents::{ActiveAgents, AgentKind, AgentsPanel};
use crate::window_tests::{draw, open_window, press, sample_project, type_text, wait_for_signal};
use crate::window_tests_cached_views::show_tool;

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

fn start_mock(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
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
}

fn composer_text(cx: &TestAppContext) -> String {
    panel(cx).read_with(cx, |panel, _| panel.composer.text.clone())
}

fn candidates(cx: &TestAppContext) -> usize {
    panel(cx).read_with(cx, |panel, cx| {
        let files = panel.files.read(cx).clone();
        panel
            .composer
            .candidates(&panel.root, files.as_slice())
            .len()
    })
}

fn chosen(cx: &TestAppContext) -> usize {
    panel(cx).read_with(cx, |panel, _| panel.composer.chosen)
}

fn send_typed(cx: &mut TestAppContext, window: WindowHandle<Workspace>, text: &str) {
    type_text(cx, window, text);
    press(cx, window, "enter");
    draw(cx, window);
    assert!(
        composer_text(cx).is_empty(),
        "the sent message leaves the box"
    );
}

#[gpui::test]
fn up_and_down_walk_the_sent_messages_and_return_the_draft(cx: &mut TestAppContext) {
    let (window, _root) = open(cx, "ai-history");
    start_mock(cx, window);
    show_tool(cx, window, AI_TOOL);

    send_typed(cx, window, "first question");
    send_typed(cx, window, "second question");

    press(cx, window, "up");
    assert_eq!(composer_text(cx), "second question");
    press(cx, window, "up");
    assert_eq!(composer_text(cx), "first question");
    press(cx, window, "up");
    assert_eq!(
        composer_text(cx),
        "first question",
        "the oldest message stays in the box"
    );
    press(cx, window, "down");
    assert_eq!(composer_text(cx), "second question");
    press(cx, window, "down");
    assert_eq!(composer_text(cx), "", "the empty draft comes back");
    press(cx, window, "down");
    assert_eq!(composer_text(cx), "", "nothing newer than the draft");

    // History works from a multiline draft as well, and Down gives the draft back.
    type_text(cx, window, "line one");
    press(cx, window, "shift-enter");
    type_text(cx, window, "line two");
    assert_eq!(composer_text(cx), "line one\nline two");
    press(cx, window, "up");
    assert_eq!(composer_text(cx), "second question");
    press(cx, window, "down");
    assert_eq!(composer_text(cx), "line one\nline two");

    // Editing a shown message turns it into the draft and leaves the history view.
    press(cx, window, "up");
    type_text(cx, window, "!");
    assert_eq!(composer_text(cx), "second question!");
    press(cx, window, "down");
    assert_eq!(
        composer_text(cx),
        "second question!",
        "the edited text is a draft, not a history entry"
    );
}

#[gpui::test]
fn arrows_choose_a_mention_while_the_mention_list_is_open(cx: &mut TestAppContext) {
    let (window, _root) = open(cx, "ai-history-mention");
    start_mock(cx, window);
    show_tool(cx, window, AI_TOOL);
    send_typed(cx, window, "sent message");

    type_text(cx, window, "@");
    wait_for_signal(cx, "the project files in the mention list", |cx| {
        candidates(cx) >= 2
    });
    let count = candidates(cx);
    assert_eq!(chosen(cx), 0);

    press(cx, window, "down");
    assert_eq!(composer_text(cx), "@");
    assert_eq!(chosen(cx), 1);

    press(cx, window, "up");
    assert_eq!(composer_text(cx), "@");
    assert_eq!(chosen(cx), 0);

    press(cx, window, "up");
    assert_eq!(
        composer_text(cx),
        "@",
        "the arrows stay with the mention list"
    );
    assert_eq!(chosen(cx), count - 1, "Up wraps to the last candidate");
}
