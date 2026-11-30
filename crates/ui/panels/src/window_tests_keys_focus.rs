//! The window keys IDEA gives everywhere, pressed from the editor, from the project tree,
//! from a tool window and from the text field of a tool window. A key that opens its
//! popup or window from the editor only is a difference from IDEA: IDEA takes the same
//! key from every one of these places.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use ui_kit::gpui::{self, TestAppContext, WindowHandle};
use workspace::{
    COMMIT_TOOL, DEBUG_TOOL, ENDPOINTS_TOOL, PROBLEMS_TOOL, PROJECT_TOOL, RUN_TOOL, SERVICES_TOOL,
    STRUCTURE_TOOL, TERMINAL_TOOL, TODO_TOOL, USAGES_TOOL, Workspace,
};

use crate::palette::Palette;
use crate::project::ActiveProjectPanel;
use crate::window_tests::{
    click, draw, open_path, open_sample_window, open_window, press, sample_project,
};
use crate::window_tests_git::has_selector;
use crate::window_tests_ui::double_shift;

/// The tool windows the matrix closes before each key and opens by name.
const TOOL_IDS: [&str; 11] = [
    PROJECT_TOOL,
    PROBLEMS_TOOL,
    SERVICES_TOOL,
    ENDPOINTS_TOOL,
    USAGES_TOOL,
    RUN_TOOL,
    COMMIT_TOOL,
    STRUCTURE_TOOL,
    TODO_TOOL,
    DEBUG_TOOL,
    TERMINAL_TOOL,
];

/// The place a key is pressed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Editor,
    Tree,
    Tool,
    Field,
}

const FOCI: [Focus; 4] = [Focus::Editor, Focus::Tree, Focus::Tool, Focus::Field];

/// What the window shows: the search popup with its mode, Find in Files, the Recent
/// Locations popup and the open tool windows.
#[derive(Debug)]
struct Shown {
    palette: Option<String>,
    finder: bool,
    places: bool,
    tools: Vec<&'static str>,
}

/// One key of the matrix and what it has to open.
struct Chord {
    name: &'static str,
    /// The keys to press; empty for Double Shift, which the helper presses.
    keys: &'static str,
    /// Checks the window after the key against the window before it.
    expect: fn(&Shown, &Shown) -> Result<(), String>,
    /// The places the key is left out of, for a reason of its own.
    skip: &'static [Focus],
}

fn palette_mode(after: &Shown, mode: &str) -> Result<(), String> {
    if after.palette.as_deref() == Some(mode) {
        Ok(())
    } else {
        Err(format!("the popup shows {:?}, not {mode}", after.palette))
    }
}

fn palette_family(after: &Shown, family: &str) -> Result<(), String> {
    if after
        .palette
        .as_deref()
        .is_some_and(|mode| mode.starts_with(family))
    {
        Ok(())
    } else {
        Err(format!("the popup shows {:?}, not {family}", after.palette))
    }
}

fn flag(shown: bool, what: &str) -> Result<(), String> {
    if shown {
        Ok(())
    } else {
        Err(format!("{what} is not open"))
    }
}

fn tool_opened(before: &Shown, after: &Shown, id: &'static str) -> Result<(), String> {
    let open = |shown: &Shown| shown.tools.contains(&id);
    if open(after) && !open(before) {
        Ok(())
    } else {
        Err(format!("{id} did not open"))
    }
}

fn chords() -> Vec<Chord> {
    vec![
        Chord {
            name: "Ctrl+E",
            keys: "ctrl-e",
            expect: |_, after| palette_mode(after, "Recent"),
            skip: &[],
        },
        Chord {
            name: "Ctrl+Shift+E",
            keys: "ctrl-shift-e",
            expect: |_, after| flag(after.places, "the Recent Locations popup"),
            skip: &[],
        },
        Chord {
            name: "Ctrl+N",
            keys: "ctrl-n",
            expect: |_, after| palette_family(after, "Everywhere(Classes"),
            skip: &[],
        },
        Chord {
            name: "Ctrl+Shift+N",
            keys: "ctrl-shift-n",
            expect: |_, after| palette_family(after, "Everywhere(Files"),
            skip: &[],
        },
        Chord {
            name: "Ctrl+Shift+A",
            keys: "ctrl-shift-a",
            expect: |_, after| palette_family(after, "Everywhere(Actions"),
            skip: &[],
        },
        Chord {
            name: "Shift Shift",
            keys: "",
            expect: |_, after| palette_family(after, "Everywhere("),
            skip: &[],
        },
        Chord {
            name: "Ctrl+Shift+F",
            keys: "ctrl-shift-f",
            expect: |_, after| flag(after.finder, "Find in Files"),
            skip: &[],
        },
        Chord {
            // From the tree the Project window is open and in front, and Alt+1 closes it,
            // as IDEA does: that is the toggle, not a difference.
            name: "Alt+1",
            keys: "alt-1",
            expect: |before, after| tool_opened(before, after, PROJECT_TOOL),
            skip: &[Focus::Tree],
        },
        Chord {
            name: "Alt+8",
            keys: "alt-8",
            expect: |before, after| tool_opened(before, after, SERVICES_TOOL),
            skip: &[],
        },
    ]
}

