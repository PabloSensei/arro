//! `check-duplicate-icons`: two buttons of one bar, tool window stripe or menu that do
//! different things show different icons. The complaint of T-0499 is two identical icons
//! side by side, where the user cannot tell the buttons apart.
//!
//! The check reads the Rust sources of the UI crates and takes a button apart from four
//! shapes, which cover every icon button of the window:
//!
//! - a call that takes the icon and the name, such as `icon_button(id, icon, label, ..)`
//!   and the local helpers of the panels written the same way;
//! - a `button_frame(..)` whose chain ends in `.child(icon(..))`;
//! - a hand-built `div().id(..).on_click(..).child(icon(..))` button, the one
//!   `check-tooltips` watches, when the icon is its only child;
//! - a menu row, `MenuEntry::new(label, ..).icon(icon)`, and a row of an action table,
//!   `vec![("id", "icon", "Label", enabled)]`.
//!
//! The bar of a button is the innermost `{..}` or `[..]` block of the source around it:
//! the body of a panel or of one `match` arm, the list of one menu, the `vec!` of one
//! toolbar. Buttons that one block can never show together, such as the arms of a
//! `match` over the selection, do not count as one bar. Two buttons of one bar with one
//! icon are a problem, unless their names stand in [`ALLOWED`] with the reason.
//!
//! The check is a text check and knows the shapes above only: an icon passed through a
//! constant, a table or a variable other than a `let name = icon(..)` is not resolved.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::Result;
use crate::tooltips::{excluded, relative, sources};

/// The UI crates whose sources are checked.
const CRATES: &[&str] = &[
    "crates/ui/ui-kit/src",
    "crates/ui/workspace/src",
    "crates/ui/panels/src",
    "crates/ui/editor-view/src",
];

/// The folder of the `arro` set: its folders are the groups of an icon name.
const ARRO: &str = "crates/ui/ui-kit/assets/icons";

/// The words that open a call but are no button: control flow, macros and the wrappers of
/// values.
const NOT_BUTTONS: &[&str] = &[
    "if",
    "for",
    "while",
    "match",
    "loop",
    "return",
    "move",
    "Some",
    "Ok",
    "Err",
    "vec",
    "format",
    "write",
    "writeln",
    "println",
    "eprintln",
    "assert",
    "assert_eq",
    "assert_ne",
    "panic",
    "when",
];

/// The buttons that share an icon on purpose, with the reason. The names are the ids of
/// the buttons or the labels of the menu rows.
struct Allowed {
    file: &'static str,
    names: &'static [&'static str],
    reason: &'static str,
}

const ALLOWED: &[Allowed] = &[Allowed {
    file: "crates/ui/panels/src/run.rs",
    // T-0497 owns the stripe of the Run and the Tests windows and gives the buttons their
    // own icons; until that change lands the pairs keep the icons they had.
    names: &[
        "run-dump-threads",
        "run-heap-dump",
        "run-rerun",
        "run-rerun-failed",
    ],
    reason: "the stripe of the Run window, changed by T-0497",
}];

pub fn run(root: &Path) -> Result {
    let groups = icon_groups(root)?;
    let mut found = Vec::new();
    for dir in CRATES {
        for file in sources(&root.join(dir))? {
            if excluded(&file) {
                continue;
            }
            let text = fs::read_to_string(&file)?;
            let name = relative(root, &file);
            for bar in bars(&text, &groups) {
                found.extend(problems(&name, &bar));
            }
        }
    }
    if found.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{}\ngive each button its own icon of the set, or list the pair in ALLOWED with the reason",
        found.join("\n")
    )
    .into())
}

