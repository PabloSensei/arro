//! Saved ACP chats of a project: the versioned JSON file in the state folder, its
//! limits and the conversion to and from the transcript of the AI sessions panel.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use agent_core::{PermissionReply, ToolStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::project_state::project_key;
use crate::transcript::{Item, Transcript};

/// The schema of the saved file. A file of another version is ignored.
pub(crate) const SCHEMA_VERSION: u32 = 1;
/// The newest chats kept for one project.
pub(crate) const MAX_SESSIONS: usize = 20;
/// The bytes kept for one tool input or output.
pub(crate) const TOOL_TEXT_LIMIT: usize = 16 * 1024;
/// Marks the clip of a long tool text.
const TRUNCATED: &str = "\n… (truncated)";

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// The path of the saved chats of a project.
pub(crate) fn sessions_path(state_dir: &Path, root: &Path) -> PathBuf {
    state_dir
        .join("ai-sessions")
        .join(format!("{}.json", project_key(root)))
}

/// One chat as the file keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SavedSession {
    pub id: usize,
    pub kind_stem: String,
    pub kind_title: String,
    pub name: Option<String>,
    pub title: Option<String>,
    pub items: Vec<SavedItem>,
}

/// One item of a saved transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum SavedItem {
    User {
        text: String,
    },
    Agent {
        text: String,
    },
    Tool {
        id: String,
        title: String,
        input: String,
        status: SavedToolStatus,
        #[serde(default)]
        output: Option<String>,
    },
    Permission {
        id: String,
        tool: String,
        description: String,
        #[serde(default)]
        answer: Option<SavedPermissionReply>,
    },
    Notice {
        text: String,
    },
    Error {
        text: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SavedToolStatus {
    Pending,
    Running,
    Done,
    Failed,
}

impl From<ToolStatus> for SavedToolStatus {
    fn from(status: ToolStatus) -> Self {
        match status {
            ToolStatus::Pending => Self::Pending,
            ToolStatus::Running => Self::Running,
            ToolStatus::Done => Self::Done,
            ToolStatus::Failed => Self::Failed,
        }
    }
}

impl From<SavedToolStatus> for ToolStatus {
    fn from(status: SavedToolStatus) -> Self {
        match status {
            SavedToolStatus::Pending => Self::Pending,
            SavedToolStatus::Running => Self::Running,
            SavedToolStatus::Done => Self::Done,
            SavedToolStatus::Failed => Self::Failed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SavedPermissionReply {
    AllowOnce,
    AllowAlways,
    Deny,
}

impl From<PermissionReply> for SavedPermissionReply {
    fn from(reply: PermissionReply) -> Self {
        match reply {
            PermissionReply::AllowOnce => Self::AllowOnce,
            PermissionReply::AllowAlways => Self::AllowAlways,
            PermissionReply::Deny => Self::Deny,
        }
    }
}

impl From<SavedPermissionReply> for PermissionReply {
    fn from(reply: SavedPermissionReply) -> Self {
        match reply {
            SavedPermissionReply::AllowOnce => Self::AllowOnce,
            SavedPermissionReply::AllowAlways => Self::AllowAlways,
            SavedPermissionReply::Deny => Self::Deny,
        }
    }
}

impl SavedItem {
    fn from_item(item: &Item) -> Self {
        match item {
            Item::User(text) => Self::User { text: text.clone() },
            Item::Agent(text) => Self::Agent { text: text.clone() },
            Item::Tool {
                id,
                title,
                input,
                status,
                output,
            } => Self::Tool {
                id: id.clone(),
                title: title.clone(),
                input: clip(input),
                status: (*status).into(),
                output: output.as_deref().map(clip),
            },
            Item::Permission {
                id,
                tool,
                description,
                answer,
            } => Self::Permission {
                id: id.clone(),
                tool: tool.clone(),
                description: description.clone(),
                answer: answer.map(Into::into),
            },
            Item::Notice(text) => Self::Notice { text: text.clone() },
            Item::Error(text) => Self::Error { text: text.clone() },
        }
    }

    fn into_item(self) -> Item {
        match self {
            Self::User { text } => Item::User(text),
            Self::Agent { text } => Item::Agent(text),
            Self::Tool {
                id,
                title,
                input,
                status,
                output,
            } => Item::Tool {
                id,
                title,
                input,
                status: status.into(),
                output,
            },
            Self::Permission {
                id,
                tool,
                description,
                answer,
            } => Item::Permission {
                id,
                tool,
                description,
                answer: answer.map(Into::into),
            },
            Self::Notice { text } => Item::Notice(text),
            Self::Error { text } => Item::Error(text),
        }
    }
}

/// Clips a long tool text to the saved limit without splitting a character.
fn clip(text: &str) -> String {
    if text.len() <= TOOL_TEXT_LIMIT {
        return text.to_string();
    }
    let mut end = TOOL_TEXT_LIMIT.saturating_sub(TRUNCATED.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{TRUNCATED}", &text[..end])
}

impl SavedSession {
    /// The saved form of a chat: the tool texts are clipped to the limit.
    pub(crate) fn from_transcript(
        id: usize,
        kind_stem: &str,
        kind_title: &str,
        name: Option<&str>,
        transcript: &Transcript,
    ) -> Self {
        Self {
            id,
            kind_stem: kind_stem.to_string(),
            kind_title: kind_title.to_string(),
            name: name.map(str::to_string),
            title: transcript.title.clone(),
            items: transcript.items.iter().map(SavedItem::from_item).collect(),
        }
    }

    /// The transcript of the saved chat: read-only, with no turn running.
    pub(crate) fn transcript(&self) -> Transcript {
        Transcript::restored(
            self.title.clone(),
            self.items
                .iter()
                .cloned()
                .map(SavedItem::into_item)
                .collect(),
        )
    }
}

/// Keeps the newest `MAX_SESSIONS` chats.
fn limited(sessions: &mut Vec<SavedSession>) {
    let extra = sessions.len().saturating_sub(MAX_SESSIONS);
    if extra > 0 {
        sessions.drain(..extra);
    }
}

/// The JSON of a saved file. An empty list is never written as a file.
pub(crate) fn encode(sessions: &[SavedSession]) -> String {
    let saved = sessions
        .iter()
        .skip(sessions.len().saturating_sub(MAX_SESSIONS))
        .collect::<Vec<_>>();
    #[derive(Serialize)]
    struct Borrowed<'a> {
        version: u32,
        sessions: Vec<&'a SavedSession>,
    }
    let file = Borrowed {
        version: SCHEMA_VERSION,
        sessions: saved,
    };
    serde_json::to_string(&file).unwrap_or_default()
}

/// Reads a saved file, tolerating unknown fields, unknown items and a file of another
/// version. Broken JSON gives no chats, never a panic.
pub(crate) fn decode(text: &str) -> Vec<SavedSession> {
    let Ok(root) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(version) = root.get("version").and_then(Value::as_u64) else {
        return Vec::new();
    };
    if version != u64::from(SCHEMA_VERSION) {
        return Vec::new();
    }
    let Some(sessions) = root.get("sessions").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut saved = sessions.iter().filter_map(decode_session).collect();
    limited(&mut saved);
    saved
}

fn decode_session(value: &Value) -> Option<SavedSession> {
    let object = value.as_object()?;
    let kind_stem = match object.get("kind_stem") {
        Some(Value::String(stem)) if !stem.is_empty() => stem.clone(),
        _ => return None,
    };
    let kind_title = object
        .get("kind_title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string);
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = object
        .get("id")
        .and_then(Value::as_u64)
        .and_then(|id| usize::try_from(id).ok())
        .unwrap_or(0);
    let items = object
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value::<SavedItem>(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    Some(SavedSession {
        id,
        kind_stem,
        kind_title,
        name,
        title,
        items,
    })
}

/// The file of the chats of one project in the state folder. Writes run off the UI
/// thread through [`SessionStore::request`], so an older snapshot never replaces a newer
/// one and a failed write leaves the previous file whole.
#[derive(Clone)]
pub(crate) struct SessionStore {
    path: PathBuf,
    state: Arc<Mutex<WriteState>>,
}

#[derive(Default)]
struct WriteState {
    next: u64,
    written: u64,
}

/// A snapshot waiting to be written.
pub(crate) struct SaveRequest {
    store: SessionStore,
    generation: u64,
    sessions: Vec<SavedSession>,
}

impl SessionStore {
    pub(crate) fn new(state_dir: &Path, root: &Path) -> Self {
        Self {
            path: sessions_path(state_dir, root),
            state: Arc::new(Mutex::new(WriteState::default())),
        }
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn load(&self) -> Vec<SavedSession> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => decode(&text),
            Err(_) => Vec::new(),
        }
    }

    pub(crate) fn request(&self, sessions: Vec<SavedSession>) -> SaveRequest {
        let mut state = self.lock();
        state.next += 1;
        SaveRequest {
            store: self.clone(),
            generation: state.next,
            sessions,
        }
    }

    fn lock(&self) -> MutexGuard<'_, WriteState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

impl SaveRequest {
    pub(crate) fn write(self) -> io::Result<()> {
        let mut state = self.store.lock();
        if self.generation <= state.written {
            return Ok(());
        }
        write_file(&self.store.path, &self.sessions)?;
        state.written = self.generation;
        Ok(())
    }
}

/// Writes the sessions atomically: a temporary file beside the target is renamed over it.
/// An empty list removes the file instead of creating one.
fn write_file(path: &Path, sessions: &[SavedSession]) -> io::Result<()> {
    if sessions.is_empty() {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = encode(sessions);
    let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("json.{}.{}.tmp", std::process::id(), serial));
    let written =
        std::fs::write(&temp, text.as_bytes()).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
mod tests {
    use agent_core::{PermissionReply, ToolStatus};

    use super::{
        MAX_SESSIONS, SavedItem, SavedSession, SessionStore, TOOL_TEXT_LIMIT, decode, encode,
        sessions_path,
    };
    use crate::transcript::{Item, Transcript};

    fn transcript() -> Transcript {
        Transcript::restored(
            Some("Find Main".to_string()),
            vec![
                Item::User("where is Main".to_string()),
                Item::Agent("looking it up".to_string()),
                Item::Tool {
                    id: "call-0".to_string(),
                    title: "find_symbol".to_string(),
                    input: "{\"query\":\"Main\"}".to_string(),
                    status: ToolStatus::Done,
                    output: Some("src/Main.txt:1".to_string()),
                },
                Item::Tool {
                    id: "call-1".to_string(),
                    title: "broken".to_string(),
                    input: String::new(),
                    status: ToolStatus::Failed,
                    output: None,
                },
                Item::Permission {
                    id: "perm-0".to_string(),
                    tool: "Edit".to_string(),
                    description: "edit src/Main.txt".to_string(),
                    answer: Some(PermissionReply::Deny),
                },
                Item::Permission {
                    id: "perm-1".to_string(),
                    tool: "Run".to_string(),
                    description: "run tests".to_string(),
                    answer: None,
                },
                Item::Notice("The agent has exited".to_string()),
                Item::Error("something failed".to_string()),
            ],
        )
    }

    fn session(id: usize, text: &str) -> SavedSession {
        SavedSession::from_transcript(
            id,
            "acp-codex",
            "Codex (ACP)",
            None,
            &Transcript::restored(None, vec![Item::User(text.to_string())]),
        )
    }

    #[test]
    fn a_transcript_round_trips_through_the_saved_json() {
        let source = transcript();
        let saved = SavedSession::from_transcript(
            3,
            "acp-claude",
            "Claude Agent (ACP)",
            Some("Review"),
            &source,
        );
        let text = encode(std::slice::from_ref(&saved));
        let loaded = decode(&text);

        assert_eq!(loaded, [saved]);
        let restored = loaded[0].transcript();
        assert_eq!(restored.items, source.items);
        assert_eq!(restored.title, source.title);
        assert!(!restored.running);
    }

    #[test]
    fn unknown_fields_and_unknown_items_are_ignored() {
        let text = r#"{
            "version": 1,
            "new_field": true,
            "sessions": [
                {
                    "id": 2,
                    "kind_stem": "acp-codex",
                    "kind_title": "Codex (ACP)",
                    "future": 1,
                    "items": [
                        {"type": "user", "text": "hi", "extra": 1},
                        {"type": "future_item", "text": "skip me"},
                        {"type": "agent", "missing_text": true},
                        {"type": "notice", "text": "still here"}
                    ]
                }
            ]
        }"#;
        let loaded = decode(text);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, 2);
        assert_eq!(
            loaded[0].items,
            [
                SavedItem::User {
                    text: "hi".to_string()
                },
                SavedItem::Notice {
                    text: "still here".to_string()
                }
            ]
        );
    }

    #[test]
    fn broken_json_and_other_versions_are_ignored() {
        assert!(decode("not json").is_empty());
        assert!(decode("{}").is_empty());
        assert!(decode(r#"{"version": 1}"#).is_empty());
        assert!(decode(r#"{"version": 99, "sessions": []}"#).is_empty());
        let other = r#"{"version": 2, "sessions": [
            {"kind_stem": "acp-codex", "items": []}
        ]}"#;
        assert!(decode(other).is_empty());
    }

    #[test]
    fn only_the_last_twenty_sessions_are_kept() {
        let sessions: Vec<SavedSession> = (0..25).map(|id| session(id, "msg")).collect();
        let loaded = decode(&encode(&sessions));

        assert_eq!(loaded.len(), MAX_SESSIONS);
        assert_eq!(loaded.first().map(|session| session.id), Some(5));
        assert_eq!(loaded.last().map(|session| session.id), Some(24));
    }

    #[test]
    fn long_tool_texts_are_clipped_to_the_limit() {
        let long = "x".repeat(TOOL_TEXT_LIMIT * 3);
        let source = Transcript::restored(
            None,
            vec![Item::Tool {
                id: "call".to_string(),
                title: "write_file".to_string(),
                input: long.clone(),
                status: ToolStatus::Running,
                output: Some(long),
            }],
        );
        let saved = SavedSession::from_transcript(1, "acp-codex", "Codex (ACP)", None, &source);
        let SavedItem::Tool { input, output, .. } = &saved.items[0] else {
            panic!("the saved item is a tool");
        };
        assert!(input.len() <= TOOL_TEXT_LIMIT, "{}", input.len());
        assert!(input.ends_with("(truncated)"), "{input:?}");
        let output = output.as_ref().expect("the output stays");
        assert!(output.len() <= TOOL_TEXT_LIMIT, "{}", output.len());
        assert!(output.ends_with("(truncated)"), "{output:?}");
    }

    #[test]
    fn an_empty_list_removes_the_file_and_does_not_create_one() {
        let folder = test_support::TempDir::new("ai-sessions-empty");
        let root = folder.join("project");
        let state = folder.join("state");
        let store = SessionStore::new(&state, &root);
        assert!(!store.path().exists());

        store.request(Vec::new()).write().expect("nothing to write");
        assert!(!store.path().exists());
        assert_eq!(store.path(), sessions_path(&state, &root));

        store
            .request(vec![session(1, "hello")])
            .write()
            .expect("the chat is written");
        assert!(store.path().is_file());
        assert_eq!(store.load().len(), 1);

        store
            .request(Vec::new())
            .write()
            .expect("the last chat is removed");
        assert!(!store.path().exists());
        assert!(store.load().is_empty());
    }

    #[test]
    fn a_failed_write_leaves_the_previous_file() {
        let folder = test_support::TempDir::new("ai-sessions-failed");
        let path = folder.join("project.json");
        // A directory in place of the file makes the rename fail after the temporary
        // file is written; the directory itself stays.
        std::fs::create_dir_all(&path).unwrap();
        let result = super::write_file(&path, &[session(1, "hello")]);
        assert!(result.is_err());
        assert!(path.is_dir());
        let leftovers: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
