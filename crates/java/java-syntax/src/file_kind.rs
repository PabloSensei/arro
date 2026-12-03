//! The kind of the main type of a file: the icon of a tab, a tree or a list names the file
//! by it rather than by its extension. The scan reads one tree in the background and never
//! blocks the interface.

use std::path::Path;

use tree_sitter::Node;

/// What the main type of a file declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Class,
    AbstractClass,
    Interface,
    Enum,
    Record,
    Annotation,
}

/// The kind of the main top-level type of `text`: the one named after the file, otherwise
/// the first one. A class is what a file that declares no type, or whose text does not
/// parse, shows.
pub fn file_kind(path: &Path, text: &str) -> FileKind {
    let Some(tree) = super::edit::parse(text) else {
        return FileKind::Class;
    };
    let stem = path.file_stem().map(|stem| stem.to_string_lossy());
    let root = tree.root_node();
    let mut first = None;
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        let Some(kind) = kind_of(child, text) else {
            continue;
        };
        let name = child
            .child_by_field_name("name")
            .and_then(|name| text.get(name.byte_range()));
        if stem.as_deref() == name {
            return kind;
        }
        first.get_or_insert(kind);
    }
    first.unwrap_or(FileKind::Class)
}

fn kind_of(node: Node<'_>, text: &str) -> Option<FileKind> {
    let kind = match node.kind() {
        "class_declaration" => {
            if super::diagram::modifiers_of(node, text).abstract_type {
                FileKind::AbstractClass
            } else {
                FileKind::Class
            }
        }
        "interface_declaration" => FileKind::Interface,
        "enum_declaration" => FileKind::Enum,
        "record_declaration" => FileKind::Record,
        "annotation_type_declaration" => FileKind::Annotation,
        _ => return None,
    };
    Some(kind)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{FileKind, file_kind};

    fn kind(path: &str, text: &str) -> FileKind {
        file_kind(Path::new(path), text)
    }

    #[test]
    fn every_declaration_gives_its_kind() {
        assert_eq!(
            kind(
                "Repo.java",
                "public interface Repo {\n    Kind kind();\n}\n"
            ),
            FileKind::Interface
        );
        assert_eq!(
            kind("Kind.java", "public enum Kind { CAT, DOG }\n"),
            FileKind::Enum
        );
        assert_eq!(
            kind("Point.java", "public record Point(int x, int y) {}\n"),
            FileKind::Record
        );
        assert_eq!(
            kind("Marker.java", "public @interface Marker {}\n"),
            FileKind::Annotation
        );
        assert_eq!(
            kind("Base.java", "public abstract class Base {}\n"),
            FileKind::AbstractClass
        );
        assert_eq!(
            kind("Owner.java", "public class Owner {}\n"),
            FileKind::Class
        );
    }

    #[test]
    fn the_type_named_after_the_file_wins_over_the_first() {
        let text = "class Helper {}\ninterface Repo {}\n";
        assert_eq!(kind("Repo.java", text), FileKind::Interface);
        assert_eq!(
            kind("Other.java", text),
            FileKind::Class,
            "a file without a type of its own shows its first type"
        );
    }

    #[test]
    fn a_file_without_a_type_or_with_broken_text_is_a_class() {
        assert_eq!(kind("Notes.java", "package demo;\n"), FileKind::Class);
        assert_eq!(kind("Broken.java", "class {{{"), FileKind::Class);
        assert_eq!(kind("Empty.java", ""), FileKind::Class);
    }
}
