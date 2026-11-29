//! How the Debug window draws the values of variables and watches: the text of a value split
//! into pieces with a colour role each, the icon that says what a variable is, and whether
//! the scopes of a frame have headers.
//!
//! The rules read what the adapter sent: the value, the type, the handle of the children, the
//! presentation hint of the variable and the hint of its scope. They need no window, so their
//! tests run on every platform.

use dap_client::{Scope, VariableHint};

/// The colour role of a piece of a value. The window maps each role to a theme colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// The text colour of the window.
    Plain,
    /// The grey of what names a value without being it: the identity of an object or array.
    Muted,
    /// A string or a character, in the colour of string literals.
    Text,
    /// A number, in the colour of number literals.
    Number,
    /// `true`, `false` and `null`, in the colour of keywords.
    Keyword,
}

/// A piece of the text of a value, with its colour role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub tone: Tone,
}

impl Piece {
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

/// The pieces of a value, as they follow `name = `.
///
/// A quoted value is a string, `true`, `false` and `null` are keywords and a plain number is
/// a number. A value that names an object or an array shows its identity, as the adapter
/// gives it, in braces, `{Type@id}`, and the text the adapter gives after the identity follows
/// in quotes. An array whose identity comes as `(id=N)` is shown as `{Type[n]@N}`. A value
/// without an identity is shown as it is.
pub fn value_pieces(value: &str, type_name: &str, reference: i64) -> Vec<Piece> {
    let text = value.trim();
    if is_quoted(text) {
        return vec![Piece::new(text, Tone::Text)];
    }
    if matches!(text, "true" | "false" | "null") {
        return vec![Piece::new(text, Tone::Keyword)];
    }
    if reference == 0 && is_number(text) {
        return vec![Piece::new(text, Tone::Number)];
    }
    if let Some(pieces) = identity_pieces(text, type_name) {
        return pieces;
    }
    vec![Piece::new(value, Tone::Plain)]
}

/// The identity of an object, `Type@id`, or of an array, `Type[n]` with its `(id=N)`, and the
/// text after it. `None` when the value names neither.
fn identity_pieces(text: &str, type_name: &str) -> Option<Vec<Piece>> {
    let (head, rest) = split_head(text);
    if let Some((_, id)) = head.rsplit_once('@')
        && !id.is_empty()
    {
        let mut pieces = vec![Piece::new(format!("{{{head}}}"), Tone::Muted)];
        if !rest.is_empty() {
            pieces.push(Piece::new(" ", Tone::Plain));
            pieces.push(Piece::new(quoted(rest), Tone::Text));
        }
        return Some(pieces);
    }
    if type_name.ends_with(']') || head.ends_with(']') {
        let shown = match array_id(rest) {
            Some(id) => format!("{{{head}@{id}}}"),
            None => format!("{{{head}}}"),
        };
        return Some(vec![Piece::new(shown, Tone::Muted)]);
    }
    None
}

/// The first word of a value and the text after it, trimmed.
fn split_head(text: &str) -> (&str, &str) {
    match text.find(char::is_whitespace) {
        Some(at) => (&text[..at], text[at..].trim()),
        None => (text, ""),
    }
}

/// The number of an array written as `(id=N)`.
fn array_id(rest: &str) -> Option<&str> {
    let inner = rest.strip_prefix("(id=")?.strip_suffix(')')?;
    (!inner.is_empty() && inner.chars().all(|c| c.is_ascii_alphanumeric())).then_some(inner)
}

fn is_quoted(text: &str) -> bool {
    text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')))
}

fn quoted(text: &str) -> String {
    if is_quoted(text) {
        text.to_owned()
    } else {
        format!("\"{text}\"")
    }
}

fn is_number(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
        && text.parse::<f64>().is_ok()
}

/// What a variable is, for its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// `this`, the object the frame runs in.
    This,
    /// A parameter of a frame: a variable of the group the adapter calls arguments.
    Parameter,
    /// A field of an object, or a static field.
    Field,
    /// A local variable, or an element of an array.
    Variable,
}