/// The folders of the `arro` set, the groups an icon name starts with.
fn icon_groups(root: &Path) -> Result<HashSet<String>> {
    let mut groups = HashSet::new();
    for entry in fs::read_dir(root.join(ARRO))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            groups.insert(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Ok(groups)
}

/// One button of a bar.
#[derive(Debug)]
struct Button {
    /// The id of the button or the label of its menu row: what the pair of `ALLOWED` names.
    name: String,
    /// The name the button shows, when the source has one beside the id.
    label: Option<String>,
    icon: String,
    /// The one-based line of the start of the button.
    line: usize,
}

/// One bar of buttons: the innermost block that holds them.
#[derive(Debug)]
struct Bar {
    buttons: Vec<Button>,
}

/// The bars of a source, each with the buttons they show.
fn bars(text: &str, groups: &HashSet<String>) -> Vec<Bar> {
    let tokens = tokens(text);
    let match_of = matching(&tokens);
    let blocks = blocks(&tokens, &match_of);
    let variables = icon_variables(text, &tokens, groups);
    let mut by_bar: BTreeMap<usize, Vec<Button>> = BTreeMap::new();
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at].kind != Kind::Punct('.') {
            at += 1;
            continue;
        }
        let start = expression_start(&tokens, at);
        let end = expression_end(&tokens, start);
        let methods = methods(text, &tokens, &match_of, start, end);
        for button in buttons_of(text, &tokens, &match_of, &methods, &variables, groups) {
            let bar = bar_start(&blocks, start);
            by_bar.entry(bar).or_default().push(button);
        }
        at += 1;
    }
    // The buttons written as a call without a method, `icon_button(id, icon, label, ..)`
    // and the local helpers of the panels, which have no `.` before them.
    for call in calls(&tokens, &match_of) {
        let name = call.name(text, &tokens);
        if NOT_BUTTONS.contains(&name) {
            continue;
        }
        let arguments = arguments(&tokens, &match_of, call.open);
        let strings: Vec<&str> = arguments
            .iter()
            .filter_map(|range| lone_string(text, &tokens, *range))
            .collect();
        let icons: Vec<&str> = strings
            .iter()
            .copied()
            .filter(|value| is_icon(value, groups))
            .collect();
        if icons.len() != 1 {
            continue;
        }
        let others: Vec<&str> = strings
            .iter()
            .copied()
            .filter(|value| !is_icon(value, groups))
            .collect();
        let Some(name) = others.first() else {
            continue;
        };
        let label = others
            .iter()
            .skip(1)
            .copied()
            .find(|value| looks_like_label(value));
        let bar = bar_start(&blocks, call.at);
        by_bar.entry(bar).or_default().push(Button {
            name: (*name).to_owned(),
            label: label.map(str::to_owned),
            icon: icons[0].to_owned(),
            line: line_of(text, tokens[call.at].start),
        });
    }
    // The rows of an action table: `vec![("id", "icon", "Label", enabled)]`.
    for (start, row) in action_rows(text, &tokens, &match_of, groups) {
        let bar = bar_start(&blocks, start);
        by_bar.entry(bar).or_default().push(row);
    }
    by_bar
        .into_values()
        .map(|mut buttons| {
            // One button found by two shapes is one button.
            buttons.sort_by_key(|button| (button.line, button.name.clone(), button.icon.clone()));
            buttons.dedup_by(|left, right| {
                left.line == right.line
                    && left.name == right.name
                    && left.label == right.label
                    && left.icon == right.icon
            });
            Bar { buttons }
        })
        .collect()
}

/// The problems of one bar: one icon on two buttons of different names.
fn problems(file: &str, bar: &Bar) -> Vec<String> {
    let mut by_icon: BTreeMap<&str, Vec<&Button>> = BTreeMap::new();
    for button in &bar.buttons {
        by_icon
            .entry(button.icon.as_str())
            .or_default()
            .push(button);
    }
    let mut found = Vec::new();
    for (icon, buttons) in by_icon {
        let names: Vec<&str> = buttons.iter().map(|button| button.name.as_str()).collect();
        let distinct: HashSet<&str> = names.iter().copied().collect();
        if distinct.len() < 2 {
            continue;
        }
        if let Some(reason) = allowed(file, &buttons) {
            println!("note: {file}: {} share an icon: {reason}", names.join(", "));
            continue;
        }
        let rows: Vec<String> = buttons
            .iter()
            .map(|button| match &button.label {
                Some(label) => format!("{} \"{label}\" (line {})", button.name, button.line),
                None => format!("{} (line {})", button.name, button.line),
            })
            .collect();
        found.push(format!(
            "{file}:{}: {} show the icon {icon}",
            buttons[0].line,
            rows.join(", ")
        ));
    }
    found
}

