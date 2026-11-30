//! The completion list as IDEA draws it: a plain row with the typed letters marked and
//! one type on the right, the overloads of a name next to each other, and a code block of
//! the documentation that does not end with an empty grey line.

use lang_api::{CompletionEntry, CompletionKind};

use crate::semantic::{Completion, CompletionCase, CompletionDoc, completion_doc_rows};

fn method(label: &str, detail: &str, sort: &str) -> CompletionEntry {
    CompletionEntry {
        label: label.to_owned(),
        detail: Some(detail.to_owned()),
        sort_text: Some(sort.to_owned()),
        kind: CompletionKind::Method,
        ..CompletionEntry::default()
    }
}

fn matched(completion: &Completion, row: usize, left: &str) -> Vec<String> {
    completion
        .highlights(row, left)
        .into_iter()
        .map(|range| left[range].to_owned())
        .collect()
}

#[test]
fn a_completion_row_marks_the_typed_letters_and_names_one_type_on_the_right() {
    let entries = vec![method(
        "substring(int beginIndex) : String",
        "String.substring(int beginIndex) : String",
        "0001",
    )];
    let completion = Completion::new(0, entries, true, "subs", CompletionCase::None, &[]);
    let row = completion.label(0);
    assert_eq!(
        row.left, "substring(int beginIndex)",
        "the parameters stand in the plain text of the name, not on the right"
    );
    assert_eq!(
        row.right.as_deref(),
        Some("String"),
        "the right column holds the type of the result and nothing else: the class that
         declares the method does not repeat it"
    );
    assert_eq!(
        matched(&completion, 0, &row.left),
        ["subs"],
        "the letters the typed prefix matched stand out"
    );
}

#[test]
fn a_member_of_the_expression_type_has_no_bold_of_its_own() {
    // IDEA draws every row of the list plain: the group of a member decides its place,
    // not its weight. The row carries the name and the type only.
    let entries = vec![
        CompletionEntry {
            label: "getCity() : String".to_owned(),
            detail: Some("Owner.getCity() : String".to_owned()),
            sort_text: Some("0009".to_owned()),
            kind: CompletionKind::Method,
            ..CompletionEntry::default()
        },
        CompletionEntry {
            label: "wait() : void".to_owned(),
            detail: Some("Object.wait() : void".to_owned()),
            sort_text: Some("0002".to_owned()),
            kind: CompletionKind::Method,
            ..CompletionEntry::default()
        },
    ];
    let completion = Completion::new(0, entries, true, "", CompletionCase::None, &[]);
    assert_eq!(
        completion.labels(),
        ["getCity() : String", "wait() : void"],
        "a member of the expression still comes before a member of the root type"
    );
    // The row has the name and the type only: there is no flag of a bold row to set,
    // so the list draws every row plain, as IDEA does.
    for row in 0..completion.shown.len() {
        let label = completion.label(row);
        assert!(!label.left.is_empty() && label.right.is_some());
    }
}

#[test]
fn the_overloads_of_one_name_stand_next_to_each_other() {
    let entries = vec![
        method("println() : void", "PrintStream.println() : void", "0001"),
        method(
            "print(String s) : void",
            "PrintStream.print(String) : void",
            "0002",
        ),
        method(
            "println(String x) : void",
            "PrintStream.println(String) : void",
            "0003",
        ),
    ];
    let completion = Completion::new(0, entries, true, "pri", CompletionCase::None, &[]);
    assert_eq!(
        completion.labels(),
        [
            "println() : void",
            "println(String x) : void",
            "print(String s) : void",
        ],
        "the second println follows the first, and the order of the names stays"
    );
}

#[test]
fn a_code_block_of_the_documentation_has_no_empty_last_line() {
    let doc = CompletionDoc::new(0, "```text\n\"unhappy\".substring(2)\n\n```\n");
    let rows = completion_doc_rows(&doc);
    let last = rows.last().expect("the block has its code line");
    assert!(
        last.runs.iter().any(|run| !run.text.trim().is_empty()),
        "the block ends with its code, not with an empty grey line: {rows:?}"
    );
}