/// The group a variable is listed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder<'a> {
    /// A scope of a frame: its handle and the presentation hint the adapter gave it.
    Scope { reference: i64, hint: &'a str },
    /// An object or an array by its handle: its variables are fields or elements.
    Object { reference: i64 },
}

impl Holder<'_> {
    /// The handle of the group, which the variables of the group name as their parent.
    pub fn reference(self) -> i64 {
        match self {
            Holder::Scope { reference, .. } | Holder::Object { reference } => reference,
        }
    }
}

/// The role of a variable from its name, its presentation hint and the group it is listed in.
pub fn role_of(name: &str, hint: &VariableHint, holder: Holder) -> Role {
    match holder {
        Holder::Scope {
            hint: scope_hint, ..
        } => {
            if name == "this" {
                Role::This
            } else if scope_hint == "arguments" {
                Role::Parameter
            } else if hint.kind == "property" || hint.is_static() {
                Role::Field
            } else {
                Role::Variable
            }
        }
        Holder::Object { .. } => {
            if is_index(name) {
                Role::Variable
            } else {
                Role::Field
            }
        }
    }
}

/// An element of an array is named by its index: `0`, or `[0]`.
fn is_index(name: &str) -> bool {
    name.starts_with('[') || (!name.is_empty() && name.chars().all(|c| c.is_ascii_digit()))
}

impl Role {
    /// The name of the icon of the role in the IntelliJ icon set.
    pub fn icon(self) -> &'static str {
        match self {
            Role::This => "nodes/class",
            Role::Parameter => "nodes/parameter",
            Role::Field => "nodes/field",
            Role::Variable => "nodes/variable",
        }
    }
}