/// The reason of the one [`Allowed`] entry that covers every button of the pair.
fn allowed(file: &str, buttons: &[&Button]) -> Option<&'static str> {
    ALLOWED
        .iter()
        .find(|exception| {
            exception.file == file
                && buttons
                    .iter()
                    .all(|button| exception.names.contains(&button.name.as_str()))
        })
        .map(|exception| exception.reason)
}

/// The buttons of the action tables, `vec![("id", "icon", "Label", enabled)]`: the token of
/// the table and the button of each row.
fn action_rows(
    text: &str,
    tokens: &[Token],
    match_of: &[Option<usize>],
    groups: &HashSet<String>,
) -> Vec<(usize, Button)> {
    let mut out = Vec::new();
    for index in 0..tokens.len().saturating_sub(2) {
        if tokens[index].kind != Kind::Word
            || &text[tokens[index].start..tokens[index].end] != "vec"
            || tokens[index + 1].kind != Kind::Punct('!')
            || tokens[index + 2].kind != Kind::Punct('[')
        {
            continue;
        }
        let open = index + 2;
        if match_of[open].is_none() {
            continue;
        }
        for (start, end) in arguments(tokens, match_of, open) {
            if tokens[start].kind != Kind::Punct('(') || match_of[start] != Some(end - 1) {
                continue;
            }
            let cells = arguments(tokens, match_of, start);
            let string = |cell: Option<&(usize, usize)>| {
                cell.and_then(|range| lone_string(text, tokens, *range))
            };
            let (Some(id), Some(icon), Some(label)) = (
                string(cells.first()),
                string(cells.get(1)),
                string(cells.get(2)),
            ) else {
                continue;
            };
            if !is_icon(icon, groups) {
                continue;
            }
            out.push((
                open,
                Button {
                    name: id.to_owned(),
                    label: Some(label.to_owned()),
                    icon: icon.to_owned(),
                    line: line_of(text, tokens[start].start),
                },
            ));
        }
    }
    out
}

/// The start of the innermost block of `blocks` that holds `at`, or 0 at the top of the
/// file.
fn bar_start(blocks: &[(usize, usize)], at: usize) -> usize {
    blocks
        .iter()
        .filter(|(open, close)| *open < at && at < *close)
        .map(|(open, _)| *open)
        .max()
        .unwrap_or(0)
}

// The source of a file as tokens, and the pairs of the brackets.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A name, a number or a keyword.
    Word,
    /// The contents of a string, without the quotes.
    String,
    Punct(char),
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    start: usize,
    end: usize,
}

/// The tokens of a source. Comments and the quotes of strings are left out; a lifetime is
/// not a character literal.
fn tokens(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => at += 1,
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let mut depth = 1usize;
                at += 2;
                while at < bytes.len() && depth > 0 {
                    if bytes[at..].starts_with(b"/*") {
                        depth += 1;
                        at += 2;
                    } else if bytes[at..].starts_with(b"*/") {
                        depth -= 1;
                        at += 2;
                    } else {
                        at += 1;
                    }
                }
            }
            b'"' => {
                let start = at + 1;
                at += 1;
                while at < bytes.len() {
                    match bytes[at] {
                        b'\\' => at += 2,
                        b'"' => break,
                        _ => at += 1,
                    }
                }
                let end = at.min(bytes.len());
                out.push(Token {
                    kind: Kind::String,
                    start,
                    end,
                });
                at = (end + 1).min(bytes.len());
            }
            b'r' | b'b' if raw_string(bytes, at).is_some() => {
                let (start, end, next) = raw_string(bytes, at).unwrap_or((at, at, at + 1));
                out.push(Token {
                    kind: Kind::String,
                    start,
                    end,
                });
                at = next;
            }
            b'\'' => {
                // A character literal is `'x'` or an escape; every other quote opens a
                // lifetime, and the name after it is a word of its own.
                if bytes.get(at + 2) == Some(&b'\'') {
                    at += 3;
                } else if bytes.get(at + 1) == Some(&b'\\') {
                    at += 2;
                    while at < bytes.len() && bytes[at] != b'\'' {
                        at += 1;
                    }
                    at = (at + 1).min(bytes.len());
                } else {
                    at += 1;
                }
            }
            byte if byte.is_ascii_alphanumeric() || byte == b'_' => {
                let start = at;
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                out.push(Token {
                    kind: Kind::Word,
                    start,
                    end: at,
                });
            }
            _ => {
                out.push(Token {
                    kind: Kind::Punct(byte as char),
                    start: at,
                    end: at + 1,
                });
                at += 1;
            }
        }
    }
    out
}

