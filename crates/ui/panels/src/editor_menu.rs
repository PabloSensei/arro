//! The context menu of the editor: the actions of the keymap, with their keys.

use std::collections::HashMap;

use editor_view::{EditorView, Semantic};
use keymap::editor as actions;
use keymap::workspace as workspace_keys;
use ui_kit::*;
use workspace::Workspace;

/// What the menu reads from the window before it is built, so that building it never
/// borrows the workspace that is already being updated.
pub(crate) struct MenuModel {
    can_run: bool,
    can_debug: bool,
    /// The click was in the gutter: the menu adds the rows of the blame column.
    gutter: bool,
    shortcuts: HashMap<&'static str, Option<SharedString>>,
}

impl MenuModel {
    pub(crate) fn of(workspace: &Workspace) -> Self {
        let ids = [
            actions::SHOW_ACTIONS,
            actions::CUT,
            actions::COPY,
            actions::COPY_REFERENCE,
            actions::PASTE,
            actions::PASTE_HISTORY,
            actions::COLUMN_MODE,
            actions::FOLD,
            actions::UNFOLD,
            actions::FOLD_ALL,
            actions::UNFOLD_ALL,
            actions::GOTO_DECLARATION,
            actions::GOTO_IMPLEMENTATION,
            actions::GOTO_SUPER,
            actions::SHOW_DIAGRAM,
            actions::SHOW_SEQUENCE_DIAGRAM,
            actions::FIND_USAGES,
            actions::RENAME,
            actions::CHANGE_SIGNATURE,
            actions::MOVE,
            actions::EXTRACT_METHOD,
            actions::EXTRACT_VARIABLE,
            actions::EXTRACT_CONSTANT,
            actions::EXTRACT_FIELD,
            actions::INTRODUCE_PARAMETER,
            actions::INLINE,
            actions::GENERATE,
            workspace_keys::ROLLBACK_CHANGED_LINES,
            workspace_keys::NEXT_CHANGE,
            workspace_keys::PREVIOUS_CHANGE,
            crate::agents::ASK_AI,
            "workspace::Run",
            "workspace::Debug",
            "workspace::ShowCommit",
            "workspace::UpdateProject",
            "workspace::PushChanges",
            "workspace::ShowBranches",
        ];
        let shortcuts = ids
            .into_iter()
            .map(|id| {
                // The labels of the window actions come from their window rows.
                let text = workspace.shortcut_of_key(id);
                (id, text.map(Into::into))
            })
            .collect();
        Self {
            can_run: workspace.can_run(),
            can_debug: workspace.can_debug(),
            gutter: false,
            shortcuts,
        }
    }

    /// The same menu for a right click in the gutter, where the blame column rows belong.
    #[cfg(test)]
    pub(crate) fn in_gutter(mut self, gutter: bool) -> Self {
        self.gutter = gutter;
        self
    }

    fn key(&self, action: &str) -> Option<SharedString> {
        self.shortcuts.get(action).cloned().flatten()
    }
}

fn action_entry(
    label: &'static str,
    action: &'static str,
    enabled: bool,
    view: &Entity<EditorView>,
    shortcut: Option<SharedString>,
) -> MenuEntry {
    let entry = if enabled {
        let view = view.clone();
        MenuEntry::new(label, move |_, cx| {
            view.update(cx, |view, cx| view.run(action, cx));
        })
    } else {
        MenuEntry::disabled(label)
    };
    match shortcut {
        Some(shortcut) => entry.shortcut(shortcut),
        None => entry,
    }
}

fn dispatch_entry(
    label: &'static str,
    shortcut: Option<SharedString>,
    make: fn() -> Box<dyn ui_kit::gpui::Action>,
) -> MenuEntry {
    let entry = MenuEntry::new(label, move |window, cx| window.dispatch_action(make(), cx));
    match shortcut {
        Some(shortcut) => entry.shortcut(shortcut),
        None => entry,
    }
}

