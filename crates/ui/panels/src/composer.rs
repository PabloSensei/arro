//! The message box of a chat: text with `@` mentions of project files and of the editor
//! selection. The logic lives here without GPUI; the panel draws it.

use std::path::{Path, PathBuf};

use agent_core::PromptPart;

/// The mention of whatever the editor has selected when the message goes out.
pub const SELECTION: &str = "selection";
const SHOWN: usize = 8;
/// How many sent messages the history of the box keeps.
const HISTORY_LIMIT: usize = 50;

/// What the editor had selected: its file, first and last line from 1, and the text.
pub type Selection = (PathBuf, (u32, u32), String);

#[derive(Default)]
pub struct Composer {
    pub text: String,
    /// The highlighted row of the mention list.
    pub chosen: usize,
    /// What Ask AI picked before the panel took the focus, for the next message.
    selection: Option<Selection>,
    /// Sent messages, newest first, without the ones around them.
    history: Vec<String>,
    /// The shown entry of `history`; `None` while the user edits a fresh draft.
    history_index: Option<usize>,
    /// The draft the user had before Up entered the history.
    draft: String,
}

fn relative(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.to_string_lossy().replace('\\', "/")
}

impl Composer {
    /// Editing the text leaves the history view: what is shown becomes the draft.
    fn leave_history(&mut self) {
        self.history_index = None;
        self.draft.clear();
    }

    pub fn insert(&mut self, text: &str) {
        self.leave_history();
        self.text.push_str(text);
        self.chosen = 0;
    }

    /// Replaces the draft with a prepared request, as the editor AI actions do.
    pub fn prefill(&mut self, text: &str) {
        self.leave_history();
        self.text.clear();
        self.text.push_str(text);
        self.chosen = 0;
    }

    pub fn backspace(&mut self) {
        self.leave_history();
        self.text.pop();
        self.chosen = 0;
    }

    pub fn take(&mut self) -> String {
        self.chosen = 0;
        self.selection = None;
        self.leave_history();
        std::mem::take(&mut self.text)
    }

    /// Adds a sent message to the history, newest first, without repeats in a row.
    pub fn remember(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.history.first().is_some_and(|last| last == text) {
            return;
        }
        self.history.insert(0, text.to_string());
        self.history.truncate(HISTORY_LIMIT);
    }

    /// Shows the message before the shown one, or the newest one from a draft; false at
    /// the oldest message or without history.
    pub fn history_previous(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        match self.history_index {
            None => {
                self.draft = self.text.clone();
                self.history_index = Some(0);
            }
            Some(index) if index + 1 < self.history.len() => {
                self.history_index = Some(index + 1);
            }
            Some(_) => return false,
        }
        let index = self.history_index.unwrap_or(0);
        self.text = self.history[index].clone();
        self.chosen = 0;
        true
    }

    /// Shows the message after the shown one; past the newest one the saved draft comes
    /// back. False without a shown history message.
    pub fn history_next(&mut self) -> bool {
        let Some(index) = self.history_index else {
            return false;
        };
        if index == 0 {
            self.history_index = None;
            self.text = std::mem::take(&mut self.draft);
        } else {
            self.history_index = Some(index - 1);
            self.text = self.history[index - 1].clone();
        }
        self.chosen = 0;
        true
    }

    /// Keeps the selection of Ask AI for the next message, so that moving the caret in
    /// the editor before sending does not change the snippet.
    pub fn keep_selection(&mut self, selection: Selection) {
        self.selection = Some(selection);
    }

    /// The selection kept for the next message, if any.
    pub fn kept_selection(&self) -> Option<Selection> {
        self.selection.clone()
    }

    /// Puts the mention of the selection in the box, once.
    pub fn mention_selection(&mut self) {
        self.leave_history();
        if self
            .text
            .split_whitespace()
            .any(|word| word.strip_prefix('@') == Some(SELECTION))
        {
            return;
        }
        if !self.text.is_empty() && !self.text.ends_with(' ') {
            self.text.push(' ');
        }
        self.text.push('@');
        self.text.push_str(SELECTION);
        self.text.push(' ');
        self.chosen = 0;
    }

    /// The word being typed after `@`, if the caret is in one.
    pub fn mention_query(&self) -> Option<&str> {
        let start = self.text.rfind(char::is_whitespace).map_or(0, |at| at + 1);
        self.text[start..].strip_prefix('@')
    }

    /// Candidates for the mention being typed: the selection first, then matching files.
    pub fn candidates(&self, root: &Path, files: &[PathBuf]) -> Vec<String> {
        let Some(query) = self.mention_query() else {
            return Vec::new();
        };
        let query = query.to_lowercase();
        let mut found = Vec::new();
        if SELECTION.starts_with(&query) {
            found.push(SELECTION.to_string());
        }
        let names = files.iter().map(|file| relative(root, file));
        let matching = names.filter(|name| name.to_lowercase().contains(&query));
        found.extend(matching.take(SHOWN));
        found
    }

    pub fn move_choice(&mut self, delta: isize, count: usize) {
        if count == 0 {
            return;
        }
        let next = self.chosen as isize + delta;
        self.chosen = next.rem_euclid(count as isize) as usize;
    }