/// The contents of a raw string at `at`, when one starts there: the range of the contents
/// and the byte after the closing quotes.
fn raw_string(bytes: &[u8], at: usize) -> Option<(usize, usize, usize)> {
    let mut index = at;
    if bytes.get(index) == Some(&b'b') {
        index += 1;
    }
    if bytes.get(index) != Some(&b'r') {
        return None;
    }
    index += 1;
    let mut hashes = 0;
    while bytes.get(index) == Some(&b'#') {
        hashes += 1;
        index += 1;
    }
    if bytes.get(index) != Some(&b'"') {
        return None;
    }
    let start = index + 1;
    let mut end = start;
    while end < bytes.len() {
        if bytes[end] == b'"' {
            let mut after = end + 1;
            let mut seen = 0;
            while seen < hashes && bytes.get(after) == Some(&b'#') {
                seen += 1;
                after += 1;
            }
            if seen == hashes {
                return Some((start, end, after));
            }
        }
        end += 1;
    }
    None
}

/// The index of the bracket that closes each bracket, and back.
fn matching(tokens: &[Token]) -> Vec<Option<usize>> {
    let mut match_of = vec![None; tokens.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            Kind::Punct('(' | '[' | '{') => stack.push(index),
            Kind::Punct(close @ (')' | ']' | '}')) => {
                let want = match close {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if let Some(position) = stack
                    .iter()
                    .rposition(|open| tokens[*open].kind == Kind::Punct(want))
                {
                    let open = stack.remove(position);
                    match_of[open] = Some(index);
                    match_of[index] = Some(open);
                }
            }
            _ => {}
        }
    }
    match_of
}

/// The ranges of the `{..}` and `[..]` blocks of a source, by token index. The body of a
/// closure is no bar of its own: a button a `then(..)` or a `children(..)` adds under a
/// condition stands in the bar that asks for it.
fn blocks(tokens: &[Token], match_of: &[Option<usize>]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token.kind, Kind::Punct('{' | '[')) {
            continue;
        }
        let closure = token.kind == Kind::Punct('{')
            && index > 0
            && tokens[index - 1].kind == Kind::Punct('|');
        if closure {
            continue;
        }
        if let Some(close) = match_of[index] {
            out.push((index, close));
        }
    }
    out
}

/// The ident of a `let name = icon(..)` binding and its icon: the icon of a button that is
/// built in a variable, such as the stripe of the Run window.
fn icon_variables(
    text: &str,
    tokens: &[Token],
    groups: &HashSet<String>,
) -> HashMap<String, String> {
    let mut variables = HashMap::new();
    let mut at = 0;
    while at + 5 < tokens.len() {
        let binding = tokens[at].kind == Kind::Word
            && &text[tokens[at].start..tokens[at].end] == "let"
            && tokens[at + 1].kind == Kind::Word
            && tokens[at + 2].kind == Kind::Punct('=')
            && tokens[at + 3].kind == Kind::Word
            && matches!(
                &text[tokens[at + 3].start..tokens[at + 3].end],
                "icon" | "icon_sized"
            )
            && tokens[at + 4].kind == Kind::Punct('(')
            && tokens[at + 5].kind == Kind::String;
        if binding {
            let name = text[tokens[at + 1].start..tokens[at + 1].end].to_owned();
            let icon = &text[tokens[at + 5].start..tokens[at + 5].end];
            if is_icon(icon, groups) {
                variables.insert(name, icon.to_owned());
            }
        }
        at += 1;
    }
    variables
}

