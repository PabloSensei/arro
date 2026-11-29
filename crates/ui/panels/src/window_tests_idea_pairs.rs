//! The table of IDEA keys that must run the action Arro gives them, on Windows. The pairs
//! are written by hand, not read from `idea-default.json`, so a change of the keymap file
//! or of a table row shows up here as a wrong action rather than passing unnoticed. The
//! editor and the workspace pairs are looked up in the keymap, the window and tree pairs in
//! their rows of key bindings. No window is opened.

use keymap::{Lookup, Modifier, Platform, editor as editor_keys, workspace as keys};
use workspace::WINDOW_KEYS;

/// Keys of the editor: the key and the editor action it runs, in the editor context and
/// the workspace context below it.
const EDITOR_PAIRS: &[(&str, &str)] = &[
    ("ctrl-c", editor_keys::COPY),
    ("ctrl-insert", editor_keys::COPY),
    ("ctrl-x", editor_keys::CUT),
    ("shift-delete", editor_keys::CUT),
    ("ctrl-v", editor_keys::PASTE),
    ("shift-insert", editor_keys::PASTE),
    ("ctrl-shift-v", editor_keys::PASTE_HISTORY),
    ("ctrl-shift-insert", editor_keys::PASTE_HISTORY),
    ("ctrl-alt-shift-v", editor_keys::PASTE_SIMPLE),
    ("ctrl-z", editor_keys::UNDO),
    ("alt-backspace", editor_keys::UNDO),
    ("ctrl-shift-z", editor_keys::REDO),
    ("alt-shift-backspace", editor_keys::REDO),
    ("delete", editor_keys::DELETE),
    ("backspace", editor_keys::BACKSPACE),
    ("shift-backspace", editor_keys::BACKSPACE),
    ("ctrl-backspace", editor_keys::DELETE_WORD_BACK),
    ("ctrl-delete", editor_keys::DELETE_WORD_FORWARD),
    ("ctrl-d", editor_keys::DUPLICATE),
    ("ctrl-y", editor_keys::DELETE_LINE),
    ("alt-shift-up", editor_keys::MOVE_LINE_UP),
    ("alt-shift-down", editor_keys::MOVE_LINE_DOWN),
    ("ctrl-/", editor_keys::TOGGLE_COMMENT),
    ("ctrl-numpad_divide", editor_keys::TOGGLE_COMMENT),
    ("ctrl-shift-/", editor_keys::BLOCK_COMMENT),
    ("ctrl-shift-j", editor_keys::JOIN_LINES),
    ("ctrl-enter", editor_keys::SPLIT_LINE),
    ("ctrl-shift-enter", editor_keys::COMPLETE_STATEMENT),
    ("shift-enter", editor_keys::START_LINE),
    ("ctrl-alt-enter", editor_keys::START_LINE_ABOVE),
    ("ctrl-w", editor_keys::EXTEND_SELECTION),
    ("ctrl-shift-w", editor_keys::SHRINK_SELECTION),
    ("alt-j", editor_keys::SELECT_NEXT_OCCURRENCE),
    ("alt-shift-j", editor_keys::UNSELECT_LAST_OCCURRENCE),
    ("ctrl-alt-shift-j", editor_keys::SELECT_ALL_OCCURRENCES),
    ("alt-shift-insert", editor_keys::COLUMN_MODE),
    ("escape", editor_keys::CLEAR_CARETS),
    ("tab", editor_keys::TAB),
    ("shift-tab", editor_keys::UNINDENT),
    ("ctrl-shift-u", editor_keys::TOGGLE_CASE),
    ("insert", editor_keys::TOGGLE_INSERT_STATE),
    ("ctrl-alt-l", editor_keys::REFORMAT),
    ("ctrl-alt-o", editor_keys::OPTIMIZE_IMPORTS),
    ("ctrl-alt-i", editor_keys::AUTO_INDENT),
    ("alt-enter", editor_keys::SHOW_ACTIONS),
    ("alt-q", editor_keys::CONTEXT_INFO),
    ("ctrl--", editor_keys::FOLD),
    ("ctrl-numpad_subtract", editor_keys::FOLD),
    ("ctrl-=", editor_keys::UNFOLD),
    ("ctrl-numpad_add", editor_keys::UNFOLD),
    ("ctrl-shift--", editor_keys::FOLD_ALL),
    ("ctrl-shift-=", editor_keys::UNFOLD_ALL),
    ("ctrl-.", editor_keys::FOLD_SELECTION),
    ("ctrl-alt-=", editor_keys::EXPAND_REGION_RECURSIVELY),
    ("ctrl-alt--", editor_keys::COLLAPSE_REGION_RECURSIVELY),
    ("ctrl-space", editor_keys::COMPLETE),
    ("ctrl-shift-space", editor_keys::SMART_TYPE_COMPLETION),
    ("ctrl-alt-space", editor_keys::CLASS_NAME_COMPLETION),
    ("ctrl-p", editor_keys::PARAMETER_INFO),
    ("ctrl-q", editor_keys::QUICK_DOC),
    ("shift-f1", editor_keys::EXTERNAL_DOC),
    ("ctrl-f1", editor_keys::ERROR_DESCRIPTION),
    ("f2", editor_keys::NEXT_ERROR),
    ("ctrl-alt-t", editor_keys::SURROUND_WITH),
    ("ctrl-alt-j", editor_keys::SURROUND_WITH_LIVE_TEMPLATE),
    ("ctrl-j", editor_keys::INSERT_TEMPLATE),
    ("ctrl-o", editor_keys::OVERRIDE_METHODS),
    ("ctrl-i", editor_keys::IMPLEMENT_METHODS),
    ("alt-insert", editor_keys::GENERATE),
    ("ctrl-shift-delete", editor_keys::UNWRAP),
    ("ctrl-alt-shift-c", editor_keys::COPY_REFERENCE),
    ("f11", editor_keys::TOGGLE_BOOKMARK),
    ("ctrl-f11", editor_keys::BOOKMARK_MNEMONIC),
    ("shift-f11", editor_keys::SHOW_BOOKMARKS),
    ("ctrl-f", editor_keys::FIND),
    ("ctrl-r", editor_keys::REPLACE),
    ("f3", editor_keys::FIND_NEXT),
    ("shift-f3", editor_keys::FIND_PREVIOUS),
    ("ctrl-f3", editor_keys::FIND_WORD_AT_CARET),
    ("ctrl-shift-f3", editor_keys::FIND_PREV_WORD_AT_CARET),
    ("ctrl-shift-f7", editor_keys::HIGHLIGHT_USAGES),
    ("ctrl-f7", editor_keys::FIND_USAGES_IN_FILE),
    ("alt-up", editor_keys::METHOD_UP),
    ("alt-down", editor_keys::METHOD_DOWN),
    ("ctrl-[", editor_keys::CODE_BLOCK_START),
    ("ctrl-]", editor_keys::CODE_BLOCK_END),
    ("ctrl-shift-m", editor_keys::MATCH_BRACKET),
    ("ctrl-shift-backspace", editor_keys::LAST_EDIT),
    ("ctrl-b", editor_keys::GOTO_DECLARATION),
    ("ctrl-alt-b", editor_keys::GOTO_IMPLEMENTATION),
    ("ctrl-u", editor_keys::GOTO_SUPER),
    ("ctrl-h", editor_keys::TYPE_HIERARCHY),
    ("ctrl-alt-h", editor_keys::CALL_HIERARCHY),
    ("alt-f7", editor_keys::FIND_USAGES),
    ("ctrl-alt-f7", editor_keys::SHOW_USAGES),
    ("ctrl-g", editor_keys::GOTO_LINE),
    ("ctrl-alt-down", editor_keys::NEXT_OCCURRENCE),
    ("ctrl-alt-up", editor_keys::PREVIOUS_OCCURRENCE),
    ("ctrl-alt-n", editor_keys::INLINE),
    ("ctrl-alt-v", editor_keys::EXTRACT_VARIABLE),
    ("ctrl-alt-f", editor_keys::EXTRACT_FIELD),
    ("ctrl-alt-c", editor_keys::EXTRACT_CONSTANT),
    ("ctrl-alt-p", editor_keys::INTRODUCE_PARAMETER),
    ("ctrl-alt-m", editor_keys::EXTRACT_METHOD),
    ("ctrl-alt-shift-t", editor_keys::REFACTOR_THIS),
    ("shift-f6", editor_keys::RENAME),
    ("f6", editor_keys::MOVE),
    ("ctrl-f6", editor_keys::CHANGE_SIGNATURE),
    ("alt-delete", editor_keys::SAFE_DELETE),
    ("ctrl-shift-up", editor_keys::MOVE_STATEMENT_UP),
    ("ctrl-shift-down", editor_keys::MOVE_STATEMENT_DOWN),
    ("ctrl-alt-shift-left", editor_keys::MOVE_ELEMENT_LEFT),
    ("ctrl-alt-shift-right", editor_keys::MOVE_ELEMENT_RIGHT),
    ("ctrl-shift-numpad_divide", editor_keys::BLOCK_COMMENT),
    ("ctrl-shift-numpad_subtract", editor_keys::FOLD_ALL),
    ("ctrl-shift-numpad_add", editor_keys::UNFOLD_ALL),
    (
        "ctrl-alt-numpad_add",
        editor_keys::EXPAND_REGION_RECURSIVELY,
    ),
    (
        "ctrl-alt-numpad_subtract",
        editor_keys::COLLAPSE_REGION_RECURSIVELY,
    ),
    ("alt-f3", editor_keys::FIND),
    ("ctrl-l", editor_keys::FIND_NEXT),
    ("ctrl-shift-l", editor_keys::FIND_PREVIOUS),
];

