//! M5b on top of the server: usages, rename, extract and inline, Generate, the type
//! under the caret, the super method and the type hierarchy.

use std::ops::Range;
use std::path::{Component, Path};

use ::platform;
use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt;
use lang_api::{
    ActionEntry, ActionKind, Confidence, DocumentEdit, DocumentSpot, ExpressionTypePlace,
    ExtractKind, MoveDestination, MoveKind, MovePlace, MoveQuery, MoveRequest, NameRole,
    PrepareRename, RenamePosition, RenameQuery, SelectionQuery, SourceSpan, TextSpan,
    WorkspaceChange, apply_to_text, ask,
};
use text_core::{EditKind, TextStore};
use ui_kit::*;

use crate::actions::{Own, Pick};
use crate::declaration::Declaration;
use crate::rename::{
    NOT_READY, PrepareOutcome, REFUSED, RenameInPlace, WAITING_FOR_LANGUAGE, can_rename_in_place,
    prepare_outcome,
};
use crate::semantic::{MAX_SHOWN, NO_ANSWER, first, is_word, offset_at, point_at, uri_path};
use crate::view::{DetailedUsage, EditorEvent, EditorView, Usage, UsagesUpdate};
use keymap::editor as editor_actions;

/// The places of the answer, each carrying the name the popup shows.
fn usages_of(name: &str, spans: Vec<SourceSpan>) -> Vec<Usage> {
    spans
        .into_iter()
        .map(|target| Usage {
            name: name.to_owned(),
            target,
        })
        .collect()
}

/// Whether the place names a file, compared the way the system compares paths.
fn same_file(uri: &str, path: &Path) -> bool {
    uri_path(uri).is_some_and(|found| platform::path_key(&found) == platform::path_key(path))
}

/// The places of the answer with the kind and the container of each, and the module of
/// the file it is in.
fn detailed_usages_of(
    name: &str,
    entries: Vec<lang_api::UsageEntry>,
    support: &dyn lang_api::LanguageSupport,
) -> Vec<DetailedUsage> {
    entries
        .into_iter()
        .map(|entry| {
            let module = uri_path(&entry.target.uri).and_then(|path| support.module_of(&path));
            DetailedUsage {
                name: name.to_owned(),
                target: entry.target,
                kind: entry.kind,
                container: entry.container,
                module,
            }
        })
        .collect()
}

/// A key that becomes text: one character, or a named one the keyboard sends as text.
fn is_typed_key(key: &str) -> bool {
    key.chars().count() == 1
        || matches!(
            key,
            "space"
                | "comma"
                | "period"
                | "minus"
                | "equal"
                | "slash"
                | "backslash"
                | "semicolon"
                | "quote"
                | "backquote"
                | "bracketleft"
                | "bracketright"
        )
}

/// The byte offset of a place the server names in UTF-16 units.
fn byte_at_utf16(text: &str, units: u32) -> Option<usize> {
    let mut seen = 0u32;
    for (at, character) in text.char_indices() {
        if seen == units {
            return Some(at);
        }
        seen += character.len_utf16() as u32;
        if seen > units {
            return None;
        }
    }
    (seen == units).then_some(text.len())
}

/// The text a place of the server covers in a text.
fn name_at(text: &str, position: &RenamePosition) -> Option<String> {
    let start = byte_at_utf16(text, position.offset)?;
    let end = byte_at_utf16(text, position.offset + position.length)?;
    text.get(start..end).map(str::to_owned)
}

/// The one line a list shows for an expression: its text with the runs of spaces and
/// the line breaks of a multi-line expression folded into single spaces.
fn expression_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The places an extract action replaces. The declaration it inserts is a place with
/// no text, not an occurrence it replaces.
fn replaced_places(entry: &ActionEntry) -> usize {
    entry
        .edits
        .iter()
        .flat_map(|source| &source.edits)
        .filter(|edit| edit.span.start != edit.span.end)
        .count()
}

/// The text of the file after the edits of the entry, or `None` when the entry has no
/// edits for it.
fn text_after(entry: &ActionEntry, uri: &str, text: &str) -> Option<String> {
    let source = entry.edits.iter().find(|source| source.uri == uri)?;
    Some(apply_to_text(text, &source.edits))
}

/// The role of the name an action introduces, by the kind of the action. An Introduce
/// Parameter of an object has no name the editor suggests.
fn name_role(entry: &ActionEntry) -> Option<NameRole> {
    let code = entry.code.as_deref()?;
    if code.starts_with("refactor.introduce.parameter.object") {
        None
    } else if code.starts_with("refactor.introduce.parameter") {
        Some(NameRole::Parameter)
    } else if code.starts_with("refactor.extract.variable") {
        Some(NameRole::Variable)
    } else if code.starts_with("refactor.extract.constant") {
        Some(NameRole::Constant)
    } else if code.starts_with("refactor.extract.field") {
        Some(NameRole::Field)
    } else {
        None
    }
}

/// The place of the name an Introduce Parameter gave the parameter, in the text after the
/// change, for a server that marks none: the expression it replaced now holds that name. The
/// line of the expression must read the same before and after the name, at the start of one
/// line of the new text, so the place is found by the text around it. `None` unless exactly
/// one line matches, so that a place is never guessed.
fn introduced_name_place(
    entry: &ActionEntry,
    uri: &str,
    text: &str,
    expression: &Range<usize>,
) -> Option<RenamePosition> {
    let after = text_after(entry, uri, text)?;
    let line_start = text[..expression.start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_end = text[expression.end..]
        .find('\n')
        .map_or(text.len(), |index| expression.end + index);
    let before = &text[line_start..expression.start];
    let behind = &text[expression.end..line_end];
    if before.is_empty() {
        return None;
    }
    let mut found = Vec::new();
    for (index, _) in after.match_indices(before) {
        if index > 0 && after.as_bytes()[index - 1] != b'\n' {
            continue;
        }
        let from = index + before.len();
        let rest = &after[from..];
        let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
        if let Some(name) = line.strip_suffix(behind) {
            found.push((from, name));
        }
    }
    let [(from, name)] = found.as_slice() else {
        return None;
    };
    if name.is_empty() {
        return None;
    }
    Some(RenamePosition {
        uri: uri.to_owned(),
        offset: after.get(..*from)?.encode_utf16().count() as u32,
        length: name.encode_utf16().count() as u32,
    })
}

/// The place of the name a server writes straight into the edits of an extract action,
/// without a rename command. The edit that replaces the selected expression or statement
/// with the new name or a call of it gives the name and its place in the text after the
/// edits. `None` when no such edit is found.
fn introduced_rename_place(
    entry: &ActionEntry,
    uri: &str,
    text: &str,
    expression: Option<&Range<usize>>,
) -> Option<RenamePosition> {
    let code = entry.code.as_deref().unwrap_or_default();
    let extracts = code.starts_with("refactor.extract.function")
        || code.starts_with("refactor.extract.variable")
        || code.starts_with("refactor.extract.constant")
        || code.starts_with("refactor.extract.field")
        || (code.starts_with("refactor.introduce.parameter")
            && !code.starts_with("refactor.introduce.parameter.object"));
    if !extracts {
        return None;
    }
    let source = entry.edits.iter().find(|source| source.uri == uri)?;
    let crlf = text.contains("\r\n");
    let mut ranges: Vec<(usize, usize, String, usize)> = source
        .edits
        .iter()
        .enumerate()
        .map(|(index, edit)| {
            let start = lang_api::offset_in(text, edit.span.start);
            let end = lang_api::offset_in(text, edit.span.end).max(start);
            let new_text = if crlf || !edit.text.contains('\r') {
                edit.text.clone()
            } else {
                edit.text.replace("\r\n", "\n").replace('\r', "\n")
            };
            (start, end, new_text, index)
        })
        .collect();
    ranges.sort_by_key(|(start, end, _, index)| (*start, *end, *index));
    let wanted = expression.map(|range| (range.start, range.end));
    let mut target = None;
    for (position, (start, end, new_text, _)) in ranges.iter().enumerate() {
        if start == end {
            continue;
        }
        if wanted.is_some_and(|(from, to)| *start < to && from < *end) || wanted.is_none() {
            if let Some(name) = new_text.trim_start().split(|c: char| !is_word(c)).next()
                && !name.is_empty()
            {
                target = Some((position, name.to_owned()));
                break;
            }
        }
    }
    let (target, name) = target?;
    let after = apply_to_text(text, &source.edits);
    let mut cursor = 0usize;
    let mut at = 0usize;
    for (position, (start, end, new_text, _)) in ranges.iter().enumerate() {
        let start = (*start).max(at);
        cursor += start - at;
        if position == target {
            let lead = new_text.len() - new_text.trim_start().len();
            let offset = cursor + lead;
            if !after
                .get(offset..offset + name.len())
                .is_some_and(|found| found == name)
            {
                return None;
            }
            return Some(RenamePosition {
                uri: uri.to_owned(),
                offset: after[..offset].encode_utf16().count() as u32,
                length: name.encode_utf16().count() as u32,
            });
        }
        cursor += new_text.len();
        at = (*end).max(start);
    }
    None
}

/// The name a parameter hint shows: its label without the colon after it, when the label is
/// a name.
fn parameter_label(label: &str) -> Option<String> {
    let name = label.trim().strip_suffix(':')?.trim_end();
    let mut characters = name.chars();
    let identifier = characters
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_' || first == '$')
        && characters
            .all(|character| character.is_alphanumeric() || character == '_' || character == '$');
    identifier.then(|| name.to_owned())
}

/// Shift+F6: the new name is typed here, not into the text. The first Enter asks
/// the server and shows what changes, the second applies it.
pub(crate) struct RenameField {
    pub at: usize,
    spot: DocumentSpot,
    pub text: String,
    /// The answer of the server for `text`, with the document version it is for.
    preview: Option<(i32, WorkspaceChange)>,
    pub summary: Option<String>,
}

/// F6: the destinations of the server, filtered by the text typed into the field.
/// Enter asks the server to move the file, Escape closes the field.
pub(crate) struct MoveField {
    pub at: usize,
    spot: DocumentSpot,
    kind: MoveKind,
    destinations: Vec<MoveDestination>,
    pub text: String,
    pub selected: usize,
    shown: Vec<usize>,
}

impl MoveField {
    fn new(
        at: usize,
        spot: DocumentSpot,
        kind: MoveKind,
        destinations: Vec<MoveDestination>,
    ) -> Self {
        let mut field = Self {
            at,
            spot,
            kind,
            destinations,
            text: String::new(),
            selected: 0,
            shown: Vec::new(),
        };
        field.filter();
        field
    }

    fn filter(&mut self) {
        let prefix = self.text.to_lowercase();
        self.shown = self
            .destinations
            .iter()
            .enumerate()
            .filter(|(_, destination)| {
                prefix.is_empty() || destination.name.to_lowercase().contains(&prefix)
            })
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
    }

    pub fn label(&self, row: usize) -> (&str, Option<&str>) {
        let destination = &self.destinations[self.shown[row]];
        (&destination.name, destination.detail.as_deref())
    }

    pub fn window(&self) -> Range<usize> {
        let start = self.selected.saturating_sub(MAX_SHOWN - 1);
        start..(start + MAX_SHOWN).min(self.shown.len())
    }

    pub fn chosen(&self) -> Option<&MoveDestination> {
        self.destinations.get(*self.shown.get(self.selected)?)
    }

    pub fn rows(&self) -> usize {
        self.shown.len()
    }
}

/// How visible the method an extract introduces is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Visibility {
    Private,
    Protected,
    Package,
    Public,
}

impl Visibility {
    fn label(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Protected => "protected",
            Self::Package => "package-private",
            Self::Public => "public",
        }
    }

    /// The modifier the text of a method starts with, and the word a package-private
    /// method has none of.
    fn modifier(self) -> Option<&'static str> {
        match self {
            Self::Private => Some("private"),
            Self::Protected => Some("protected"),
            Self::Package => None,
            Self::Public => Some("public"),
        }
    }

    fn next(self, forward: bool) -> Self {
        let steps = [Self::Private, Self::Protected, Self::Package, Self::Public];
        let at = steps.iter().position(|step| *step == self).unwrap_or(0);
        let len = steps.len();
        steps[(at + if forward { 1 } else { len - 1 }) % len]
    }
}

/// The field over an extract: the name the server chose, ready to be typed over, and
/// the visibility of a new method. Enter applies the refactoring with that name.
pub(crate) struct ExtractNameField {
    pub at: usize,
    pub label: &'static str,
    pub text: String,
    /// The first typed character replaces the name of the server instead of following it.
    selected: bool,
    entry: ActionEntry,
    version: i32,
    rename: RenamePosition,
    default_name: String,
    /// Extract Method has a visibility of its own; the other extracts do not.
    visibility: Option<Visibility>,
}

impl ExtractNameField {
    /// The line under the name: what Enter writes into the code.
    pub fn preview(&self) -> String {
        match self.visibility {
            Some(visibility) => format!("{} {}(...)", visibility.label(), self.text),
            None => format!("Name: {}", self.text),
        }
    }

    pub fn visibility_line(&self) -> Option<&'static str> {
        self.visibility.map(Visibility::label)
    }
}