/// A call of a free function or of a local helper, with the token index of its name.
struct Call {
    at: usize,
    open: usize,
}

impl Call {
    fn name<'a>(&self, text: &'a str, tokens: &[Token]) -> &'a str {
        &text[tokens[self.at].start..tokens[self.at].end]
    }
}

/// The calls of a source: a word that opens a bracket and that a `.` does not take as its
/// method.
fn calls(tokens: &[Token], match_of: &[Option<usize>]) -> Vec<Call> {
    let mut out = Vec::new();
    for index in 0..tokens.len().saturating_sub(1) {
        if tokens[index].kind != Kind::Word || tokens[index + 1].kind != Kind::Punct('(') {
            continue;
        }
        if index > 0 && tokens[index - 1].kind == Kind::Punct('.') {
            continue;
        }
        if match_of[index + 1].is_none() {
            continue;
        }
        out.push(Call {
            at: index,
            open: index + 1,
        });
    }
    out
}

/// One method call of an expression: its name and the range of its arguments.
struct Method {
    name: String,
    open: usize,
}

/// The methods of the expression between the two token indices, in order. The arguments
/// of a method are skipped, so a call inside an argument is not a method of the chain.
fn methods(
    text: &str,
    tokens: &[Token],
    match_of: &[Option<usize>],
    start: usize,
    end: usize,
) -> Vec<Method> {
    let mut out = Vec::new();
    let mut at = start;
    while at < end {
        if tokens[at].kind == Kind::Punct('(')
            && let Some(close) = match_of[at]
        {
            if at > start && tokens[at - 1].kind == Kind::Word {
                out.push(Method {
                    name: text[tokens[at - 1].start..tokens[at - 1].end].to_owned(),
                    open: at,
                });
            }
            at = close + 1;
            continue;
        }
        at += 1;
    }
    out
}

/// The buttons one expression builds.
fn buttons_of(
    text: &str,
    tokens: &[Token],
    match_of: &[Option<usize>],
    methods: &[Method],
    variables: &HashMap<String, String>,
    groups: &HashSet<String>,
) -> Vec<Button> {
    let mut out = Vec::new();
    // A menu row: `.icon(icon)`.
    for method in methods.iter().filter(|method| method.name == "icon") {
        let Some(icon) = first_icon(text, tokens, match_of, method, groups) else {
            continue;
        };
        let name = menu_label(text, tokens, method.open).unwrap_or_else(|| {
            format!(
                "the row of line {}",
                line_of(text, tokens[method.open].start)
            )
        });
        out.push(Button {
            name,
            label: None,
            icon,
            line: line_of(text, tokens[method.open].start),
        });
    }
    // The frame of a button whose icon is its child: `button_frame(..).child(icon(..))`.
    if let Some(frame) = methods.iter().find(|method| method.name == "button_frame") {
        let strings: Vec<&str> = arguments(tokens, match_of, frame.open)
            .into_iter()
            .filter_map(|range| lone_string(text, tokens, range))
            .collect();
        if let Some(name) = strings.first() {
            for icon in children_icons(text, tokens, match_of, methods, variables) {
                out.push(Button {
                    name: (*name).to_owned(),
                    label: strings.get(1).map(|label| (*label).to_owned()),
                    icon,
                    line: line_of(text, tokens[frame.open].start),
                });
            }
        }
    }
    // A hand-built button, the one `check-tooltips` watches: an id, a click handler and
    // nothing visible but its icon.
    let has_id = methods.iter().any(|method| method.name == "id");
    let has_click = methods
        .iter()
        .any(|method| method.name == "on_click" || method.name == "on_mouse_down");
    if has_id && has_click && !methods.iter().any(|method| method.name == "button_frame") {
        let children: Vec<&Method> = methods
            .iter()
            .filter(|method| method.name == "child")
            .collect();
        let icons: Vec<String> = children_icons(text, tokens, match_of, methods, variables);
        let visible = children
            .iter()
            .any(|child| !is_icon_child(text, tokens, match_of, child, variables));
        if icons.len() == 1 && !visible {
            let name = methods
                .iter()
                .find(|method| method.name == "id")
                .and_then(|method| first_string(text, tokens, match_of, method).map(str::to_owned));
            if let Some(name) = name {
                out.push(Button {
                    name,
                    label: None,
                    icon: icons[0].clone(),
                    line: line_of(text, tokens[children[0].open].start),
                });
            }
        }
    }
    out
}