/// Keys of the window that are not the editor's: navigation, search, refactoring and the
/// workspace commands. The editor context comes first, so a key of the editor is looked up
/// there before it reaches these.
const WORKSPACE_PAIRS: &[(&str, &str)] = &[
    ("ctrl-shift-n", keys::GOTO_FILE),
    ("ctrl-n", keys::GOTO_CLASS),
    ("ctrl-alt-shift-n", keys::GOTO_SYMBOL),
    ("ctrl-shift-a", keys::FIND_ACTION),
    ("ctrl-e", keys::RECENT_FILES),
    ("ctrl-shift-e", keys::RECENT_LOCATIONS),
    ("ctrl-alt-left", keys::BACK),
    ("ctrl-alt-right", keys::FORWARD),
    ("ctrl-shift-t", keys::GOTO_TEST),
    ("alt-home", keys::SHOW_NAV_BAR),
    ("ctrl-alt-f12", keys::SHOW_FILE_PATH),
    ("ctrl-shift-f", keys::FIND_IN_FILES),
    ("ctrl-shift-r", keys::REPLACE_IN_FILES),
    ("ctrl-f12", keys::FILE_STRUCTURE),
    ("ctrl-shift-f10", keys::RUN_CLASS),
    ("ctrl-`", keys::QUICK_CHANGE_SCHEME),
    ("ctrl-tab", keys::SWITCHER),
    ("ctrl-shift-tab", keys::SWITCHER),
    ("ctrl-alt-shift-insert", keys::NEW_SCRATCH_FILE),
    ("ctrl-alt-shift-f7", keys::SHOW_SETTINGS_AND_FIND_USAGES),
    ("ctrl-alt-e", keys::TOGGLE_FIND_IN_SELECTION),
    ("alt-shift-right", keys::NEXT_EDITOR_TAB),
    ("alt-shift-left", keys::PREVIOUS_EDITOR_TAB),
    ("ctrl-shift-f4", keys::CLOSE_ACTIVE_TAB),
    ("ctrl-alt-z", keys::ROLLBACK_CHANGED_LINES),
    ("ctrl-alt-shift-down", keys::NEXT_CHANGE),
    ("ctrl-alt-shift-up", keys::PREVIOUS_CHANGE),
    ("ctrl-shift-f12", keys::HIDE_ALL_WINDOWS),
    ("f12", keys::JUMP_TO_LAST_WINDOW),
    ("ctrl-shift-'", keys::MAXIMIZE_TOOL_WINDOW),
    ("ctrl-shift-o", keys::RELOAD_PROJECT),
    ("alt-shift-c", keys::RECENT_CHANGES),
    ("menu", keys::SHOW_POPUP_MENU),
];

