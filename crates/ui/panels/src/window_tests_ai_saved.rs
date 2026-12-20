//! Saved ACP chats: a chat of a mock session goes to the state folder of the project, a
//! new window restores its tab read-only, and closing a tab removes its record.

use std::fs;
use std::path::{Path, PathBuf};

use agent_core::{PermissionReply, SessionStatus};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle};
use workspace::{AI_TOOL, Workspace};

use crate::agents::{ActiveAgents, AgentKind, AgentsPanel};
use crate::ai_sessions::{SessionStore, sessions_path};
use crate::window_tests::{
    draw, open_window_with_state, project_setup, sample_project, scratch, wait_for_settled_bounds,
    wait_for_signal,
};
use crate::window_tests_cached_views::show_tool;

fn panel(cx: &TestAppContext) -> gpui::Entity<AgentsPanel> {
    cx.read(|cx| cx.global::<ActiveAgents>().0.clone())
}

fn open_state(
    cx: &mut TestAppContext,
    root: &Path,
    state: &Path,
    cache: &str,
) -> WindowHandle<Workspace> {
    let window = open_window_with_state(
        cx,
        root.to_path_buf(),
        project_setup(scratch(cache)),
        state.to_path_buf(),
    );
    cx.run_until_parked();
    draw(cx, window);
    store::TrustList::new(state).trust(root).unwrap();
    window
}

fn start_saved_mock(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    let agents = panel(cx);
    window
        .update(cx, |_, window, cx| {
            agents.update(cx, |panel, cx| {
                panel.persist_mock_for_test();
                panel.request(AgentKind::Mock, window, cx)
            })
        })
        .unwrap();
    draw(cx, window);
    wait_for_signal(cx, "the mock session", |cx| {
        agents.read_with(cx, |panel, _| panel.entries.len() == 1)
    });
}

fn send(cx: &mut TestAppContext, text: &str) {
    let agents = panel(cx);
    cx.update(|cx| {
        agents.update(cx, |panel, cx| {
            panel.composer.text = text.to_string();
            panel.send(cx);
        })
    });
}

/// Sends a message, lets the permission question come and denies it, then waits until the
/// saved file has the whole turn.
fn finish_a_saved_turn(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    state: &Path,
    root: &Path,
    message: &str,
) {
    let agents = panel(cx);
    send(cx, message);
    draw(cx, window);
    wait_for_signal(cx, "the permission question", |cx| {
        draw(cx, window);
        agents.read_with(cx, |panel, _| {
            panel
                .active_entry()
                .is_some_and(|entry| entry.transcript.pending_permission().is_some())
        })
    });

    cx.update(|cx| {
        agents.update(cx, |panel, cx| panel.answer(PermissionReply::Deny, cx));
    });
    draw(cx, window);
    wait_for_signal(cx, "the end of the turn", |cx| {
        draw(cx, window);
        agents.read_with(cx, |panel, _| {
            panel.active_entry().is_some_and(|entry| {
                !entry.transcript.running && entry.transcript.pending_permission().is_none()
            })
        })
    });

    let store = SessionStore::new(state, root);
    wait_for_signal(cx, "the saved chat", |cx| {
        draw(cx, window);
        let shown = agents.read_with(cx, |panel, _| {
            panel.active_entry().map(|entry| {
                (
                    entry.transcript.title.clone(),
                    entry.transcript.items.clone(),
                )
            })
        });
        let Some((title, items)) = shown else {
            return false;
        };
        let saved = store.load();
        saved.len() == 1
            && saved[0].kind_stem == "mock"
            && saved[0].transcript().title == title
            && saved[0].transcript().items == items
    });
}