/// How long a refactoring waits for the language before the hint under the caret says that
/// the editor is still looking for expressions, in milliseconds.
const LOOKING_HINT_DELAY_MS: u64 = 500;
/// The hint under the caret of a long wait.
const LOOKING_FOR_EXPRESSIONS: &str = "Looking for expressions…";
/// The note of a refactoring that cannot be asked: no action provider, or no document version
/// to ask with.
const NOT_ASKED: &str = "The language server is not ready for this file";
/// The note of a refactoring whose entry names no change.
const NO_CHANGE: &str = "The language server returned no change for this";
/// The note of a refactoring whose text moved on while the language answered.
const TEXT_CHANGED: &str = "The text changed while the language server answered";

/// A refactoring that waits for the language: the expressions under the caret, then the
/// actions of the place they name. The wait stands until its answer decides what the window
/// shows. Escape, another action of the editor, a move of the caret, an edit of the text or
/// the loss of the focus takes it back, and the answers of a taken-back wait are dropped.
pub(crate) struct RefactorWait {
    /// The number of the wait. An answer is used only while its number still stands.
    token: u64,
    /// The caret and the version of the text when the wait began.
    caret: usize,
    version: u64,
    /// The question on its way. Dropping it cancels the question at the language.
    _question: Option<Task<()>>,
    /// The hint of a long wait. Dropping it hides the hint, when no answer came in time.
    _hint: Option<Task<()>>,
}

/// What a refactoring key asks the server for: a prefix of the kind of its action.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refactoring {
    ExtractMethod,
    ExtractVariable,
    ExtractField,
    ExtractConstant,
    IntroduceParameter,
    Inline,
}

impl Refactoring {
    fn code(self) -> &'static str {
        match self {
            Self::ExtractMethod => "refactor.extract.function",
            Self::ExtractVariable => "refactor.extract.variable",
            Self::ExtractField => "refactor.extract.field",
            Self::ExtractConstant => "refactor.extract.constant",
            Self::IntroduceParameter => "refactor.introduce.parameter",
            Self::Inline => "refactor.inline",
        }
    }

    fn missing(self) -> &'static str {
        match self {
            Self::Inline => "Nothing to inline here",
            Self::IntroduceParameter => "Select an expression to introduce as a parameter",
            _ => "Select an expression or statements to extract",
        }
    }

    /// The name the window gives the entry of Local History.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ExtractMethod => "Extract Method",
            Self::ExtractVariable => "Extract Variable",
            Self::ExtractField => "Extract Field",
            Self::ExtractConstant => "Extract Constant",
            Self::IntroduceParameter => "Introduce Parameter",
            Self::Inline => "Inline",
        }
    }

    fn from_code(code: &str) -> &'static str {
        if code.starts_with("refactor.extract.function") {
            "Extract Method"
        } else if code.starts_with("refactor.extract.variable") {
            "Extract Variable"
        } else if code.starts_with("refactor.extract.constant") {
            "Extract Constant"
        } else if code.starts_with("refactor.extract.field") {
            "Extract Field"
        } else if code.starts_with("refactor.introduce.parameter") {
            "Introduce Parameter"
        } else if code.starts_with("refactor.inline") {
            "Inline"
        } else {
            "Refactoring"
        }
    }
}

/// The file name and the line of a place, for a row of a list.
pub(crate) fn place_label(target: &SourceSpan, detail: Option<&str>) -> String {
    let name = target.uri.rsplit('/').next().unwrap_or(&target.uri);
    let name = name.split(['?', '#']).next().unwrap_or(name);
    match detail {
        Some(detail) => format!("{detail}  {name}:{}", target.span.start.line + 1),
        None => format!("{name}:{}", target.span.start.line + 1),
    }
}

fn summary(change: &WorkspaceChange) -> String {
    let files = change
        .edits
        .iter()
        .filter(|source| !source.edits.is_empty())
        .count();
    let edits: usize = change.edits.iter().map(|source| source.edits.len()).sum();
    let mut text = format!("{edits} changes in {files} files");
    if !change.renames.is_empty() {
        text.push_str(&format!(", {} files renamed", change.renames.len()));
    }
    text + ". Enter applies, Escape cancels"
}

/// What a drop on a folder did in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderMove {
    /// The move went to the server or the package picker opened.
    Handled,
    /// The file is not a class, so it moves as it is.
    Plain,
    /// The file is a class and the folder is not a package of any source root: moving
    /// it as it is would leave its references behind, so the window asks first.
    AskPlain,
}

/// The folder components of a path, in one case on Windows, where the file system does
/// not tell two cases apart.
fn folders(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(if cfg!(windows) {
                part.to_string_lossy().to_lowercase()
            } else {
                part.to_string_lossy().into_owned()
            }),
            _ => None,
        })
        .collect()
}

fn same_case(text: &str) -> String {
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.to_owned()
    }
}

fn ends_with(path: &[String], suffix: &[String]) -> bool {
    !suffix.is_empty() && path.len() >= suffix.len() && path[path.len() - suffix.len()..] == *suffix
}

fn contains(path: &[String], part: &[String]) -> bool {
    !part.is_empty() && path.windows(part.len()).any(|window| window == part)
}

/// The parts of a package name; the default package has none.
fn package_parts(name: &str) -> Vec<String> {
    if name == "(default package)" {
        return Vec::new();
    }
    name.split('.')
        .filter(|part| !part.is_empty())
        .map(same_case)
        .collect()
}

/// The default path of a destination: first the project, then the folders under it.
/// The server puts the source root and the package in it.
fn destination_path(detail: Option<&str>) -> Option<Vec<String>> {
    let detail = detail?;
    let path = detail
        .split_whitespace()
        .find(|part| part.starts_with('/'))?;
    let parts: Vec<String> = path
        .split('/')
        .filter(|part| !part.is_empty())
        .map(same_case)
        .collect();
    (!parts.is_empty()).then_some(parts)
}

/// The ends of a folder path a destination can mean. The server may print the project
/// and the source root only, or the package folder as well.
fn destination_suffixes(destination: &MoveDestination) -> Vec<Vec<String>> {
    let Some(path) = destination_path(destination.detail.as_deref()) else {
        return Vec::new();
    };
    let package = package_parts(&destination.name);
    let relative = path.get(1..).unwrap_or(&[]).to_vec();
    let mut suffixes = vec![path.clone(), relative.clone()];
    let mut with_package = relative;
    with_package.extend(package.iter().cloned());
    suffixes.push(with_package);
    let mut full_with_package = path;
    full_with_package.extend(package);
    suffixes.push(full_with_package);
    suffixes.retain(|suffix| !suffix.is_empty());
    suffixes
}

/// The destinations that name `folder`.
fn destinations_for(destinations: &[MoveDestination], folder: &Path) -> Vec<MoveDestination> {
    let folder = folders(folder);
    destinations
        .iter()
        .filter(|destination| {
            // A folder the server named is the exact answer: another module may have
            // the same package and source root under a different one.
            if let Some(named) = &destination.folder {
                return folders(named) == folder;
            }
            destination_suffixes(destination)
                .iter()
                .any(|suffix| ends_with(&folder, suffix))
        })
        .cloned()
        .collect()
}

/// Whether `folder` lies under the source root of any destination, so it is a package
/// folder even if the server did not offer it.
fn under_source_root(destinations: &[MoveDestination], folder: &Path) -> bool {
    let target = folders(folder);
    destinations.iter().any(|destination| {
        let package = package_parts(&destination.name);
        if let Some(named) = &destination.folder {
            let mut root = folders(named);
            if ends_with(&root, &package) {
                root.truncate(root.len() - package.len());
            }
            return !root.is_empty()
                && target.len() >= root.len()
                && target[..root.len()] == root[..];
        }
        let Some(mut root) = destination_path(destination.detail.as_deref()) else {
            return false;
        };
        if ends_with(&root, &package) {
            root.truncate(root.len() - package.len());
        }
        let relative = root.get(1..).unwrap_or(&[]);
        contains(&target, relative)
    })
}

/// The groups of Refactor This, in the order IDEA shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RefactorGroup {
    /// The name of the element: Rename, Change Signature, Move, Copy, Safe Delete.
    Names,
    /// Extract and introduce: the extractions of values, members and types.
    Extractions,
    /// The members of the type hierarchy: Pull Members Up, Push Members Down.
    Hierarchy,
    /// Inline, and the rows of the server that name none of the groups above.
    Other,
}

/// The group and the place in it of a row of the editor.
fn own_place(own: Own) -> (RefactorGroup, usize) {
    use RefactorGroup::{Extractions, Hierarchy, Names, Other};
    match own {
        Own::Rename => (Names, 0),
        Own::ChangeSignature => (Names, 1),
        Own::Move => (Names, 2),
        Own::Copy => (Names, 3),
        Own::SafeDelete => (Names, 4),
        Own::ExtractMethod => (Extractions, 0),
        Own::ExtractVariable => (Extractions, 1),
        Own::ExtractField => (Extractions, 2),
        Own::ExtractConstant => (Extractions, 3),
        Own::IntroduceParameter => (Extractions, 4),
        Own::IntroduceParameterObject => (Extractions, 5),
        Own::ExtractSuperclass => (Extractions, 7),
        Own::PullMembersUp => (Hierarchy, 0),
        Own::PushMembersDown => (Hierarchy, 1),
        Own::Inline => (Other, 0),
    }
}

/// The place of the server's extractions in their group, by the prefix of the code of the
/// action. A longer prefix comes first, since a shorter one is a prefix of it too.
const EXTRACTION_PLACES: [(&str, usize); 8] = [
    ("refactor.introduce.parameter.object", 5),
    ("refactor.introduce.parameter", 4),
    ("refactor.extract.function", 0),
    ("refactor.extract.variable", 1),
    ("refactor.extract.field", 2),
    ("refactor.extract.constant", 3),
    ("refactor.extract.interface", 6),
    ("refactor.extract.superclass", 7),
];

/// The note of Ctrl+Alt+N at a declaration of a library. The word is the kind the server's
/// inline row names; a method when no row names one.
fn library_inline_message(entries: &[ActionEntry]) -> String {
    let title = entries
        .iter()
        .find(|entry| crate::actions::is_inline_action(entry))
        .map_or_else(String::new, |entry| entry.title.to_lowercase());
    let kind = if title.contains("constant") {
        "constant"
    } else if title.contains("variable") {
        "variable"
    } else {
        "method"
    };
    format!("Cannot inline a {kind} of a library")
}

/// The group and the place of a row of the server, by the kind of its action. A kind that
/// no group names goes to the end of its group, or of the list.
fn server_place(code: &str) -> (RefactorGroup, usize) {
    if code.starts_with("refactor.change.signature") {
        return (RefactorGroup::Names, 1);
    }
    if let Some((_, place)) = EXTRACTION_PLACES
        .iter()
        .find(|(kind, _)| code.starts_with(*kind))
    {
        return (RefactorGroup::Extractions, *place);
    }
    if code.starts_with("refactor.extract.") || code.starts_with("refactor.introduce.") {
        return (RefactorGroup::Extractions, usize::MAX);
    }
    if code.starts_with("refactor.pull.up") {
        return (RefactorGroup::Hierarchy, 0);
    }
    if code.starts_with("refactor.push.down") {
        return (RefactorGroup::Hierarchy, 1);
    }
    (RefactorGroup::Other, usize::MAX)
}

/// The names of Refactor This as the menu spells them. The ellipsis marks a refactoring that
/// opens a dialog, a form or a field of its own, as the menu of the editor does.
const MENU_NAMES: [&str; 16] = [
    "Rename...",
    "Change Signature...",
    "Move...",
    "Copy...",
    "Safe Delete...",
    "Extract Method...",
    "Extract Variable...",
    "Extract Field...",
    "Extract Constant...",
    "Introduce Parameter...",
    "Introduce Parameter Object...",
    "Extract Interface...",
    "Extract Superclass...",
    "Pull Members Up...",
    "Push Members Down...",
    "Inline...",
];

/// The label of a row of Refactor This as the menu spells it. A name the menu knows takes
/// its spelling and its ellipsis, in any case and with or without the ellipsis; any other
/// label stays as the server gave it.
fn menu_label(label: &str) -> String {
    let bare = label
        .trim()
        .trim_end_matches("...")
        .trim_end_matches('…')
        .trim_end();
    MENU_NAMES
        .iter()
        .find(|name| name.trim_end_matches("...").eq_ignore_ascii_case(bare))
        .map_or_else(|| label.to_owned(), |name| (*name).to_owned())
}

impl EditorView {
    /// Alt+F7: the uses of the symbol, listed in the Usages window.
    pub fn find_usages(&mut self, cx: &mut Context<Self>) {
        self.usage_search(false, false, cx);
    }

    /// Ctrl+F7: the uses of the symbol in this file, listed in the Usages window.
    pub fn find_usages_in_file(&mut self, cx: &mut Context<Self>) {
        self.usage_search(false, true, cx);
    }

    /// Ctrl+Alt+F7: the uses of the symbol, in the popup at the caret.
    pub(crate) fn show_usages(&mut self, cx: &mut Context<Self>) {
        self.usage_search(true, false, cx);
    }

