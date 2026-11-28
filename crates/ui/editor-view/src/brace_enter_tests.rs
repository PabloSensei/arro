//! Enter after a `{` that no closing brace answers, checked on the state of an editor without
//! a window and on the text the rule reads.

use text_core::FileFormat;

use crate::blocks::opens_unclosed_block;
use crate::state::EditorState;

fn state(text: &str) -> EditorState {
    EditorState::new(text, FileFormat::default(), None, false)
}

#[test]
fn enter_after_an_unclosed_brace_puts_the_closing_brace_below() {
    let mut state = state("class A {");
    state.select_range(9..9);
    assert!(state.newline_closing_block().is_some());
    assert_eq!(state.text(), "class A {\n    \n}");
    assert_eq!(
        state.head(),
        14,
        "the caret is on the empty line, one step deeper"
    );
}

#[test]
fn the_closing_brace_goes_on_the_line_of_the_brace_indent() {
    let mut state = state("    void f() {");
    state.select_range(14..14);
    assert!(state.newline_closing_block().is_some());
    assert_eq!(state.text(), "    void f() {\n        \n    }");
    assert_eq!(state.head(), 23);
}

#[test]
fn enter_after_a_brace_with_its_closing_brace_stays_a_plain_enter() {
    let mut state = state("class A {\n}");
    state.select_range(9..9);
    assert!(state.newline_closing_block().is_none());
    assert_eq!(state.text(), "class A {\n}");
}

#[test]
fn a_selection_or_text_after_the_brace_keeps_the_plain_enter() {
    let mut text_after = state("void f() { return;");
    text_after.select_range(10..10);
    assert!(
        text_after.newline_closing_block().is_none(),
        "text follows the brace on its line"
    );
    let mut selected = state("class A {");
    selected.select_range(0..9);
    assert!(
        selected.newline_closing_block().is_none(),
        "a selection is not a caret"
    );
}

#[test]
fn a_brace_in_a_string_or_a_comment_does_not_count() {
    // The brace of the string is not a brace of the code, so the method's brace is the only
    // one left open.
    let text = "String s = \"{\";\n// {\nvoid f() {";
    assert!(opens_unclosed_block(text, text.len()));
    // A brace in a comment opens nothing: Enter after it is the plain Enter.
    let commented = "class A {\n// {";
    assert!(!opens_unclosed_block(commented, commented.len()));
}

#[test]
fn a_pasted_signature_in_a_class_is_unclosed_when_the_file_has_one_brace_more() {
    let text =
        "class A {\n    List<String> namesOf(Collection<Owner> list) {\n    void b() {\n    }\n}";
    let caret = text.find("list) {").expect("the signature") + "list) {".len();
    assert!(opens_unclosed_block(text, caret));
}

#[test]
fn a_block_with_two_unclosed_braces_is_left_alone() {
    let text = "class A {\n    void f() {";
    assert!(!opens_unclosed_block(text, text.len()));
}
