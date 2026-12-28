//! Explain Code, Review Code, Write Tests and Find Bugs from the editor menu, their commands
//! and Find Action: they put a ready request with `@selection` in the message box of a mock
//! session and send nothing.

use std::path::PathBuf;

use keymap::workspace as keys;
use ui_kit::gpui;
use ui_kit::gpui::{Entity, MouseButton, TestAppContext, VisualTestContext, WindowHandle};
use ui_kit::{Modifiers, px, size};
use workspace::{AI_TOOL, Workspace};

use crate::agents::{ActiveAgents, AgentKind, AgentsPanel, EXPLAIN_CODE, REVIEW_CODE};
use crate::palette::Palette;
use crate::window_tests::{
    bounds_of, click, draw, line_height, open_palette, open_path, open_sample_window, open_window,
    press, sample_project, type_text, wait_for_signal,
};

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

fn panel_focused(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> bool {
    let focus = panel(cx).read_with(cx, |panel, _| panel.focus.clone());
    window
        .update(cx, |_, window, cx| window.focused(cx))
        .unwrap()
        == Some(focus)
}

/// The sent messages and the transcript items of the active session.
fn panel_state(cx: &TestAppContext) -> (usize, usize) {
    let panel = panel(cx);
    panel.read_with(cx, |panel, _| {
        panel
            .active_entry()
            .map(|entry| (entry.sent, entry.transcript.items.len()))
            .unwrap_or((0, 0))
    })
}

/// A window tall enough for the whole editor menu.
fn tall_window(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.resize(size(px(1100.), px(1100.)));
        window.bounds_changed(cx);
    });
    drop(visual);
    cx.run_until_parked();
    draw(cx, window);
}

fn right_click_at(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    position: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    drop(visual);
    cx.run_until_parked();
    draw(cx, window);
}

fn right_click_editor(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    let body = bounds_of(cx, window, "editor-body-0");
    let first_line = body.top() + px(line_height(cx) / 2.);
    right_click_at(cx, window, gpui::point(body.left() + px(300.), first_line));
}

/// Clicks the row of the open menu whose label is `label`.
fn click_menu_row(cx: &mut TestAppContext, window: WindowHandle<Workspace>, label: &str) {
    let index = window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().and_then(|entries| {
                entries
                    .iter()
                    .position(|entry| entry.label.as_ref() == label)
            })
        })
        .unwrap()
        .unwrap_or_else(|| panic!("no menu row {label}"));
    let selector: &'static str = Box::leak(format!("menu-{index}").into_boxed_str());
    click(cx, window, selector);
    draw(cx, window);
}

fn menu_row_enabled(
    cx: &TestAppContext,
    window: WindowHandle<Workspace>,
    label: &str,
) -> Option<bool> {
    window
        .read_with(cx, |workspace, _| {
            workspace.menu_entries().and_then(|entries| {
                entries
                    .iter()
                    .find(|entry| entry.label.as_ref() == label)
                    .map(|entry| entry.on_click.is_some())
            })
        })
        .unwrap()
}

/// Opens the AI tool window on the sample file with all of its text selected.
fn open_with_selection(cx: &mut TestAppContext, name: &str) -> (WindowHandle<Workspace>, PathBuf) {
    let (window, root) = open(cx, name);
    start_mock(cx, window);
    tall_window(cx, window);
    let file = root.join("src").join("main.txt");
    open_path(cx, window, &file);
    press(cx, window, "ctrl-a");
    draw(cx, window);
    (window, root)
}

fn prepared_by_menu(cx: &mut TestAppContext, name: &str, label: &str, expected: &str) {
    let (window, _root) = open_with_selection(cx, name);
    let before = panel_state(cx);
    right_click_editor(cx, window);
    assert_eq!(
        menu_row_enabled(cx, window, label),
        Some(true),
        "the row of a selection is enabled"
    );
    click_menu_row(cx, window, label);

    let open = window
        .read_with(cx, |workspace, _| workspace.tool_open(AI_TOOL))
        .unwrap();
    assert!(open, "the action opens the AI Sessions tool window");
    assert_eq!(composer_text(cx), expected);
    assert!(panel_focused(cx, window), "the message box takes the focus");
    assert_eq!(panel_state(cx), before, "the prepared message is not sent");

    // The field takes what the user types, so the message is finished, not sent.
    type_text(cx, window, "why?");
    draw(cx, window);
    assert_eq!(composer_text(cx), format!("{expected}why?"));
    assert_eq!(
        panel_state(cx),
        before,
        "typing does not send the message either"
    );
}

#[gpui::test]
fn explain_code_in_the_editor_menu_prepares_the_request_without_sending(cx: &mut TestAppContext) {
    prepared_by_menu(
        cx,
        "ai-explain-menu",
        "Explain Code",
        "Explain the selected code. @selection ",
    );
}

#[gpui::test]
fn review_code_in_the_editor_menu_prepares_the_request_without_sending(cx: &mut TestAppContext) {
    prepared_by_menu(
        cx,
        "ai-review-menu",
        "Review Code",
        "Review the selected code for bugs, risks and possible improvements. @selection ",
    );
}