/// Whether the Variables list writes the name of each scope. A frame with one scope shows
/// its variables straight; with several (Local, Static) each scope keeps its header.
pub fn shows_scope_headers(scopes: &[Scope]) -> bool {
    scopes.len() > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(kind: &str, attributes: &[&str]) -> VariableHint {
        VariableHint {
            kind: kind.to_owned(),
            attributes: attributes.iter().map(|word| (*word).to_owned()).collect(),
        }
    }

    fn scope(name: &str, hint: &str) -> Scope {
        Scope {
            name: name.to_owned(),
            reference: 1,
            expensive: false,
            hint: hint.to_owned(),
        }
    }

    #[test]
    fn an_object_shows_its_identity_in_braces_and_no_type() {
        assert_eq!(
            value_pieces("Thing@1", "Thing", 101),
            vec![Piece::new("{Thing@1}", Tone::Muted)]
        );
        // An object without children has no handle of its own, but the same identity.
        assert_eq!(
            value_pieces("Thing@1", "Thing", 0),
            vec![Piece::new("{Thing@1}", Tone::Muted)]
        );
    }

    #[test]
    fn the_text_after_the_identity_of_an_object_follows_in_quotes() {
        assert_eq!(
            value_pieces("Thing@1 Mock for Owner, hashCode: 1234", "Thing", 101),
            vec![
                Piece::new("{Thing@1}", Tone::Muted),
                Piece::new(" ", Tone::Plain),
                Piece::new("\"Mock for Owner, hashCode: 1234\"", Tone::Text),
            ]
        );
    }

    #[test]
    fn a_quoted_value_is_a_string_even_when_it_has_children() {
        assert_eq!(
            value_pieces("\"abc\"", "String", 7),
            vec![Piece::new("\"abc\"", Tone::Text)]
        );
        assert_eq!(
            value_pieces("\"abc\"", "String", 0),
            vec![Piece::new("\"abc\"", Tone::Text)]
        );
    }

    #[test]
    fn numbers_keywords_and_null_have_their_own_tones() {
        assert_eq!(
            value_pieces("42", "int", 0),
            vec![Piece::new("42", Tone::Number)]
        );
        assert_eq!(
            value_pieces("-1.5E3", "double", 0),
            vec![Piece::new("-1.5E3", Tone::Number)]
        );
        assert_eq!(
            value_pieces("true", "boolean", 0),
            vec![Piece::new("true", Tone::Keyword)]
        );
        assert_eq!(
            value_pieces("null", "Thing", 0),
            vec![Piece::new("null", Tone::Keyword)]
        );
    }

    #[test]
    fn an_array_shows_its_type_and_its_identity() {
        assert_eq!(
            value_pieces("int[3]  (id=45)", "int[]", 46),
            vec![Piece::new("{int[3]@45}", Tone::Muted)]
        );
        assert_eq!(
            value_pieces("int[3]", "int[]", 46),
            vec![Piece::new("{int[3]}", Tone::Muted)]
        );
    }

    #[test]
    fn a_value_without_an_identity_is_shown_as_it_is() {
        assert_eq!(
            value_pieces("ArrayList (2)", "ArrayList", 101),
            vec![Piece::new("ArrayList (2)", Tone::Plain)]
        );
    }

    #[test]
    fn a_field_of_the_object_and_a_static_field_are_fields() {
        assert_eq!(
            role_of("mockMvc", &hint("", &[]), Holder::Object { reference: 101 }),
            Role::Field
        );
        assert_eq!(
            role_of(
                "owners",
                &hint("property", &[]),
                Holder::Scope {
                    reference: 1,
                    hint: ""
                }
            ),
            Role::Field
        );
        assert_eq!(
            role_of(
                "CONSTANT",
                &hint("", &["static"]),
                Holder::Scope {
                    reference: 1,
                    hint: ""
                }
            ),
            Role::Field
        );
    }

    #[test]
    fn this_is_the_class_icon_and_a_parameter_comes_from_the_arguments_group() {
        assert_eq!(
            role_of(
                "this",
                &hint("", &[]),
                Holder::Scope {
                    reference: 1,
                    hint: "locals"
                }
            ),
            Role::This
        );
        assert_eq!(
            role_of(
                "id",
                &hint("", &[]),
                Holder::Scope {
                    reference: 1,
                    hint: "arguments"
                }
            ),
            Role::Parameter
        );
    }

    #[test]
    fn a_local_variable_and_an_element_of_an_array_are_variables() {
        assert_eq!(
            role_of(
                "count",
                &hint("", &[]),
                Holder::Scope {
                    reference: 1,
                    hint: "locals"
                }
            ),
            Role::Variable
        );
        assert_eq!(
            role_of("0", &hint("", &[]), Holder::Object { reference: 101 }),
            Role::Variable
        );
        assert_eq!(
            role_of("[1]", &hint("", &[]), Holder::Object { reference: 101 }),
            Role::Variable
        );
    }

    #[test]
    fn the_roles_name_different_icons() {
        let icons = [
            Role::This.icon(),
            Role::Parameter.icon(),
            Role::Field.icon(),
            Role::Variable.icon(),
        ];
        for (index, icon) in icons.iter().enumerate() {
            assert!(!icons[..index].contains(icon), "{icon} is named twice");
        }
        assert_eq!(Role::This.icon(), "nodes/class");
        assert_eq!(Role::Field.icon(), "nodes/field");
        assert_eq!(Role::Variable.icon(), "nodes/variable");
        assert_eq!(Role::Parameter.icon(), "nodes/parameter");
    }

    #[test]
    fn one_scope_has_no_header_and_two_scopes_have_both() {
        assert!(!shows_scope_headers(&[]));
        assert!(!shows_scope_headers(&[scope("Local", "locals")]));
        assert!(shows_scope_headers(&[
            scope("Local", "locals"),
            scope("Static", ""),
        ]));
    }
}