/// The menu of the editor at `position`, for the right click in the text.
pub(crate) fn show(
    view: Entity<EditorView>,
    workspace: WeakEntity<Workspace>,
    model: MenuModel,
    position: Point<Pixels>,
    cx: &mut App,
) {
    let entries = build(view.clone(), workspace.clone(), model, cx);
    workspace
        .update(cx, |workspace, cx| {
            workspace.show_menu(position, entries, cx)
        })
        .ok();
}

/// The same menu from a command of the window, where the workspace is at hand and is
/// already being updated.
pub(crate) fn show_now(
    workspace: &mut Workspace,
    view: Entity<EditorView>,
    weak: WeakEntity<Workspace>,
    model: MenuModel,
    position: Point<Pixels>,
    cx: &mut Context<Workspace>,
) {
    let entries = build(view, weak, model, cx);
    workspace.show_menu(position, entries, cx);
}

/// Adds `group` as the next group of the menu: an empty group adds nothing, and a group
/// after another one takes one separator before it.
fn push_group(entries: &mut Vec<MenuEntry>, group: Vec<MenuEntry>) {
    if group.is_empty() {
        return;
    }
    if !entries.is_empty() {
        entries.push(MenuEntry::separator());
    }
    entries.extend(group);
}

/// The rows of a submenu without a separator at either end or two in a row, as IDEA
/// leaves them out when the rows between them do not apply.
fn tidy(mut rows: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut kept: Vec<MenuEntry> = Vec::with_capacity(rows.len());
    for row in rows.drain(..) {
        if row.label.is_empty() && kept.last().is_none_or(|last| last.label.is_empty()) {
            continue;
        }
        kept.push(row);
    }
    while kept.last().is_some_and(|row| row.label.is_empty()) {
        kept.pop();
    }
    kept
}

