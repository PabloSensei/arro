//! A mark that the text outran asks for a line or an offset past the end.

use text_core::{RopeStore, TextStore};

#[test]
fn a_line_past_the_end_is_the_end_of_the_text() {
    let store = RopeStore::from_text("one\ntwo\n");
    assert_eq!(store.line_count(), 3);
    assert_eq!(store.line_to_offset(3), store.len());
    assert_eq!(store.line_to_offset(186), store.len());
}

#[test]
fn an_offset_past_the_end_is_on_the_last_line() {
    let store = RopeStore::from_text("one\ntwo");
    assert_eq!(store.offset_to_line(500), 1);
}