/// The icons of the `child` methods of a chain.
fn children_icons(
    text: &str,
    tokens: &[Token],
    match_of: &[Option<usize>],
    methods: &[Method],
    variables: &HashMap<String, String>,
) -> Vec<String> {
    let mut out = Vec::new();
    for child in methods.iter().filter(|method| method.name == "child") {
        let arguments = arguments(tokens, match_of, child.open);
        let Some((start, end)) = arguments.first().copied() else {
            continue;
        };
        if let Some(icon) = icon_call(text, tokens, start, end) {
            out.push(icon);
            continue;
        }
        if let Some(name) = lone_word(text, tokens, (start, end))
            && let Some(icon) = variables.get(&name)
        {
            out.push(icon.clone());
        }
    }
    out
}

/// Whether a `child(..)` shows something other than an icon.
fn is_icon_child(
    text: &str,
    tokens: &[Token],
    match_of: &[Option<usize>],
    child: &Method,
    variables: &HashMap<String, String>,
) -> bool {
    let Some((start, end)) = arguments(tokens, match_of, child.open).first().copied() else {
        return false;
    };
    if let Some(name) = lone_word(text, tokens, (start, end)) {
        return variables.contains_key(&name);
    }
    if icon_call(text, tokens, start, end).is_some() {
        return true;
    }
    // An empty `div()` is a spacer, not a label.
    if tokens[start].kind == Kind::Word && &text[tokens[start].start..tokens[start].end] == "div" {
        let has_string = (start..end).any(|index| tokens[index].kind == Kind::String);
        let has_child = methods(text, tokens, match_of, start, end)
            .iter()
            .any(|method| method.name == "child" || method.name == "children");
        return has_string || has_child;
    }
    false
}

/// The icon of an `icon(icon, ..)` or `icon_sized(icon, ..)` call that is exactly the range
/// of the arguments.
fn icon_call(text: &str, tokens: &[Token], start: usize, end: usize) -> Option<String> {
    if end < start + 4 || tokens[start].kind != Kind::Word {
        return None;
    }
    let name = &text[tokens[start].start..tokens[start].end];
    if !matches!(name, "icon" | "icon_sized")
        || tokens[start + 1].kind != Kind::Punct('(')
        || tokens[start + 2].kind != Kind::String
    {
        return None;
    }
    let icon = tokens[start + 2];
    Some(text[icon.start..icon.end].to_owned())
}

/// The first icon string of the arguments of a method.
fn first_icon(
    text: &str,
    tokens: &[Token],
    match_of: &[Option<usize>],
    method: &Method,
    groups: &HashSet<String>,
) -> Option<String> {
    arguments(tokens, match_of, method.open)
        .into_iter()
        .filter_map(|range| lone_string(text, tokens, range))
        .find(|value| is_icon(value, groups))
        .map(str::to_owned)
}

/// The first string of the arguments of a method.
fn first_string<'a>(
    text: &'a str,
    tokens: &[Token],
    match_of: &[Option<usize>],
    method: &Method,
) -> Option<&'a str> {
    arguments(tokens, match_of, method.open)
        .into_iter()
        .find_map(|range| lone_string(text, tokens, range))
}