fn build(
    view: Entity<EditorView>,
    workspace: WeakEntity<Workspace>,
    model: MenuModel,
    cx: &mut App,
) -> Vec<MenuEntry> {
    let path = view.read(cx).path().to_path_buf();
    let support = cx
        .try_global::<Semantic>()
        .map(|semantic| semantic.0.clone());
    let matches = support
        .as_ref()
        .is_some_and(|support| support.matches(&path));
    let actions_available = matches && support.as_ref().is_some_and(|s| s.actions().is_some());
    let navigation = matches && support.as_ref().is_some_and(|s| s.navigation().is_some());
    let references = matches && support.as_ref().is_some_and(|s| s.references().is_some());
    let reference = matches
        && support
            .as_ref()
            .is_some_and(|s| s.reference_string().is_some());
    let rename = matches && support.as_ref().is_some_and(|s| s.rename().is_some());
    let diagram = matches && support.as_ref().is_some_and(|s| s.type_graph().is_some());
    let sequence = matches
        && support
            .as_ref()
            .is_some_and(|s| s.sequence_diagram().is_some());
    let moves = matches
        && support
            .as_ref()
            .is_some_and(|s| s.move_destinations().is_some() && s.move_file().is_some());
    let selected = view
        .read(cx)
        .selection()
        .is_some_and(|(range, _)| !range.is_empty());
    let paste = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .is_some();
    let history = !editor_view::clipboard_history(cx).is_empty();
    let git = cx
        .try_global::<crate::git::ActiveGit>()
        .is_some_and(|git| git.0.read(cx).repo().is_some());

    let key = |action: &str| model.key(action);
    let entry = |label, action, enabled| action_entry(label, action, enabled, &view, key(action));
    let mut entries = Vec::new();

    // Show Context Actions, the inline watch of a paused debugger and Ask AI.
    let mut context = vec![entry("Show Context Actions", actions::SHOW_ACTIONS, true)];
    if let Some(panel) = cx
        .try_global::<crate::debug::ActiveDebug>()
        .map(|panel| panel.0.clone())
        && panel.read(cx).state().1
        && let Some((line, expression)) = view.read(cx).inline_watch_at_caret()
    {
        let path = view.read(cx).path().to_path_buf();
        context.push(MenuEntry::new("Add Inline Watch", move |_, cx| {
            panel.update(cx, |panel, cx| {
                panel.add_inline_watch(path.clone(), line as u32 + 1, expression.clone(), cx)
            });
        }));
    }
    // Ask AI: the row is dead without a selection, because there is no snippet to send,
    // and the row goes away with the AI features of the settings.
    if crate::fix_with_ai::enabled(cx) {
        let runner = workspace.clone();
        let ask_ai = if selected {
            MenuEntry::new("Ask AI...", move |window, cx| {
                runner
                    .update(cx, |workspace, cx| {
                        workspace.run_command(crate::agents::ASK_AI, window, cx)
                    })
                    .ok();
            })
        } else {
            MenuEntry::disabled("Ask AI...")
        };
        context.push(match model.key(crate::agents::ASK_AI) {
            Some(shortcut) => ask_ai.shortcut(shortcut),
            None => ask_ai,
        });
        // Every row here needs a selection to name as `@selection`, so without one the
        // rows stay out of the menu.
        if selected {
            for (label, command) in [
                ("Explain Code", crate::agents::EXPLAIN_CODE),
                ("Review Code", crate::agents::REVIEW_CODE),
                ("Write Tests", crate::agents::WRITE_TESTS),
                ("Find Bugs", crate::agents::FIND_BUGS),
            ] {
                let runner = workspace.clone();
                context.push(MenuEntry::new(label, move |window, cx| {
                    runner
                        .update(cx, |workspace, cx| {
                            workspace.run_command(command, window, cx)
                        })
                        .ok();
                }));
            }
        }
    }
    push_group(&mut entries, context);

    // Cut and Copy need a selection, Paste stays in place for its dead row of an empty
    // clipboard, and the rest of the clipboard rows share their submenu.
    let mut clipboard = Vec::new();
    if selected {
        clipboard.push(entry("Cut", actions::CUT, true));
        clipboard.push(entry("Copy", actions::COPY, true));
    }
    clipboard.push(entry("Paste", actions::PASTE, paste));
    let mut special = Vec::new();
    if reference {
        special.push(entry("Copy Reference", actions::COPY_REFERENCE, true));
    }
    let text = path.display().to_string();
    special.push(MenuEntry::new("Copy Path", move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
    }));
    if history {
        special.push(entry("Paste from History...", actions::PASTE_HISTORY, true));
    }
    if ::http_client::is_request_file(&path) {
        for (label, command) in [
            ("Copy as cURL", "http.copy_curl"),
            ("Copy as cURL (cmd)", "http.copy_curl_cmd"),
        ] {
            let runner = workspace.clone();
            special.push(MenuEntry::new(label, move |window, cx| {
                runner
                    .update(cx, |workspace, cx| {
                        workspace.run_command(command, window, cx)
                    })
                    .ok();
            }));
        }
    }
    let special = tidy(special);
    if !special.is_empty() {
        clipboard.push(MenuEntry::submenu("Copy / Paste Special", special));
    }
    clipboard.push(entry("Column Selection Mode", actions::COLUMN_MODE, true));
    push_group(&mut entries, clipboard);

    // Find Usages, Go To and Folding. A language without navigation keeps Folding alone.
    let mut navigation_rows = Vec::new();
    if references {
        navigation_rows.push(entry("Find Usages", actions::FIND_USAGES, true));
    }
    if navigation {
        navigation_rows.push(MenuEntry::submenu(
            "Go To",
            vec![
                entry("Declaration or Usages", actions::GOTO_DECLARATION, true),
                entry("Implementation(s)", actions::GOTO_IMPLEMENTATION, true),
                entry("Super Method", actions::GOTO_SUPER, true),
            ],
        ));
    }
    navigation_rows.push(MenuEntry::submenu(
        "Folding",
        vec![
            entry("Expand", actions::UNFOLD, true),
            entry("Collapse", actions::FOLD, true),
            entry("Expand All", actions::UNFOLD_ALL, true),
            entry("Collapse All", actions::FOLD_ALL, true),
        ],
    ));
    push_group(&mut entries, navigation_rows);

    // Refactor, with the extract group inside it, and Generate.
    let mut edit = Vec::new();
    let mut refactor = Vec::new();
    if rename {
        refactor.push(entry("Rename...", actions::RENAME, true));
    }
    if actions_available {
        refactor.push(entry(
            "Change Signature...",
            actions::CHANGE_SIGNATURE,
            true,
        ));
        if moves {
            refactor.push(entry("Move...", actions::MOVE, true));
        }
        refactor.push(MenuEntry::separator());
        refactor.push(MenuEntry::submenu(
            "Extract/Introduce",
            vec![
                entry("Variable...", actions::EXTRACT_VARIABLE, true),
                entry("Constant...", actions::EXTRACT_CONSTANT, true),
                entry("Field...", actions::EXTRACT_FIELD, true),
                entry("Parameter...", actions::INTRODUCE_PARAMETER, true),
                MenuEntry::separator(),
                entry("Method...", actions::EXTRACT_METHOD, true),
            ],
        ));
        refactor.push(entry("Inline...", actions::INLINE, true));
    }
    let refactor = tidy(refactor);
    if !refactor.is_empty() {
        edit.push(MenuEntry::submenu("Refactor", refactor));
    }
    if actions_available {
        edit.push(entry("Generate...", actions::GENERATE, true));
    }
    push_group(&mut entries, edit);

    // Run and Debug, then the runs of the file itself.
    let mut run = Vec::new();
    if model.can_run {
        run.push(dispatch_entry("Run", key("workspace::Run"), || {
            Box::new(workspace::Run)
        }));
    }
    if model.can_debug {
        run.push(dispatch_entry("Debug", key("workspace::Debug"), || {
            Box::new(workspace::Debug)
        }));
    }
    let terminal_workspace = workspace.clone();
    run.push(MenuEntry::new(
        "Run Selection in Terminal",
        move |window, cx| {
            terminal_workspace
                .update(cx, |workspace, cx| {
                    workspace.run_command(workspace_keys::RUN_IN_TERMINAL, window, cx);
                })
                .ok();
        },
    ));
    if ::http_client::is_request_file(&path) && model.gutter {
        let clicked = view.clone();
        let requests = workspace.clone();
        run.push(
            MenuEntry::new("Run All Requests", move |window, cx| {
                requests
                    .update(cx, |workspace, cx| {
                        crate::http::run_all(&clicked, workspace, window, cx)
                    })
                    .ok();
            })
            .icon("run/run")
            .colored_icon(),
        );
    }
    if crate::database_console::is_sql_file(&path) {
        let runner = workspace.clone();
        run.push(
            MenuEntry::new("Run SQL Script", move |window, cx| {
                runner
                    .update(cx, |workspace, cx| {
                        crate::database_panel::run_script(workspace, window, cx)
                    })
                    .ok();
            })
            .icon("run/run")
            .colored_icon(),
        );
    }
    push_group(&mut entries, run);

    // Local History and Git.
    let mut scm = Vec::new();
    let history_workspace = workspace.clone();
    scm.push(
        MenuEntry::submenu(
            "Local History",
            vec![MenuEntry::new("Show History", move |window, cx| {
                history_workspace
                    .update(cx, |workspace, cx| {
                        workspace.run_command("local_history.show", window, cx);
                    })
                    .ok();
            })],
        )
        .icon("general/history"),
    );

    if git {
        let mut rows = vec![
            dispatch_entry("Commit...", key("workspace::ShowCommit"), || {
                Box::new(workspace::ShowCommit)
            }),
            dispatch_entry("Update Project", key("workspace::UpdateProject"), || {
                Box::new(workspace::UpdateProject)
            }),
            dispatch_entry("Push...", key("workspace::PushChanges"), || {
                Box::new(workspace::PushChanges)
            }),
            MenuEntry::separator(),
        ];
        let revert = keymap::workspace::ROLLBACK_CHANGED_LINES;
        let runner = workspace.clone();
        let rollback = MenuEntry::new("Rollback Lines", move |window, cx| {
            runner
                .update(cx, |workspace, cx| {
                    workspace.run_command(revert, window, cx)
                })
                .ok();
        });
        rows.push(match key(revert) {
            Some(shortcut) => rollback.shortcut(shortcut),
            None => rollback,
        });
        for (label, command) in [
            ("Show Next Change", keymap::workspace::NEXT_CHANGE),
            ("Show Previous Change", keymap::workspace::PREVIOUS_CHANGE),
        ] {
            let runner = workspace.clone();
            let entry = MenuEntry::new(label, move |window, cx| {
                runner
                    .update(cx, |workspace, cx| {
                        workspace.run_command(command, window, cx)
                    })
                    .ok();
            });
            rows.push(match key(command) {
                Some(shortcut) => entry.shortcut(shortcut),
                None => entry,
            });
        }
        rows.push(MenuEntry::separator());
        rows.push(dispatch_entry(
            "Branches...",
            key("workspace::ShowBranches"),
            || Box::new(workspace::ShowBranches),
        ));
        for (label, command) in [
            ("Show History for Selection", "git.show_selection_history"),
            ("Show History for Method", "git.show_method_history"),
        ] {
            let runner = workspace.clone();
            rows.push(
                MenuEntry::new(label, move |window, cx| {
                    runner
                        .update(cx, |workspace, cx| {
                            workspace.run_command(command, window, cx)
                        })
                        .ok();
                })
                .icon("general/vcs"),
            );
        }
        if model.gutter {
            // The row toggles, as the gutter menu of IDEA does: the column of the open
            // editor is either annotated already or gets its blame now.
            let (label, command) = if view.read(cx).has_annotations() {
                ("Close Annotations", crate::git::CLOSE_ANNOTATIONS_COMMAND)
            } else {
                ("Annotate with Git Blame", crate::git::ANNOTATE_COMMAND)
            };
            let runner = workspace.clone();
            rows.push(MenuEntry::separator());
            rows.push(
                MenuEntry::new(label, move |window, cx| {
                    runner
                        .update(cx, |workspace, cx| {
                            workspace.run_command(command, window, cx)
                        })
                        .ok();
                })
                .icon("general/vcs"),
            );
        }
        scm.push(MenuEntry::submenu("Git", tidy(rows)).icon("general/vcs"));
    }
    push_group(&mut entries, scm);

    // Compare with the clipboard and the diagrams the language draws. A clipboard without
    // text has nothing to compare with, so the row stays out then.
    let mut last = Vec::new();
    if paste {
        let compare_workspace = workspace.clone();
        last.push(MenuEntry::new(
            "Compare with Clipboard",
            move |window, cx| {
                compare_workspace
                    .update(cx, |workspace, cx| {
                        workspace.run_command("workspace.compare_with_clipboard", window, cx)
                    })
                    .ok();
            },
        ));
    }
    let mut diagrams = Vec::new();
    if diagram {
        diagrams.push(entry("Show Diagram", actions::SHOW_DIAGRAM, true));
    }
    if sequence {
        diagrams.push(entry(
            "Generate Sequence Diagram",
            actions::SHOW_SEQUENCE_DIAGRAM,
            true,
        ));
    }
    if !diagrams.is_empty() {
        last.push(MenuEntry::submenu("Diagrams", diagrams));
    }
    push_group(&mut entries, last);

    entries
}
