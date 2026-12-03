//! Enter in front of the spaces and tabs of a line, checked on the state of an editor without a
//! window: the blanks after the caret leave with the line break, and the new line keeps only the
//! indent of its block.

use keymap::editor as actions;
use text_core::FileFormat;

use crate::state::EditorState;

fn state(text: &str) -> EditorState {
    EditorState::new(text, FileFormat::default(), None, false)
}

#[test]
fn enter_before_a_tab_leaves_one_indent_before_the_text() {
    // A comment typed in front of a field, then Enter at the end of the comment.
    let mut state = state("\t// changed for the walk\tprivate String city;");
    state.select_range(24..24);
    state.perform(actions::NEWLINE, 10);
    assert_eq!(
        state.text(),
        "\t// changed for the walk\n\tprivate String city;"
    );
}

#[test]
fn enter_before_spaces_leaves_one_indent_before_the_text() {
    let mut state = state("    // changed    private String city;");
    state.select_range(14..14);
    state.perform(actions::NEWLINE, 10);
    assert_eq!(state.text(), "    // changed\n    private String city;");
}

#[test]
fn enter_before_a_deeper_line_keeps_its_depth() {
    let mut state = state("\t\tfoo();\t\tbar();");
    state.select_range(8..8);
    state.perform(actions::NEWLINE, 10);
    assert_eq!(state.text(), "\t\tfoo();\n\t\tbar();");
}

#[test]
fn enter_in_a_word_keeps_the_text_after_the_caret() {
    let mut state = state("  abcd");
    state.select_range(4..4);
    state.perform(actions::NEWLINE, 10);
    assert_eq!(state.text(), "  ab\n  cd");
}

#[test]
fn two_carets_in_one_run_of_blanks_each_replace_their_own_blanks() {
    let mut state = state("\ta    b");
    state.select_range(2..2);
    state.click(4, false, true, 1);
    state.perform(actions::NEWLINE, 10);
    assert_eq!(state.text(), "\ta\n\t\n\tb");
    assert_eq!(state.selections().len(), 2);
}