/// The label of the nearest `MenuEntry::new(label, ..)`, `::submenu(label, ..)` or
/// `::disabled(label)` before the icon of a row.
fn menu_label(text: &str, tokens: &[Token], open: usize) -> Option<String> {
    let mut at = open;
    while at > 0 {
        at -= 1;
        if tokens[at].kind != Kind::Word {
            continue;
        }
        let word = &text[tokens[at].start..tokens[at].end];
        if !matches!(word, "MenuEntry" | "MenuItem") {
            continue;
        }
        // `MenuEntry :: new ( "label", .. )`
        if tokens.get(at + 1).map(|token| token.kind) != Some(Kind::Punct(':'))
            || tokens.get(at + 2).map(|token| token.kind) != Some(Kind::Punct(':'))
            || tokens.get(at + 3).map(|token| token.kind) != Some(Kind::Word)
        {
            continue;
        }
        let kind = &text[tokens[at + 3].start..tokens[at + 3].end];
        if !matches!(kind, "new" | "submenu" | "disabled")
            || tokens.get(at + 4).map(|token| token.kind) != Some(Kind::Punct('('))
        {
            continue;
        }
        if let Some(label) = tokens
            .get(at + 5)
            .filter(|token| token.kind == Kind::String)
        {
            return Some(text[label.start..label.end].to_owned());
        }
    }
    None
}

/// The token ranges of the top-level arguments of a call.
fn arguments(tokens: &[Token], match_of: &[Option<usize>], open: usize) -> Vec<(usize, usize)> {
    let Some(close) = match_of[open] else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut start = open + 1;
    let mut at = open + 1;
    while at < close {
        if matches!(tokens[at].kind, Kind::Punct('(' | '[' | '{'))
            && let Some(end) = match_of[at]
        {
            at = end + 1;
            continue;
        }
        if tokens[at].kind == Kind::Punct(',') {
            out.push((start, at));
            start = at + 1;
        }
        at += 1;
    }
    if start < close {
        out.push((start, close));
    }
    out
}

/// The string of a range of one token.
fn lone_string<'a>(text: &'a str, tokens: &[Token], range: (usize, usize)) -> Option<&'a str> {
    let (start, end) = range;
    if end != start + 1 || tokens[start].kind != Kind::String {
        return None;
    }
    Some(&text[tokens[start].start..tokens[start].end])
}

/// The word of a range of one token.
fn lone_word(text: &str, tokens: &[Token], range: (usize, usize)) -> Option<String> {
    let (start, end) = range;
    if end != start + 1 || tokens[start].kind != Kind::Word {
        return None;
    }
    Some(text[tokens[start].start..tokens[start].end].to_owned())
}

/// Whether a string is the visible name of a button rather than a key or an id.
fn looks_like_label(value: &str) -> bool {
    value.contains(' ')
        || value
            .chars()
            .next()
            .is_some_and(|first| first.is_uppercase())
}