#[gpui::test]
fn explain_and_review_are_unavailable_without_a_selection(cx: &mut TestAppContext) {
    let (window, root) = open(cx, "ai-actions-empty");
    let file = root.join("src").join("main.txt");
    open_path(cx, window, &file);
    draw(cx, window);

    right_click_editor(cx, window);
    for label in ["Explain Code", "Review Code"] {
        assert_eq!(
            menu_row_enabled(cx, window, label),
            None,
            "{label} stays out of the menu of a caret without a selection"
        );
    }
    assert_eq!(
        menu_row_enabled(cx, window, "Ask AI..."),
        Some(false),
        "Ask AI keeps its disabled row without a selection"
    );
    press(cx, window, "escape");
    draw(cx, window);

    // The commands do nothing either: there is no snippet to name as `@selection`.
    for command in [EXPLAIN_CODE, REVIEW_CODE] {
        window
            .update(cx, |workspace, window, cx| {
                workspace.run_command(command, window, cx);
            })
            .unwrap();
    }
    draw(cx, window);
    let open = window
        .read_with(cx, |workspace, _| workspace.tool_open(AI_TOOL))
        .unwrap();
    assert!(
        !open,
        "a command without a selection does not open the panel"
    );
    assert!(composer_text(cx).is_empty());
}

#[gpui::test]
fn write_tests_in_the_editor_menu_prepares_the_request_without_sending(cx: &mut TestAppContext) {
    prepared_by_menu(
        cx,
        "ai-write-tests-menu",
        "Write Tests",
        "Write tests for the selected code. @selection ",
    );
}

#[gpui::test]
fn find_bugs_in_the_editor_menu_prepares_the_request_without_sending(cx: &mut TestAppContext) {
    prepared_by_menu(
        cx,
        "ai-find-bugs-menu",
        "Find Bugs",
        "Find bugs and edge cases in the selected code. @selection ",
    );
}

fn prepared_by_command(cx: &mut TestAppContext, name: &str, command: &str, expected: &str) {
    let (window, _root) = open_with_selection(cx, name);
    let before = panel_state(cx);
    window
        .update(cx, |workspace, window, cx| {
            workspace.run_command(command, window, cx);
        })
        .unwrap();
    draw(cx, window);

    let open = window
        .read_with(cx, |workspace, _| workspace.tool_open(AI_TOOL))
        .unwrap();
    assert!(open, "the command opens the AI Sessions tool window");
    assert_eq!(composer_text(cx), expected);
    assert!(panel_focused(cx, window), "the message box takes the focus");
    assert_eq!(panel_state(cx), before, "the prepared message is not sent");
}

#[gpui::test]
fn write_tests_command_prepares_the_request_without_sending(cx: &mut TestAppContext) {
    prepared_by_command(
        cx,
        "ai-write-tests-command",
        crate::agents::WRITE_TESTS,
        "Write tests for the selected code. @selection ",
    );
}

#[gpui::test]
fn find_bugs_command_prepares_the_request_without_sending(cx: &mut TestAppContext) {
    prepared_by_command(
        cx,
        "ai-find-bugs-command",
        crate::agents::FIND_BUGS,
        "Find bugs and edge cases in the selected code. @selection ",
    );
}

#[gpui::test]
fn write_tests_and_find_bugs_are_unavailable_without_a_selection(cx: &mut TestAppContext) {
    let (window, root) = open(cx, "ai-actions-bugs-empty");
    let file = root.join("src").join("main.txt");
    open_path(cx, window, &file);
    draw(cx, window);

    right_click_editor(cx, window);
    for label in ["Write Tests", "Find Bugs"] {
        assert_eq!(
            menu_row_enabled(cx, window, label),
            None,
            "{label} stays out of the menu of a caret without a selection"
        );
    }
    press(cx, window, "escape");
    draw(cx, window);

    for command in [crate::agents::WRITE_TESTS, crate::agents::FIND_BUGS] {
        window
            .update(cx, |workspace, window, cx| {
                workspace.run_command(command, window, cx);
            })
            .unwrap();
    }
    draw(cx, window);
    let open = window
        .read_with(cx, |workspace, _| workspace.tool_open(AI_TOOL))
        .unwrap();
    assert!(
        !open,
        "a command without a selection does not open the panel"
    );
    assert!(composer_text(cx).is_empty());
}

#[gpui::test]
fn find_action_finds_write_tests_and_find_bugs(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "ai-actions-find-bugs");
    for title in ["Write Tests", "Find Bugs"] {
        let rows = search_actions(cx, window, title);
        assert!(
            rows.iter().any(|(row, _, _)| row == title),
            "Find Action lists {title}: {rows:?}"
        );
        press(cx, window, "escape");
        draw(cx, window);
    }
}

fn palette(cx: &TestAppContext, window: WindowHandle<Workspace>) -> Entity<Palette> {
    let view = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap()
        .expect("a popup is open");
    view.downcast::<Palette>()
        .expect("the popup is the palette")
}

fn search_actions(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    query: &str,
) -> Vec<(String, Option<String>, &'static str)> {
    open_palette(cx, window, keys::FIND_ACTION);
    type_text(cx, window, query);
    draw(cx, window);
    palette(cx, window).read_with(cx, |palette, _| palette.action_rows_text())
}

#[gpui::test]
fn find_action_finds_explain_code_and_review_code(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "ai-actions-find");
    for title in ["Explain Code", "Review Code"] {
        let rows = search_actions(cx, window, title);
        assert!(
            rows.iter().any(|(row, _, _)| row == title),
            "Find Action lists {title}: {rows:?}"
        );
        press(cx, window, "escape");
        draw(cx, window);
    }
}