    /// The uses of the declaration the caret names: Ctrl+B on the name of a field, a
    /// method or a type shows them, one use goes there at once and several open the list
    /// of uses as Ctrl+Alt+F7 does.
    pub(crate) fn usages_of_declaration(&mut self, caret: usize, cx: &mut Context<Self>) {
        let Some((spot, _)) = self.spot() else {
            return;
        };
        let Some(support) = self.lsp.as_ref().map(|lsp| lsp.support.clone()) else {
            return;
        };
        let name = self.word_at_caret(caret);
        if let Some(provider) = support.usages() {
            let mut replies = ask(provider, spot);
            cx.spawn(async move |this, cx| {
                let mut latest = Vec::new();
                while let Some(answer) = replies.next().await {
                    if answer.confidence == Confidence::Unknown {
                        continue;
                    }
                    latest = answer.value;
                }
                this.update(cx, |this, cx| {
                    let targets: Vec<SourceSpan> =
                        latest.into_iter().map(|entry| entry.target).collect();
                    this.show_declaration_usages(caret, &name, targets, cx);
                })
                .ok();
            })
            .detach();
            return;
        }
        let Some(provider) = support.references() else {
            self.show_note(caret, "No usages found", cx);
            return;
        };
        let replies = ask(provider, spot);
        cx.spawn(async move |this, cx| {
            let Some((spans, confidence)) = first(replies).await else {
                return;
            };
            this.update(cx, |this, cx| {
                if confidence == Confidence::Unknown {
                    this.show_note(caret, "No usages found", cx);
                    return;
                }
                this.show_declaration_usages(caret, &name, spans, cx);
            })
            .ok();
        })
        .detach();
    }

