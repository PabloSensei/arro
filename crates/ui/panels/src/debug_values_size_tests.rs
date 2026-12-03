//! The size the adapter appends to a collection, `size=N`: the Variables list shows the
//! identity of the collection in braces and the size in grey, `{HashMap@36}  size = 6`,
//! and a line of the editor shows the size after the value without the braces.
//!
//! `cargo test -p panels debug_values_size_tests`

use dap_client::ValueShape;

use crate::debug_values::{Piece, Tone, inline_value, value_pieces};

#[test]
fn a_size_after_the_identity_of_a_collection_stands_apart_in_grey() {
    assert_eq!(
        value_pieces("HashMap@36 size=6", "HashMap", 36, ValueShape::Plain),
        vec![
            Piece::new("{HashMap@36}", Tone::Muted),
            Piece::new("  ", Tone::Plain),
            Piece::new("size = 6", Tone::Muted),
        ]
    );
}

#[test]
fn an_array_keeps_its_length_in_its_identity() {
    assert_eq!(
        value_pieces("int[3]@12", "int[]", 12, ValueShape::Plain),
        vec![Piece::new("{int[3]@12}", Tone::Muted)]
    );
}

#[test]
fn a_string_a_number_and_null_keep_their_text() {
    assert_eq!(
        value_pieces("\"abc\"", "String", 7, ValueShape::Plain),
        vec![Piece::new("\"abc\"", Tone::Text)]
    );
    assert_eq!(
        value_pieces("42", "int", 0, ValueShape::Plain),
        vec![Piece::new("42", Tone::Number)]
    );
    assert_eq!(
        value_pieces("null", "Thing", 0, ValueShape::Plain),
        vec![Piece::new("null", Tone::Keyword)]
    );
}

#[test]
fn an_inline_value_shows_the_size_and_leaves_the_other_values_alone() {
    assert_eq!(inline_value("HashMap@36 size=6"), "HashMap@36  size = 6");
    assert_eq!(inline_value("int[3]@12"), "int[3]@12");
    assert_eq!(inline_value("\"abc\""), "\"abc\"");
    assert_eq!(inline_value("null"), "null");
}