    /// Puts `choice` in place of the mention being typed.
    pub fn complete(&mut self, choice: &str) {
        self.leave_history();
        let start = self.text.rfind(char::is_whitespace).map_or(0, |at| at + 1);
        self.text.truncate(start);
        self.text.push('@');
        self.text.push_str(choice);
        self.text.push(' ');
        self.chosen = 0;
    }

    /// The message as prompt parts: the text as typed, then one part per mention.
    pub fn parts(text: &str, root: &Path, selection: Option<Selection>) -> Vec<PromptPart> {
        let mut parts = vec![PromptPart::Text(text.to_string())];
        let mut seen = Vec::new();
        for word in text.split_whitespace() {
            let Some(name) = word.strip_prefix('@') else {
                continue;
            };
            let name = name.trim_end_matches([',', '.', ';', ':', ')']);
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            if name == SELECTION {
                if let Some((path, lines, text)) = selection.clone() {
                    parts.push(PromptPart::Snippet { path, lines, text });
                }
                continue;
            }
            let file = root.join(name);
            if file.is_file() {
                parts.push(PromptPart::File(file));
            }
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mention_is_offered_and_completed() {
        let root = Path::new("C:/p");
        let files = [root.join("src/Main.txt"), root.join("pom.xml")];
        let mut composer = Composer::default();
        composer.insert("look at @ma");

        assert_eq!(composer.mention_query(), Some("ma"));
        assert_eq!(composer.candidates(root, &files), ["src/Main.txt"]);
        composer.complete("src/Main.txt");
        assert_eq!(composer.text, "look at @src/Main.txt ");
        assert_eq!(composer.mention_query(), None);

        composer.insert("@");
        assert_eq!(composer.candidates(root, &files)[0], SELECTION);
    }

    #[test]
    fn mentions_become_parts_and_unknown_ones_stay_text() {
        let root = std::env::temp_dir().join(format!("composer-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "x").unwrap();
        let selection = (root.join("b.txt"), (2, 3), "picked".to_string());

        let parts = Composer::parts("see @a.txt, @selection and @nope", &root, Some(selection));

        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1], PromptPart::File(root.join("a.txt")));
        assert!(matches!(
            &parts[2],
            PromptPart::Snippet { lines: (2, 3), .. }
        ));
    }

    #[test]
    fn history_keeps_trimmed_messages_newest_first_without_repeats_up_to_fifty() {
        let mut composer = Composer::default();
        for text in ["", "   ", "\n"] {
            composer.remember(text);
        }
        assert!(!composer.history_previous(), "nothing was sent yet");

        composer.remember("  first  ");
        composer.remember("first");
        composer.remember("second\n");
        assert!(composer.history_previous());
        assert_eq!(composer.text, "second");
        assert!(composer.history_previous());
        assert_eq!(composer.text, "first");
        assert!(!composer.history_previous(), "the oldest stays in place");

        let mut composer = Composer::default();
        for index in 1..=60 {
            composer.remember(&format!("message {index}"));
        }
        assert!(composer.history_previous());
        assert_eq!(composer.text, "message 60");
        for _ in 0..49 {
            assert!(composer.history_previous());
        }
        assert_eq!(composer.text, "message 11");
        assert!(!composer.history_previous(), "older messages fall off");
    }

    #[test]
    fn history_arrows_go_from_the_draft_to_the_oldest_and_back() {
        let mut composer = Composer::default();
        composer.remember("first");
        composer.remember("second");
        composer.insert("multi\nline draft");

        assert!(composer.history_previous());
        assert_eq!(composer.text, "second");
        assert!(composer.history_previous());
        assert_eq!(composer.text, "first");
        assert!(!composer.history_previous());
        assert_eq!(composer.text, "first");

        assert!(composer.history_next());
        assert_eq!(composer.text, "second");
        assert!(composer.history_next());
        assert_eq!(composer.text, "multi\nline draft");
        assert!(!composer.history_next(), "the draft is not history");
        assert_eq!(composer.text, "multi\nline draft");

        composer.take();
        assert!(composer.history_previous());
        assert_eq!(composer.text, "second");
        assert!(composer.history_next());
        assert_eq!(composer.text, "", "the empty draft comes back");
    }

    #[test]
    fn editing_a_shown_history_message_starts_a_new_draft() {
        let mut composer = Composer::default();
        composer.remember("older");
        composer.remember("newer");
        composer.insert("draft");
        composer.history_previous();
        composer.insert("!");
        assert_eq!(composer.text, "newer!");
        assert!(
            !composer.history_next(),
            "the edited text is a draft, not a history entry"
        );

        composer.history_previous();
        assert_eq!(composer.text, "newer");
        assert!(composer.history_previous());
        composer.backspace();
        assert_eq!(composer.text, "olde");
        assert!(!composer.history_next());
        assert_eq!(composer.take(), "olde");

        assert!(composer.history_previous());
        assert_eq!(composer.text, "newer", "take keeps the history");
        assert!(composer.history_next());
        assert_eq!(composer.text, "", "take resets the view to a fresh draft");
        assert!(!composer.history_next());
    }
}