#[gpui::test]
fn a_saved_chat_comes_back_read_only_and_closing_it_removes_the_record(cx: &mut TestAppContext) {
    let root = sample_project("ai-saved-chat");
    let state = scratch("ai-saved-chat-state");
    let window = open_state(cx, &root, &state, "ai-saved-chat-cache");
    start_saved_mock(cx, window);
    finish_a_saved_turn(cx, window, &state, &root, "remember this chat");

    let agents = panel(cx);
    let expected = agents.read_with(cx, |panel, _| {
        let entry = panel.active_entry().expect("the chat is active");
        (
            entry.id,
            entry.transcript.title.clone(),
            entry.transcript.items.clone(),
        )
    });
    assert!(
        sessions_path(&state, &root).is_file(),
        "the state folder keeps the file under the key of the project"
    );

    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    let second = open_state(cx, &root, &state, "ai-saved-chat-cache-2");
    let restored = panel(cx);
    restored.read_with(cx, |panel, _| {
        assert_eq!(panel.entries.len(), 1, "one restored tab");
        let entry = panel.active_entry().expect("the restored chat is active");
        assert!(entry.is_restored(), "the tab has no live process");
        assert_eq!(entry.id, expected.0);
        assert_eq!(entry.stem(), "mock");
        assert_eq!(entry.status, SessionStatus::Done);
        assert_eq!(entry.transcript.title, expected.1);
        assert_eq!(entry.transcript.items, expected.2);
        assert!(!entry.transcript.running);
        assert!(!panel.input_ready(), "the restored chat takes no input");
    });

    show_tool(cx, second, AI_TOOL);
    wait_for_settled_bounds(cx, second, "chat-ended");
    draw(cx, second);
    let mut visual = VisualTestContext::from_window(second.into(), cx);
    assert!(
        visual.debug_bounds("chat-ended").is_some(),
        "the chat names the ended session"
    );
    assert!(
        visual.debug_bounds("chat-composer").is_none(),
        "the restored chat has no message box"
    );
    drop(visual);

    let before = restored.read_with(cx, |panel, _| {
        panel
            .active_entry()
            .map(|entry| entry.transcript.items.clone())
            .unwrap_or_default()
    });
    cx.update(|cx| {
        restored.update(cx, |panel, cx| {
            panel.composer.text = "continue where you stopped".to_string();
            panel.send(cx);
        });
    });
    restored.read_with(cx, |panel, _| {
        assert_eq!(
            panel
                .active_entry()
                .map(|entry| entry.transcript.items.clone()),
            Some(before),
            "a message never reaches the restored chat"
        );
        assert!(
            panel
                .error
                .as_deref()
                .is_some_and(|error| error.contains("New Session")),
            "{:?}",
            panel.error
        );
    });

    cx.update(|cx| restored.update(cx, |panel, cx| panel.close(0, cx)));
    let path: PathBuf = sessions_path(&state, &root);
    wait_for_signal(cx, "the record of the restored chat to go", |cx| {
        draw(cx, second);
        !path.exists() && SessionStore::new(&state, &root).load().is_empty()
    });
    restored.read_with(cx, |panel, _| assert!(panel.entries.is_empty()));
}

#[gpui::test]
fn a_plain_mock_chat_is_not_saved(cx: &mut TestAppContext) {
    let root = sample_project("ai-saved-mock");
    let state = scratch("ai-saved-mock-state");
    let window = open_state(cx, &root, &state, "ai-saved-mock-cache");
    let agents = panel(cx);
    window
        .update(cx, |_, window, cx| {
            agents.update(cx, |panel, cx| panel.request(AgentKind::Mock, window, cx))
        })
        .unwrap();
    draw(cx, window);
    wait_for_signal(cx, "the mock session", |cx| {
        agents.read_with(cx, |panel, _| panel.entries.len() == 1)
    });
    send(cx, "a temporary chat");
    draw(cx, window);
    wait_for_signal(cx, "the permission question", |cx| {
        draw(cx, window);
        agents.read_with(cx, |panel, _| {
            panel
                .active_entry()
                .is_some_and(|entry| entry.transcript.pending_permission().is_some())
        })
    });
    draw(cx, window);
    assert!(!sessions_path(&state, &root).exists());
    assert!(SessionStore::new(&state, &root).load().is_empty());
}

#[gpui::test]
fn a_corrupt_file_is_ignored_and_a_live_chat_close_removes_its_record(cx: &mut TestAppContext) {
    let root = sample_project("ai-saved-corrupt");
    let state = scratch("ai-saved-corrupt-state");
    let path = sessions_path(&state, &root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let corrupt = b"{ not json at all";
    fs::write(&path, corrupt).unwrap();

    let window = open_state(cx, &root, &state, "ai-saved-corrupt-cache");
    let agents = panel(cx);
    agents.read_with(cx, |panel, _| {
        assert!(panel.entries.is_empty(), "a corrupt file restores nothing");
    });
    draw(cx, window);
    assert_eq!(
        fs::read(&path).unwrap(),
        corrupt,
        "opening the panel does not rewrite a corrupt file"
    );

    start_saved_mock(cx, window);
    finish_a_saved_turn(cx, window, &state, &root, "a fresh chat");
    let saved = SessionStore::new(&state, &root).load();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].kind_stem, "mock");

    cx.update(|cx| agents.update(cx, |panel, cx| panel.close(0, cx)));
    wait_for_signal(cx, "the record of the live chat to go", |cx| {
        draw(cx, window);
        !path.exists() && SessionStore::new(&state, &root).load().is_empty()
    });
}