/// Keys of the window without a context: they run from anywhere, the editor included, so
/// each one is the row of the window table with the action spelled as the table has it.
const WINDOW_PAIRS: &[(&str, Option<&str>, &str)] = &[
    ("alt-1", None, "workspace::ToggleProject"),
    ("alt-2", None, "workspace::ToggleBookmarks"),
    ("alt-3", None, "workspace::ToggleUsages"),
    ("alt-4", None, "workspace::ToggleRun"),
    ("alt-5", None, "workspace::ToggleDebug"),
    ("alt-6", None, "workspace::ToggleProblems"),
    ("alt-7", None, "workspace::ToggleStructure"),
    ("alt-8", None, "workspace::ToggleServices"),
    ("alt-9", None, "workspace::ToggleLog"),
    ("alt-0", None, "workspace::ToggleCommit"),
    ("alt-f12", None, "workspace::ToggleTerminal"),
    ("shift-escape", None, "workspace::HideToolWindow"),
    ("escape", None, "workspace::Dismiss"),
    ("alt-left", None, "workspace::TabLeft"),
    ("alt-right", None, "workspace::TabRight"),
    ("ctrl-f4", None, "workspace::CloseTab"),
    ("ctrl-alt-s", None, "workspace::ShowSettings"),
    ("ctrl-alt-shift-s", None, "workspace::ProjectStructure"),
    ("ctrl-alt-insert", None, "workspace::NewElementSamePlace"),
    ("ctrl-k", None, "workspace::ShowCommit"),
    ("ctrl-shift-k", None, "workspace::PushChanges"),
    ("ctrl-t", None, "workspace::UpdateProject"),
    ("ctrl-shift-`", None, "workspace::ShowBranches"),
    ("alt-`", None, "workspace::VcsQuickList"),
    ("ctrl-alt-y", None, "workspace::Synchronize"),
    ("shift-f10", None, "workspace::Run"),
    ("shift-f9", None, "workspace::Debug"),
    ("ctrl-f9", None, "workspace::BuildProject"),
    ("ctrl-shift-f9", None, "workspace::Compile"),
    ("ctrl-f5", None, "workspace::Rerun"),
    ("ctrl-f2", None, "workspace::Stop"),
    ("f8", None, "workspace::StepOver"),
    ("f7", None, "workspace::StepInto"),
    ("shift-f8", None, "workspace::StepOut"),
    ("f9", None, "workspace::Resume"),
    ("alt-f9", None, "workspace::RunToCursor"),
    ("alt-f8", None, "workspace::Evaluate"),
    ("ctrl-f8", None, "workspace::ToggleBreakpoint"),
    ("alt-shift-f10", None, "workspace::ChooseRunConfiguration"),
    ("alt-shift-f9", None, "workspace::ChooseDebugConfiguration"),
    ("f5", None, "workspace::CopyElement"),
    ("ctrl-alt-home", None, "workspace::GotoRelated"),
    ("ctrl-alt-]", None, "workspace::NextProjectWindow"),
    ("ctrl-alt-[", None, "workspace::PreviousProjectWindow"),
    ("ctrl-s", Some("Workspace"), "workspace::SaveAll"),
    ("f2", Some("Workspace"), "workspace::NextProblem"),
    ("shift-f2", Some("Workspace"), "workspace::PreviousProblem"),
    ("ctrl-shift-f8", None, "workspace::EditBreakpoint"),
    ("ctrl-alt-f8", None, "workspace::QuickEvaluate"),
];