/// Whether a string is `group/name` of the set.
fn is_icon(value: &str, groups: &HashSet<String>) -> bool {
    let Some((group, name)) = value.split_once('/') else {
        return false;
    };
    groups.contains(group)
        && !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// The start of the expression that holds the `.` at `index`.
fn expression_start(tokens: &[Token], index: usize) -> usize {
    let mut depth = 0usize;
    let mut at = index;
    while at > 0 {
        at -= 1;
        match tokens[at].kind {
            Kind::Punct(')') | Kind::Punct(']') | Kind::Punct('}') => depth += 1,
            Kind::Punct('(') | Kind::Punct('[') | Kind::Punct('{') => {
                if depth == 0 {
                    return at + 1;
                }
                depth -= 1;
            }
            Kind::Punct(';') | Kind::Punct(',') if depth == 0 => return at + 1,
            _ => {}
        }
    }
    0
}

/// The end of the expression that starts at `start`.
fn expression_end(tokens: &[Token], start: usize) -> usize {
    let mut depth = 0usize;
    let mut at = start;
    while at < tokens.len() {
        match tokens[at].kind {
            Kind::Punct('(') | Kind::Punct('[') | Kind::Punct('{') => depth += 1,
            Kind::Punct(')') | Kind::Punct(']') | Kind::Punct('}') => {
                if depth == 0 {
                    return at;
                }
                depth -= 1;
            }
            Kind::Punct(';') | Kind::Punct(',') if depth == 0 => return at,
            _ => {}
        }
        at += 1;
    }
    tokens.len()
}

/// The one-based line of a byte of the source.
fn line_of(text: &str, at: usize) -> usize {
    text[..at].bytes().filter(|byte| *byte == b'\n').count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups() -> HashSet<String> {
        ["general", "run", "nodes", "toolwindows"]
            .into_iter()
            .map(String::from)
            .collect()
    }

    fn problems_of(text: &str) -> Vec<String> {
        let groups = groups();
        let mut found = Vec::new();
        for bar in bars(text, &groups) {
            found.extend(super::problems("test.rs", &bar));
        }
        found
    }

    #[test]
    fn two_buttons_of_one_bar_with_one_icon_are_found() {
        let text = r#"
fn header(theme: &Theme) -> Div {
    div()
        .child(icon_button("first", "general/arrowLeft", "First Page", None, theme))
        .child(icon_button("previous", "general/arrowLeft", "Previous Page", None, theme))
}
"#;
        let found = problems_of(text);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("general/arrowLeft"), "{found:?}");
        assert!(found[0].contains("First Page"), "{found:?}");
        assert!(found[0].contains("Previous Page"), "{found:?}");
    }

    #[test]
    fn different_icons_of_one_bar_pass() {
        let text = r#"
fn header(theme: &Theme) -> Div {
    div()
        .child(icon_button("first", "general/firstPage", "First Page", None, theme))
        .child(icon_button("previous", "general/arrowLeft", "Previous Page", None, theme))
}
"#;
        assert!(problems_of(text).is_empty());
    }

    #[test]
    fn two_bars_may_share_an_icon() {
        let text = r#"
fn left(theme: &Theme) -> Div {
    div().child(icon_button("a", "general/refresh", "Refresh", None, theme))
}
fn right(theme: &Theme) -> Div {
    div().child(icon_button("b", "general/refresh", "Refresh", None, theme))
}
"#;
        assert!(problems_of(text).is_empty());
    }

    #[test]
    fn the_arms_of_a_match_are_not_one_bar() {
        let text = r#"
fn actions(selected: bool, theme: &Theme) -> Vec<Div> {
    if selected {
        vec![icon_button("a", "general/refresh", "Refresh", None, theme)]
    } else {
        vec![icon_button("b", "general/refresh", "Refresh", None, theme)]
    }
}
"#;
        assert!(problems_of(text).is_empty());
    }

    #[test]
    fn a_frame_and_a_menu_row_are_buttons_too() {
        let buttons = r#"
fn stripe(theme: &Theme) -> Div {
    div()
        .child(button_frame("dump", "Dump Threads", None, theme).child(icon("general/logs", theme)))
        .child(button_frame("memory", "Memory Snapshot", None, theme).child(icon("general/logs", theme)))
}
"#;
        let found = problems_of(buttons);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("general/logs"), "{found:?}");

        let menu = r#"
fn menu(panel: WeakEntity<Panel>) -> Vec<MenuEntry> {
    let mut entries = Vec::new();
    entries.push(
        MenuEntry::new("Commit...", move |_, cx| run(panel, cx)).icon("general/vcs"),
    );
    entries.push(
        MenuEntry::new("Push...", move |_, cx| run(panel, cx)).icon("general/vcs"),
    );
    entries
}
"#;
        let found = problems_of(menu);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("Commit..."), "{found:?}");
        assert!(found[0].contains("Push..."), "{found:?}");
    }

    #[test]
    fn a_hand_built_icon_button_is_a_button() {
        let text = r#"
fn strip(theme: &Theme) -> Div {
    div()
        .child(div().id("one").on_click(f).child(icon("general/add", theme)))
        .child(div().id("two").on_click(f).child(icon("general/add", theme)))
}
"#;
        let found = problems_of(text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("one"), "{found:?}");
        assert!(found[0].contains("two"), "{found:?}");
    }

    #[test]
    fn a_row_of_an_action_table_is_a_button() {
        let text = r#"
fn actions(theme: &Theme) -> Vec<(&'static str, &'static str, &'static str, bool)> {
    vec![
        ("run", "run/run", "Run", true),
        ("debug", "run/run", "Debug", true),
    ]
}
"#;
        let found = problems_of(text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("run/run"), "{found:?}");
        assert!(found[0].contains("Debug"), "{found:?}");
    }

    #[test]
    fn the_ui_crates_pass() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        run(&root).unwrap();
    }
}