/// What the window shows now, after a draw.
fn shown(cx: &mut TestAppContext, window: WindowHandle<Workspace>) -> Shown {
    draw(cx, window);
    let overlay = window
        .read_with(cx, |workspace, _| workspace.overlay_view())
        .unwrap();
    let palette = overlay
        .and_then(|view| view.downcast::<Palette>().ok())
        .map(|palette| format!("{:?}", palette.read_with(cx, |palette, _| palette.mode())));
    let mut tools = Vec::new();
    for id in TOOL_IDS {
        if window
            .read_with(cx, |workspace, _| workspace.tool_open(id))
            .unwrap()
        {
            tools.push(id);
        }
    }
    Shown {
        palette,
        finder: has_selector(cx, window, "finder"),
        places: has_selector(cx, window, "places-popup"),
        tools,
    }
}

/// Closes the popups and the tool windows, so that the next key starts from the same state.
fn reset(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    window
        .update(cx, |workspace, window, cx| {
            workspace.dismiss(window, cx);
            for id in TOOL_IDS {
                if workspace.tool_open(id) {
                    workspace.toggle_tool(id, window, cx);
                }
            }
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
}

/// Puts the focus where the key is pressed from.
fn focus(cx: &mut TestAppContext, window: WindowHandle<Workspace>, file: &Path, from: Focus) {
    match from {
        Focus::Editor => {
            open_path(cx, window, file);
            window
                .update(cx, |workspace, window, cx| {
                    workspace.run_command(keymap::workspace::FOCUS_EDITOR, window, cx)
                })
                .unwrap();
        }
        Focus::Tree => {
            window
                .update(cx, |workspace, window, cx| {
                    workspace.show_tool(PROJECT_TOOL, window, cx)
                })
                .unwrap();
            cx.run_until_parked();
            draw(cx, window);
            let panel = cx.update(|cx| cx.global::<ActiveProjectPanel>().0.clone());
            panel.update(cx, |panel, cx| panel.select_path(file, cx));
            window
                .update(cx, |_, window, cx| {
                    panel.update(cx, |panel, cx| window.focus(&panel.focus(), cx));
                })
                .unwrap();
            // The tree column of the matrix means nothing unless the tree has the focus.
            let handle = panel.read_with(cx, |panel, _| panel.focus());
            let focused = window
                .update(cx, |_, window, _| handle.is_focused(window))
                .unwrap();
            assert!(focused, "the project tree has the focus");
        }
        Focus::Tool => {
            window
                .update(cx, |workspace, window, cx| {
                    workspace.show_tool(PROBLEMS_TOOL, window, cx)
                })
                .unwrap();
        }
        Focus::Field => {
            window
                .update(cx, |workspace, window, cx| {
                    workspace.show_tool(ENDPOINTS_TOOL, window, cx)
                })
                .unwrap();
            cx.run_until_parked();
            draw(cx, window);
            click(cx, window, "endpoints-filter");
        }
    }
    cx.run_until_parked();
    draw(cx, window);
}

/// Ctrl+Shift+O runs Reload Project from the window: the key is bound in the keymap and the
/// window runs the command it names, here a command that records the call.
#[ui_kit::gpui::test]
fn ctrl_shift_o_runs_reload_project_from_the_window(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "keys-reload-project");
    let ran = Rc::new(Cell::new(false));
    let recorded = ran.clone();
    window
        .update(cx, |workspace, _, _| {
            workspace.register_command(
                keymap::workspace::RELOAD_PROJECT,
                "Reload Project",
                move |_, _, _| recorded.set(true),
            );
        })
        .unwrap();
    press(cx, window, "ctrl-shift-o");
    assert!(ran.get(), "Ctrl+Shift+O runs Reload Project");
}

/// Every key of [`chords`] from every place of [`FOCI`]: each one must open what the
/// editor opens. The failures are collected, so that one run lists them all.
#[ui_kit::gpui::test]
fn the_window_keys_open_the_same_from_the_editor_the_tree_a_tool_and_a_field(
    cx: &mut TestAppContext,
) {
    let root = sample_project("keys-focus-matrix");
    let file = root.join("src").join("main.txt");
    fs::write(&file, "alpha\nbeta\n").unwrap();
    let window = open_window(cx, root);
    cx.run_until_parked();
    draw(cx, window);

    let mut failures = Vec::new();
    for chord in chords() {
        for from in FOCI {
            if chord.skip.contains(&from) {
                continue;
            }
            reset(cx, window);
            focus(cx, window, &file, from);
            let before = shown(cx, window);
            if chord.keys.is_empty() {
                double_shift(cx, window);
            } else {
                press(cx, window, chord.keys);
            }
            let after = shown(cx, window);
            if let Err(why) = (chord.expect)(&before, &after) {
                failures.push(format!("{} from {from:?}: {why} ({after:?})", chord.name));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "keys that do not work from every place:\n{}",
        failures.join("\n")
    );
}
