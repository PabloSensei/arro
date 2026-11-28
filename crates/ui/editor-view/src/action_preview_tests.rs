//! The lines an Alt+Enter preview shows for an edit: the lines the edit changes, with one line
//! of the text kept before and after them.

use crate::actions::change_lines;

#[test]
fn an_import_added_to_a_long_header_shows_that_line_with_its_context() {
    let header: Vec<String> = (1..=40).map(|number| format!("line {number}")).collect();
    let before = header.join("\n") + "\n";
    // The server rewrites the first forty lines: the same lines, and one import after the
    // twentieth.
    let mut rewritten = header.clone();
    rewritten.insert(20, "import acme.util.Collection;".to_owned());
    let after = rewritten.join("\n") + "\n";
    assert_eq!(
        change_lines(&before, &after),
        ["  line 20", "+ import acme.util.Collection;", "  line 21"]
    );
}

#[test]
fn a_change_without_common_lines_shows_the_plain_pair() {
    assert_eq!(change_lines("problem", "fixed"), ["- problem", "+ fixed"]);
}

#[test]
fn an_edit_that_changes_nothing_shows_nothing() {
    assert!(change_lines("same\ntext", "same\ntext").is_empty());
}

#[test]
fn the_caps_count_the_changed_lines_and_not_the_kept_ones() {
    let before = "top\nold 1\nold 2\nold 3\nold 4\nold 5\nold 6\nbottom";
    let after =
        "top\nnew 1\nnew 2\nnew 3\nnew 4\nnew 5\nnew 6\nnew 7\nnew 8\nnew 9\nnew 10\nbottom";
    let lines = change_lines(before, after);
    assert_eq!(lines.first().map(String::as_str), Some("  top"));
    assert_eq!(lines.last().map(String::as_str), Some("  bottom"));
    let removed = lines.iter().filter(|line| line.starts_with("- ")).count();
    let added = lines.iter().filter(|line| line.starts_with("+ ")).count();
    assert_eq!(
        (removed, added),
        (4, 8),
        "four removed and eight added lines at most"
    );
}