    /// One use of a declaration goes there at once; several open the popup of uses.
    fn show_declaration_usages(
        &mut self,
        caret: usize,
        name: &str,
        targets: Vec<SourceSpan>,
        cx: &mut Context<Self>,
    ) {
        // The declaration is not a use of itself, and a server may name one place twice.
        let path = self.path().to_path_buf();
        let mut seen = std::collections::HashSet::new();
        let targets: Vec<SourceSpan> = targets
            .into_iter()
            .filter(|target| {
                let here = uri_path(&target.uri)
                    .is_some_and(|found| platform::path_key(&found) == platform::path_key(&path));
                let own_name = here
                    && self.state.as_ref().is_some_and(|state| {
                        let from = offset_at(&state.store(), target.span.start);
                        let to = offset_at(&state.store(), target.span.end).max(from);
                        from <= caret && caret <= to
                    });
                !own_name
                    && seen.insert((
                        target.uri.clone(),
                        target.span.start.line,
                        target.span.start.character,
                    ))
            })
            .collect();
        match targets.as_slice() {
            [] => self.show_note(caret, "No usages found", cx),
            [one] => {
                let target = one.clone();
                self.go_to_location(&target, cx);
            }
            _ => {
                // The popup opens with the search and takes the whole answer after it.
                cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                    name: name.to_owned(),
                    usages: Vec::new(),
                    done: false,
                }));
                cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                    name: name.to_owned(),
                    usages: usages_of(name, targets),
                    done: true,
                }));
            }
        }
    }

    /// The places of the usages answer that are in this file, so Ctrl+Alt+Down and
    /// Ctrl+Alt+Up walk them without the focus leaving the editor.
    fn set_usage_ranges(&mut self, spans: &[SourceSpan]) {
        let Some(state) = &self.state else {
            return;
        };
        let path = self.path().to_path_buf();
        let store = state.store();
        let mut ranges: Vec<Range<usize>> = spans
            .iter()
            .filter(|span| uri_path(&span.uri).as_deref() == Some(path.as_path()))
            .map(|span| {
                let start = offset_at(&store, span.span.start);
                start..offset_at(&store, span.span.end).max(start)
            })
            .collect();
        ranges.sort_by_key(|range| range.start);
        ranges.dedup();
        self.usages = (!ranges.is_empty()).then_some(ranges);
    }

    /// How often a search or a list that waits for the language server asks whether it is
    /// ready, in milliseconds.
    pub(crate) const WAIT_TICK_MS: u64 = 200;

    /// Alt+F7 or Ctrl+F7 while the server imports. The Usages window opens at once with the
    /// waiting line, and the search runs by itself when the server is ready, at the caret
    /// it was asked at. Escape, a closed tab or a hidden window cancel the wait.
    fn wait_for_usages(
        &mut self,
        search: u64,
        name: String,
        in_file: bool,
        caret: usize,
        cx: &mut Context<Self>,
    ) {
        let cancel = ::base::Cancel::new();
        cx.emit(EditorEvent::UsagesWaiting {
            search,
            name,
            in_file,
            cancel: cancel.clone(),
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(Self::WAIT_TICK_MS))
                    .await;
                if cancel.is_cancelled() {
                    return;
                }
                match this.update(cx, |this, _| this.server_ready()) {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(_) => return,
                }
            }
            this.update(cx, |this, cx| {
                if !cancel.is_cancelled() {
                    this.usage_search_at(caret, false, in_file, true, search, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The end of a search that waited for the server, when the server then gives no
    /// answer: the Usages window shows no uses, so its waiting line does not stay.
    fn end_waiting_search(
        &mut self,
        search: u64,
        in_file: bool,
        detailed: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(match (detailed, in_file) {
            (true, true) => EditorEvent::UsagesDetailedInFile {
                search,
                usages: Vec::new(),
            },
            (true, false) => EditorEvent::UsagesDetailed {
                search,
                usages: Vec::new(),
            },
            (false, true) => EditorEvent::UsagesInFile {
                search,
                usages: Vec::new(),
            },
            (false, false) => EditorEvent::Usages {
                search,
                usages: Vec::new(),
            },
        });
    }

    pub(crate) fn usage_search(&mut self, popup: bool, in_file: bool, cx: &mut Context<Self>) {
        if in_file {
            let has_provider = self.lsp.as_ref().is_some_and(|lsp| {
                lsp.support.usages().is_some() || lsp.support.references().is_some()
            });
            // A file whose language has no usages keeps the marks of Ctrl+Shift+F7.
            if !has_provider {
                return self.highlight_usages(cx);
            }
        }
        let Some((_, caret)) = self.spot() else {
            return;
        };
        let search = crate::next_usages_search();
        self.usage_search_at(caret, popup, in_file, false, search, cx);
    }

    /// The search of [`EditorView::usage_search`] for the caret at `caret`. A search that
    /// waited for the server is `resumed`, so an answer that is still missing ends the
    /// Usages window with no uses.
    fn usage_search_at(
        &mut self,
        caret: usize,
        popup: bool,
        in_file: bool,
        resumed: bool,
        search: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(len) = self.state.as_ref().map(|state| state.store().len()) else {
            return;
        };
        let caret = caret.min(len);
        let Some(spot) = self.spot_at(caret) else {
            return;
        };
        let Some(support) = self.lsp.as_ref().map(|lsp| lsp.support.clone()) else {
            return;
        };
        let name = self.word_at_caret(caret);
        let searches = support.usages().is_some() || support.references().is_some();
        if searches && !self.server_ready() {
            if !popup {
                return self.wait_for_usages(search, name, in_file, caret, cx);
            }
            self.importing_note(caret, cx);
        }
        if !popup {
            let detailed = support.usages();
            let references = support.references();
            if let Some(provider) = detailed {
                let replies = ask(provider, spot);
                let support = support.clone();
                let here = in_file.then(|| self.path.clone());
                // A search that the window can show opens it before the answer comes.
                if !resumed {
                    cx.emit(EditorEvent::UsagesSearchStarted {
                        search,
                        name: name.clone(),
                        in_file,
                    });
                }
                cx.spawn(async move |this, cx| {
                    let answer = first(replies).await;
                    this.update(cx, |this, cx| match answer {
                        Some((_, Confidence::Unknown)) => {
                            this.show_note(caret, NO_ANSWER, cx);
                            if resumed {
                                this.end_waiting_search(search, in_file, true, cx);
                            }
                        }
                        Some((mut entries, _)) => {
                            if let Some(here) = &here {
                                entries.retain(|entry| same_file(&entry.target.uri, here));
                            }
                            let usages = detailed_usages_of(&name, entries, &*support);
                            cx.emit(if here.is_some() {
                                EditorEvent::UsagesDetailedInFile { search, usages }
                            } else {
                                EditorEvent::UsagesDetailed { search, usages }
                            });
                        }
                        None => {
                            if resumed {
                                this.end_waiting_search(search, in_file, true, cx);
                            }
                        }
                    })
                    .ok();
                })
                .detach();
                return;
            }
            let Some(provider) = references else {
                return;
            };
            let replies = ask(provider, spot);
            let here = in_file.then(|| self.path.clone());
            if !resumed {
                cx.emit(EditorEvent::UsagesSearchStarted {
                    search,
                    name: name.clone(),
                    in_file,
                });
            }
            cx.spawn(async move |this, cx| {
                let answer = first(replies).await;
                this.update(cx, |this, cx| match answer {
                    Some((_, Confidence::Unknown)) => {
                        this.show_note(caret, NO_ANSWER, cx);
                        if resumed {
                            this.end_waiting_search(search, in_file, false, cx);
                        }
                    }
                    Some((mut spans, _)) => {
                        if let Some(here) = &here {
                            spans.retain(|span| same_file(&span.uri, here));
                        }
                        this.set_usage_ranges(&spans);
                        let usages = usages_of(&name, spans);
                        cx.emit(if here.is_some() {
                            EditorEvent::UsagesInFile { search, usages }
                        } else {
                            EditorEvent::Usages { search, usages }
                        });
                    }
                    None => {
                        if resumed {
                            this.end_waiting_search(search, in_file, false, cx);
                        }
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        if let Some(provider) = support.usages() {
            let mut replies = ask(provider, spot);
            cx.spawn(async move |this, cx| {
                let opened = this.update(cx, |_, cx| {
                    cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                        name: name.clone(),
                        usages: Vec::new(),
                        done: false,
                    }));
                });
                if opened.is_err() {
                    return;
                }
                let mut latest = Vec::new();
                while let Some(answer) = replies.next().await {
                    if answer.confidence == Confidence::Unknown {
                        continue;
                    }
                    latest = answer.value;
                    let usages = usages_of(
                        &name,
                        latest
                            .iter()
                            .filter(|entry| entry.kind != lang_api::UsageKind::Declaration)
                            .map(|entry| entry.target.clone())
                            .collect(),
                    );
                    let shown = this.update(cx, |_, cx| {
                        cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                            name: name.clone(),
                            usages,
                            done: false,
                        }));
                    });
                    if shown.is_err() {
                        return;
                    }
                }
                this.update(cx, |_, cx| {
                    let spans = latest
                        .iter()
                        .filter(|entry| entry.kind != lang_api::UsageKind::Declaration)
                        .map(|entry| entry.target.clone())
                        .collect();
                    cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                        name: name.clone(),
                        usages: usages_of(&name, spans),
                        done: true,
                    }));
                })
                .ok();
            })
            .detach();
            return;
        }
        let Some(provider) = support.references() else {
            return;
        };
        let mut replies = ask(provider, spot);
        cx.spawn(async move |this, cx| {
            let opened = this.update(cx, |_, cx| {
                cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                    name: name.clone(),
                    usages: Vec::new(),
                    done: false,
                }));
            });
            if opened.is_err() {
                return;
            }
            let mut latest = Vec::new();
            while let Some(answer) = replies.next().await {
                if answer.confidence == Confidence::Unknown {
                    continue;
                }
                latest = answer.value;
                let usages = usages_of(&name, latest.clone());
                let shown = this.update(cx, |_, cx| {
                    cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                        name: name.clone(),
                        usages,
                        done: false,
                    }));
                });
                if shown.is_err() {
                    return;
                }
            }
            this.update(cx, |_, cx| {
                cx.emit(EditorEvent::ShowUsages(UsagesUpdate {
                    name: name.clone(),
                    usages: usages_of(&name, latest),
                    done: true,
                }));
            })
            .ok();
        })
        .detach();
    }

    /// The word under the caret, the name the usages popup shows.
    pub(crate) fn word_at_caret(&self, caret: usize) -> String {
        self.state
            .as_ref()
            .map(|state| {
                let store = state.store();
                let (mut start, mut end) = (caret, caret);
                while start > 0
                    && store
                        .char_at(store.prev_boundary(start))
                        .is_some_and(is_word)
                {
                    start = store.prev_boundary(start);
                }
                while store.char_at(end).is_some_and(is_word) {
                    end = store.next_boundary(end);
                }
                store.slice(start..end)
            })
            .unwrap_or_default()
    }

    /// Shift+F6 opens the field with the word under the caret, or starts changing the
    /// name in the text itself. A second Shift+F6 in that mode opens the field.
    pub(crate) fn start_rename(&mut self, cx: &mut Context<Self>) {
        if self
            .lsp
            .as_ref()
            .is_some_and(|lsp| lsp.rename_in_place.is_some())
        {
            self.open_rename_options(cx);
            return;
        }
        let Some((spot, caret)) = self.spot() else {
            return;
        };
        let Some(state) = &self.state else {
            return;
        };
        let store = state.store();
        let mut start = caret;
        while start > 0
            && store
                .char_at(store.prev_boundary(start))
                .is_some_and(is_word)
        {
            start = store.prev_boundary(start);
        }
        let mut end = caret;
        while store.char_at(end).is_some_and(is_word) {
            end = store.next_boundary(end);
        }
        if start == end {
            // Not a name: nothing changes, and the status bar says why.
            self.report_status("Put the caret on a name to rename", cx);
            return;
        }
        let text = store.slice(start..end);
        // A type whose name is the name of the file is renamed with the file.
        if self
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem == text)
        {
            self.open_rename_field(start, text, spot, cx);
            return;
        }
        let Some(lsp) = &self.lsp else {
            return;
        };
        if lsp.support.prepare_rename().is_some() {
            // The mode starts at once with the places of the name in this file. The
            // language answers later, and its refusal ends the mode.
            if !can_rename_in_place(&text, lsp.support.reserved_word(&text)) {
                self.report_status(REFUSED, cx);
                return;
            }
            self.begin_rename_in_place(spot, start..end, cx);
            return;
        }
        if lsp.support.rename().is_some() || lsp.support.server().is_none() {
            if lsp.support.rename().is_none() {
                // No server: the text of this file is all the editor can change.
                if !can_rename_in_place(&text, lsp.support.reserved_word(&text)) {
                    self.report_status(REFUSED, cx);
                    return;
                }
                self.begin_rename_in_place(spot, start..end, cx);
            } else {
                self.open_rename_field(start, text, spot, cx);
            }
            return;
        }
        self.rename_not_available(start, cx);
    }

    /// The window with the name field, which previews the change of every file.
    fn open_rename_field(
        &mut self,
        at: usize,
        text: String,
        spot: DocumentSpot,
        cx: &mut Context<Self>,
    ) {
        if let Some(lsp) = &mut self.lsp {
            lsp.completion = None;
            lsp.actions = None;
            lsp.note = None;
            lsp.move_to = None;
            lsp.name = None;
            lsp.rename_in_place = None;
            lsp.rename = Some(RenameField {
                at,
                spot,
                text,
                preview: None,
                summary: None,
            });
            cx.notify();
        }
    }

    /// Starts the linked editing of the name at `word` at once, with the places of the name
    /// in this file. The language answers later: a refusal ends the mode, and its places
    /// replace the whole-word ones when they come before the first typed character.
    fn begin_rename_in_place(
        &mut self,
        spot: DocumentSpot,
        word: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.state else {
            return;
        };
        let Some(mut rename) = RenameInPlace::new(state, word) else {
            return;
        };
        let main = rename.main_range();
        let Some(lsp) = &mut self.lsp else {
            return;
        };
        lsp.rename_session += 1;
        let session = lsp.rename_session;
        rename.session = session;
        rename.waiting = lsp.support.prepare_rename().is_some();
        let asks_prepare = rename.waiting;
        lsp.completion = None;
        lsp.actions = None;
        lsp.note = None;
        lsp.move_to = None;
        lsp.name = None;
        lsp.rename = None;
        lsp.rename_pending = false;
        lsp.highlights.clear();
        lsp.rename_in_place = Some(rename);
        state.select_range(main);
        if asks_prepare {
            self.ask_prepare_in_place(spot.clone(), session, cx);
        }
        self.rename_occurrences(spot, session, cx);
        cx.notify();
    }

    /// Asks the language whether it renames the name at `spot`. Its answer counts only for
    /// the mode of `session`.
    fn ask_prepare_in_place(&mut self, spot: DocumentSpot, session: u64, cx: &mut Context<Self>) {
        let Some(provider) = self
            .lsp
            .as_ref()
            .and_then(|lsp| lsp.support.prepare_rename())
        else {
            return;
        };
        let replies = ask(provider, spot);
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| this.prepare_answered(session, answer, cx))
                .ok();
        })
        .detach();
    }

    /// The language answered about the name the mode changes. A refusal ends the mode and
    /// puts the text back. An answer that never came keeps the mode on the places of this
    /// file, unless Enter waits for it: then Enter goes on or the name stays here.
    fn prepare_answered(
        &mut self,
        session: u64,
        answer: Option<(Option<PrepareRename>, Confidence)>,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = self
            .lsp
            .as_mut()
            .and_then(|lsp| lsp.rename_in_place.as_mut())
            .filter(|rename| rename.session == session)
        else {
            return;
        };
        rename.waiting = false;
        let finish = std::mem::take(&mut rename.finish_when_ready);
        match prepare_outcome(&answer) {
            PrepareOutcome::Refused => {
                self.cancel_rename_in_place(cx);
                cx.emit(EditorEvent::Status(REFUSED.into()));
            }
            PrepareOutcome::Accepted | PrepareOutcome::Stale if finish => {
                self.finish_rename_in_place(cx);
            }
            PrepareOutcome::NotReady if finish => self.end_rename_not_ready(cx),
            _ => cx.notify(),
        }
    }

    /// Asks the language for the places of the name, so that the occurrences are the
    /// symbol's and not the same word in a comment. The answer counts only for the mode of
    /// `session`.
    fn rename_occurrences(&mut self, spot: DocumentSpot, session: u64, cx: &mut Context<Self>) {
        let Some(provider) = self.lsp.as_ref().and_then(|lsp| lsp.support.highlights()) else {
            return;
        };
        let replies = ask(provider, spot.clone());
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| {
                let Some((spans, Confidence::Certain)) = answer else {
                    return;
                };
                let (Some(state), Some(lsp)) = (&mut this.state, &mut this.lsp) else {
                    return;
                };
                if state.version() as i32 != spot.version {
                    return;
                }
                let Some(rename) = &mut lsp.rename_in_place else {
                    return;
                };
                if rename.session != session || rename.text != rename.original {
                    return;
                }
                let store = state.store();
                let mut ranges: Vec<Range<usize>> = spans
                    .into_iter()
                    .map(|span| {
                        let start = offset_at(&store, span.start);
                        start..offset_at(&store, span.end).max(start)
                    })
                    .filter(|range| range.start < range.end)
                    .collect();
                ranges.sort_by_key(|range| range.start);
                ranges.dedup();
                if ranges.is_empty() {
                    return;
                }
                let main_at = rename.main_start();
                let main = match ranges
                    .iter()
                    .position(|range| range.start <= main_at && main_at <= range.end)
                    .or_else(|| ranges.iter().position(|range| range.start >= main_at))
                {
                    Some(main) => main,
                    None => return,
                };
                let focused = ranges[main].clone();
                rename.spans = ranges;
                rename.main = main;
                state.select_range(focused);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A name the language refuses: the status bar says so and no mode starts.
    fn rename_not_available(&mut self, at: usize, cx: &mut Context<Self>) {
        let message: SharedString = "This name cannot be renamed".into();
        self.show_note(at, message.clone(), cx);
        cx.emit(EditorEvent::Status(message));
    }

    /// The second Shift+F6: the field of the name with the options, as it was before the
    /// linked editing. The text of the file goes back to the original name.
    fn open_rename_options(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.lsp.as_mut().and_then(|lsp| lsp.rename_in_place.take()) else {
            return;
        };
        let text = rename.text.clone();
        let at = if text != rename.original {
            rename.main_start_after_revert()
        } else {
            rename.main_start()
        };
        if text != rename.original {
            let edits = rename.revert_edits();
            let after = rename.selection_after_revert();
            let change = self.state.as_mut().and_then(|state| {
                let change = state.apply_template_edits(edits, after, EditKind::Command);
                state.settle_saved_text();
                change
            });
            self.changed(change, cx);
        }
        let spot = self.spot_at(at);
        if let (Some(lsp), Some(spot)) = (&mut self.lsp, spot) {
            lsp.rename = Some(RenameField {
                at,
                spot,
                text,
                preview: None,
                summary: None,
            });
        }
        cx.notify();
    }

    /// Typed text goes to an open rename field or to the name changed in place. Returns
    /// whether it took the text.
    pub(crate) fn rename_typed(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if self
            .lsp
            .as_ref()
            .is_some_and(|lsp| lsp.rename_in_place.is_some())
        {
            let typed = text.trim_end_matches(['\r', '\n']);
            if typed.is_empty() {
                return true;
            }
            self.type_in_rename_place(typed, cx);
            return true;
        }
        let Some(field) = self.lsp.as_mut().and_then(|lsp| lsp.rename.as_mut()) else {
            // The language is still renaming the name the mode left: the typing goes on in
            // the text, and a note at the caret says why the rename has not come yet.
            let pending = self.lsp.as_ref().is_some_and(|lsp| lsp.rename_pending);
            let at = self
                .state
                .as_ref()
                .map(|state| state.selections().primary().head);
            if let (true, Some(at)) = (pending, at) {
                self.show_note(at, WAITING_FOR_LANGUAGE, cx);
            }
            return false;
        };
        field.text.push_str(text.trim_end_matches(['\r', '\n']));
        field.preview = None;
        field.summary = None;
        cx.notify();
        true
    }

    /// Keys of an open rename field, or of a name changed in place. Returns whether the
    /// key was taken.
    pub(crate) fn rename_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self
            .lsp
            .as_ref()
            .is_some_and(|lsp| lsp.rename_in_place.is_some())
        {
            return match key {
                "escape" => {
                    self.cancel_rename_in_place(cx);
                    true
                }
                "enter" => {
                    self.finish_rename_in_place(cx);
                    true
                }
                "backspace" => {
                    self.backspace_rename_place(cx);
                    true
                }
                _ => !is_typed_key(key),
            };
        }
        let Some(lsp) = &mut self.lsp else {
            return false;
        };
        let Some(field) = &mut lsp.rename else {
            return false;
        };
        match key {
            "escape" => lsp.rename = None,
            "backspace" => {
                field.text.pop();
                field.preview = None;
                field.summary = None;
            }
            "enter" => match field.preview.take() {
                Some((version, change)) => {
                    lsp.rename = None;
                    self.apply_change_labeled(version, change, Some("Rename"), cx);
                }
                None => self.ask_rename(cx),
            },
            // A typed character goes through text input, where `rename_typed` appends it.
            // Every other key stays in the field, so the text is not edited under it.
            _ => return !is_typed_key(key),
        }
        cx.notify();
        true
    }

    fn type_in_rename_place(&mut self, text: &str, cx: &mut Context<Self>) {
        let change = match (&mut self.state, &mut self.lsp) {
            (Some(state), Some(lsp)) => lsp
                .rename_in_place
                .as_mut()
                .and_then(|rename| rename.type_text(state, text, false)),
            _ => None,
        };
        self.refresh_rename_problem();
        self.changed(change, cx);
    }

    fn backspace_rename_place(&mut self, cx: &mut Context<Self>) {
        let change = match (&mut self.state, &mut self.lsp) {
            (Some(state), Some(lsp)) => lsp
                .rename_in_place
                .as_mut()
                .and_then(|rename| rename.backspace(state, false)),
            _ => None,
        };
        self.refresh_rename_problem();
        self.changed(change, cx);
    }

    fn refresh_rename_problem(&mut self) {
        let Some(lsp) = &mut self.lsp else {
            return;
        };
        let support = lsp.support.clone();
        if let Some(rename) = &mut lsp.rename_in_place {
            let reserved = support.reserved_word(&rename.text);
            rename.refresh_problem(reserved);
        }
    }

    /// Escape: the original name comes back into every occurrence and the mode ends.
    fn cancel_rename_in_place(&mut self, cx: &mut Context<Self>) {
        let Some(mut rename) = self.lsp.as_mut().and_then(|lsp| lsp.rename_in_place.take()) else {
            return;
        };
        let collapsed = if rename.text == rename.original {
            Some(rename.main_start() + rename.original.len())
        } else {
            None
        };
        let change = self.state.as_mut().and_then(|state| {
            let change = rename.cancel(state);
            if let Some(at) = collapsed {
                state.select_range(at..at);
            }
            change
        });
        self.changed(change, cx);
    }

    /// Enter: the name stays in this file and the language renames every other place. While
    /// the language has not answered about the name, Enter waits for its answer.
    pub(crate) fn finish_rename_in_place(&mut self, cx: &mut Context<Self>) {
        self.end_rename_in_place(true, cx);
    }

    /// A click or a blur ends the mode as Enter does, except that it does not wait for the
    /// language: a name the language has not answered for stays in this file.
    pub(crate) fn leave_rename_in_place(&mut self, cx: &mut Context<Self>) {
        self.end_rename_in_place(false, cx);
    }

    fn end_rename_in_place(&mut self, may_wait: bool, cx: &mut Context<Self>) {
        if self
            .lsp
            .as_ref()
            .and_then(|lsp| lsp.rename_in_place.as_ref())
            .is_some_and(|rename| rename.problem.is_some())
        {
            cx.notify();
            return;
        }
        let renames = self
            .lsp
            .as_ref()
            .is_some_and(|lsp| lsp.support.rename().is_some());
        let waiting = renames
            && self
                .lsp
                .as_ref()
                .and_then(|lsp| lsp.rename_in_place.as_ref())
                .is_some_and(|rename| rename.waiting && rename.text != rename.original);
        if waiting {
            if may_wait {
                if let Some(rename) = self
                    .lsp
                    .as_mut()
                    .and_then(|lsp| lsp.rename_in_place.as_mut())
                {
                    rename.finish_when_ready = true;
                }
                cx.notify();
            } else {
                self.end_rename_not_ready(cx);
            }
            return;
        }
        let Some(rename) = self.lsp.as_mut().and_then(|lsp| lsp.rename_in_place.take()) else {
            return;
        };
        if rename.text == rename.original {
            if let Some(state) = &mut self.state {
                let at = rename.main_start() + rename.original.len();
                state.select_range(at..at);
                state.settle_saved_text();
            }
            cx.notify();
            return;
        }
        // No server: the text of this file is the whole rename, and it is already there.
        if !renames {
            if let Some(state) = &mut self.state {
                let at = rename.main_start() + rename.text.len();
                state.select_range(at..at);
            }
            cx.notify();
            return;
        }
        self.rename_across(rename, cx);
    }

    /// Asks the language to rename the name across the project. The edits of this file are
    /// taken back first, so that the language renames the name it knows, and its change
    /// applies. When the language does not rename it, the typed name goes back here.
    fn rename_across(&mut self, mut rename: RenameInPlace, cx: &mut Context<Self>) {
        let at = rename.main_start_after_revert();
        let new_name = rename.text.clone();
        let edits = rename.revert_edits();
        let after = rename.selection_after_revert();
        let revert = self
            .state
            .as_mut()
            .and_then(|state| state.apply_template_edits(edits, after, EditKind::Command));
        // The places of the name follow the revert, so that they can be typed over again.
        if let (Some(revert), Some(state)) = (&revert, &self.state) {
            rename.follow(&revert.steps, &state.text(), state.version(), false);
        }
        let version_after = self.state.as_ref().map_or(0, |state| state.version());
        self.changed(revert, cx);
        let Some(spot) = self.spot_at(at) else {
            self.keep_typed_name(rename, version_after, new_name, cx);
            return;
        };
        let Some(provider) = self.lsp.as_ref().and_then(|lsp| lsp.support.rename()) else {
            self.keep_typed_name(rename, version_after, new_name, cx);
            return;
        };
        let version = spot.version;
        let replies = ask(
            provider,
            RenameQuery {
                spot,
                new_name: new_name.clone(),
            },
        );
        if let Some(lsp) = &mut self.lsp {
            lsp.rename_pending = true;
        }
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| {
                if let Some(lsp) = &mut this.lsp {
                    lsp.rename_pending = false;
                }
                match answer {
                    Some((change, Confidence::Certain)) if !change.is_empty() => {
                        this.apply_change_labeled(version, change, Some("Rename"), cx);
                    }
                    answer => {
                        this.keep_typed_name(rename, version_after, new_name, cx);
                        let message = match answer {
                            Some((_, Confidence::Certain)) => "Cannot rename this",
                            _ => NOT_READY,
                        };
                        this.show_note(at, message, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Puts the typed name back into the places the rename took out, so that the name stays
    /// in this file. The text is left alone when it changed since the revert: the places of
    /// the name would be wrong.
    fn keep_typed_name(
        &mut self,
        mut rename: RenameInPlace,
        version_after: u64,
        new_name: String,
        cx: &mut Context<Self>,
    ) {
        let change = match &mut self.state {
            Some(state) if state.version() == version_after => rename.replace_all(state, &new_name),
            _ => None,
        };
        self.changed(change, cx);
    }

    /// The language cannot rename the name now: the mode ends, the typed name stays in this
    /// file, and a note at the caret says so.
    fn end_rename_not_ready(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.lsp.as_mut().and_then(|lsp| lsp.rename_in_place.take()) else {
            return;
        };
        let at = rename.main_start() + rename.text.len();
        if let Some(state) = &mut self.state {
            state.select_range(at..at);
            if rename.text == rename.original {
                state.settle_saved_text();
            }
        }
        if rename.text != rename.original {
            self.show_note(at, NOT_READY, cx);
        }
        cx.notify();
    }

    fn ask_rename(&mut self, cx: &mut Context<Self>) {
        let Some(lsp) = &self.lsp else {
            return;
        };
        let (Some(provider), Some(field)) = (lsp.support.rename(), &lsp.rename) else {
            return;
        };
        let query = RenameQuery {
            spot: field.spot.clone(),
            new_name: field.text.clone(),
        };
        let (version, asked) = (field.spot.version, field.text.clone());
        let replies = ask(provider, query);
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| {
                let Some(lsp) = this.lsp.as_mut() else {
                    return;
                };
                let Some(field) = lsp.rename.as_mut() else {
                    return;
                };
                if field.text != asked {
                    return;
                }
                match answer {
                    Some((change, Confidence::Certain)) if !change.is_empty() => {
                        field.summary = Some(summary(&change));
                        field.preview = Some((version, change));
                    }
                    Some((_, Confidence::Unknown)) => field.summary = Some(NO_ANSWER.to_owned()),
                    Some(_) => field.summary = Some("Cannot rename this".to_owned()),
                    // The text changed under the field: it asked about an old one.
                    None => lsp.rename = None,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether the change stays in the text of this file.
    fn local_change(&self, change: &WorkspaceChange) -> bool {
        let Some(lsp) = &self.lsp else {
            return false;
        };
        change.renames.is_empty()
            && change
                .edits
                .iter()
                .all(|source| source.uri == lsp.uri || source.edits.is_empty())
    }

    /// Opens the field of the name the server introduced. The field shows the name the
    /// language suggests when it has one, and the name of the server otherwise: the user
    /// types over it, and Enter applies the refactoring with that name through the rename.
    /// An action without such a place applies as it is. An Introduce Parameter opens the
    /// field only with a suggestion, since its name is the text its edits put in place of
    /// the expression.
    ///
    /// The expression is the one the action was asked about, `asked`, else the selection, else
    /// the innermost expression at the caret. The edits of the server do not tell it: a server
    /// may replace the value with one wide edit, which is no expression.
    pub(crate) fn start_extract_name(
        &mut self,
        version: i32,
        entry: ActionEntry,
        label: Option<&'static str>,
        asked: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let apply = |this: &mut Self, cx: &mut Context<Self>| {
            let change = WorkspaceChange {
                edits: entry.edits.clone(),
                renames: entry.renames.clone(),
            };
            this.apply_change_labeled(version, change, label, cx);
        };
        let role = name_role(&entry);
        let Some(lsp) = &self.lsp else {
            return;
        };
        let Some(state) = &self.state else {
            return;
        };
        let text = state.text();
        let caret = state.selections().primary().head;
        let selection = state.selections().primary().range();
        let expression = asked
            .filter(|range| range.start < range.end && range.end <= text.len())
            .or_else(|| (!selection.is_empty()).then_some(selection))
            .or_else(|| {
                lsp.support
                    .expressions_at(&text, caret)
                    .into_iter()
                    .filter(|range| range.start <= caret && caret <= range.end)
                    .min_by_key(|range| range.len())
            });
        let placed = entry
            .rename
            .clone()
            .or_else(|| {
                (role == Some(NameRole::Parameter))
                    .then(|| {
                        expression.as_ref().and_then(|expression| {
                            introduced_name_place(&entry, &lsp.uri, &text, expression)
                        })
                    })
                    .flatten()
            })
            .or_else(|| introduced_rename_place(&entry, &lsp.uri, &text, expression.as_ref()));
        let Some(rename) = placed else {
            apply(self, cx);
            return;
        };
        if rename.uri != lsp.uri
            || !self.local_change(&WorkspaceChange {
                edits: entry.edits.clone(),
                renames: entry.renames.clone(),
            })
        {
            apply(self, cx);
            return;
        }
        let Some(after) = text_after(&entry, &lsp.uri, &text) else {
            apply(self, cx);
            return;
        };
        let Some(default_name) = name_at(&after, &rename) else {
            apply(self, cx);
            return;
        };
        if default_name.is_empty() {
            apply(self, cx);
            return;
        }
        let suggested = match (role, expression.as_ref()) {
            (Some(role), Some(expression)) => {
                // The parameter hint before the expression names the parameter it fills.
                let hint = state
                    .inlays()
                    .iter()
                    .find(|inlay| inlay.offset == expression.start)
                    .and_then(|inlay| parameter_label(&inlay.text));
                lsp.support
                    .suggest_name(&text, expression.clone(), role, hint.as_deref())
            }
            _ => None,
        };
        if role == Some(NameRole::Parameter) && suggested.is_none() {
            apply(self, cx);
            return;
        }
        let at = state.selections().primary().head;
        let label = label
            .unwrap_or_else(|| Refactoring::from_code(entry.code.as_deref().unwrap_or_default()));
        let method = entry
            .code
            .as_deref()
            .is_some_and(|code| code.starts_with("refactor.extract.function"));
        let shown = suggested.unwrap_or_else(|| default_name.clone());
        if let Some(lsp) = &mut self.lsp {
            lsp.completion = None;
            lsp.actions = None;
            lsp.note = None;
            lsp.rename = None;
            lsp.move_to = None;
            lsp.name = Some(ExtractNameField {
                at,
                label,
                text: shown,
                selected: true,
                entry,
                version,
                rename,
                default_name,
                visibility: method.then_some(Visibility::Private),
            });
        }
        cx.notify();
    }

    /// The text of the name field of an extraction, while the field is open.
    pub fn name_field_text(&self) -> Option<String> {
        self.lsp
            .as_ref()?
            .name
            .as_ref()
            .map(|field| field.text.clone())
    }

    /// Typed text goes to an open extract name field. The first character replaces the
    /// name of the server.
    pub(crate) fn name_typed(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.lsp.as_mut().and_then(|lsp| lsp.name.as_mut()) else {
            return false;
        };
        if field.selected {
            field.text.clear();
            field.selected = false;
        }
        field.text.push_str(text.trim_end_matches(['\r', '\n']));
        cx.notify();
        true
    }

    /// Keys of an open extract name field. Returns whether the key was taken.
    pub(crate) fn name_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(lsp) = &mut self.lsp else {
            return false;
        };
        let Some(field) = lsp.name.as_mut() else {
            return false;
        };
        match key {
            "escape" => lsp.name = None,
            "backspace" => {
                if field.selected {
                    field.text.clear();
                    field.selected = false;
                } else {
                    field.text.pop();
                }
            }
            "up" | "down" => {
                if let Some(visibility) = field.visibility.as_mut() {
                    *visibility = visibility.next(key == "down");
                }
            }
            "enter" => {
                let name = lsp.name.take().expect("the name field is open");
                self.finish_extract_name(name, cx);
                return true;
            }
            // A typed character goes through text input, where `name_typed` writes it.
            _ => return !is_typed_key(key),
        }
        cx.notify();
        true
    }

    /// Applies the refactoring with the typed name, then puts the name into every place
    /// the server introduced, as one step of undo.
    fn finish_extract_name(&mut self, field: ExtractNameField, cx: &mut Context<Self>) {
        let ExtractNameField {
            at,
            label,
            text,
            entry,
            version,
            rename,
            default_name,
            visibility,
            ..
        } = field;
        let change = WorkspaceChange {
            edits: entry.edits.clone(),
            renames: entry.renames.clone(),
        };
        if !self.local_change(&change) {
            let message =
                "The refactoring reached other files, so the name stays as the server chose it";
            self.apply_change_labeled(version, change, Some(label), cx);
            self.show_note(at, message, cx);
            return;
        }
        self.apply_change_labeled(version, change, Some(label), cx);
        let Some(name_start) = self
            .state
            .as_ref()
            .and_then(|state| byte_at_utf16(&state.text(), rename.offset))
        else {
            return;
        };
        let mut steps = 1;
        let mut shift = 0isize;
        if let Some(visibility) = visibility {
            shift = self.apply_visibility(name_start, visibility, cx);
            if shift != 0 {
                steps += 1;
            }
        }
        let name = text.trim().to_owned();
        if name.is_empty() || name == default_name {
            self.merge_undo_steps(steps);
            return;
        }
        let start = (name_start as isize + shift).max(0) as usize;
        let Some(provider) = self.lsp.as_ref().and_then(|lsp| lsp.support.rename()) else {
            self.merge_undo_steps(steps);
            return;
        };
        let Some(spot) = self.spot_at(start) else {
            self.merge_undo_steps(steps);
            return;
        };
        let asked = spot.version;
        let replies = ask(
            provider,
            RenameQuery {
                spot,
                new_name: name.clone(),
            },
        );
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| match answer {
                Some((change, Confidence::Certain)) if !change.is_empty() => {
                    this.apply_change_labeled(asked, change, Some(label), cx);
                    this.merge_undo_steps(steps + 1);
                }
                Some((_, Confidence::Unknown)) => {
                    this.merge_undo_steps(steps);
                    this.show_note(at, NO_ANSWER, cx);
                }
                Some(_) => {
                    this.merge_undo_steps(steps);
                    this.show_note(at, "Cannot rename the new name", cx);
                }
                None => this.merge_undo_steps(steps),
            })
            .ok();
        })
        .detach();
    }

    /// The step of undo per change: the extract and the name it introduced are one press.
    fn merge_undo_steps(&mut self, count: usize) {
        if count > 1
            && let Some(state) = &mut self.state
        {
            state.merge_last_undo(count);
        }
    }

    /// Replaces the modifier of the method the extract introduced. Returns how far the
    /// text moved, in bytes.
    fn apply_visibility(
        &mut self,
        name_start: usize,
        visibility: Visibility,
        cx: &mut Context<Self>,
    ) -> isize {
        let Some(state) = &self.state else {
            return 0;
        };
        let text = state.text();
        if name_start > text.len() {
            return 0;
        }
        let line_start = text[..name_start].rfind('\n').map_or(0, |at| at + 1);
        let head = &text[line_start..name_start];
        let trimmed = head.trim_start();
        let indent = head.len() - trimmed.len();
        let Some(old) = ["private", "protected", "public"]
            .into_iter()
            .find(|word| trimmed.starts_with(word))
        else {
            return 0;
        };
        let start = line_start + indent;
        let mut end = start + old.len();
        if !matches!(text[end..].chars().next(), Some(' ' | '\t')) {
            return 0;
        }
        let replacement = visibility.modifier().unwrap_or_default();
        if old == replacement {
            return 0;
        }
        // The space after the modifier goes with it only when nothing takes its place.
        if replacement.is_empty() {
            end += 1;
        }
        let shift = replacement.len() as isize - (end - start) as isize;
        let span = TextSpan {
            start: point_at(&state.store(), start),
            end: point_at(&state.store(), end),
        };
        self.apply_document_edits(
            vec![DocumentEdit {
                span,
                text: replacement.to_owned(),
            }],
            cx,
        );
        shift
    }

    /// Ctrl+F6: the window shows the signature of the place and edits it.
    pub(crate) fn change_signature(&mut self, cx: &mut Context<Self>) {
        let Some((spot, _)) = self.spot() else {
            return;
        };
        cx.emit(EditorEvent::ChangeSignature(spot));
    }

    /// Pull Members Up, Push Members Down, Extract Superclass and Introduce Parameter
    /// Object: the window asks the language for the members and the places.
    pub(crate) fn member_refactoring(
        &mut self,
        refactoring: lang_api::MemberRefactoring,
        cx: &mut Context<Self>,
    ) {
        let Some((spot, _)) = self.spot() else {
            return;
        };
        cx.emit(EditorEvent::MemberRefactoring { refactoring, spot });
    }

    /// F6: on a member it opens the form of Move Members, and elsewhere it asks where
    /// the file can go and shows the destinations in a searchable list.
    pub(crate) fn start_move(&mut self, cx: &mut Context<Self>) {
        let Some((spot, caret)) = self.spot() else {
            return;
        };
        let place = match (&self.lsp, &self.state) {
            (Some(lsp), Some(state)) => lsp.support.move_place(&state.text(), caret),
            _ => MovePlace::File,
        };
        match place {
            MovePlace::Member => {
                cx.emit(EditorEvent::MoveMembers(spot));
                return;
            }
            MovePlace::InstanceMethod => {
                cx.emit(EditorEvent::MoveTargets(spot));
                return;
            }
            MovePlace::Unmovable(reason) => {
                self.show_note(caret, reason, cx);
                return;
            }
            MovePlace::File => {}
        }
        let Some(provider) = self
            .lsp
            .as_ref()
            .and_then(|lsp| lsp.support.move_destinations())
        else {
            return;
        };
        let kind = MoveKind::File;
        let replies = ask(
            provider,
            MoveQuery {
                spot: spot.clone(),
                kind,
            },
        );
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| match answer {
                Some((_, Confidence::Unknown)) => this.show_note(caret, NO_ANSWER, cx),
                Some((destinations, _)) if destinations.is_empty() => {
                    this.show_note(caret, "No package to move this to", cx)
                }
                Some((destinations, _)) => {
                    this.open_move_field(caret, spot, kind, destinations, None, cx)
                }
                None => {}
            })
            .ok();
        })
        .detach();
    }

    fn open_move_field(
        &mut self,
        caret: usize,
        spot: DocumentSpot,
        kind: MoveKind,
        destinations: Vec<MoveDestination>,
        note: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(lsp) = &mut self.lsp else {
            return;
        };
        lsp.completion = None;
        lsp.actions = None;
        lsp.rename = None;
        lsp.note = note.map(|text| crate::semantic::Note {
            at: caret,
            text: text.to_owned().into(),
        });
        lsp.move_to = Some(MoveField::new(caret, spot, kind, destinations));
        cx.notify();
    }

    /// Typed text goes to an open move field. Returns whether it took the text.
    pub(crate) fn move_typed(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.lsp.as_mut().and_then(|lsp| lsp.move_to.as_mut()) else {
            return false;
        };
        field.text.push_str(text.trim_end_matches(['\r', '\n']));
        field.filter();
        cx.notify();
        true
    }

    /// Keys of an open move field. Returns whether the key was taken.
    pub(crate) fn move_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(lsp) = &mut self.lsp else {
            return false;
        };
        let Some(field) = &mut lsp.move_to else {
            return false;
        };
        let rows = field.rows();
        match key {
            "escape" => lsp.move_to = None,
            "up" if rows > 0 => field.selected = (field.selected + rows - 1) % rows,
            "down" if rows > 0 => field.selected = (field.selected + 1) % rows,
            "backspace" => {
                field.text.pop();
                field.filter();
            }
            "enter" => {
                let chosen = field.chosen().cloned();
                let (spot, kind) = (field.spot.clone(), field.kind);
                lsp.move_to = None;
                if let Some(destination) = chosen {
                    self.ask_move(spot, kind, destination, cx);
                }
            }
            // A typed character goes through text input, where `move_typed` appends it.
            // Every other key stays in the field, so the text is not edited under it.
            _ => return !is_typed_key(key),
        }
        cx.notify();
        true
    }

    fn ask_move(
        &mut self,
        spot: DocumentSpot,
        kind: MoveKind,
        destination: MoveDestination,
        cx: &mut Context<Self>,
    ) {
        let Some(provider) = self.lsp.as_ref().and_then(|lsp| lsp.support.move_file()) else {
            return;
        };
        let version = spot.version;
        let caret = self
            .state
            .as_ref()
            .map_or(0, |state| state.selections().primary().head);
        let query = MoveRequest {
            spot,
            kind,
            destination,
            update_references: true,
        };
        let replies = ask(provider, query);
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| match answer {
                Some((_, Confidence::Unknown)) => this.show_note(caret, NO_ANSWER, cx),
                Some((outcome, _)) if outcome.error.is_some() => {
                    let error = outcome.error.unwrap_or_default();
                    this.show_note(caret, error, cx);
                }
                Some((outcome, _)) if !outcome.change.is_empty() => {
                    this.apply_change_labeled(version, outcome.change, Some("Move"), cx);
                }
                Some(_) => this.show_note(caret, "Cannot move this", cx),
                None => {}
            })
            .ok();
        })
        .detach();
    }

    /// F6 to a folder, from a drag in the project tree: picks the one destination of the
    /// server that is that folder and moves the file there with its references. When no
    /// single destination matches, it opens the package picker instead of guessing.
    /// `None` means the file has no language with a move; the caller moves it as it is.
    pub fn move_to_folder(
        &mut self,
        folder: &Path,
        cx: &mut Context<Self>,
    ) -> Option<UnboundedReceiver<FolderMove>> {
        let (spot, caret) = self.spot()?;
        let provider = self.lsp.as_ref()?.support.move_destinations()?;
        let is_class = self.lsp.is_some();
        let folder = folder.to_path_buf();
        let kind = MoveKind::File;
        let replies = ask(
            provider,
            MoveQuery {
                spot: spot.clone(),
                kind,
            },
        );
        let (sender, receiver) = futures_channel::mpsc::unbounded();
        cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            let done = this
                .update(cx, |this, cx| match answer {
                    Some((_, Confidence::Unknown)) => {
                        this.show_note(caret, NO_ANSWER, cx);
                        FolderMove::Handled
                    }
                    Some((destinations, _)) => {
                        let matches = destinations_for(&destinations, &folder);
                        match matches.len() {
                            1 => {
                                if let Some(destination) = matches.into_iter().next() {
                                    this.ask_move(spot, kind, destination, cx);
                                }
                                FolderMove::Handled
                            }
                            0 if is_class
                                && !destinations.is_empty()
                                && !under_source_root(&destinations, &folder) =>
                            {
                                FolderMove::AskPlain
                            }
                            0 => {
                                let note = "No package matches that folder; choose one";
                                this.open_move_field(
                                    caret,
                                    spot,
                                    kind,
                                    destinations,
                                    Some(note),
                                    cx,
                                );
                                FolderMove::Handled
                            }
                            many => {
                                let note = format!("{many} packages match that folder; choose one");
                                this.open_move_field(
                                    caret,
                                    spot,
                                    kind,
                                    destinations,
                                    Some(&note),
                                    cx,
                                );
                                FolderMove::Handled
                            }
                        }
                    }
                    None => FolderMove::Handled,
                })
                .ok();
            if let Some(done) = done {
                let _ = sender.unbounded_send(done);
            }
        })
        .detach();
        Some(receiver)
    }

    /// The key of a refactoring of the editor as the menus write it: the binding of the
    /// open keymap first, the IDEA file for an action the window binds itself, F5.
    fn hinted(&self, cx: &App, action: &str, idea: &str) -> String {
        let key = self
            .current_keymap(cx)
            .shortcuts_for(action)
            .first()
            .map(ToString::to_string)
            .or_else(|| keymap::idea_shortcut(idea));
        key.map_or_else(String::new, |key| {
            keymap::shortcut_label(&key, keymap::platform())
        })
    }

    /// Runs a refactoring picked by name in Refactor This, as its key would.
    pub(crate) fn run_own(&mut self, own: Own, cx: &mut Context<Self>) {
        match own {
            Own::Rename => self.start_rename(cx),
            Own::ChangeSignature => self.change_signature(cx),
            Own::Move => self.start_move(cx),
            Own::Copy => cx.emit(EditorEvent::CopyElement),
            Own::SafeDelete => self.safe_delete(cx),
            Own::ExtractMethod => self.refactor(Refactoring::ExtractMethod, cx),
            Own::ExtractVariable => self.refactor(Refactoring::ExtractVariable, cx),
            Own::ExtractField => self.refactor(Refactoring::ExtractField, cx),
            Own::ExtractConstant => self.refactor(Refactoring::ExtractConstant, cx),
            Own::IntroduceParameter => self.refactor(Refactoring::IntroduceParameter, cx),
            Own::PullMembersUp => self.member_refactoring(lang_api::MemberRefactoring::PullUp, cx),
            Own::PushMembersDown => {
                self.member_refactoring(lang_api::MemberRefactoring::PushDown, cx)
            }
            Own::ExtractSuperclass => {
                self.member_refactoring(lang_api::MemberRefactoring::ExtractSuperclass, cx)
            }
            Own::IntroduceParameterObject => {
                self.member_refactoring(lang_api::MemberRefactoring::IntroduceParameterObject, cx)
            }
            Own::Inline => self.refactor(Refactoring::Inline, cx),
        }
    }

    /// Ctrl+Alt+Shift+T: every refactoring the server offers at the selection and the ones
    /// of the editor that the server did not name, each with its key. The rows fall into
    /// the groups of IDEA under the heading Refactor This, and the first row is selected.
    pub(crate) fn refactor_this(&mut self, cx: &mut Context<Self>) {
        let Some(span) = self.selection_span() else {
            return;
        };
        let only = Some(ActionKind::Refactor);
        // The keys of the editor's own rows, read before the answer arrives.
        let own = [
            (
                Own::Rename,
                "Rename",
                editor_actions::RENAME,
                "RenameElement",
                None,
            ),
            (
                Own::ChangeSignature,
                "Change Signature",
                editor_actions::CHANGE_SIGNATURE,
                "ChangeSignature",
                Some("refactor.change.signature"),
            ),
            (Own::Move, "Move", editor_actions::MOVE, "Move", None),
            (
                Own::Copy,
                "Copy",
                "workspace.copy_element",
                "CopyElement",
                None,
            ),
            (
                Own::SafeDelete,
                "Safe Delete",
                editor_actions::SAFE_DELETE,
                "SafeDelete",
                None,
            ),
            (
                Own::ExtractMethod,
                "Extract Method",
                editor_actions::EXTRACT_METHOD,
                "ExtractMethod",
                Some("refactor.extract.function"),
            ),
            (
                Own::ExtractVariable,
                "Extract Variable",
                editor_actions::EXTRACT_VARIABLE,
                "IntroduceVariable",
                Some("refactor.extract.variable"),
            ),
            (
                Own::ExtractField,
                "Extract Field",
                editor_actions::EXTRACT_FIELD,
                "IntroduceField",
                Some("refactor.extract.field"),
            ),
            (
                Own::ExtractConstant,
                "Extract Constant",
                editor_actions::EXTRACT_CONSTANT,
                "IntroduceConstant",
                Some("refactor.extract.constant"),
            ),
            (
                Own::IntroduceParameter,
                "Introduce Parameter",
                editor_actions::INTRODUCE_PARAMETER,
                "IntroduceParameter",
                Some("refactor.introduce.parameter"),
            ),
            (
                Own::PullMembersUp,
                "Pull Members Up",
                editor_actions::PULL_MEMBERS_UP,
                "PullUp",
                Some("refactor.pull.up"),
            ),
            (
                Own::PushMembersDown,
                "Push Members Down",
                editor_actions::PUSH_MEMBERS_DOWN,
                "PushDown",
                Some("refactor.push.down"),
            ),
            (
                Own::ExtractSuperclass,
                "Extract Superclass",
                editor_actions::EXTRACT_SUPERCLASS,
                "ExtractSuperclass",
                Some("refactor.extract.superclass"),
            ),
            (
                Own::IntroduceParameterObject,
                "Introduce Parameter Object",
                editor_actions::INTRODUCE_PARAMETER_OBJECT,
                "IntroduceParameterObject",
                Some("refactor.introduce.parameter.object"),
            ),
            (
                Own::Inline,
                "Inline",
                editor_actions::INLINE,
                "Inline",
                Some("refactor.inline"),
            ),
        ];
        let hints: Vec<String> = own
            .iter()
            .map(|(_, _, action, idea, _)| self.hinted(cx, action, idea))
            .collect();
        self.ask_actions(span, only, cx, move |this, _, caret, entries, cx| {
            let mut codes = Vec::new();
            // Each row says whether it inlines a symbol: those rows wait for the declaration.
            let mut rows: Vec<(RefactorGroup, usize, Pick, bool)> = Vec::new();
            for mut entry in entries {
                let code = entry.code.clone().unwrap_or_default();
                codes.push(code.clone());
                // A move of the server needs a destination of its own; the editor's
                // own Move row below runs F6, which moves the file.
                if code.starts_with("refactor.move") {
                    continue;
                }
                let inline = code.starts_with("refactor.inline");
                let (group, place) = server_place(&code);
                entry.title = menu_label(&entry.title);
                if code.starts_with("refactor.change.signature") {
                    let pick = Pick::ChangeSignature { label: entry.title };
                    rows.push((group, place, pick, inline));
                    continue;
                }
                if let Some(handle) = entry.handle {
                    let pick = Pick::Form {
                        label: entry.title,
                        handle,
                    };
                    rows.push((group, place, pick, inline));
                    continue;
                }
                if !entry.edits.is_empty() || !entry.renames.is_empty() {
                    rows.push((group, place, Pick::Action(entry), inline));
                }
            }
            // The editor's own refactorings take their place in their group, and only when
            // the server named no action of that kind. Its Inline waits for the declaration too.
            for ((own, label, _, _, code), hint) in own.into_iter().zip(hints) {
                if code.is_some_and(|code| codes.iter().any(|known| known.starts_with(code))) {
                    continue;
                }
                let (group, place) = own_place(own);
                let pick = Pick::Refactor {
                    label: menu_label(label),
                    hint,
                    own,
                };
                rows.push((group, place, pick, own == Own::Inline));
            }
            let (inline_rows, rest): (Vec<_>, Vec<_>) =
                rows.into_iter().partition(|(_, _, _, inline)| *inline);
            let rest: Vec<(RefactorGroup, usize, Pick)> = rest
                .into_iter()
                .map(|(group, place, pick, _)| (group, place, pick))
                .collect();
            let inline_rows: Vec<(RefactorGroup, usize, Pick)> = inline_rows
                .into_iter()
                .map(|(group, place, pick, _)| (group, place, pick))
                .collect();
            // A language with no navigation keeps its rows. Otherwise the rows of an inline
            // refactoring wait for the declaration at the caret, and the list opens without them.
            let (shown, waiting) = match this.known_declaration() {
                Some(declaration) if declaration.offers_inline() => {
                    let mut shown = rest;
                    shown.extend(inline_rows);
                    (shown, Vec::new())
                }
                Some(_) => (rest, Vec::new()),
                None if rest.is_empty() => (Vec::new(), inline_rows),
                None => (rest, inline_rows),
            };
            if shown.is_empty() && !waiting.is_empty() {
                // Nothing else to list: the list waits for the declaration instead of saying
                // that there is no refactoring.
                let task = this.ask_declaration(cx, move |this, declaration, cx| {
                    let rows = if declaration.offers_inline() {
                        waiting
                    } else {
                        Vec::new()
                    };
                    this.show_refactor_rows(caret, rows, cx);
                });
                if let Some(task) = task {
                    task.detach();
                }
                return;
            }
            // The question goes out before the list shows; the list does not wait for it.
            let task = if waiting.is_empty() {
                None
            } else {
                let version = this
                    .state
                    .as_ref()
                    .map_or(0, |state| state.version() as i32);
                this.ask_declaration(cx, move |this, declaration, cx| {
                    if declaration.offers_inline() {
                        this.join_declared_refactorings(caret, version, waiting, cx);
                    }
                })
            };
            this.show_refactor_rows(caret, shown, cx);
            if let Some(task) = task {
                this.keep_declaration_task(Some(task));
            }
        });
    }

    /// Shows the rows of Refactor This in their groups, with the heading and the separators
    /// of the list. The sort is stable: a row keeps the order the server gave it in its group.
    fn show_refactor_rows(
        &mut self,
        caret: usize,
        mut rows: Vec<(RefactorGroup, usize, Pick)>,
        cx: &mut Context<Self>,
    ) {
        rows.sort_by_key(|(group, place, _)| (*group, *place));
        let listed = !rows.is_empty();
        let groups: Vec<usize> = rows.iter().map(|(group, _, _)| *group as usize).collect();
        let picks: Vec<Pick> = rows.into_iter().map(|(_, _, pick)| pick).collect();
        self.show_picks(caret, picks, "No refactorings here", cx);
        if listed && let Some(menu) = self.lsp.as_mut().and_then(|lsp| lsp.actions.as_mut()) {
            menu.title = Some("Refactor This");
            menu.groups = groups;
        }
    }

    /// Adds the inline rows that the declaration allowed to the Refactor This list that is open
    /// at the same caret and text. A row of the server's Inline comes last: its place is the
    /// end of its group, and the group is the last of the list. The editor's own Inline comes
    /// first in its group, which is its place.
    fn join_declared_refactorings(
        &mut self,
        caret: usize,
        version: i32,
        rows: Vec<(RefactorGroup, usize, Pick)>,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .as_ref()
            .is_none_or(|state| state.version() as i32 != version)
        {
            return;
        }
        let Some(lsp) = &mut self.lsp else {
            return;
        };
        let Some(menu) = &mut lsp.actions else {
            return;
        };
        if menu.at != caret
            || menu.title != Some("Refactor This")
            || menu.rows.iter().any(Pick::is_waiting)
        {
            return;
        }
        for (group, place, pick) in rows {
            let len = menu.groups.len();
            let index = if place == usize::MAX {
                len
            } else {
                menu.groups
                    .iter()
                    .position(|known| *known >= group as usize)
                    .unwrap_or(len)
            };
            menu.rows.insert(index, pick);
            menu.groups.insert(index, group as usize);
            if index <= menu.selected {
                menu.selected += 1;
            }
        }
        cx.notify();
    }

    /// Ctrl+Alt+M, V, F, C, P and Ctrl+Alt+N: the action of that kind for the selection.
    /// An extract with no selection first asks the server which expressions are under
    /// the caret, as IDEA lists them.
    pub(crate) fn refactor(&mut self, refactoring: Refactoring, cx: &mut Context<Self>) {
        let Some(span) = self.selection_span() else {
            return;
        };
        let kind = match refactoring {
            Refactoring::ExtractMethod => Some(ExtractKind::Method),
            Refactoring::ExtractVariable => Some(ExtractKind::Variable),
            Refactoring::ExtractConstant => Some(ExtractKind::Constant),
            Refactoring::ExtractField => Some(ExtractKind::Field),
            Refactoring::IntroduceParameter => Some(ExtractKind::Parameter),
            Refactoring::Inline => None,
        };
        let empty = span.start == span.end;
        let provider = self
            .lsp
            .as_ref()
            .and_then(|lsp| lsp.support.refactor_selections());
        let (Some(kind), true, Some(provider)) = (kind, empty, provider) else {
            self.refactor_span(refactoring, span, cx);
            return;
        };
        let Some((spot, caret)) = self.spot() else {
            return;
        };
        let replies = ask(provider, SelectionQuery { spot, kind });
        // One wait covers the expressions and then the actions of the refactoring: the hint
        // under the caret tells that the editor is still looking for either of them.
        let token = self.begin_refactor_wait(true, cx);
        let task = cx.spawn(async move |this, cx| {
            let answer = first(replies).await;
            this.update(cx, |this, cx| {
                // A caret moved or a text edited since the question takes the wait back, even
                // when the move did not pass through the editor's own paths.
                this.follow_refactor_wait(cx);
                if !this.refactor_waits(token) {
                    return;
                }
                let entries = answer.map_or_else(Vec::new, |(entries, _)| entries);
                let Some((text, store)) = this
                    .state
                    .as_ref()
                    .map(|state| (state.text(), state.store()))
                else {
                    this.cancel_refactor_wait(cx);
                    return;
                };
                let mut found: Vec<(String, TextSpan, usize)> = entries
                    .into_iter()
                    .filter(|entry| entry.length > 0)
                    .filter_map(|entry| {
                        let start = byte_at_utf16(&text, entry.offset)?;
                        let end = byte_at_utf16(&text, entry.offset + entry.length)?;
                        // The list shows the expression as the file spells it: the server
                        // normalizes the name it sends, and that loses the spaces of the
                        // text. The name of the server stays as a fallback.
                        let label = text
                            .get(start..end)
                            .map_or_else(|| entry.name.clone(), str::to_owned);
                        Some((
                            label,
                            TextSpan {
                                start: point_at(&store, start),
                                end: point_at(&store, end),
                            },
                            end.saturating_sub(start),
                        ))
                    })
                    .collect();
                // A server that names fewer than two expressions leaves the others around the
                // caret to the tree of the language, as IDEA lists them. Only Introduce Variable
                // takes them from the tree: the other extractions keep the server's answer.
                if found.len() < 2 && matches!(refactoring, Refactoring::ExtractVariable) {
                    let around = this
                        .lsp
                        .as_ref()
                        .map(|lsp| lsp.support.expressions_at(&text, caret))
                        .unwrap_or_default();
                    for range in around {
                        let span = TextSpan {
                            start: point_at(&store, range.start),
                            end: point_at(&store, range.end),
                        };
                        if found.iter().all(|(_, known, _)| *known != span) {
                            found.push((text[range.clone()].to_owned(), span, range.len()));
                        }
                    }
                }
                // The expressions around the caret are nested: the innermost is the
                // shortest, and IDEA lists it first.
                found.sort_by_key(|(_, _, length)| *length);
                found.dedup_by(|a, b| a.1 == b.1);
                match found.len() {
                    0 => this.refactor_span_waiting(refactoring, span, token, cx),
                    1 => {
                        let (_, found, _) = found.remove(0);
                        this.refactor_span_waiting(refactoring, found, token, cx);
                    }
                    _ => {
                        this.end_refactor_wait(token, cx);
                        let rows = found
                            .into_iter()
                            .map(|(label, span, _)| Pick::Expression {
                                label: expression_line(&label),
                                span,
                                refactoring,
                            })
                            .collect();
                        this.show_picks(caret, rows, refactoring.missing(), cx);
                        if let Some(menu) = this.lsp.as_mut().and_then(|lsp| lsp.actions.as_mut()) {
                            menu.title = Some("Expressions");
                        }
                        if let Some(lsp) = &mut this.lsp {
                            lsp.highlights.clear();
                        }
                        this.highlight_action_row();
                        cx.notify();
                    }
                }
            })
            .ok();
        });
        self.keep_refactor_question(token, Some(task), cx);
    }

    /// The action of the refactoring for the span, which an extract with a choice of
    /// expressions takes from the row the user picked. Inline of a declaration in a library
    /// says so at the caret instead of running. The action waits in a wait of its own.
    pub(crate) fn refactor_span(
        &mut self,
        refactoring: Refactoring,
        span: TextSpan,
        cx: &mut Context<Self>,
    ) {
        let token = self.begin_refactor_wait(false, cx);
        self.refactor_span_waiting(refactoring, span, token, cx);
    }

    /// Applies the entry of a refactoring the editor asked about, or says at the caret why it
    /// does not: an entry that names no change, or a text that moved on while the language
    /// answered. The entry has no form here; a form opens in its own window.
    fn apply_refactoring_entry(
        &mut self,
        version: i32,
        entry: ActionEntry,
        label: &'static str,
        asked: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let at = self
            .state
            .as_ref()
            .map_or(0, |state| state.selections().primary().head);
        if entry.edits.is_empty() && entry.renames.is_empty() {
            self.show_note(at, NO_CHANGE, cx);
            return;
        }
        if !self
            .state
            .as_ref()
            .is_some_and(|state| state.version() as i32 == version)
        {
            self.show_note(at, TEXT_CHANGED, cx);
            return;
        }
        self.apply_entry_labeled(version, entry, Some(label), asked, cx);
    }

    /// [`EditorView::refactor_span`] within the wait `token`, which the action ends.
    fn refactor_span_waiting(
        &mut self,
        refactoring: Refactoring,
        span: TextSpan,
        token: u64,
        cx: &mut Context<Self>,
    ) {
        let only = Some(ActionKind::Refactor);
        // The expression the action is asked about, as byte offsets of the text it is asked in.
        let asked = self.state.as_ref().map(|state| {
            let store = state.store();
            let start = offset_at(&store, span.start);
            start..offset_at(&store, span.end).max(start)
        });
        let task = self.ask_actions_task(
            Some(token),
            span,
            only,
            cx,
            move |this, version, caret, entries, cx| {
                let choose =
                    move |this: &mut Self, entries: Vec<ActionEntry>, cx: &mut Context<Self>| {
                        let mut found: Vec<ActionEntry> = entries
                            .into_iter()
                            .filter(|entry| {
                                entry
                                    .code
                                    .as_deref()
                                    .is_some_and(|code| code.starts_with(refactoring.code()))
                            })
                            .collect();
                        match found.len() {
                            0 => this.show_note(caret, refactoring.missing(), cx),
                            1 => {
                                let entry = found.remove(0);
                                if let Some(handle) = entry.handle {
                                    cx.emit(EditorEvent::RefactorForm(handle));
                                    return;
                                }
                                this.apply_refactoring_entry(
                                    version,
                                    entry,
                                    refactoring.label(),
                                    asked.clone(),
                                    cx,
                                );
                            }
                            _ => {
                                // An extract of a value has two rows of the server, this place and
                                // every place: they say what they replace before they run.
                                let replacing = refactoring == Refactoring::ExtractVariable
                                    && found.iter().all(|entry| {
                                        entry.code.as_deref().is_some_and(|code| {
                                            code.starts_with("refactor.extract.variable")
                                        })
                                    });
                                if replacing {
                                    let all = found.iter().position(|entry| {
                                        entry.title.to_lowercase().contains("all")
                                    });
                                    let places = all.map_or(0, |row| replaced_places(&found[row]));
                                    if places == 1 {
                                        // One occurrence has no choice to make: the row of this
                                        // place runs and the name of the new variable is typed
                                        // over, as IDEA goes straight to the name.
                                        let this_row = found
                                            .iter()
                                            .position(|entry| {
                                                !entry.title.to_lowercase().contains("all")
                                            })
                                            .or(all)
                                            .unwrap_or(0);
                                        let entry = found.swap_remove(this_row);
                                        if let Some(handle) = entry.handle {
                                            cx.emit(EditorEvent::RefactorForm(handle));
                                            return;
                                        }
                                        this.apply_refactoring_entry(
                                            version,
                                            entry,
                                            refactoring.label(),
                                            asked.clone(),
                                            cx,
                                        );
                                        return;
                                    }
                                }
                                let mut all = false;
                                let rows = found
                                    .into_iter()
                                    .filter_map(|entry| {
                                        let mut entry = entry;
                                        if replacing {
                                            let every = entry.title.to_lowercase().contains("all");
                                            if every && all {
                                                return None;
                                            }
                                            all |= every;
                                            entry.title = if every {
                                                format!(
                                                    "Replace all {} occurrences",
                                                    replaced_places(&entry)
                                                )
                                            } else {
                                                "Replace this occurrence only".to_owned()
                                            };
                                        }
                                        match entry.handle {
                                            Some(handle) => Some(Pick::Form {
                                                label: entry.title,
                                                handle,
                                            }),
                                            None if !entry.edits.is_empty()
                                                || !entry.renames.is_empty() =>
                                            {
                                                Some(Pick::Action(entry))
                                            }
                                            None => None,
                                        }
                                    })
                                    .collect();
                                this.show_picks(caret, rows, refactoring.missing(), cx);
                                if replacing {
                                    if let Some(menu) =
                                        this.lsp.as_mut().and_then(|lsp| lsp.actions.as_mut())
                                    {
                                        menu.title = Some("Multiple occurrences found");
                                    }
                                    this.highlight_action_row();
                                    cx.notify();
                                }
                            }
                        }
                    };
                if refactoring != Refactoring::Inline {
                    this.end_refactor_wait(token, cx);
                    choose(this, entries, cx);
                    return;
                }
                // Inline waits for the declaration too; the wait ends with that answer.
                let message = library_inline_message(&entries);
                let task = this.with_declaration(cx, move |this, declaration, cx| {
                    if !this.end_refactor_wait(token, cx) {
                        return;
                    }
                    if declaration == Declaration::Library {
                        this.show_note(caret, message, cx);
                    } else {
                        choose(this, entries, cx);
                    }
                });
                this.keep_refactor_question(token, task, cx);
            },
        );
        // A question that was not asked has no answer coming: the wait ends with a note at the
        // caret that says why nothing else follows.
        if task.is_none() && self.end_refactor_wait(token, cx) {
            let at = self
                .state
                .as_ref()
                .map_or(0, |state| state.selections().primary().head);
            self.show_note(at, NOT_ASKED, cx);
        }
        self.keep_refactor_question(token, task, cx);
    }

    /// Ctrl+Shift+P: the type of the expression at the caret, or of the selection, as the
    /// language gives it in one line. A literal has its type from the text; a name, a field or a
    /// call takes it from the hover answer at the place the language names.
    pub(crate) fn expression_type(&mut self, cx: &mut Context<Self>) {
        const NO_TYPE: &str = "No type here";
        let Some((_, caret)) = self.spot() else {
            return;
        };
        let (Some(lsp), Some(state)) = (self.lsp.as_ref(), self.state.as_ref()) else {
            return;
        };
        let support = lsp.support.clone();
        let text = state.text();
        let selection = state.selections().primary().range();
        // Without a selection, the innermost expression that holds the caret.
        let expression = if selection.is_empty() {
            support
                .expressions_at(&text, caret)
                .into_iter()
                .filter(|range| range.start <= caret && caret <= range.end)
                .min_by_key(|range| range.len())
        } else {
            Some(selection)
        };
        let place =
            expression.and_then(|expression| support.expression_type_place(&text, expression));
        match place {
            None => self.show_note(caret, NO_TYPE, cx),
            Some(ExpressionTypePlace::Known(type_name)) => self.show_note(caret, type_name, cx),
            Some(ExpressionTypePlace::Hover(offset)) => {
                let Some(provider) = support.hover() else {
                    return;
                };
                let Some(spot) = self.spot_at(offset) else {
                    return;
                };
                let replies = ask(provider, spot);
                cx.spawn(async move |this, cx| {
                    let answer = first(replies).await;
                    this.update(cx, |this, cx| match answer {
                        Some((_, Confidence::Unknown)) => this.show_note(caret, NO_ANSWER, cx),
                        Some((hover, _)) => {
                            let shown = support
                                .expression_type_from_hover(&text, offset, &hover.0)
                                .unwrap_or_else(|| NO_TYPE.to_owned());
                            this.show_note(caret, shown, cx);
                        }
                        None => {}
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Ctrl+H: the window shows the type hierarchy of the type at the caret.
    pub(crate) fn type_hierarchy(&mut self, cx: &mut Context<Self>) {
        let Some((spot, caret)) = self.spot() else {
            return;
        };
        if self
            .lsp
            .as_ref()
            .and_then(|lsp| lsp.support.type_hierarchy())
            .is_none()
        {
            return;
        }
        self.importing_note(caret, cx);
        cx.emit(EditorEvent::TypeHierarchy(spot));
    }

    /// Starts a wait of a refactoring, which takes back the wait before it. `hint` shows the
    /// hint under the caret once the wait has lasted. Returns the number of the wait.
    pub(crate) fn begin_refactor_wait(&mut self, hint: bool, cx: &mut Context<Self>) -> u64 {
        self.cancel_refactor_wait(cx);
        self.refactor_tokens += 1;
        let token = self.refactor_tokens;
        let (caret, version) = self.state.as_ref().map_or((0, 0), |state| {
            (state.selections().primary().head, state.version())
        });
        let hint = hint.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(LOOKING_HINT_DELAY_MS))
                    .await;
                this.update(cx, |this, cx| this.show_refactor_hint(token, cx))
                    .ok();
            })
        });
        self.refactor_wait = Some(RefactorWait {
            token,
            caret,
            version,
            _question: None,
            _hint: hint,
        });
        token
    }

    /// Whether the wait `token` still stands. An answer of a wait that was taken back is
    /// dropped.
    pub(crate) fn refactor_waits(&self, token: u64) -> bool {
        self.refactor_wait
            .as_ref()
            .is_some_and(|wait| wait.token == token)
    }

    /// Ends the wait `token` once its answer decides what the window shows. Returns false when
    /// the wait was taken back, and then the answer is dropped.
    pub(crate) fn end_refactor_wait(&mut self, token: u64, cx: &mut Context<Self>) -> bool {
        if !self.refactor_waits(token) {
            return false;
        }
        self.drop_refactor_wait(cx);
        true
    }

    /// Takes the wait back: its question is cancelled at the language and its hint goes.
    /// Returns whether a wait was standing.
    pub(crate) fn cancel_refactor_wait(&mut self, cx: &mut Context<Self>) -> bool {
        if self.refactor_wait.is_none() {
            return false;
        }
        self.drop_refactor_wait(cx);
        true
    }

    fn drop_refactor_wait(&mut self, cx: &mut Context<Self>) {
        // The hint is the note of the wait only while the wait stands; another message stays.
        if let Some(lsp) = &mut self.lsp
            && lsp
                .note
                .as_ref()
                .is_some_and(|note| &*note.text == LOOKING_FOR_EXPRESSIONS)
        {
            lsp.note = None;
        }
        self.refactor_wait = None;
        cx.notify();
    }

    /// Keeps the question of the wait `token`, so that taking the wait back cancels it. A
    /// question that was not asked ends the wait, as no answer is coming to end it.
    pub(crate) fn keep_refactor_question(
        &mut self,
        token: u64,
        task: Option<Task<()>>,
        cx: &mut Context<Self>,
    ) {
        if !self.refactor_waits(token) {
            return;
        }
        match task {
            Some(task) => {
                if let Some(wait) = &mut self.refactor_wait {
                    wait._question = Some(task);
                }
            }
            None => {
                self.end_refactor_wait(token, cx);
            }
        }
    }

    /// The editor lost the focus: a refactoring that waits for the language is taken back, and
    /// the name of an extract that was open closes. Neither comes back with the focus.
    pub(crate) fn leave_refactor(&mut self, cx: &mut Context<Self>) {
        self.cancel_refactor_wait(cx);
        if let Some(lsp) = &mut self.lsp
            && lsp.name.take().is_some()
        {
            cx.notify();
        }
    }

    /// The text or the caret moved: the wait asked about the place it stood in, so a move or
    /// an edit takes it back. A change that keeps both leaves it standing.
    pub(crate) fn follow_refactor_wait(&mut self, cx: &mut Context<Self>) {
        let Some(wait) = &self.refactor_wait else {
            return;
        };
        let Some(state) = &self.state else {
            return;
        };
        let moved =
            state.version() != wait.version || state.selections().primary().head != wait.caret;
        if moved {
            self.cancel_refactor_wait(cx);
        }
    }

    /// The hint of a wait that has lasted. It stands under the caret until the answer or Escape.
    fn show_refactor_hint(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(at) = self
            .refactor_wait
            .as_ref()
            .filter(|wait| wait.token == token)
            .map(|wait| wait.caret)
        else {
            return;
        };
        self.show_note(at, LOOKING_FOR_EXPRESSIONS, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lang_api::MoveDestination;

    use super::{destinations_for, under_source_root};

    fn destination(name: &str, detail: &str, folder: &Path) -> MoveDestination {
        MoveDestination {
            name: name.to_owned(),
            detail: Some(detail.to_owned()),
            folder: Some(folder.to_path_buf()),
            handle: "handle".to_owned(),
        }
    }

    #[cfg(windows)]
    fn names(found: &[MoveDestination]) -> Vec<&str> {
        found
            .iter()
            .map(|destination| destination.name.as_str())
            .collect()
    }

    #[test]
    fn petclinic_package_folder_is_found_by_its_full_package() {
        let folder = Path::new(
            r"C:\corpus\petclinic\src\main\source\org\springframework\samples\petclinic\owner",
        );
        let owner = destination(
            "org.springframework.samples.petclinic.owner",
            "spring-petclinic  /spring-petclinic/src/main/source/org/springframework/samples/petclinic/owner",
            folder,
        );

        assert_eq!(
            destinations_for(std::slice::from_ref(&owner), folder),
            vec![owner]
        );
    }

    #[test]
    fn a_package_of_two_modules_takes_the_folder_of_its_own_module() {
        let common = Path::new(r"C:\work\apollo\apollo-common\src\main\source\com\x\util");
        let biz = Path::new(r"C:\work\apollo\apollo-biz\src\main\source\com\x\util");
        let in_common = destination(
            "com.x.util",
            "apollo-common  /apollo-common/src/main/source/com/x/util",
            common,
        );
        let in_biz = destination(
            "com.x.util",
            "apollo-biz  /apollo-biz/src/main/source/com/x/util",
            biz,
        );
        let all = [in_common.clone(), in_biz.clone()];

        assert_eq!(destinations_for(&all, common), vec![in_common]);
        assert_eq!(destinations_for(&all, biz), vec![in_biz]);
    }

    #[test]
    fn a_one_word_package_of_another_module_is_not_this_folder() {
        let folder = Path::new(r"C:\work\apollo\apollo-common\src\main\source\util");
        let other = destination(
            "util",
            "apollo-biz  /apollo-biz/src/main/source/util",
            Path::new(r"C:\work\apollo\apollo-biz\src\main\source\util"),
        );

        assert!(destinations_for(std::slice::from_ref(&other), folder).is_empty());
        assert!(!under_source_root(&[other], folder));
    }

    #[test]
    fn a_folder_that_is_not_a_package_matches_no_destination() {
        let owner = destination(
            "org.springframework.samples.petclinic.owner",
            "spring-petclinic  /spring-petclinic/src/main/source/org/springframework/samples/petclinic/owner",
            Path::new(
                r"C:\corpus\petclinic\src\main\source\org\springframework\samples\petclinic\owner",
            ),
        );
        let docs = Path::new(r"C:\corpus\petclinic\docs");

        assert!(destinations_for(std::slice::from_ref(&owner), docs).is_empty());
        assert!(!under_source_root(&[owner], docs));
    }

    #[cfg(windows)]
    #[test]
    fn a_new_package_folder_lies_under_a_source_root() {
        let owner = destination(
            "org.springframework.samples.petclinic.owner",
            "spring-petclinic  /spring-petclinic/src/main/source/org/springframework/samples/petclinic/owner",
            Path::new(
                r"C:\corpus\petclinic\src\main\source\org\springframework\samples\petclinic\owner",
            ),
        );
        let new_package = Path::new(
            r"C:\corpus\petclinic\src\main\source\org\springframework\samples\petclinic\newpkg",
        );

        assert!(destinations_for(std::slice::from_ref(&owner), new_package).is_empty());
        assert!(under_source_root(&[owner], new_package));
    }

    #[cfg(windows)]
    #[test]
    fn the_detail_alone_finds_the_folder_of_the_server_notation() {
        let folder = Path::new(r"C:\work\shop\src\main\source\com\shop\api");
        let by_path = MoveDestination {
            name: "com.shop.api".to_owned(),
            detail: Some("shop  /shop/src/main/source/com/shop/api".to_owned()),
            folder: None,
            handle: "handle".to_owned(),
        };

        assert_eq!(
            names(&destinations_for(&[by_path], folder)),
            vec!["com.shop.api"]
        );
    }
}
