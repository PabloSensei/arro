//! Grammar and queries of the language.

mod config_keys;
mod declaration_spans;
mod declarations;
mod diagram;
mod edit;
mod endpoints;
mod expressions;
mod extract_name;
mod file_kind;
mod implicit;
mod inline;
mod spelling;
mod spring_beans;
mod spring_data;
mod statement;
mod structural;

use std::sync::OnceLock;

pub use config_keys::{ConfigKey, config_key_at};
pub use declaration_spans::declaration_spans;
pub use diagram::{
    DiagramField, DiagramFile, DiagramMethod, DiagramType, DiagramTypeKind, DiagramTypeRef,
    DiagramVisibility, diagram_file,
};
pub use edit::{
    Deletion, DeletionKind, SuppressTarget, SuppressionEdit, TestableMethod, UnwrapEdit, deletion,
    enclosing_type_at, first_type_name, first_type_offset, method_at, method_body_at,
    superclass_name, suppression_edit, testable_method_signatures, testable_methods,
    type_declares_method, unwrap_edits,
};
pub use endpoints::endpoints;
pub use expressions::{ExpressionShape, LiteralKind, expression_shape, expressions_at};
pub use extract_name::suggest_name;
pub use file_kind::{FileKind, file_kind};
pub use implicit::implicit_use_spans;
pub use inline::identifiers_around;
pub use lang_api::StructuralTemplate as ReadyTemplate;
pub use spelling::{Place as SpellPlaceFound, places as spelling_places};
pub use spring_beans::{
    Annotation, Constructor, FACTORY, Field, File as SpringFile, Method, Parameter, STEREOTYPES,
    Type, spring_file,
};
pub use spring_data::{
    Alias, AliasSource, Boundary, Condition, Connector, MethodCursor, MethodName, OPERATOR_WORDS,
    Operator, Order, Prefix, PropertyPath, Query, Reference, Segment, Token as QueryToken,
    TokenKind, method_cursor, parse_method_name, parse_query, token_at, tokens as query_tokens,
};
pub use statement::{StatementEdit, complete_statement};
pub use structural::{
    Search as StructuralSearch, find as structural_find, ready_templates,
    replace as structural_replace, variables as structural_variables,
};
use syntax::{FoldStyle, LanguageConfig, StatementRules, TagSymbols};

const FOLD_STYLES: &[FoldStyle] = &[
    FoldStyle {
        capture: "fold.imports",
        placeholder: "...",
        keep: "import ".len(),
        joined: true,
        collapsed_on_open: true,
    },
    FoldStyle {
        capture: "fold.doc",
        placeholder: "/** ... */",
        keep: 0,
        joined: false,
        collapsed_on_open: false,
    },
    FoldStyle {
        capture: "fold.comment",
        placeholder: "/* ... */",
        keep: 0,
        joined: false,
        collapsed_on_open: false,
    },
    FoldStyle {
        capture: "fold",
        placeholder: "{...}",
        keep: 0,
        joined: false,
        collapsed_on_open: false,
    },
];

const STATEMENTS: StatementRules = StatementRules {
    terminator: ";",
    block_words: &[
        "if",
        "else",
        "for",
        "while",
        "do",
        "switch",
        "try",
        "catch",
        "finally",
        "synchronized",
        "class",
        "interface",
        "enum",
        "record",
    ],
};

pub fn config() -> LanguageConfig {
    LanguageConfig {
        name: "Java",
        grammar: tree_sitter_java_orchard::LANGUAGE.into(),
        highlights: include_str!("../../../../queries/java/highlights.scm"),
        folds: include_str!("../../../../queries/java/folds.scm"),
        indents: include_str!("../../../../queries/java/indents.scm"),
        fold_styles: FOLD_STYLES,
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        statements: Some(STATEMENTS),
        move_units: include_str!("../../../../queries/java/move.scm"),
        indent_unit: "    ",
        file_mask: "*.java !*Test.java",
        injections: Vec::new(),
    }
}

/// Declarations of a source file, for Go to Class and the file structure.
pub fn symbols() -> &'static TagSymbols {
    static SYMBOLS: OnceLock<TagSymbols> = OnceLock::new();
    SYMBOLS.get_or_init(|| {
        let query = include_str!("../../../../queries/java/symbols.scm");
        TagSymbols::new(tree_sitter_java_orchard::LANGUAGE.into(), query)
            .expect("the symbols query fits the grammar")
    })
}

/// The same declarations with the binary name of the type that owns each one: the package
/// with dots and nested types with `$`, the way a JVM debugger names a field or a method.
pub struct JavaSymbols(&'static TagSymbols);

impl lang_api::SymbolProvider for JavaSymbols {
    fn file_symbols(&self, _path: &std::path::Path, text: &str) -> Vec<lang_api::Symbol> {
        let mut symbols = self.0.symbols(text);
        qualify_owners(&mut symbols);
        symbols
    }

    /// One parse for the names and the signatures, so the outline costs what the names cost.
    fn file_declarations(&self, _path: &std::path::Path, text: &str) -> Vec<lang_api::Declared> {
        let Some(tree) = self.0.parse(text) else {
            return Vec::new();
        };
        let mut symbols = self.0.symbols_in(&tree, text);
        qualify_owners(&mut symbols);
        symbols
            .into_iter()
            .map(|symbol| declarations::declared(&tree, text, symbol))
            .collect()
    }
}

/// Replaces the dotted container of a declaration with the binary name of its type.
fn qualify_owners(symbols: &mut [lang_api::Symbol]) {
    use lang_api::SymbolKind;

    let Some(package) = symbols
        .iter()
        .find(|symbol| symbol.kind == SymbolKind::Module)
        .map(|symbol| symbol.name.clone())
    else {
        return;
    };
    for symbol in symbols.iter_mut() {
        if symbol.kind == SymbolKind::Module {
            continue;
        }
        let Some(container) = symbol.container.as_mut() else {
            continue;
        };
        // A top-level type already has the package, and a field or a method has its type.
        if *container == package {
            continue;
        }
        if let Some(rest) = container.strip_prefix(&format!("{package}.")) {
            *container = format!("{package}.{}", rest.replace('.', "$"));
        } else {
            *container = format!("{package}.{}", container.replace('.', "$"));
        }
    }
}

/// The declarations of a Java file for the outline and the debugger.
pub fn java_symbols() -> &'static JavaSymbols {
    static SYMBOLS: OnceLock<JavaSymbols> = OnceLock::new();
    SYMBOLS.get_or_init(|| JavaSymbols(symbols()))
}