/// Keys of the project tree, which run in its context on top of the window keys.
const TREE_PAIRS: &[(&str, &str)] = &[
    ("alt-insert", "project_panel::NewItem"),
    ("shift-f6", "project_panel::RenameRow"),
    ("delete", "project_panel::DeleteRow"),
    ("alt-delete", "project_panel::SafeDeleteRow"),
    ("ctrl-x", "project_panel::CutRows"),
    ("ctrl-c", "project_panel::CopyRows"),
    ("ctrl-v", "project_panel::PasteRows"),
    ("ctrl-shift-c", "project_panel::CopyPaths"),
    ("ctrl-=", "project_panel::ExpandAllRows"),
    ("ctrl--", "project_panel::CollapseAllRows"),
    ("numpad_add", "project_panel::ExpandNode"),
    ("numpad_subtract", "project_panel::CollapseNode"),
    ("shift-enter", "project_panel::OpenInRightSplitRow"),
    ("ctrl-d", "project_panel::CompareTwoFiles"),
    ("ctrl-alt-l", "project_panel::ReformatRows"),
    ("f4", "project_panel::OpenRow"),
];

#[test]
fn the_editor_and_workspace_keys_run_their_idea_actions() {
    let (_registry, keyboard) = keymap::default_keymap_for(Platform::Windows);
    let contexts = [editor_keys::CONTEXT, keys::CONTEXT];
    for (chord, action) in EDITOR_PAIRS.iter().chain(WORKSPACE_PAIRS) {
        let stroke =
            keymap::Keystroke::parse(chord).unwrap_or_else(|error| panic!("{chord}: {error}"));
        let found = keyboard.lookup(&[stroke], &contexts);
        assert_eq!(
            found,
            Lookup::Action(action),
            "{chord} in the editor and the window"
        );
    }
    assert_eq!(
        keyboard.double(Modifier::Shift),
        Some(keys::SEARCH_EVERYWHERE)
    );
    assert_eq!(keyboard.double(Modifier::Ctrl), Some(keys::RUN_ANYTHING));
}

