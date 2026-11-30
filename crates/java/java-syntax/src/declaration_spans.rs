//! The lines of the declarations of a Java source. The editor puts the row of a code
//! lens above the whole declaration, as IDEA draws it: over its first annotation and
//! under its documentation comment, which is a comment beside the declaration and not a
//! part of it.

use std::ops::Range;

use tree_sitter::Node;

use crate::spring_beans::{TYPE_DECLARATIONS, parse};

/// The members a code lens can speak about, besides the types.
const MEMBER_DECLARATIONS: &[&str] = &[
    "method_declaration",
    "constructor_declaration",
    "compact_constructor_declaration",
    "field_declaration",
    "constant_declaration",
    "enum_constant",
    "annotation_type_element_declaration",
];

/// The spans of the declarations of `text`: from the first line of a declaration, its
/// annotations included, to the line of its name. Lines count from zero and the end of a
/// span is not in it. A file the grammar cannot parse gives no span.
pub fn declaration_spans(text: &str) -> Vec<Range<u32>> {
    let Some(tree) = parse(text) else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    collect(tree.root_node(), &mut spans);
    spans
}

/// Visits every declaration of a node, the nested ones too.
fn collect(node: Node<'_>, spans: &mut Vec<Range<u32>>) {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if TYPE_DECLARATIONS.contains(&child.kind()) || MEMBER_DECLARATIONS.contains(&child.kind())
        {
            push_span(child, spans);
        }
        collect(child, spans);
    }
}

/// Adds the span of a declaration: its first line through the line of its name. A compact
/// constructor has no name of its own and stands on the line it starts on.
fn push_span(declaration: Node<'_>, spans: &mut Vec<Range<u32>>) {
    let start = declaration.start_position().row as u32;
    let end = declaration
        .child_by_field_name("name")
        .map_or(start, |name| name.start_position().row as u32);
    spans.push(start..end + 1);
}

#[cfg(test)]
mod tests {
    use super::declaration_spans;

    #[test]
    fn a_span_starts_at_the_first_annotation_after_the_documentation() {
        let text = "\
class Owner {
    /**
     * Doc.
     */
    @GetMapping(\"/owners\")
    public String show() { return \"\"; }

    void plain() {}
}
";
        let spans = declaration_spans(text);
        assert!(
            spans.contains(&(4..6)),
            "the label stands under the documentation: {spans:?}"
        );
        assert!(
            spans.contains(&(7..8)),
            "a declaration without annotations keeps its line: {spans:?}"
        );
    }
}