#[test]
fn the_plugin_keys_run_their_idea_actions_on_each_platform() {
    let contexts = [editor_keys::CONTEXT, keys::CONTEXT];
    let (_, windows) = keymap::default_keymap_for(Platform::Windows);
    let found = windows.lookup(&[keymap_stroke("ctrl-shift-o")], &contexts);
    assert_eq!(
        found,
        Lookup::Action(keys::RELOAD_PROJECT),
        "Ctrl+Shift+O on Windows"
    );
    let (_, mac) = keymap::default_keymap_for(Platform::MacOs);
    let found = mac.lookup(&[keymap_stroke("cmd-shift-i")], &contexts);
    assert_eq!(
        found,
        Lookup::Action(keys::RELOAD_PROJECT),
        "Command+Shift+I on macOS"
    );
}

fn keymap_stroke(text: &str) -> keymap::Keystroke {
    keymap::Keystroke::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[test]
fn the_window_keys_run_their_idea_actions() {
    for (chord, context, action) in WINDOW_PAIRS {
        let found = WINDOW_KEYS
            .iter()
            .any(|row| row.keys == *chord && row.context == *context && row.action == *action);
        assert!(found, "{chord} in {context:?} runs {action}");
    }
}

#[test]
fn the_tree_keys_run_their_idea_actions() {
    for (chord, action) in TREE_PAIRS {
        let found = crate::project::PANEL_KEYS.iter().any(|row| {
            row.keys == *chord && row.context == Some("ProjectPanel") && row.action == *action
        });
        assert!(found, "{chord} in the project tree runs {action}");
    }
}
