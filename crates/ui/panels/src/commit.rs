//! The Commit tool window: the changed files with check boxes, the message, Commit and
//! Commit and Push. A double click on a file shows its diff.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use editor_view::EditorView;
use lang_api::Severity;
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use vcs::{CommitOptions, CommitRequest, FileStatus, Hunk, PartialFile, Stash};
use workspace::{COMMIT_TOOL, FileIcons, Settings, Workspace};

use crate::change_tree::{self, FOLDER_ICON, MODULE_ICON, NodeKind, TreeNode};
use crate::changelists::{Changelists, Grouping};
use crate::diff_view::{DiffColours, DiffView, read_diff_colours};
use crate::git::{CommitOutcome, GitState, Kind, relative_of, short_commit};
use crate::inspect::ActiveInspect;
use crate::project_state::project_key;
use crate::prompt::{Prompt, TextField};
use crate::shelf::{Shelf, ShelfRow, ShelfStore, UnshelveDialog, created_label, shelf_rows};
use crate::stash::{StashRow, stash_rows};

const GROUP: &str = "left-panel";
const ROW_MARGIN: f32 = SPACE_L;
const MESSAGE_HEIGHT: f32 = 84.;
/// The height of one line of the message, which is the height of its caret too.
const MESSAGE_LINE_HEIGHT: f32 = 18.;
const CONTEXT: &str = "CommitPanel";

actions!(
    commit_panel,
    [
        RevertSelected,
        ToggleAmend,
        MessageHistory,
        MoveToChangelist,
        SetActiveChangelist,
        Rename,
        GroupByDirectory,
        GroupByModule,
        ShowCommitOptions,
        Shelve,
        Unshelve,
        ShowDiff,
        AddToVcs
    ]
);

macro_rules! commit_keys {
    ($(($keys:literal, $action:ident, $idea:expr, $mac:expr)),* $(,)?) => {
        /// Ctrl+Alt+Z, Alt+M, Ctrl+M and the keys of the change lists and the shelves.
        fn bind_keys(cx: &mut App) {
            bind_keys_for(cx, keymap::platform());
        }

        /// Binds the keys of one platform, so that a test reads the macOS table on every
        /// runner.
        fn bind_keys_for(cx: &mut App, platform: keymap::Platform) {
            $(
                let row = workspace::KeyRow {
                    keys: $keys,
                    mac: $mac,
                    action: concat!("commit_panel::", stringify!($action)),
                    context: Some(CONTEXT),
                    idea: $idea,
                };
                for key in row.keys_for(platform) {
                    cx.bind_keys([KeyBinding::new(key, $action, Some(CONTEXT))]);
                }
            )*
        }

        #[cfg(test)]
        pub(crate) const KEYS: &[workspace::KeyRow] = &[
            $(workspace::KeyRow {
                keys: $keys,
                mac: $mac,
                action: concat!("commit_panel::", stringify!($action)),
                context: Some(CONTEXT),
                idea: $idea,
            }),*
        ];
    };
}

commit_keys![
    (
        "ctrl-alt-z",
        RevertSelected,
        Some("ChangesView.Revert"),
        None
    ),
    (
        "alt-m",
        ToggleAmend,
        Some("Vcs.ToggleAmendCommitMode"),
        None
    ),
    (
        "ctrl-m",
        MessageHistory,
        Some("Vcs.ShowMessageHistory"),
        None
    ),
    (
        "alt-shift-m",
        MoveToChangelist,
        Some("ChangesView.Move"),
        None
    ),
    (
        "ctrl-space",
        SetActiveChangelist,
        Some("ChangesView.SetDefault"),
        None
    ),
    ("f2", Rename, Some("ChangesView.Rename"), None),
    ("shift-f6", Rename, Some("ChangesView.Rename"), None),
    (
        "ctrl-alt-p",
        GroupByDirectory,
        Some("ChangesView.GroupBy.Directory"),
        None
    ),
    (
        "ctrl-alt-m",
        GroupByModule,
        Some("ChangesView.GroupBy.Module"),
        None
    ),
    (
        "ctrl-o",
        ShowCommitOptions,
        Some("ChangesView.ShowCommitOptions"),
        None
    ),
    (
        "ctrl-shift-u",
        Unshelve,
        Some("ShelveChanges.UnshelveWithDialog"),
        None
    ),
    ("ctrl-d", ShowDiff, Some("Diff.ShowDiff"), None),
    ("ctrl-alt-a", AddToVcs, None, Some("cmd-alt-a")),
];

/// F2 and Shift+F6 rename the selected shelf on the Shelf tab: the same keys and action.
#[cfg(test)]
pub(crate) const SHELF_RENAME: &[workspace::KeyRow] = &[workspace::KeyRow {
    keys: "f2",
    mac: None,
    action: "commit_panel::Rename",
    context: Some(CONTEXT),
    idea: Some("ShelvedChanges.Rename"),
}];

/// Which tab of the Commit tool window is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Commit,
    Shelf,
    Stash,
}

/// An open editor that may hold text the file on disk does not have yet.
struct OpenFile {
    /// The path the editor writes.
    path: PathBuf,
    /// The path as git names it in the status.
    relative: String,
    dirty: bool,
}

/// Why the Commit button did not run git. The message in the field stays as the user left it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CommitProblem {
    NoMessage,
    NoFiles,
    /// Amend without a ticked file and with the message the last commit has: nothing would
    /// change.
    NothingToAmend,
    Save(String),
}

impl CommitProblem {
    fn text(&self) -> &str {
        match self {
            Self::NoMessage => "Write a commit message first",
            Self::NoFiles => "Tick at least one file",
            Self::NothingToAmend => "Change the message or tick a file",
            Self::Save(message) => message,
        }
    }
}

/// Whether Amend changes the last commit: its message must be known and differ from the
/// message in the field. Without ticked files that is the only change an Amend makes.
fn amend_changes(message: &str, last_message: Option<&str>) -> bool {
    last_message.is_some_and(|last| last.trim() != message.trim())
}

/// The question before an Amend rewrites a commit the upstream already has. A protected
/// branch gets a warning: its history is shared, so a force push rewrites what others have.
pub(crate) fn force_push_question(branch: Option<&str>) -> String {
    let mut question =
        String::from("The amended commit was already pushed. Force push with lease?");
    if let Some(branch @ ("main" | "master")) = branch {
        question.push_str(&format!(
            " Warning: {branch} is a protected branch, and a force push \
             rewrites the history others may have."
        ));
    }
    question
}

/// Builds the request for git from the message and the ticked files, writing the open
/// editors of those files first. One failed save stops the commit: nothing may go to git
/// while the user sees text the disk does not have.
#[cfg(test)]
fn prepare_commit(
    message: &str,
    paths: &[String],
    open: Vec<OpenFile>,
    save: impl FnMut(&Path) -> Result<(), String>,
) -> Result<CommitRequest, CommitProblem> {
    prepare_commit_with(message, paths, open, false, None, save)
}

/// Like [`prepare_commit`], with `amend` saying whether the last commit is rewritten and
/// `last_message` the message it has. An Amend without ticked files only rewrites the
/// message, so it needs one that differs from `last_message`.
fn prepare_commit_with(
    message: &str,
    paths: &[String],
    open: Vec<OpenFile>,
    amend: bool,
    last_message: Option<&str>,
    mut save: impl FnMut(&Path) -> Result<(), String>,
) -> Result<CommitRequest, CommitProblem> {
    let message = message.trim();
    if message.is_empty() {
        return Err(CommitProblem::NoMessage);
    }
    if paths.is_empty() {
        if !amend {
            return Err(CommitProblem::NoFiles);
        }
        if !amend_changes(message, last_message) {
            return Err(CommitProblem::NothingToAmend);
        }
    }
    for file in open {
        if !file.dirty || !paths.contains(&file.relative) {
            continue;
        }
        save(&file.path).map_err(CommitProblem::Save)?;
    }
    Ok(CommitRequest {
        message: message.to_string(),
        paths: paths.to_vec(),
        amend,
    })
}

/// The diff of the shelf file on screen, read in the background.
#[derive(Clone)]
struct ShelfPreview {
    base: String,
    current: String,
    hunks: Vec<vcs::Hunk>,
    /// The syntax colours of both texts, read in the background after the diff.
    colours: DiffColours,
}

/// The preview of the Shelf tab or the one of the Stash tab.
#[derive(Clone, Copy)]
enum PreviewOf {
    Shelf,
    Stash,
}

/// The text and the colour of each piece of the lines of a preview, as the preview paints them.
#[cfg(test)]
fn preview_runs(preview: Option<&ShelfPreview>, cx: &App) -> Vec<(String, Hsla)> {
    let Some(preview) = preview else {
        return Vec::new();
    };
    let theme = *cx.global::<Theme>();
    preview
        .hunks
        .iter()
        .flat_map(|hunk| {
            crate::diff_view::hunk_runs(
                &preview.base,
                &preview.current,
                &preview.colours,
                hunk,
                &theme,
            )
        })
        .collect()
}

/// How the ticks under a row add up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tick {
    On,
    Off,
    /// Some of the files are on, or a file has some of its hunks left out.
    Partial,
}

/// A row of the tree of the Commit window and the state of the changes it belongs to.
struct Row {
    node: TreeNode,
    /// `changes` or `unversioned`; empty for a repository heading.
    bucket: &'static str,
}

/// The path and the index of each of the files at `indices`, as the tree builder takes them.
fn entries_of<'a>(files: &'a [FileStatus], indices: &[usize]) -> Vec<(&'a str, usize)> {
    indices
        .iter()
        .map(|&index| (files[index].path.as_str(), index))
        .collect()
}

/// The debug selectors of a row: the row, its tick and the mark of a partial tick. A file keeps
/// the selectors the tests of the window know.
fn selectors_of(node: &TreeNode, bucket: &str) -> (String, String, String) {
    let subject = match node.kind {
        NodeKind::File => {
            let index = node.file.unwrap_or_default();
            return (
                format!("commit-row-{index}"),
                format!("commit-check-{index}"),
                format!("commit-partial-{index}"),
            );
        }
        NodeKind::Root => node.path.clone(),
        NodeKind::Group => bucket.to_owned(),
        NodeKind::Module => format!("{bucket}-{}", node.label),
        NodeKind::Folder => format!("{bucket}-{}", node.path),
    };
    let word = match node.kind {
        NodeKind::Root => "root",
        NodeKind::Group => "group",
        NodeKind::Module => "module",
        NodeKind::Folder | NodeKind::File => "folder",
    };
    (
        format!("commit-{word}-{subject}"),
        format!("commit-{word}-check-{subject}"),
        format!("commit-{word}-partial-{subject}"),
    )
}

/// A button of the tree toolbar: the icon of the shared set in a frame named by the button. The
/// icon sits in a box of its own with the selector `{id}-icon`, so a test finds this icon inside
/// this button, not the same icon that another tool window draws elsewhere.
fn tree_button(
    id: &'static str,
    icon_name: &'static str,
    label: &'static str,
    shortcut: Option<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame(id, label, shortcut, theme)
        .debug_selector(move || id.to_owned())
        .child(
            div()
                .debug_selector(move || format!("{id}-icon"))
                .child(icon(icon_name, theme)),
        )
}

/// The box of a tick: a mark when it is on, a bar when it is partial. The bar carries the
/// selector `partial`.
fn tick_box(tick: Tick, partial: String, theme: &Theme) -> Div {
    let on = tick != Tick::Off;
    div()
        .flex_none()
        .size(px(14.))
        .mr(px(SPACE_M))
        .rounded(px(3.))
        .border_1()
        .border_color(if on {
            theme.accent
        } else {
            ui_kit::checkbox_border(theme)
        })
        .when(on, |this| this.bg(theme.accent))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .when(tick == Tick::On, |this| {
                    this.child(icon_sized("general/check", 10., theme))
                })
                .when(tick == Tick::Partial, |this| {
                    this.child(
                        div()
                            .debug_selector(move || partial.clone())
                            .w(px(8.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(theme.over_accent),
                    )
                }),
        )
}

/// A commit waiting for the answer about the problems of the analysis.
struct PendingCommit {
    request: CommitRequest,
    push: bool,
    options: CommitOptions,
    /// The files whose hunks were picked one by one.
    partial: Vec<PartialFile>,
}

/// What the Commit window and the Local Changes tab of the Git window share: the message
/// typed so far, the ticks of the files, Amend, the commit options and the change lists.
/// The Commit window and the tab are two views of this one draft, so a message or a tick
/// made in one of them is what the other shows, and the lists are saved from here alone.
pub struct CommitDraft {
    message: TextField,
    /// Files the user took the tick off. A tracked file starts ticked.
    unchecked: HashSet<String>,
    /// Files Git does not track yet that the user ticked. An untracked file starts
    /// without a tick, and joining the index makes it an ordinary change.
    checked_untracked: HashSet<String>,
    /// Alt+M: the next commit rewrites the last one.
    amend: bool,
    /// The whole message of the last commit, which Amend rewrites. Known once Amend is on.
    last_message: Option<String>,
    /// The text of the field when Amend was ticked. Amend puts the message of the last
    /// commit in its place, and an untick brings this text back unless the user changed it.
    message_before_amend: Option<String>,
    /// The switches of the commit options popup.
    sign_off: bool,
    author: Option<String>,
    /// Run Inspect Code over the chosen files before the commit.
    analysis: bool,
    lists: Changelists,
    /// The store key of [`CommitDraft::lists`].
    lists_key: String,
    store: Option<std::sync::Arc<store::Store>>,
    /// The hunks the user took the tick off, by the path git knows them by. They stay
    /// out of the commit and in the working tree.
    excluded_hunks: HashMap<String, Vec<Hunk>>,
}

impl CommitDraft {
    /// The one draft of the project: its change lists come from the store, the rest
    /// starts empty.
    pub fn create(
        root: &Path,
        store: Option<std::sync::Arc<store::Store>>,
        cx: &mut App,
    ) -> Entity<Self> {
        let lists_key = format!("changelists:{}", project_key(root));
        let lists = Changelists::load(store.as_deref(), &lists_key);
        let analysis = cx
            .try_global::<Settings>()
            .is_some_and(|settings| settings.git_analyze_before_commit);
        cx.new(|_| Self {
            message: TextField::default(),
            unchecked: HashSet::new(),
            checked_untracked: HashSet::new(),
            amend: false,
            last_message: None,
            message_before_amend: None,
            sign_off: false,
            author: None,
            analysis,
            lists,
            lists_key,
            store,
            excluded_hunks: HashMap::new(),
        })
    }

    fn save_lists(&self) {
        self.lists.save(self.store.as_deref(), &self.lists_key);
    }

    /// The hunks of `path` that stay out of the commit.
    pub fn excluded_hunks(&self, path: &str) -> &[Hunk] {
        self.excluded_hunks
            .get(path)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Whether one hunk of a file goes into the commit.
    pub fn hunk_checked(&self, path: &str, hunk: &Hunk) -> bool {
        !self.excluded_hunks(path).contains(hunk)
    }

    /// The tick of one hunk of the diff. Taking the last hunk off takes the tick off the
    /// file; a file with a tick again has every hunk.
    pub fn set_hunk_checked(&mut self, path: &str, hunk: &Hunk, checked: bool, total: usize) {
        let excluded = {
            let hunks = self.excluded_hunks.entry(path.to_string()).or_default();
            if checked {
                hunks.retain(|known| known != hunk);
            } else if !hunks.contains(hunk) {
                hunks.push(hunk.clone());
            }
            hunks.len()
        };
        if excluded == 0 {
            self.excluded_hunks.remove(path);
        }
        if total > 0 && excluded >= total {
            self.unchecked.insert(path.to_string());
        } else {
            self.unchecked.remove(path);
        }
    }
}

/// The paths of the files Git does not track yet. They start without a tick.
fn untracked_paths(status: &vcs::Status) -> HashSet<String> {
    status
        .files
        .iter()
        .filter(|file| Kind::of(file) == Kind::Untracked)
        .map(|file| file.path.clone())
        .collect()
}

/// The kind of a file of a stash, from the change git wrote for it.
fn kind_of_change(change: vcs::Change) -> Kind {
    match change {
        vcs::Change::Added => Kind::Added,
        vcs::Change::Deleted => Kind::Deleted,
        vcs::Change::Conflicted => Kind::Conflicted,
        _ => Kind::Modified,
    }
}

pub struct CommitPanel {
    git: Entity<GitState>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    /// The state both views share. The fields below are its last values, copied at every
    /// change so that drawing reads them without a borrow of the draft.
    draft: Entity<CommitDraft>,
    message: TextField,
    /// Files the user took the tick off. A tracked file starts ticked.
    unchecked: HashSet<String>,
    /// The paths Git does not track yet, copied with the status. They start without a tick.
    untracked: HashSet<String>,
    /// Untracked files the user ticked, copied from the draft.
    checked_untracked: HashSet<String>,
    /// The hunks taken off, by path, so that a file shows a partial tick.
    partial: HashMap<String, Vec<Hunk>>,
    selected: Option<usize>,
    /// The key of the heading or the folder that is selected, when no file is.
    selected_node: Option<String>,
    /// The keys of the headings and folders of the tree whose rows are closed.
    collapsed: HashSet<String>,
    scroll_files: ScrollHandle,
    scroll_shelves: ScrollHandle,
    scroll_shelf_diff: ScrollHandle,
    scroll_stashes: ScrollHandle,
    scroll_stash_diff: ScrollHandle,
    /// The keys go to the list of files rather than to the message field.
    files_focused: bool,
    /// Alt+M: the next commit rewrites the last one.
    amend: bool,
    /// The whole message of the last commit, copied from the draft.
    last_message: Option<String>,
    /// The switches of the commit options popup.
    sign_off: bool,
    author: Option<String>,
    /// Run Inspect Code over the chosen files before the commit.
    analysis: bool,
    tab: Tab,
    lists: Changelists,
    shelves: Vec<Shelf>,
    shelf_store: ShelfStore,
    shelf_selected: Option<usize>,
    shelf_file: Option<usize>,
    shelf_preview: Option<ShelfPreview>,
    /// The keys of the shelves and folders of the Shelf tree whose rows are closed.
    shelf_collapsed: HashSet<String>,
    /// Whether the files of the Shelf tree are grouped by their folders.
    shelf_grouped: bool,
    /// The serial of the shelf list read in the background, so a late one is dropped.
    shelves_serial: u64,
    /// The serial of the preview read in the background, so a late one is dropped.
    preview_serial: u64,
    /// The stashes of the repository, newest first.
    stashes: Vec<Stash>,
    /// The files of each stash with the kind of their change, in the order of [`Self::stashes`].
    stash_files: Vec<Vec<(String, Kind)>>,
    stash_selected: Option<usize>,
    stash_file: Option<usize>,
    stash_preview: Option<ShelfPreview>,
    /// The keys of the stashes and folders of the Stash tree whose rows are closed.
    stash_collapsed: HashSet<String>,
    /// The serial of the stash list read in the background, so a late one is dropped.
    stashes_serial: u64,
    /// The serial of the stash preview read in the background.
    stash_preview_serial: u64,
    /// The revision of the git state the stash list was read at, so an action reloads it.
    git_revision: u64,
    /// The commit whose analysis is running.
    analyzing: Option<PendingCommit>,
    analysis_observe: Option<Subscription>,
    /// The commit waiting for Review or Commit anyway.
    pending_commit: Option<PendingCommit>,
    /// The window of the panel, for the question after the analysis.
    window: AnyWindowHandle,
    row_bounds: Rc<std::cell::RefCell<HashMap<usize, Bounds<Pixels>>>>,
    root: PathBuf,
    /// The panel stands in a tab of another window, such as Local Changes of the Git
    /// window: its own header and tabs stay out of sight.
    embedded: bool,
    _git: Subscription,
    _draft: Subscription,
}

impl CommitPanel {
    pub fn create(
        git: Entity<GitState>,
        workspace: WeakEntity<Workspace>,
        root: PathBuf,
        state_dir: PathBuf,
        draft: Entity<CommitDraft>,
        window: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        bind_keys(cx);
        let shelf_store = ShelfStore::new(&state_dir, &root);
        let window = window.window_handle();
        let panel = cx.new(|cx| {
            let git_revision = git.read(cx).revision();
            let observe = cx.observe(&git, |this: &mut Self, git, cx| {
                let revision = git.read(cx).revision();
                let status = git.read(cx).status().clone();
                this.status_changed(&status, cx);
                if revision != this.git_revision {
                    this.git_revision = revision;
                    // Apply, Pop, Drop and Clear change only the stash list.
                    if this.tab == Tab::Stash {
                        this.reload_stashes(false, cx);
                    }
                }
                cx.notify();
            });
            let observe_draft = cx.observe(&draft, |this: &mut Self, _, cx| {
                this.pull(cx);
                cx.notify();
            });
            let shared = draft.read(cx);
            let message = shared.message.clone();
            let unchecked = shared.unchecked.clone();
            let checked_untracked = shared.checked_untracked.clone();
            let partial = shared.excluded_hunks.clone();
            let amend = shared.amend;
            let last_message = shared.last_message.clone();
            let sign_off = shared.sign_off;
            let author = shared.author.clone();
            let analysis = shared.analysis;
            let lists = shared.lists.clone();
            let untracked = untracked_paths(git.read(cx).status());
            Self {
                git,
                workspace,
                focus: cx.focus_handle(),
                draft,
                message,
                unchecked,
                untracked,
                checked_untracked,
                partial,
                selected: None,
                selected_node: None,
                collapsed: HashSet::new(),
                scroll_files: ScrollHandle::new(),
                scroll_shelves: ScrollHandle::new(),
                scroll_shelf_diff: ScrollHandle::new(),
                scroll_stashes: ScrollHandle::new(),
                scroll_stash_diff: ScrollHandle::new(),
                files_focused: false,
                amend,
                last_message,
                sign_off,
                author,
                analysis,
                tab: Tab::Commit,
                lists,
                shelves: Vec::new(),
                shelf_store,
                shelf_selected: None,
                shelf_file: None,
                shelf_preview: None,
                shelf_collapsed: HashSet::new(),
                shelf_grouped: false,
                shelves_serial: 0,
                preview_serial: 0,
                stashes: Vec::new(),
                stash_files: Vec::new(),
                stash_selected: None,
                stash_file: None,
                stash_preview: None,
                stash_collapsed: HashSet::new(),
                stashes_serial: 0,
                stash_preview_serial: 0,
                git_revision,
                analyzing: None,
                analysis_observe: None,
                pending_commit: None,
                window,
                row_bounds: Rc::new(std::cell::RefCell::new(HashMap::new())),
                root,
                embedded: false,
                _git: observe,
                _draft: observe_draft,
            }
        });
        // The shelves are listed in the background: a shelf holds its whole patch.
        panel.update(cx, |this, cx| this.reload_shelves(false, cx));
        panel
    }

    /// Makes the panel a tab of another window: the list, the message and the buttons
    /// stay, the header and the tabs of the Commit window go away.
    pub fn set_embedded(&mut self, embedded: bool) {
        self.embedded = embedded;
    }

    /// Runs a change of the draft both views show. This view reads the draft back at
    /// once; the other one reads it when the draft says it changed.
    fn change<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut CommitDraft) -> R) -> R {
        let result = self.draft.update(cx, |draft, cx| {
            let result = f(draft);
            cx.notify();
            result
        });
        self.pull(cx);
        result
    }

    /// Copies the draft into the fields this view draws.
    fn pull(&mut self, cx: &App) {
        let draft = self.draft.read(cx);
        self.message = draft.message.clone();
        self.unchecked = draft.unchecked.clone();
        self.checked_untracked = draft.checked_untracked.clone();
        self.partial = draft.excluded_hunks.clone();
        self.amend = draft.amend;
        self.last_message = draft.last_message.clone();
        self.sign_off = draft.sign_off;
        self.author = draft.author.clone();
        self.analysis = draft.analysis;
        self.lists = draft.lists.clone();
    }

    /// The message field was edited: both views get the text with the caret.
    fn flush_message(&mut self, cx: &mut Context<Self>) {
        let message = self.message.clone();
        self.change(cx, |draft| draft.message = message);
    }

    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn workspace(&self) -> WeakEntity<Workspace> {
        self.workspace.clone()
    }

    /// The message typed so far, for scripts.
    pub fn message(&self) -> &str {
        &self.message.text
    }

    /// Whether the file carries a tick. An untracked file starts without one and gets it
    /// only from the user; joining the index makes it an ordinary change.
    pub fn is_checked(&self, path: &str) -> bool {
        if self.untracked.contains(path) {
            self.checked_untracked.contains(path) && !self.unchecked.contains(path)
        } else {
            !self.unchecked.contains(path)
        }
    }

    /// Whether the next commit rewrites the last one, for scripts and tests.
    #[cfg(test)]
    pub fn amending(&self) -> bool {
        self.amend
    }

    #[cfg(test)]
    pub fn tab(&self) -> Tab {
        self.tab
    }

    #[cfg(test)]
    pub fn active_changelist(&self) -> &str {
        &self.lists.active
    }

    #[cfg(test)]
    pub fn changelist_names(&self) -> &[String] {
        self.lists.names()
    }

    #[cfg(test)]
    pub fn grouping(&self) -> Grouping {
        self.lists.grouping
    }

    #[cfg(test)]
    pub fn shelves(&self) -> &[Shelf] {
        &self.shelves
    }

    #[cfg(test)]
    pub fn stashes(&self) -> &[Stash] {
        &self.stashes
    }

    /// The files of the stash at `index`, with the kind of their change, for tests.
    #[cfg(test)]
    pub fn stash_files(&self, index: usize) -> &[(String, Kind)] {
        self.stash_files
            .get(index)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// How many hunks the preview of the stash file shows, for tests.
    #[cfg(test)]
    pub fn stash_preview_hunks(&self) -> usize {
        self.stash_preview
            .as_ref()
            .map_or(0, |preview| preview.hunks.len())
    }

    #[cfg(test)]
    pub fn signs_off(&self) -> bool {
        self.sign_off
    }

    /// Whether the commit runs Inspect Code first, for tests.
    #[cfg(test)]
    pub fn analysis_enabled(&self) -> bool {
        self.analysis
    }

    /// The headings of the roots the file list groups by, for tests.
    #[cfg(test)]
    pub fn root_headings(&self, cx: &App) -> Vec<String> {
        self.git
            .read(cx)
            .roots()
            .into_iter()
            .map(|(_, label)| label)
            .collect()
    }

    /// Whether the file belongs to a list other than the active one.
    #[cfg(test)]
    pub fn assigned_to_another_list(&self, path: &str) -> bool {
        self.lists.assigned.contains_key(path)
    }

    /// The heading of the file in the grouping of the window, for tests.
    #[cfg(test)]
    pub fn group_of_path(&self, path: &str, cx: &App) -> String {
        self.group_of(path, cx)
    }

    /// How many hunks the preview of the shelf file shows, for tests.
    #[cfg(test)]
    pub fn shelf_preview_hunks(&self) -> usize {
        self.shelf_preview
            .as_ref()
            .map_or(0, |preview| preview.hunks.len())
    }

    /// The text and the colour of each piece of the lines of the shelf preview, for tests.
    #[cfg(test)]
    pub fn shelf_preview_runs(&self, cx: &App) -> Vec<(String, Hsla)> {
        preview_runs(self.shelf_preview.as_ref(), cx)
    }

    /// The text and the colour of each piece of the lines of the stash preview, for tests.
    #[cfg(test)]
    pub fn stash_preview_runs(&self, cx: &App) -> Vec<(String, Hsla)> {
        preview_runs(self.stash_preview.as_ref(), cx)
    }

    pub fn set_message(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.change(cx, |draft| draft.message.text = text);
        cx.notify();
    }

    pub fn set_checked(&mut self, path: &str, checked: bool, cx: &mut Context<Self>) {
        let path = path.to_string();
        let untracked = self.untracked.contains(&path);
        self.change(cx, |draft| {
            if untracked {
                if checked {
                    draft.checked_untracked.insert(path.clone());
                    draft.unchecked.remove(&path);
                    draft.excluded_hunks.remove(&path);
                } else {
                    draft.checked_untracked.remove(&path);
                }
            } else if checked {
                draft.unchecked.remove(&path);
                draft.excluded_hunks.remove(&path);
            } else {
                draft.unchecked.insert(path);
            }
        });
        cx.notify();
    }

    /// Alt+M: the last commit is rewritten with its whole message, which the field takes when
    /// Amend is ticked. An untick brings back the text the field had, unless the user has
    /// changed the text Amend put there: that text is theirs.
    fn toggle_amend(&mut self, cx: &mut Context<Self>) {
        if self.amend {
            self.change(cx, |draft| {
                draft.amend = false;
                let filled = draft.last_message.as_deref() == Some(draft.message.text.as_str());
                let before = draft.message_before_amend.take();
                if let Some(before) = before.filter(|_| filled) {
                    draft.message = TextField::from_text(before);
                }
                draft.last_message = None;
            });
            cx.notify();
            return;
        }
        self.change(cx, |draft| {
            draft.amend = true;
            draft.message_before_amend = Some(draft.message.text.clone());
        });
        let Some(repo) = self.git.read(cx).repo() else {
            cx.notify();
            return;
        };
        let job = cx
            .background_executor()
            .spawn(async move { repo.last_commit_message().ok().flatten() });
        cx.spawn(async move |this, cx| {
            let message = job.await;
            this.update(cx, |this, cx| {
                if this.amend
                    && let Some(message) = message
                {
                    this.change(cx, |draft| {
                        draft.last_message = Some(message.clone());
                        draft.message = TextField::from_text(message);
                    });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Ctrl+M: the messages of the last commits as a popup.
    fn show_message_history(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(repo) = self.git.read(cx).repo() else {
            return;
        };
        let job = cx.background_executor().spawn(async move {
            repo.log(20, 0)
                .map(|commits| {
                    commits
                        .into_iter()
                        .map(|commit| commit.subject)
                        .filter(|subject| !subject.trim().is_empty())
                        .collect::<Vec<_>>()
                })
                .map_err(|error| error.to_string())
        });
        let me = cx.weak_entity();
        let workspace = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| match result {
                Ok(messages) if messages.is_empty() => {
                    this.git.update(cx, |git, cx| {
                        git.tell("Message History", "There are no earlier messages", cx)
                    });
                }
                Ok(messages) => {
                    let me = me.clone();
                    let entries = messages
                        .into_iter()
                        .map(|message| {
                            let me = me.clone();
                            let shown = message.clone();
                            MenuEntry::new(shown, move |_, cx| {
                                me.update(cx, |this, cx| {
                                    this.set_message(&message, cx);
                                })
                                .ok();
                            })
                            .icon("general/vcs")
                        })
                        .collect();
                    workspace
                        .update(cx, |workspace, cx| {
                            workspace.show_menu(position, entries, cx)
                        })
                        .ok();
                }
                Err(message) => this
                    .git
                    .update(cx, |git, cx| git.report("Message History", message, cx)),
            })
            .ok();
        })
        .detach();
    }

    /// Ctrl+Alt+Z: the selected file, or the ticked ones, go back to the last commit.
    fn revert_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        let question = if count == 1 {
            format!("Roll back {}?", paths[0])
        } else {
            format!("Roll back {count} files?")
        };
        let git = self.git.clone();
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::ask(
                    "Rollback",
                    &question,
                    move |cx| {
                        git.update(cx, |git, cx| git.revert_paths(paths.clone(), cx));
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    /// The ticks of the files the active list shows.
    fn checked_paths(&self, cx: &App) -> Vec<String> {
        let files = &self.git.read(cx).status().files;
        self.visible_files(cx)
            .into_iter()
            .filter_map(|index| files.get(index))
            .filter(|file| self.is_checked(&file.path))
            .map(|file| file.path.clone())
            .collect()
    }

    /// Whether Commit and Commit and Push run: a file is ticked, or Amend changes the
    /// message of the last commit.
    fn can_commit(&self, checked: &[String]) -> bool {
        !checked.is_empty()
            || (self.amend && amend_changes(&self.message.text, self.last_message.as_deref()))
    }

    /// The text beside the buttons: how many ticked files the commit takes and the branch,
    /// or what git is doing.
    fn summary(&self, cx: &App) -> String {
        let count = self.checked_paths(cx).len();
        let git = self.git.read(cx);
        let busy = git.busy();
        let branch = git.status().branch.clone();
        let summary = match (busy, branch) {
            (Some(what), _) => format!("{what}..."),
            // An Amend without files only changes the message.
            (None, _) if self.amend && count == 0 => "message only".to_string(),
            (None, Some(branch)) => format!("{count} changed on {branch}"),
            (None, None) => format!("{count} changed"),
        };
        if self.amend {
            format!("Amend · {summary}")
        } else {
            summary
        }
    }

    /// The text beside the buttons, for tests.
    #[cfg(test)]
    pub fn summary_text(&self, cx: &App) -> String {
        self.summary(cx)
    }

    /// The indices of the status the active change list shows, in the order of the status.
    fn visible_files(&self, cx: &App) -> Vec<usize> {
        let git = self.git.read(cx);
        git.status()
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| self.lists.list_of(&file.path) == self.lists.active)
            .map(|(index, _)| index)
            .collect()
    }

    /// The files the list actions work on: the file under the cursor, or every ticked one.
    fn target_paths(&self, cx: &App) -> Vec<String> {
        if let Some(key) = &self.selected_node {
            let indices = self.node_files(key, cx);
            return self.paths_of(&indices, cx);
        }
        let visible = self.visible_files(cx);
        if let Some(selected) = self.selected
            && visible.contains(&selected)
            && let Some(file) = self.git.read(cx).status().files.get(selected)
        {
            return vec![file.path.clone()];
        }
        self.checked_paths(cx)
    }

    fn status_changed(&mut self, status: &vcs::Status, cx: &mut Context<Self>) {
        let paths: HashSet<String> = status.files.iter().map(|file| file.path.clone()).collect();
        let untracked = untracked_paths(status);
        self.untracked = untracked.clone();
        self.change(cx, |draft| {
            draft.excluded_hunks.retain(|path, _| paths.contains(path));
            draft
                .checked_untracked
                .retain(|path| untracked.contains(path));
            if draft.lists.retain_paths(&paths) {
                draft.save_lists();
            }
        });
        if self.selected.is_some() && !self.visible_files(cx).contains(&self.selected.unwrap_or(0))
        {
            self.selected = None;
        }
        if let Some(key) = self.selected_node.clone() {
            let shown = self
                .tree_rows(cx, &self.collapsed)
                .iter()
                .any(|row| row.node.key == key);
            if !shown {
                self.selected_node = None;
            }
        }
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.files_focused = false;
        self.selected = None;
        self.selected_node = None;
        if tab == Tab::Shelf {
            self.reload_shelves(true, cx);
        } else if tab == Tab::Stash {
            self.reload_stashes(true, cx);
        }
        cx.notify();
    }

    /// Lists the shelves on the background executor: a shelf holds its whole patch. The list
    /// replaces the shelves when it is read, and a list that a later one has overtaken is
    /// dropped. With `select_first`, the first shelf and its first file are selected when
    /// nothing is selected, and the preview follows.
    fn reload_shelves(&mut self, select_first: bool, cx: &mut Context<Self>) {
        self.shelves_serial += 1;
        let serial = self.shelves_serial;
        let store = self.shelf_store.clone();
        let task = cx.background_executor().spawn(async move { store.list() });
        cx.spawn(async move |this, cx| {
            let shelves = task.await;
            this.update(cx, |this, cx| {
                if serial != this.shelves_serial {
                    return;
                }
                this.shelves = shelves;
                if this
                    .shelf_selected
                    .is_some_and(|index| index >= this.shelves.len())
                {
                    this.shelf_selected = None;
                }
                this.shelf_file = None;
                this.shelf_preview = None;
                if select_first {
                    if this.shelf_selected.is_none() && !this.shelves.is_empty() {
                        this.shelf_selected = Some(0);
                        this.shelf_file = Some(0);
                    }
                    this.refresh_shelf_preview(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select_shelf(&mut self, index: usize, cx: &mut Context<Self>) {
        self.shelf_selected = Some(index);
        self.shelf_file = self
            .shelves
            .get(index)
            .and_then(|shelf| (!shelf.files.is_empty()).then_some(0));
        self.refresh_shelf_preview(cx);
        cx.notify();
    }

    /// Selects a file of a shelf and reads its diff. A file of another shelf selects that shelf.
    fn select_shelf_file(&mut self, shelf: usize, file: usize, cx: &mut Context<Self>) {
        self.shelf_selected = Some(shelf);
        self.shelf_file = Some(file);
        self.refresh_shelf_preview(cx);
        cx.notify();
    }

    /// Reads the diff of the selected shelf file in the background for the preview.
    fn refresh_shelf_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_serial += 1;
        let serial = self.preview_serial;
        let Some(shelf) = self.selected_shelf() else {
            self.shelf_preview = None;
            return;
        };
        let Some(file) = self
            .shelf_file
            .and_then(|index| shelf.files.get(index))
            .cloned()
        else {
            self.shelf_preview = None;
            return;
        };
        let Some(repo) = self.git.read(cx).repo() else {
            self.shelf_preview = None;
            return;
        };
        let absolute = self.root.join(&file);
        let path = absolute.clone();
        let patch = shelf.patch.clone();
        let job = cx.background_executor().spawn(async move {
            let relative = relative_of(repo.root(), &absolute);
            repo.shelf_diff(&patch, &relative).ok().flatten()
        });
        cx.spawn(async move |this, cx| {
            let diff = job.await;
            this.update(cx, |this, cx| {
                if serial != this.preview_serial {
                    return;
                }
                this.shelf_preview = diff.map(|diff| ShelfPreview {
                    base: diff.base,
                    current: diff.current,
                    hunks: diff.hunks,
                    colours: DiffColours::default(),
                });
                this.colour_preview(PreviewOf::Shelf, serial, &path, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Ctrl+D on a sheet file, or a double click: the diff of `HEAD` and the shelf.
    fn open_shelf_diff(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shelf) = self.selected_shelf() else {
            return;
        };
        let Some(file) = shelf.files.get(index).cloned() else {
            return;
        };
        let path = self.root.join(&file);
        DiffView::open_shelf(
            self.git.clone(),
            self.workspace.clone(),
            shelf.name.clone(),
            path,
            shelf.patch.clone(),
            window,
            cx,
        );
    }

    /// Lists the stashes and their files on the background executor: every stash holds a
    /// patch. The list replaces the stashes when it is read, and a list that a later one has
    /// overtaken is dropped. With `select_first`, the first stash and its first file are
    /// selected when nothing is selected, and the preview follows.
    fn reload_stashes(&mut self, select_first: bool, cx: &mut Context<Self>) {
        self.stashes_serial += 1;
        let serial = self.stashes_serial;
        let Some(repo) = self.git.read(cx).repo() else {
            self.stashes.clear();
            self.stash_files.clear();
            return;
        };
        let job = cx.background_executor().spawn(async move {
            let stashes = repo.stash_list()?;
            let mut files = Vec::with_capacity(stashes.len());
            for stash in &stashes {
                let changes = repo.stash_changes(stash.index).unwrap_or_default();
                files.push(
                    changes
                        .into_iter()
                        .map(|change| (change.path, kind_of_change(change.change)))
                        .collect::<Vec<_>>(),
                );
            }
            Ok::<_, std::io::Error>((stashes, files))
        });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            this.update(cx, |this, cx| {
                if serial != this.stashes_serial {
                    return;
                }
                let (stashes, files) = read.unwrap_or_default();
                this.stashes = stashes;
                this.stash_files = files;
                if this
                    .stash_selected
                    .is_some_and(|index| index >= this.stashes.len())
                {
                    this.stash_selected = None;
                    this.stash_file = None;
                    this.stash_preview = None;
                }
                if select_first {
                    if this.stash_selected.is_none() && !this.stashes.is_empty() {
                        this.stash_selected = Some(0);
                        this.stash_file = this
                            .stash_files
                            .first()
                            .and_then(|files| (!files.is_empty()).then_some(0));
                    }
                    this.refresh_stash_preview(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select_stash(&mut self, index: usize, cx: &mut Context<Self>) {
        self.stash_selected = Some(index);
        self.stash_file = self
            .stash_files
            .get(index)
            .and_then(|files| (!files.is_empty()).then_some(0));
        self.refresh_stash_preview(cx);
        cx.notify();
    }

    /// Selects a file of a stash and reads its diff. A file of another stash selects that stash.
    fn select_stash_file(&mut self, stash: usize, file: usize, cx: &mut Context<Self>) {
        self.stash_selected = Some(stash);
        self.stash_file = Some(file);
        self.refresh_stash_preview(cx);
        cx.notify();
    }

    /// Reads the diff of the selected stash file in the background for the preview.
    fn refresh_stash_preview(&mut self, cx: &mut Context<Self>) {
        self.stash_preview_serial += 1;
        let serial = self.stash_preview_serial;
        let (Some(stash_index), Some(file_index)) = (self.stash_selected, self.stash_file) else {
            self.stash_preview = None;
            return;
        };
        let Some(stash) = self.stashes.get(stash_index).cloned() else {
            self.stash_preview = None;
            return;
        };
        let Some(file) = self
            .stash_files
            .get(stash_index)
            .and_then(|files| files.get(file_index))
            .map(|(path, _)| path.clone())
        else {
            self.stash_preview = None;
            return;
        };
        let Some(repo) = self.git.read(cx).repo() else {
            self.stash_preview = None;
            return;
        };
        let path = self.root.join(&file);
        let job = cx.background_executor().spawn(async move {
            let Ok(mut blobs) = repo.blobs() else {
                return None;
            };
            repo.stash_file_diff(&mut blobs, stash.index, &file).ok()
        });
        cx.spawn(async move |this, cx| {
            let diff = job.await;
            this.update(cx, |this, cx| {
                if serial != this.stash_preview_serial {
                    return;
                }
                this.stash_preview = diff.map(|diff| ShelfPreview {
                    base: diff.base,
                    current: diff.current,
                    hunks: diff.hunks,
                    colours: DiffColours::default(),
                });
                this.colour_preview(PreviewOf::Stash, serial, &path, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads the syntax colours of both texts of the preview in the background, once for its
    /// file. They reach the preview when they are read, and only while the serial the preview was
    /// read with is still the current one: a file selected since keeps its own colours.
    fn colour_preview(&self, which: PreviewOf, serial: u64, path: &Path, cx: &mut Context<Self>) {
        let preview = match which {
            PreviewOf::Shelf => self.shelf_preview.as_ref(),
            PreviewOf::Stash => self.stash_preview.as_ref(),
        };
        let Some(preview) = preview.filter(|preview| !preview.hunks.is_empty()) else {
            return;
        };
        let Some(task) = read_diff_colours(path, &preview.base, &preview.current, cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let colours = task.await;
            this.update(cx, |this, cx| {
                let (current, slot) = match which {
                    PreviewOf::Shelf => (this.preview_serial, &mut this.shelf_preview),
                    PreviewOf::Stash => (this.stash_preview_serial, &mut this.stash_preview),
                };
                if let Some(preview) = slot.as_mut().filter(|_| current == serial) {
                    preview.colours = colours;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Apply or Pop of the selected stash: git puts its changes back, and a Pop drops the
    /// entry once they are applied.
    fn apply_selected_stash(&mut self, pop: bool, cx: &mut Context<Self>) {
        let Some(index) = self
            .stash_selected
            .or((self.stashes.len() == 1).then_some(0))
        else {
            self.git.update(cx, |git, cx| {
                git.report("Unstash", "Choose a stash first".to_string(), cx)
            });
            return;
        };
        self.git
            .update(cx, |git, cx| git.apply_stash(index, pop, cx));
    }

    fn ask_drop_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.stash_selected else {
            self.git.update(cx, |git, cx| {
                git.report("Drop Stash", "Choose a stash first".to_string(), cx)
            });
            return;
        };
        let me = cx.weak_entity();
        let question = format!("Drop stash@{{{index}}}?");
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::ask(
                    "Drop Stash",
                    &question,
                    move |cx| {
                        me.update(cx, |this, cx| {
                            this.git.update(cx, |git, cx| git.drop_stash(index, cx))
                        })
                        .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn ask_clear_stashes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stashes.is_empty() {
            return;
        }
        let me = cx.weak_entity();
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::ask(
                    "Clear Stashes",
                    "Drop every stash of the repository?",
                    move |cx| {
                        me.update(cx, |this, cx| {
                            this.git.update(cx, |git, cx| git.clear_stashes(cx))
                        })
                        .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn show_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == Tab::Shelf {
            if let Some(index) = self.shelf_file {
                self.open_shelf_diff(index, window, cx);
            }
            return;
        }
        if self.tab == Tab::Stash {
            return;
        }
        if let Some(index) = self.selected {
            self.open_diff(index, window, cx);
        }
    }

    fn add_changelist(&mut self, name: String, cx: &mut Context<Self>) {
        let added = self.change(cx, |draft| {
            let added = draft.lists.add_list(&name);
            if added {
                draft.save_lists();
                draft.unchecked.clear();
            }
            added
        });
        if added {
            self.selected = None;
            cx.notify();
        } else {
            let name = name.trim().to_string();
            self.git.update(cx, |git, cx| {
                git.report(
                    "Changelists",
                    format!("A list named {name} exists already or the name is empty"),
                    cx,
                )
            });
        }
    }

    fn ask_new_changelist(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::show(
                    "New Changelist",
                    "Changelist name",
                    move |name, cx| {
                        me.update(cx, |this, cx| this.add_changelist(name, cx)).ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn set_active_list(&mut self, name: String, cx: &mut Context<Self>) {
        let changed = self.change(cx, |draft| {
            let changed = draft.lists.set_active(&name);
            if changed {
                draft.save_lists();
                draft.unchecked.clear();
            }
            changed
        });
        if changed {
            self.selected = None;
            cx.notify();
        }
    }

    fn ask_rename_changelist(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == Tab::Shelf {
            self.ask_rename_shelf(window, cx);
            return;
        }
        let name = self.lists.active.clone();
        let me = cx.weak_entity();
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::show_with(
                    "Rename Changelist",
                    &name,
                    move |name, cx| {
                        me.update(cx, |this, cx| {
                            let renamed = this.change(cx, |draft| {
                                let renamed = draft.lists.rename_active(&name);
                                if renamed {
                                    draft.save_lists();
                                }
                                renamed
                            });
                            if renamed {
                                this.selected = None;
                                cx.notify();
                            }
                        })
                        .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn delete_changelist(&mut self, cx: &mut Context<Self>) {
        if self.tab == Tab::Shelf {
            return;
        }
        let deleted = self.change(cx, |draft| {
            let deleted = draft.lists.delete_active();
            if deleted {
                draft.save_lists();
                draft.unchecked.clear();
            }
            deleted
        });
        if deleted {
            self.selected = None;
            cx.notify();
        } else {
            self.git.update(cx, |git, cx| {
                git.report(
                    "Changelists",
                    "The last changelist cannot be deleted".to_string(),
                    cx,
                )
            });
        }
    }

    fn move_to_list(&mut self, list: String, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        if paths.is_empty() {
            self.git.update(cx, |git, cx| {
                git.report("Changelists", "Choose a file first".to_string(), cx)
            });
            return;
        }
        self.change(cx, |draft| {
            draft.lists.move_paths(&paths, &list);
            draft.save_lists();
        });
        self.selected = None;
        let count = paths.len();
        self.git.update(cx, |git, cx| {
            git.tell(
                "Changelists",
                format!("Moved {count} file(s) to {list}"),
                cx,
            )
        });
        cx.notify();
    }

    fn set_grouping(&mut self, grouping: Grouping, cx: &mut Context<Self>) {
        self.change(cx, |draft| {
            draft.lists.grouping = grouping;
            draft.save_lists();
        });
        cx.notify();
    }

    fn show_changelist_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let mut entries = Vec::new();
        for name in self.lists.names() {
            let me = me.clone();
            let list = name.clone();
            let label = if *name == self.lists.active {
                format!("{name}  (active)")
            } else {
                name.clone()
            };
            entries.push(
                MenuEntry::new(label, move |_, cx| {
                    let list = list.clone();
                    me.update(cx, |this, cx| this.set_active_list(list, cx))
                        .ok();
                })
                .icon("general/vcs"),
            );
        }
        entries.push(MenuEntry::separator());
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("New Changelist...", move |window, cx| {
                    me.update(cx, |this, cx| this.ask_new_changelist(window, cx))
                        .ok();
                })
                .icon("general/add"),
            );
        }
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Move to Another Changelist...", move |window, cx| {
                    let position = window.mouse_position();
                    me.update(cx, |this, cx| this.show_move_menu(position, cx))
                        .ok();
                })
                .icon("general/vcs"),
            );
        }
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Rename...", move |window, cx| {
                    me.update(cx, |this, cx| this.ask_rename_changelist(window, cx))
                        .ok();
                })
                .icon("general/vcs"),
            );
        }
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Delete", move |_, cx| {
                    me.update(cx, |this, cx| this.delete_changelist(cx)).ok();
                })
                .icon("general/delete"),
            );
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
    }

    fn show_move_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let mut entries = Vec::new();
        for name in self.lists.names() {
            if *name == self.lists.active {
                continue;
            }
            let me = me.clone();
            let list = name.clone();
            entries.push(
                MenuEntry::new(name.clone(), move |_, cx| {
                    let list = list.clone();
                    me.update(cx, |this, cx| this.move_to_list(list, cx)).ok();
                })
                .icon("general/vcs"),
            );
        }
        if entries.is_empty() {
            entries.push(MenuEntry::disabled("No other changelist"));
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
    }

    fn show_commit_options(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let amend = if self.amend { "✓ Amend" } else { "Amend" };
        let sign_off = if self.sign_off {
            "✓ Sign-off"
        } else {
            "Sign-off"
        };
        let author = self.author.as_ref().map_or_else(
            || "Author...".to_string(),
            |author| format!("Author: {author}"),
        );
        let mut entries = Vec::new();
        {
            let me = me.clone();
            entries.push(MenuEntry::new(amend, move |_, cx| {
                me.update(cx, |this, cx| this.toggle_amend(cx)).ok();
            }));
        }
        {
            let me = me.clone();
            entries.push(MenuEntry::new(sign_off, move |_, cx| {
                me.update(cx, |this, cx| {
                    this.change(cx, |draft| draft.sign_off = !draft.sign_off);
                    cx.notify();
                })
                .ok();
            }));
        }
        {
            let me = me.clone();
            entries.push(MenuEntry::new(author, move |window, cx| {
                me.update(cx, |this, cx| this.ask_author(window, cx)).ok();
            }));
        }
        let analysis = self
            .workspace
            .read_with(cx, |workspace, _| {
                workspace
                    .commands()
                    .get(keymap::workspace::INSPECT_CODE)
                    .is_some()
            })
            .unwrap_or(false);
        if analysis {
            let label = if self.analysis {
                "✓ Run code analysis"
            } else {
                "Run code analysis"
            };
            let me = me.clone();
            entries.push(MenuEntry::new(label, move |_, cx| {
                me.update(cx, |this, cx| {
                    this.change(cx, |draft| draft.analysis = !draft.analysis);
                    cx.notify();
                })
                .ok();
            }));
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
    }

    fn ask_author(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let current = self.author.clone().unwrap_or_default();
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::show_with(
                    "Commit Author",
                    &current,
                    move |author, cx| {
                        let author = author.trim().to_string();
                        me.update(cx, |this, cx| {
                            let author = (!author.is_empty()).then_some(author);
                            this.change(cx, |draft| draft.author = author);
                            cx.notify();
                        })
                        .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    /// Writes the open editors of the files, so that the patch holds what the user sees.
    fn save_paths(&self, paths: &[String], cx: &mut Context<Self>) -> Result<(), String> {
        for path in paths {
            let absolute = self.root.join(path);
            self.workspace
                .update(cx, |workspace, cx| workspace.save_editor_now(&absolute, cx))
                .unwrap_or_else(|_| Err("the window is gone".to_string()))?;
        }
        Ok(())
    }

    pub(crate) fn shelve(&mut self, cx: &mut Context<Self>) {
        let paths = self.checked_paths(cx);
        self.shelve_paths(paths, cx);
    }

    /// Shelves `paths`, which the button takes from the ticks and the context menu of a
    /// file from the selection.
    fn shelve_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            self.git.update(cx, |git, cx| {
                git.report("Shelve", "Tick at least one file".to_string(), cx)
            });
            return;
        }
        if let Err(message) = self.save_paths(&paths, cx) {
            self.git
                .update(cx, |git, cx| git.report("Shelve", message, cx));
            return;
        }
        let name = self.message.text.trim();
        let name = self
            .shelf_store
            .unique_name(if name.is_empty() { "Changes" } else { name });
        let store = self.shelf_store.clone();
        let files = paths.clone();
        let shown = name.clone();
        let changed: Vec<PathBuf> = paths.iter().map(|path| self.root.join(path)).collect();
        let me = cx.weak_entity();
        self.git.update(cx, |git, cx| {
            git.run(
                "Shelve",
                move |repo| {
                    let patch = repo.shelve(&paths)?;
                    // The shelf is on disk before the files go back to HEAD, so a failed
                    // write loses nothing.
                    store.create(&name, files, patch)?;
                    repo.reset_paths_to_head(&paths)?;
                    Ok(())
                },
                move |git, (), cx| {
                    git.reload_paths(&changed, cx);
                    me.update(cx, |this, cx| {
                        this.change(cx, |draft| {
                            draft.message.text.clear();
                            draft.unchecked.clear();
                        });
                        this.reload_shelves(false, cx);
                    })
                    .ok();
                    git.tell("Shelve", format!("Shelved to {shown}"), cx);
                },
                cx,
            )
        });
    }

    fn selected_shelf(&self) -> Option<Shelf> {
        let index = self
            .shelf_selected
            .or((self.shelves.len() == 1).then_some(0))?;
        self.shelves.get(index).cloned()
    }

    pub(crate) fn ask_unshelve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shelf) = self.selected_shelf() else {
            self.git.update(cx, |git, cx| {
                git.report("Unshelve", "Choose a shelf first".to_string(), cx)
            });
            return;
        };
        let me = cx.weak_entity();
        self.workspace
            .update(cx, |workspace, cx| {
                UnshelveDialog::show(
                    &shelf,
                    move |files, delete_after, cx| {
                        me.update(cx, |this, cx| this.apply_shelf(delete_after, files, cx))
                            .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn apply_shelf(&mut self, delete_after: bool, files: Vec<String>, cx: &mut Context<Self>) {
        let Some(shelf) = self.selected_shelf() else {
            return;
        };
        if files.is_empty() {
            return;
        }
        for file in &files {
            let absolute = self.root.join(file);
            if absolute.exists() {
                crate::history::snapshot_file(&absolute, local_history::Cause::BeforeReplace, cx);
            }
        }
        if let Err(message) = self.save_paths(&files, cx) {
            self.git
                .update(cx, |git, cx| git.report("Unshelve", message, cx));
            return;
        }
        let patch = shelf.patch.clone();
        let shown = shelf.name.clone();
        let id = shelf.id.clone();
        let store = self.shelf_store.clone();
        let count = files.len();
        let paths = files.clone();
        let applied = files.clone();
        let changed: Vec<PathBuf> = files.iter().map(|file| self.root.join(file)).collect();
        let me = cx.weak_entity();
        self.git.update(cx, |git, cx| {
            git.run(
                "Unshelve",
                move |repo| repo.apply_patch(&patch, Some(&paths)),
                move |git, (), cx| {
                    // The files that went back leave the shelf; the rest of the shelf stays
                    // and goes away with its last file.
                    let mut shelf_gone = false;
                    if delete_after {
                        match store.remove_applied(&id, &applied) {
                            Ok(gone) => shelf_gone = gone,
                            Err(error) => git.report(
                                "Unshelve",
                                format!("the shelf keeps its files: {error}"),
                                cx,
                            ),
                        }
                    }
                    git.reload_paths(&changed, cx);
                    me.update(cx, |this, cx| this.reload_shelves(false, cx))
                        .ok();
                    let text = match (delete_after, shelf_gone) {
                        (true, true) => {
                            format!("Unshelved {count} file(s) from {shown} and deleted it")
                        }
                        (true, false) => {
                            format!("Unshelved {count} file(s) from {shown}; the rest stays in it")
                        }
                        (false, _) => format!("Unshelved {count} file(s) from {shown}"),
                    };
                    git.tell("Unshelve", text, cx);
                },
                cx,
            )
        });
    }

    fn ask_rename_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shelf) = self.selected_shelf() else {
            return;
        };
        let id = shelf.id.clone();
        let name = shelf.name.clone();
        let current = name.clone();
        let store = self.shelf_store.clone();
        let me = cx.weak_entity();
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::show_with(
                    "Rename Shelf",
                    &name,
                    move |new_name, cx| {
                        if new_name.trim().is_empty() || new_name.trim() == current {
                            return;
                        }
                        let new_name = store.unique_name(&new_name);
                        if let Err(error) = store.rename(&id, &new_name) {
                            eprintln!("shelf is not renamed: {error}");
                        }
                        me.update(cx, |this, cx| this.reload_shelves(false, cx))
                            .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    fn delete_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shelf) = self.selected_shelf() else {
            return;
        };
        let id = shelf.id.clone();
        let store = self.shelf_store.clone();
        let me = cx.weak_entity();
        let question = format!("Delete shelf {}?", shelf.name);
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::ask(
                    "Delete Shelf",
                    &question,
                    move |cx| {
                        store.delete(&id);
                        me.update(cx, |this, cx| this.reload_shelves(false, cx))
                            .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }

    /// The open editors, with the path git knows them by and whether they have unsaved text.
    fn open_files(&self, cx: &App) -> Vec<OpenFile> {
        let Some(repo) = self.git.read(cx).repo() else {
            return Vec::new();
        };
        let open = self
            .workspace
            .read_with(cx, |workspace, _| workspace.open_editors())
            .unwrap_or_default();
        let root = repo.root();
        open.into_iter()
            .filter_map(|(path, view)| {
                let view = view.downcast::<EditorView>().ok()?;
                Some(OpenFile {
                    relative: relative_of(root, &path),
                    dirty: view.read(cx).is_dirty(),
                    path,
                })
            })
            .collect()
    }

    /// Commits the ticked files with the message, and sends them when `push` is set.
    pub fn commit(&mut self, push: bool, cx: &mut Context<Self>) {
        let paths = self.checked_paths(cx);
        self.warn_crlf(&paths, cx);
        let open = self.open_files(cx);
        let request = match prepare_commit_with(
            &self.message.text,
            &paths,
            open,
            self.amend,
            self.last_message.as_deref(),
            |path| {
                self.workspace
                    .update(cx, |workspace, cx| workspace.save_editor_now(path, cx))
                    .unwrap_or_else(|_| Err("the window is gone".to_string()))
            },
        ) {
            Ok(request) => request,
            Err(problem) => {
                let text = problem.text().to_string();
                self.git
                    .update(cx, |git, cx| git.report("Commit", text, cx));
                return;
            }
        };
        let options = CommitOptions {
            sign_off: self.sign_off,
            author: self.author.clone(),
        };
        let partial = self.partial_files(&request.paths, cx);
        if self.analysis && self.start_analysis(&request, push, partial.clone(), cx) {
            return;
        }
        self.commit_now(request, push, options, partial, false, cx);
    }

    /// The ticked files whose hunks the user picked one by one. A deleted file has no
    /// hunks to pick and goes into the commit whole.
    fn partial_files(&self, paths: &[String], cx: &App) -> Vec<PartialFile> {
        let git = self.git.read(cx);
        let files = &git.status().files;
        paths
            .iter()
            .filter_map(|path| {
                let excluded = self.partial.get(path)?;
                if excluded.is_empty() {
                    return None;
                }
                let file = files.iter().find(|file| &file.path == path)?;
                let deleted =
                    file.index == vcs::Change::Deleted || file.worktree == vcs::Change::Deleted;
                (!deleted).then(|| PartialFile {
                    path: path.clone(),
                    excluded: excluded.clone(),
                })
            })
            .collect()
    }

    /// Warns about CRLF line separators of the ticked files, as the settings ask. The
    /// commit goes on: the warning is the point.
    fn warn_crlf(&self, paths: &[String], cx: &mut Context<Self>) {
        let warn = cx
            .try_global::<Settings>()
            .is_none_or(|settings| settings.git_warn_crlf);
        if !warn {
            return;
        }
        // The files are read on the background executor; the commit does not wait for them.
        let root = self.root.clone();
        let paths = paths.to_vec();
        let task = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .filter(|path| {
                    std::fs::read(root.join(path))
                        .is_ok_and(|text| text.windows(2).any(|pair| pair == b"\r\n"))
                })
                .collect::<Vec<String>>()
        });
        let workspace = self.workspace.clone();
        cx.spawn(async move |_, cx| {
            let turned = task.await;
            let text = match turned.as_slice() {
                [] => return,
                [path] => format!("{path} has CRLF line separators. The commit goes on."),
                [_, ..] => format!(
                    "{} files have CRLF line separators. The commit goes on.",
                    turned.len()
                ),
            };
            workspace
                .update(cx, |workspace, cx| {
                    workspace.notify_warning("Commit", text, cx)
                })
                .ok();
        })
        .detach();
    }

    /// Sends the request to git. The message field stays as the user left it when git
    /// fails. `force` is the answer to the force push question of an Amend: with it the
    /// commit goes with a lease.
    fn commit_now(
        &mut self,
        request: CommitRequest,
        push: bool,
        options: CommitOptions,
        partial: Vec<PartialFile>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        // The answer to the force push question retries the commit on the same state, so the
        // label of the first try stands for both.
        if !force {
            let root = self
                .workspace
                .read_with(cx, |workspace, _| workspace.root().to_path_buf());
            if let Ok(root) = root {
                crate::history::put_label(&root, "Before commit".to_string(), cx);
            }
        }
        let me = cx.weak_entity();
        let amend = request.amend;
        let retry = (request.clone(), options.clone(), partial.clone());
        self.git.update(cx, |git, cx| {
            git.commit_roots(
                request,
                options,
                push,
                force,
                partial,
                move |git: &mut GitState, outcome, cx| {
                    if matches!(outcome, CommitOutcome::ForcePushNeeded) {
                        // Nothing was written. The question opens once this update of the Git
                        // state is over: the panel reads the Git state, and this update holds it.
                        let branch = git.status().branch.clone();
                        let (request, options, partial) = retry;
                        cx.defer(move |cx| {
                            me.update(cx, |this, cx| {
                                this.ask_force_push(branch, request, options, partial, cx)
                            })
                            .ok();
                        });
                        return;
                    }
                    let text = if amend && push {
                        "Amended the commit and pushed".to_string()
                    } else if amend {
                        "Amended the commit".to_string()
                    } else if push {
                        "Committed and pushed".to_string()
                    } else {
                        "Committed".to_string()
                    };
                    git.tell("Commit", text, cx);
                    me.update(cx, |this, cx| {
                        this.change(cx, |draft| {
                            draft.message.text.clear();
                            draft.amend = false;
                            draft.last_message = None;
                            draft.message_before_amend = None;
                            draft.excluded_hunks.clear();
                            draft.unchecked.clear();
                            draft.checked_untracked.clear();
                        });
                        cx.notify();
                    })
                    .ok();
                },
                cx,
            )
        });
    }

    /// The question before an Amend rewrites a commit the upstream already has. Force Push
    /// sends the commit with a lease; Cancel leaves the commit, the remote and the field as
    /// they were.
    fn ask_force_push(
        &mut self,
        branch: Option<String>,
        request: CommitRequest,
        options: CommitOptions,
        partial: Vec<PartialFile>,
        cx: &mut Context<Self>,
    ) {
        let question = force_push_question(branch.as_deref());
        let me = cx.weak_entity();
        let submit = move |cx: &mut App| {
            let (request, options, partial) = (request.clone(), options.clone(), partial.clone());
            me.update(cx, |this, cx| {
                this.commit_now(request, true, options, partial, true, cx)
            })
            .ok();
        };
        let workspace = self.workspace.clone();
        self.window
            .update(cx, |_, window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        Prompt::ask("Force Push", &question, submit, workspace, window, cx);
                    })
                    .ok();
            })
            .ok();
    }

    /// Runs Inspect Code over the files of the commit. `false` means the inspection
    /// cannot run, so the commit goes on without it.
    fn start_analysis(
        &mut self,
        request: &CommitRequest,
        push: bool,
        partial: Vec<PartialFile>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(hub) = cx.try_global::<ActiveInspect>().map(|hub| hub.0.clone()) else {
            return false;
        };
        let files: Vec<PathBuf> = request
            .paths
            .iter()
            .map(|path| self.root.join(path))
            .collect();
        let started = hub.update(cx, |hub, cx| hub.start_files(files, cx));
        if !started {
            return false;
        }
        self.analyzing = Some(PendingCommit {
            request: request.clone(),
            push,
            options: CommitOptions {
                sign_off: self.sign_off,
                author: self.author.clone(),
            },
            partial,
        });
        let observe = cx.observe(&hub, |this, hub, cx| {
            if hub.read(cx).is_running() {
                return;
            }
            this.analysis_finished(cx);
        });
        self.analysis_observe = Some(observe);
        cx.notify();
        true
    }

    /// The inspection is over: no errors commit at once, errors wait for the answer.
    fn analysis_finished(&mut self, cx: &mut Context<Self>) {
        self.analysis_observe = None;
        let Some(pending) = self.analyzing.take() else {
            return;
        };
        let Some(hub) = cx.try_global::<ActiveInspect>().map(|hub| hub.0.clone()) else {
            self.commit_now(
                pending.request,
                pending.push,
                pending.options,
                pending.partial,
                false,
                cx,
            );
            return;
        };
        let errors = hub
            .read(cx)
            .findings()
            .iter()
            .filter(|finding| finding.severity == Severity::Error)
            .count();
        if errors == 0 {
            self.commit_now(
                pending.request,
                pending.push,
                pending.options,
                pending.partial,
                false,
                cx,
            );
            return;
        }
        self.pending_commit = Some(pending);
        self.ask_about_analysis(errors, cx);
    }

    /// Review / Commit anyway, as IDEA asks after an inspection with errors.
    fn ask_about_analysis(&mut self, errors: usize, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let window = self.window;
        let workspace = self.workspace.clone();
        let review_workspace = workspace.clone();
        let review = move |window: &mut Window, cx: &mut App| {
            let workspace = review_workspace.clone();
            let _ = me.update(cx, |this, cx| {
                this.pending_commit = None;
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.show_tool(workspace::INSPECTION_TOOL, window, cx)
                    })
                    .ok();
            });
        };
        let commit_me = cx.weak_entity();
        let commit = move |_: &mut Window, cx: &mut App| {
            let _ = commit_me.update(cx, |this, cx| {
                let Some(pending) = this.pending_commit.take() else {
                    return;
                };
                this.commit_now(
                    pending.request,
                    pending.push,
                    pending.options,
                    pending.partial,
                    false,
                    cx,
                );
            });
        };
        window
            .update(cx, |_, window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        AnalysisDialog::show(errors, review, commit, workspace, window, cx);
                    })
                    .ok();
            })
            .ok();
    }

    fn open_diff(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let git = self.git.read(cx);
        let Some(file) = git.status().files.get(index) else {
            return;
        };
        if let Some((old, new)) = git.pointer(&file.path).cloned() {
            let Some(repo) = git.repo_of(&file.path) else {
                return;
            };
            let path = file.path.clone();
            let title = file.path.clone();
            let window = window.window_handle();
            let job = cx.background_executor().spawn(async move {
                repo.submodule_commits(&path, old.as_deref(), new.as_deref())
                    .map_err(|error| error.to_string())
            });
            let workspace = self.workspace.clone();
            cx.spawn(async move |this, cx| {
                let result = job.await;
                this.update(cx, |this, cx| match result {
                    Ok(commits) => {
                        let _ = window.update(cx, |_, window, cx| {
                            workspace
                                .update(cx, |workspace, cx| {
                                    PointerView::open(title, commits, workspace, window, cx)
                                })
                                .ok();
                        });
                    }
                    Err(message) => this.git.update(cx, |git, cx| {
                        git.report("Submodule", message, cx);
                    }),
                })
                .ok();
            })
            .detach();
            return;
        }
        let Some(path) = git.absolute(&file.path) else {
            return;
        };
        let files: Vec<PathBuf> = git
            .status()
            .files
            .iter()
            .filter_map(|file| git.absolute(&file.path))
            .collect();
        let index = files.iter().position(|file| *file == path).unwrap_or(0);
        DiffView::open_commit_list(
            self.git.clone(),
            self.workspace.clone(),
            self.draft.clone(),
            files,
            index,
            window,
            cx,
        );
    }

    fn open_file(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let git = self.git.read(cx);
        let Some(path) = git
            .status()
            .files
            .get(index)
            .and_then(|f| git.absolute(&f.path))
        else {
            return;
        };
        self.workspace
            .update(cx, |workspace, cx| workspace.open_file(path, window, cx))
            .ok();
    }

    /// Opens the file of the selected row, as a double click does.
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.selected {
            self.open_file(index, window, cx);
        }
    }

    /// The context menu of a file of the tree: open it, show its diff, roll it back or
    /// shelve the selected changes.
    fn show_file_menu(&mut self, index: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.files_focused = true;
        self.selected = Some(index);
        self.selected_node = None;
        let me = cx.weak_entity();
        let untracked = self
            .git
            .read(cx)
            .status()
            .files
            .get(index)
            .is_some_and(|file| Kind::of(file) == Kind::Untracked);
        let mut entries = Vec::new();
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Open", move |window, cx| {
                    me.update(cx, |this, cx| this.open_selected(window, cx))
                        .ok();
                })
                .icon("fileTypes/text"),
            );
        }
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Show Diff", move |window, cx| {
                    me.update(cx, |this, cx| this.show_diff(window, cx)).ok();
                })
                .icon("general/diff")
                .shortcut("Ctrl+D")
                .keys("ctrl-d"),
            );
        }
        if untracked {
            let me = me.clone();
            let path = self
                .git
                .read(cx)
                .status()
                .files
                .get(index)
                .map(|file| file.path.clone())
                .unwrap_or_default();
            entries.push(
                MenuEntry::new("Add to VCS", move |_, cx| {
                    me.update(cx, |this, cx| this.add_paths_to_vcs(vec![path.clone()], cx))
                        .ok();
                })
                .icon("general/vcs")
                .shortcut("Ctrl+Alt+A")
                .keys("ctrl-alt-a"),
            );
        }
        entries.push(MenuEntry::separator());
        if untracked {
            let me = me.clone();
            let path = self
                .git
                .read(cx)
                .status()
                .files
                .get(index)
                .map(|file| file.path.clone())
                .unwrap_or_default();
            entries.push(
                MenuEntry::new("Delete...", move |window, cx| {
                    me.update(cx, |this, cx| {
                        this.ask_delete_paths(vec![path.clone()], window, cx)
                    })
                    .ok();
                })
                .icon("general/trash"),
            );
        } else {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Rollback...", move |window, cx| {
                    me.update(cx, |this, cx| this.revert_selected(window, cx))
                        .ok();
                })
                .icon("general/trash")
                .shortcut("Ctrl+Alt+Z")
                .keys("ctrl-alt-z"),
            );
        }
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Shelve Changes...", move |_, cx| {
                    me.update(cx, |this, cx| {
                        let paths = this.target_paths(cx);
                        this.shelve_paths(paths, cx);
                    })
                    .ok();
                })
                .icon("general/vcs"),
            );
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
        cx.notify();
    }

    /// The menu of a heading or a folder: Add to VCS and Delete of its unversioned files, and
    /// Rollback of the tracked ones.
    fn show_node_menu(
        &mut self,
        key: String,
        indices: Vec<usize>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.files_focused = true;
        self.selected = None;
        self.selected_node = Some(key);
        let untracked: Vec<String> = self
            .paths_of(&indices, cx)
            .into_iter()
            .filter(|path| self.untracked.contains(path))
            .collect();
        let me = cx.weak_entity();
        let mut entries = Vec::new();
        if !untracked.is_empty() {
            let paths = untracked.clone();
            let me = me.clone();
            entries.push(
                MenuEntry::new("Add to VCS", move |_, cx| {
                    me.update(cx, |this, cx| this.add_paths_to_vcs(paths.clone(), cx))
                        .ok();
                })
                .icon("general/vcs")
                .shortcut("Ctrl+Alt+A")
                .keys("ctrl-alt-a"),
            );
        }
        let tracked = indices.len() > untracked.len();
        if tracked {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Rollback...", move |window, cx| {
                    me.update(cx, |this, cx| this.revert_selected(window, cx))
                        .ok();
                })
                .icon("general/trash")
                .shortcut("Ctrl+Alt+Z")
                .keys("ctrl-alt-z"),
            );
        }
        if !untracked.is_empty() {
            let me = cx.weak_entity();
            entries.push(
                MenuEntry::new("Delete...", move |window, cx| {
                    me.update(cx, |this, cx| {
                        this.ask_delete_paths(untracked.clone(), window, cx)
                    })
                    .ok();
                })
                .icon("general/trash"),
            );
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
        cx.notify();
    }

    /// Ctrl+Alt+A: `git add` of the unversioned files of the selection or the ticks.
    fn add_selected_to_vcs(&mut self, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let untracked: Vec<String> = paths
            .into_iter()
            .filter(|path| self.untracked.contains(path))
            .collect();
        self.add_paths_to_vcs(untracked, cx);
    }

    fn add_paths_to_vcs(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            self.git.update(cx, |git, cx| {
                git.report(
                    "Add to VCS",
                    "Choose an unversioned file first".to_string(),
                    cx,
                )
            });
            return;
        }
        let absolute: Vec<PathBuf> = paths.iter().map(|path| self.root.join(path)).collect();
        self.git.update(cx, |git, cx| git.add_to_vcs(absolute, cx));
    }

    /// The question before the files of the selection leave the disk for good.
    fn ask_delete_paths(
        &mut self,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let absolute: Vec<PathBuf> = paths.iter().map(|path| self.root.join(path)).collect();
        let question = if absolute.len() == 1 {
            format!("Delete {}?", paths[0])
        } else {
            format!("Delete {} files?", absolute.len())
        };
        let git = self.git.clone();
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::ask(
                    "Delete Files",
                    &question,
                    move |cx| {
                        for path in &absolute {
                            crate::history::snapshot_file(
                                path,
                                local_history::Cause::BeforeDelete,
                                cx,
                            );
                            if let Err(error) = crate::tree_ops::delete_on_disk(path) {
                                git.update(cx, |git, cx| {
                                    git.report("Delete", format!("{}: {error}", path.display()), cx)
                                });
                            }
                        }
                        git.update(cx, |git, cx| git.refresh(cx));
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.tab == Tab::Stash {
            match key.key.as_str() {
                "up" => {
                    self.stash_selected = Some(
                        self.stash_selected
                            .map_or(0, |index| index.saturating_sub(1)),
                    );
                    self.stash_file = None;
                    self.refresh_stash_preview(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "down" => {
                    let count = self.stashes.len().saturating_sub(1);
                    self.stash_selected = Some(
                        self.stash_selected
                            .map_or(0, |index| (index + 1).min(count)),
                    );
                    self.stash_file = None;
                    self.refresh_stash_preview(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" | "f4" => {
                    self.apply_selected_stash(false, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if self.tab == Tab::Shelf {
            match key.key.as_str() {
                "up" => {
                    self.shelf_selected = Some(
                        self.shelf_selected
                            .map_or(0, |index| index.saturating_sub(1)),
                    );
                    self.shelf_file = None;
                    self.refresh_shelf_preview(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "down" => {
                    let count = self.shelves.len().saturating_sub(1);
                    self.shelf_selected = Some(
                        self.shelf_selected
                            .map_or(0, |index| (index + 1).min(count)),
                    );
                    self.shelf_file = None;
                    self.refresh_shelf_preview(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" | "f4" => {
                    self.ask_unshelve(window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if key.key == "enter" && key.modifiers.control {
            cx.stop_propagation();
            self.commit(key.modifiers.shift, cx);
            return;
        }
        if key.key == "tab" {
            cx.stop_propagation();
            self.files_focused = !self.files_focused;
            if self.files_focused && self.selected.is_none() {
                self.selected = self.visible_files(cx).first().copied();
            }
            cx.notify();
            return;
        }
        if self.files_focused {
            match key.key.as_str() {
                "up" => {
                    self.move_selection(-1, cx);
                    cx.stop_propagation();
                    return;
                }
                "down" => {
                    self.move_selection(1, cx);
                    cx.stop_propagation();
                    return;
                }
                "left" => {
                    self.fold_selected(true, cx);
                    cx.stop_propagation();
                    return;
                }
                "right" => {
                    self.fold_selected(false, cx);
                    cx.stop_propagation();
                    return;
                }
                "space" | " " => {
                    self.toggle_selected(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if self.message.key_with_clipboard(event, true, cx) {
            self.flush_message(cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// The space bar of the list: the file under the cursor gets the tick or loses it.
    fn toggle_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.selected_node.clone() {
            let indices = self.node_files(&key, cx);
            self.toggle_indices(&indices, cx);
            return;
        }
        let Some(path) = self
            .selected
            .and_then(|index| self.git.read(cx).status().files.get(index))
            .map(|file| file.path.clone())
        else {
            return;
        };
        let checked = self.is_checked(&path);
        self.set_checked(&path, !checked, cx);
    }

    fn popup_anchor(&self, window: &Window) -> Point<Pixels> {
        if self.tab == Tab::Commit
            && let Some(bounds) = self
                .selected
                .and_then(|index| self.row_bounds.borrow().get(&index).copied())
        {
            return point(bounds.left() + px(8.), bounds.bottom() - px(4.));
        }
        window.mouse_position()
    }

    /// The rows of the tree the window draws: the repositories when there are several, the two
    /// states of the changes, the modules when the files are grouped by module, and the folders
    /// and files below them. A row whose key is in `collapsed` has no rows below it.
    fn tree_rows(&self, cx: &App, collapsed: &HashSet<String>) -> Vec<Row> {
        let git = self.git.read(cx);
        let files = &git.status().files;
        let shown_roots = git.roots().len() > 1;
        let root_of = |index: usize| {
            if shown_roots {
                git.root_of(&files[index].path)
            } else {
                String::new()
            }
        };
        let visible = self.visible_files(cx);
        let mut prefixes: Vec<String> = Vec::new();
        for &index in &visible {
            let prefix = root_of(index);
            if !prefixes.contains(&prefix) {
                prefixes.push(prefix);
            }
        }
        let mut rows = Vec::new();
        for prefix in prefixes {
            let members: Vec<usize> = visible
                .iter()
                .copied()
                .filter(|&index| root_of(index) == prefix)
                .collect();
            let mut depth = 0;
            if shown_roots {
                let key = format!("root:{prefix}");
                let open = !collapsed.contains(&key);
                let label = git.root_label(&prefix);
                rows.push(Row {
                    node: change_tree::heading(
                        NodeKind::Root,
                        depth,
                        key,
                        label,
                        prefix.clone(),
                        members.clone(),
                        open,
                    ),
                    bucket: "",
                });
                if !open {
                    continue;
                }
                depth += 1;
            }
            for (bucket, label, untracked) in [
                ("changes", "Changes", false),
                ("unversioned", "Unversioned Files", true),
            ] {
                let group: Vec<usize> = members
                    .iter()
                    .copied()
                    .filter(|&index| (Kind::of(&files[index]) == Kind::Untracked) == untracked)
                    .collect();
                if group.is_empty() {
                    continue;
                }
                let key = format!("group:{prefix}|{bucket}");
                let open = !collapsed.contains(&key);
                rows.push(Row {
                    node: change_tree::heading(
                        NodeKind::Group,
                        depth,
                        key,
                        label.to_owned(),
                        String::new(),
                        group.clone(),
                        open,
                    ),
                    bucket,
                });
                if !open {
                    continue;
                }
                let scope = format!("{prefix}|{bucket}");
                if self.lists.grouping == Grouping::Module {
                    let mut modules: BTreeMap<String, Vec<usize>> = BTreeMap::new();
                    for &index in &group {
                        let module = self.group_of(&files[index].path, cx);
                        modules.entry(module).or_default().push(index);
                    }
                    for (module, indices) in modules {
                        let key = format!("module:{scope}|{module}");
                        let open = !collapsed.contains(&key);
                        rows.push(Row {
                            node: change_tree::heading(
                                NodeKind::Module,
                                depth + 1,
                                key,
                                module.clone(),
                                String::new(),
                                indices.clone(),
                                open,
                            ),
                            bucket,
                        });
                        if open {
                            let entries = entries_of(files, &indices);
                            let module_scope = format!("{scope}|{module}");
                            rows.extend(
                                change_tree::tree_rows(
                                    &entries,
                                    &module_scope,
                                    depth + 2,
                                    collapsed,
                                )
                                .into_iter()
                                .map(|node| Row { node, bucket }),
                            );
                        }
                    }
                } else {
                    let entries = entries_of(files, &group);
                    rows.extend(
                        change_tree::tree_rows(&entries, &scope, depth + 1, collapsed)
                            .into_iter()
                            .map(|node| Row { node, bucket }),
                    );
                }
            }
        }
        rows
    }

    /// The elements of the rows of the tree, in the order they are drawn.
    fn tree_elements(
        &self,
        icons: &FileIcons,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows = self.tree_rows(cx, &self.collapsed);
        rows.iter()
            .enumerate()
            .map(|(position, row)| self.tree_row(position, row, icons, theme, cx))
            .collect()
    }

    /// One row of the tree: the arrow of a heading or a folder, the tick, the icon, the name,
    /// the count of a heading and the pointer of a file of a submodule.
    fn tree_row(
        &self,
        position: usize,
        row: &Row,
        icons: &FileIcons,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let node = &row.node;
        let (selector, tick_selector, partial_selector) = selectors_of(node, row.bucket);
        let name_selector = format!("{selector}-name");
        let icon_box_selector = format!("{selector}-icon");
        let tick = self.tick_of(&node.files, cx);
        let (color, icon_name, pointer) = match node.file {
            Some(_) => {
                let git = self.git.read(cx);
                match git.status().files.get(node.file.unwrap_or_default()) {
                    Some(file) => {
                        let pointer = git.pointer(&file.path).cloned().map(|(old, new)| {
                            let old =
                                old.map_or_else(|| "0000000".to_owned(), |id| short_commit(&id));
                            let new =
                                new.map_or_else(|| "0000000".to_owned(), |id| short_commit(&id));
                            format!("commit {old} → {new}")
                        });
                        (
                            Kind::of(file).color(theme),
                            Some(icons.icon_for(Path::new(&file.path))),
                            pointer,
                        )
                    }
                    None => (theme.text, None, None),
                }
            }
            None => {
                let color = match node.kind {
                    NodeKind::Root => theme.link,
                    NodeKind::Folder => theme.text,
                    NodeKind::Group | NodeKind::Module | NodeKind::File => theme.text_secondary,
                };
                let icon_name = match node.kind {
                    NodeKind::Folder => Some(FOLDER_ICON),
                    NodeKind::Module => Some(MODULE_ICON),
                    _ => None,
                };
                (color, icon_name, None)
            }
        };
        // A name after an icon keeps the gap of the project tree; a heading has no icon.
        let has_icon = icon_name.is_some();
        let count =
            (node.kind == NodeKind::Group).then(|| change_tree::file_count(node.files.len()));
        let arrow = match node.kind {
            NodeKind::File => None,
            _ => Some(if node.open {
                "general/chevronDown"
            } else {
                "general/chevronRight"
            }),
        };
        let selected = self.row_is_selected(node);
        let hover = theme.selection_hover;
        let indent = node.depth as f32 * change_tree::INDENT;
        let key = node.key.clone();
        let indices = node.files.clone();
        let menu_key = node.key.clone();
        let menu_files = node.files.clone();
        let tick_element = tick_box(tick, partial_selector, theme)
            .id(("commit-tick", position))
            .debug_selector(move || tick_selector.clone());
        let tick_element = match node.file {
            Some(_) => {
                let path = node.path.clone();
                tick_element.on_click(cx.listener(move |this, _, _, cx| {
                    this.files_focused = true;
                    let now = !this.is_checked(&path);
                    this.set_checked(&path, now, cx);
                }))
            }
            None => tick_element.on_click(cx.listener(move |this, _, _, cx| {
                // The tick of a folder or a heading leaves the click to the tick alone.
                cx.stop_propagation();
                this.files_focused = true;
                this.toggle_indices(&indices, cx);
            })),
        };
        let row_bounds = self.row_bounds.clone();
        let row_id: ElementId = match node.file {
            Some(index) => ("commit-row", index).into(),
            None => ("commit-node", position).into(),
        };
        let base = div()
            .id(row_id)
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .pl(px(indent + ROW_PADDING_X))
            .pr(px(ROW_PADDING_X))
            .rounded(px(ROW_RADIUS))
            .when(selected, |this| this.bg(theme.selection_inactive))
            .when(!selected, |this| this.hover(move |style| style.bg(hover)))
            .child(
                div()
                    .size(px(16.))
                    .flex_none()
                    .children(arrow.map(|name| icon(name, theme))),
            )
            .child(tick_element)
            .children(icon_name.map(|name| {
                div()
                    .flex_none()
                    .ml(px(SPACE_S))
                    .debug_selector(move || icon_box_selector.clone())
                    .child(icon(name, theme))
            }))
            .child(
                div()
                    // The name is cut with an ellipsis when the path of a folder is too long for the
                    // row; the count and the pointer after it keep their width.
                    .min_w_0()
                    .truncate()
                    .flex_shrink(1.)
                    .when(has_icon, |this| this.ml(px(TREE_ICON_GAP)))
                    .debug_selector(move || name_selector.clone())
                    .text_color(color)
                    .when(
                        matches!(
                            node.kind,
                            NodeKind::Root | NodeKind::Group | NodeKind::Module
                        ),
                        |this| this.font_weight(FontWeight::MEDIUM),
                    )
                    .child(node.label.clone()),
            )
            .children(count.map(|text| {
                div()
                    .ml(px(SPACE_M))
                    .flex_none()
                    .text_color(theme.text_secondary)
                    .child(text)
            }))
            .children(pointer.map(|text| {
                div()
                    .ml(px(SPACE_S))
                    .flex_none()
                    .text_color(theme.text_secondary)
                    .debug_selector(|| "commit-pointer".to_owned())
                    .child(text)
            }));
        let row = match node.file {
            Some(index) => {
                let open_diff = cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.files_focused = true;
                    this.selected = Some(index);
                    this.selected_node = None;
                    if event.click_count() >= 2 {
                        this.open_diff(index, window, cx);
                    }
                    cx.notify();
                });
                let open_menu = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.show_file_menu(index, event.position, cx)
                });
                base.on_click(open_diff)
                    .on_mouse_down(MouseButton::Right, open_menu)
            }
            None => base
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.files_focused = true;
                    this.selected = None;
                    this.selected_node = Some(key.clone());
                    this.toggle_row(&key, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.show_node_menu(
                            menu_key.clone(),
                            menu_files.clone(),
                            event.position,
                            cx,
                        )
                    }),
                ),
        };
        let wrapper = div().w_full().px(px(ROW_MARGIN)).child(row);
        match node.file {
            Some(index) => wrapper
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(bounds) = bounds.first() {
                        row_bounds.borrow_mut().insert(index, *bounds);
                    }
                })
                .into_any_element(),
            None => wrapper.into_any_element(),
        }
    }

    /// The icons above the tree: Refresh, Rollback, Show Diff, Expand All and Collapse All.
    fn tree_toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .flex_none()
            .px(px(ROW_MARGIN))
            .pt(px(SPACE_S))
            .child(
                tree_button(
                    "commit-tree-refresh",
                    "general/refresh",
                    "Refresh",
                    None,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                tree_button(
                    "commit-tree-rollback",
                    "general/trash",
                    "Rollback",
                    Some("Ctrl+Alt+Z".into()),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.revert_selected(window, cx))),
            )
            .child(
                tree_button(
                    "commit-tree-diff",
                    "general/diff",
                    "Show Diff",
                    Some("Ctrl+D".into()),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.show_diff(window, cx))),
            )
            .child(
                tree_button(
                    "commit-tree-expand",
                    "general/expandAll",
                    "Expand All",
                    None,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.expand_all(cx))),
            )
            .child(
                tree_button(
                    "commit-tree-collapse",
                    "general/collapseAll",
                    "Collapse All",
                    None,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
            )
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.git.update(cx, |git, cx| git.refresh(cx));
    }

    /// Opens every heading and folder of the tree.
    fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.collapsed.clear();
        cx.notify();
    }

    /// Closes every heading and folder of the tree, the ones that are hidden too.
    fn collapse_all(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<String> = self
            .tree_rows(cx, &HashSet::new())
            .into_iter()
            .filter(|row| row.node.file.is_none())
            .map(|row| row.node.key)
            .collect();
        self.collapsed.extend(keys);
        cx.notify();
    }

    /// Opens the heading or the folder with the key when it is closed, and closes it when it is
    /// open.
    fn toggle_row(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_owned());
        }
        cx.notify();
    }

    /// Left closes the selected heading or folder, Right opens it.
    fn fold_selected(&mut self, fold: bool, cx: &mut Context<Self>) {
        let Some(key) = self.selected_node.clone() else {
            return;
        };
        if fold {
            self.collapsed.insert(key);
        } else {
            self.collapsed.remove(&key);
        }
        cx.notify();
    }

    /// Up and Down move the selection over the rows the window draws, headings included.
    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let rows = self.tree_rows(cx, &self.collapsed);
        if rows.is_empty() {
            return;
        }
        let next = match rows.iter().position(|row| self.row_is_selected(&row.node)) {
            None => 0,
            Some(position) => (position as isize + step).clamp(0, rows.len() as isize - 1) as usize,
        };
        self.select_node(&rows[next].node);
        cx.notify();
    }

    /// Whether the row of a node is the selected one: a file by its index, a heading or a
    /// folder by its key.
    fn row_is_selected(&self, node: &TreeNode) -> bool {
        match node.file {
            Some(index) => self.selected == Some(index),
            None => self.selected_node.as_deref() == Some(node.key.as_str()),
        }
    }

    fn select_node(&mut self, node: &TreeNode) {
        match node.file {
            Some(index) => {
                self.selected = Some(index);
                self.selected_node = None;
            }
            None => {
                self.selected = None;
                self.selected_node = Some(node.key.clone());
            }
        }
    }

    /// The tick of one file: off when the user left it out, partial when some of its hunks
    /// are left out, on otherwise. An untracked file is on only when the user ticked it.
    fn file_tick(&self, path: &str) -> Tick {
        if !self.is_checked(path) {
            Tick::Off
        } else if self
            .partial
            .get(path)
            .is_some_and(|hunks| !hunks.is_empty())
        {
            Tick::Partial
        } else {
            Tick::On
        }
    }

    /// The tick of a heading or a folder: on when all its files are on, off when all of them
    /// are off, partial otherwise.
    fn tick_of(&self, indices: &[usize], cx: &App) -> Tick {
        let files = &self.git.read(cx).status().files;
        let mut on = 0;
        let mut off = 0;
        let mut total = 0;
        for file in indices.iter().filter_map(|&index| files.get(index)) {
            total += 1;
            match self.file_tick(&file.path) {
                Tick::On => on += 1,
                Tick::Off => off += 1,
                Tick::Partial => {}
            }
        }
        if total == 0 || off == total {
            Tick::Off
        } else if on == total {
            Tick::On
        } else {
            Tick::Partial
        }
    }

    /// The paths of the files with the indices.
    fn paths_of(&self, indices: &[usize], cx: &App) -> Vec<String> {
        let files = &self.git.read(cx).status().files;
        indices
            .iter()
            .filter_map(|&index| files.get(index))
            .map(|file| file.path.clone())
            .collect()
    }

    /// The files under the heading or the folder with the key, in the rows the window draws.
    fn node_files(&self, key: &str, cx: &App) -> Vec<usize> {
        self.tree_rows(cx, &self.collapsed)
            .into_iter()
            .find(|row| row.node.key == key)
            .map(|row| row.node.files)
            .unwrap_or_default()
    }

    /// Ticks the files of a heading or a folder, or takes the ticks off all of them: when they
    /// are not all on, the click ticks every one.
    fn toggle_indices(&mut self, indices: &[usize], cx: &mut Context<Self>) {
        let checked = self.tick_of(indices, cx) != Tick::On;
        let paths = self.paths_of(indices, cx);
        self.set_checked_paths(&paths, checked, cx);
    }

    /// Ticks or unticks several files at once, as one change of the draft both views share.
    fn set_checked_paths(&mut self, paths: &[String], checked: bool, cx: &mut Context<Self>) {
        let paths = paths.to_vec();
        let untracked = self.untracked.clone();
        self.change(cx, |draft| {
            for path in paths {
                if untracked.contains(&path) {
                    if checked {
                        draft.checked_untracked.insert(path);
                    } else {
                        draft.checked_untracked.remove(&path);
                    }
                } else if checked {
                    draft.unchecked.remove(&path);
                    draft.excluded_hunks.remove(&path);
                } else {
                    draft.unchecked.insert(path);
                }
            }
        });
        cx.notify();
    }

    /// The text of each row of the tree, for tests: a heading with its count, a folder or a file.
    #[cfg(test)]
    pub(crate) fn tree_summary(&self, cx: &App) -> Vec<String> {
        self.tree_rows(cx, &self.collapsed)
            .iter()
            .map(|row| match row.node.kind {
                NodeKind::Group => format!(
                    "{} {}",
                    row.node.label,
                    change_tree::file_count(row.node.files.len())
                ),
                _ => row.node.label.clone(),
            })
            .collect()
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        theme: &Theme,
    ) -> Stateful<Div> {
        let (hover, pressed) = (theme.hover, theme.pressed);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .justify_center()
            .h(px(26.))
            .px(px(12.))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(if primary {
                theme.accent
            } else {
                theme.popup_border
            })
            .when(primary, |this| {
                this.bg(theme.accent).text_color(theme.over_accent)
            })
            .when(!primary, |this| {
                this.hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(pressed))
            })
            .child(label)
    }

    fn project_name(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Project".to_string())
    }

    /// The heading a file is grouped under, in the choice of the user.
    fn group_of(&self, path: &str, cx: &App) -> String {
        match self.lists.grouping {
            Grouping::Directory => path
                .rsplit_once('/')
                .map_or_else(|| self.project_name(), |(folder, _)| folder.to_string()),
            Grouping::Module => {
                let absolute = self.root.join(path);
                cx.try_global::<crate::script::ActiveRunPanel>()
                    .and_then(|panel| panel.0.read(cx).module_of(&absolute))
                    .unwrap_or_else(|| self.project_name())
            }
        }
    }

    /// The body of the Commit window in a project outside any repository: what the window is
    /// for, and the link that makes a repository, which runs VCS > Create Git Repository....
    fn no_repository_body(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(SPACE_S))
            .p(px(SPACE_M))
            .child(
                div()
                    .text_color(theme.text_secondary)
                    .child("Version control integration is not enabled"),
            )
            .child(
                div()
                    .id("commit-create-repository")
                    .debug_selector(|| "commit-create-repository".to_owned())
                    .text_color(theme.link)
                    .underline()
                    .cursor_pointer()
                    .child("Create Git Repository...")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.create_repository(window, cx)),
                    ),
            )
            .into_any_element()
    }

    /// The link of the empty Commit window: the command of VCS > Create Git Repository....
    fn create_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.run_command("git.init", window, cx);
            })
            .ok();
    }

    fn tab_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str,
                   label: &'static str,
                   target: Tab,
                   active: bool,
                   cx: &mut Context<Self>| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(8.))
                .rounded(px(CONTROL_RADIUS))
                .when(active, |this| this.bg(theme.selection_inactive))
                .when(!active, |this| {
                    let hover = theme.hover;
                    this.hover(move |style| style.bg(hover))
                })
                .text_color(if active {
                    theme.text
                } else {
                    theme.text_secondary
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(target, cx)))
                .child(label)
        };
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_XS))
            .flex_none()
            .child(tab(
                "commit-tab",
                "Commit",
                Tab::Commit,
                self.tab == Tab::Commit,
                cx,
            ))
            .child(tab(
                "shelf-tab",
                "Shelf",
                Tab::Shelf,
                self.tab == Tab::Shelf,
                cx,
            ))
            .child(tab(
                "stash-tab",
                "Stash",
                Tab::Stash,
                self.tab == Tab::Stash,
                cx,
            ))
    }

    fn changelist_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = format!("{}  ▾", self.lists.active);
        let summary = self.summary(cx);
        let tip = summary.clone();
        div()
            .id("changelist-active")
            .debug_selector(|| "changelist-active".to_owned())
            .flex()
            .items_center()
            .flex_none()
            .h(px(ROW_HEIGHT))
            .mx(px(ROW_MARGIN))
            .px(px(ROW_PADDING_X))
            .rounded(px(ROW_RADIUS))
            .text_color(theme.text_secondary)
            .hover({
                let hover = theme.hover;
                move |style| style.bg(hover)
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.show_changelist_menu(window.mouse_position(), cx)
            }))
            .child(label)
            .child(
                div()
                    .id("commit-summary")
                    .debug_selector(|| "commit-summary".to_owned())
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .justify_end()
                    .ml(px(SPACE_M))
                    .truncate()
                    .tooltip(move |_, cx| tooltip(tip.clone(), None, cx))
                    .child(summary),
            )
    }

    /// The icons above the Shelf tree: Unshelve, Delete, Show Diff, Group By Directory, Expand
    /// All and Collapse All. Unshelve, Delete and Show Diff act as their menus do.
    fn shelf_toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let grouped = self.shelf_grouped;
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .flex_none()
            .px(px(ROW_MARGIN))
            .pt(px(SPACE_S))
            .child(
                tree_button(
                    "shelf-unshelve",
                    "general/download",
                    "Unshelve",
                    Some("Ctrl+Shift+U".into()),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.ask_unshelve(window, cx))),
            )
            .child(
                tree_button("shelf-delete", "general/delete", "Delete", None, theme)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_shelf(window, cx))),
            )
            .child(
                tree_button(
                    "shelf-show-diff",
                    "general/diff",
                    "Show Diff",
                    Some("Ctrl+D".into()),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.show_diff(window, cx))),
            )
            .child(
                tree_button(
                    "shelf-group",
                    "nodes/folder",
                    "Group By Directory",
                    None,
                    theme,
                )
                .when(grouped, |this| this.bg(theme.selection_inactive))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.shelf_grouped = !this.shelf_grouped;
                    cx.notify();
                })),
            )
            .child(
                tree_button(
                    "shelf-expand",
                    "general/expandAll",
                    "Expand All",
                    None,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.expand_all_shelves(cx))),
            )
            .child(
                tree_button(
                    "shelf-collapse",
                    "general/collapseAll",
                    "Collapse All",
                    None,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.collapse_all_shelves(cx))),
            )
    }

    /// Opens every shelf and folder of the Shelf tree.
    fn expand_all_shelves(&mut self, cx: &mut Context<Self>) {
        self.shelf_collapsed.clear();
        cx.notify();
    }

    /// Closes every shelf and folder of the Shelf tree.
    fn collapse_all_shelves(&mut self, cx: &mut Context<Self>) {
        self.shelf_collapsed = shelf_rows(&self.shelves, &HashSet::new(), true)
            .into_iter()
            .filter(|row| row.node.file.is_none())
            .map(|row| row.node.key)
            .collect();
        cx.notify();
    }

    /// Opens a closed shelf or folder of the Shelf tree, or closes an open one.
    fn toggle_shelf_node(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.shelf_collapsed.remove(key) {
            self.shelf_collapsed.insert(key.to_owned());
        }
        cx.notify();
    }

    /// One row of the Shelf tree. A shelf is a heading with its icon, its name and its creation
    /// time. A folder has its arrow and its icon. A file has its icon, its name in the colour of
    /// its change and, when the files are not grouped, its folder in grey.
    fn shelf_tree_row(
        &self,
        position: usize,
        row: &ShelfRow,
        icons: &FileIcons,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let node = &row.node;
        let shelf_index = row.shelf;
        let shelf = &self.shelves[shelf_index];
        let file = node.file;
        // A shelf or a file can be selected; a folder is only opened and closed.
        let selected = node.kind != NodeKind::Folder
            && self.shelf_selected == Some(shelf_index)
            && match file {
                Some(index) => self.shelf_file == Some(index),
                None => self.shelf_file.is_none(),
            };
        let hover = theme.selection_hover;
        let indent = node.depth as f32 * change_tree::INDENT;
        let selector = match node.kind {
            NodeKind::Folder => format!("shelf-folder-{shelf_index}-{}", node.path),
            NodeKind::File => format!("shelf-file-{shelf_index}-{}", file.unwrap_or_default()),
            _ => format!("shelf-row-{shelf_index}"),
        };
        let arrow_selector = format!("{selector}-arrow");
        let icon_selector = format!("{selector}-icon");
        let name_selector = format!("{selector}-name");
        let date_selector = format!("{selector}-date");
        let path_selector = format!("{selector}-path");

        let arrow = match node.kind {
            NodeKind::File => div().size(px(16.)).flex_none().into_any_element(),
            _ => {
                let key = node.key.clone();
                let (label, arrow_icon): (SharedString, &'static str) = if node.open {
                    ("Collapse".into(), "general/chevronDown")
                } else {
                    ("Expand".into(), "general/chevronRight")
                };
                div()
                    .id(("shelf-arrow", position))
                    .debug_selector(move || arrow_selector.clone())
                    .size(px(16.))
                    .flex_none()
                    .tooltip(move |_, cx| tooltip(label.clone(), None, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // The arrow opens or closes the row; the row itself only selects it.
                        cx.stop_propagation();
                        this.toggle_shelf_node(&key, cx);
                    }))
                    .child(icon(arrow_icon, theme))
                    .into_any_element()
            }
        };
        let (icon_name, name_color) = match (node.kind, file) {
            (NodeKind::Folder, _) => (Some(FOLDER_ICON), theme.text),
            (NodeKind::File, Some(_)) => (
                Some(icons.icon_for(Path::new(&node.path))),
                shelf
                    .kinds
                    .get(&node.path)
                    .copied()
                    .unwrap_or(Kind::Modified)
                    .color(theme),
            ),
            _ => (Some("general/stash"), theme.text),
        };
        let date = match node.kind {
            NodeKind::Group => shelf_created_text(shelf),
            _ => None,
        };
        // Grouped files sit under their folder rows; flat files show their folder in grey.
        let folder = match node.kind {
            NodeKind::File if !self.shelf_grouped => node
                .path
                .rsplit_once('/')
                .map(|(folder, _)| folder.to_owned()),
            _ => None,
        };
        let heading = node.kind == NodeKind::Group;
        let base = div()
            .id(("shelf-tree-row", position))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .pl(px(indent + ROW_PADDING_X))
            .pr(px(ROW_PADDING_X))
            .rounded(px(ROW_RADIUS))
            .when(selected, |this| this.bg(theme.selection_inactive))
            .when(!selected, |this| this.hover(move |style| style.bg(hover)))
            .child(arrow)
            .children(icon_name.map(|name| {
                div()
                    .flex_none()
                    .ml(px(SPACE_S))
                    .debug_selector(move || icon_selector.clone())
                    .child(icon(name, theme))
            }))
            .child(
                div()
                    .flex_none()
                    .when(icon_name.is_some(), |this| this.ml(px(TREE_ICON_GAP)))
                    .debug_selector(move || name_selector.clone())
                    .text_color(name_color)
                    .when(heading, |this| this.font_weight(FontWeight::MEDIUM))
                    .child(node.label.clone()),
            )
            .children(date.map(|text| {
                div()
                    .ml(px(SPACE_M))
                    .flex_none()
                    .text_color(theme.text_secondary)
                    .debug_selector(move || date_selector.clone())
                    .child(text)
            }))
            .children(folder.map(|text| {
                div()
                    .ml(px(SPACE_M))
                    .flex_none()
                    .text_color(theme.text_secondary)
                    .debug_selector(move || path_selector.clone())
                    .child(text)
            }));
        let base = match (node.kind, file) {
            (NodeKind::File, Some(index)) => {
                let open_diff = cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.select_shelf_file(shelf_index, index, cx);
                    if event.click_count() >= 2 {
                        this.open_shelf_diff(index, window, cx);
                    }
                });
                let open_menu = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.show_shelf_file_menu(shelf_index, index, event.position, cx)
                });
                base.on_click(open_diff)
                    .on_mouse_down(MouseButton::Right, open_menu)
            }
            (NodeKind::Folder, _) => {
                let key = node.key.clone();
                base.on_click(cx.listener(move |this, _, _, cx| this.toggle_shelf_node(&key, cx)))
            }
            _ => {
                let open_menu = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.show_shelf_menu(shelf_index, event.position, cx)
                });
                base.on_click(cx.listener(move |this, _, _, cx| this.select_shelf(shelf_index, cx)))
                    .on_mouse_down(MouseButton::Right, open_menu)
            }
        };
        div()
            .id(("shelf-row-wrap", position))
            .w_full()
            .px(px(ROW_MARGIN))
            .child(base)
            .into_any_element()
    }

    /// The diff of the selected file of the shelf, under the tree. With no file selected the
    /// pane says how to select one.
    fn shelf_preview_pane(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut lines: Vec<AnyElement> = Vec::new();
        match (self.shelf_file, &self.shelf_preview) {
            (None, _) => lines.push(
                div()
                    .debug_selector(|| "shelf-hint".to_owned())
                    .text_color(theme.text_secondary)
                    .child("Select a file to see its changes")
                    .into_any_element(),
            ),
            // The diff of the file is read in the background, so the pane waits for it.
            (Some(_), None) => {}
            (Some(_), Some(preview)) if preview.hunks.is_empty() => lines.push(
                div()
                    .debug_selector(|| "shelf-no-changes".to_owned())
                    .text_color(theme.text_secondary)
                    .child("No changes")
                    .into_any_element(),
            ),
            (Some(_), Some(preview)) => {
                for hunk in &preview.hunks {
                    let rows = crate::diff_view::code_hunk_lines(
                        &preview.base,
                        &preview.current,
                        &preview.colours,
                        hunk,
                        theme,
                    );
                    lines.push(rows.into_any_element());
                }
            }
        }
        scrollable(
            "shelf-diff",
            &self.scroll_shelf_diff,
            div()
                .id("shelf-diff")
                .debug_selector(|| "shelf-diff".to_owned())
                .flex()
                .flex_col()
                .px(px(SPACE_M))
                .pt(px(SPACE_S))
                .overflow_y_scroll()
                .track_scroll(&self.scroll_shelf_diff)
                .children(lines),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    /// The Shelf tab: the icons, the tree of the shelves and their files, and the diff of the
    /// selected file under the tree, which share the height of the tab.
    fn shelf_body(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.shelves.is_empty() {
            return shelf_empty(theme).into_any_element();
        }
        let icons = self
            .workspace
            .read_with(cx, |workspace, _| workspace.icons().clone())
            .unwrap_or_default();
        let rows = shelf_rows(&self.shelves, &self.shelf_collapsed, self.shelf_grouped);
        let elements: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(position, row)| self.shelf_tree_row(position, row, &icons, theme, cx))
            .collect();
        let preview = self.shelf_preview_pane(theme, window, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.shelf_toolbar(theme, cx))
            .child(
                scrollable(
                    "shelf-list",
                    &self.scroll_shelves,
                    div()
                        .id("shelf-list")
                        .flex()
                        .flex_col()
                        .pt(px(SPACE_S))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll_shelves)
                        .children(elements),
                    theme,
                    window,
                    cx,
                )
                .flex_1()
                .min_h_0(),
            )
            .child(div().h(px(1.)).flex_none().bg(theme.popup_border))
            .child(preview)
            .into_any_element()
    }

    /// The icons above the Stash tree: Apply, Pop, Drop, Clear.
    fn stash_toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_S))
            .flex_none()
            .px(px(ROW_MARGIN))
            .pt(px(SPACE_S))
            .child(
                tree_button("stash-apply", "general/download", "Apply", None, theme)
                    .on_click(cx.listener(|this, _, _, cx| this.apply_selected_stash(false, cx))),
            )
            .child(
                tree_button("stash-pop", "general/arrowUp", "Pop", None, theme)
                    .on_click(cx.listener(|this, _, _, cx| this.apply_selected_stash(true, cx))),
            )
            .child(
                tree_button("stash-drop", "general/delete", "Drop", None, theme)
                    .on_click(cx.listener(|this, _, window, cx| this.ask_drop_stash(window, cx))),
            )
            .child(
                tree_button("stash-clear", "general/clear", "Clear", None, theme).on_click(
                    cx.listener(|this, _, window, cx| this.ask_clear_stashes(window, cx)),
                ),
            )
    }

    /// Opens a closed stash or folder of the Stash tree, or closes an open one.
    fn toggle_stash_node(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.stash_collapsed.remove(key) {
            self.stash_collapsed.insert(key.to_owned());
        }
        cx.notify();
    }

    /// One row of the Stash tree. A stash is a heading with its message, the branch it was
    /// made on and the date. A folder has its arrow and its icon. A file has its icon and its
    /// name in the colour of its change.
    fn stash_tree_row(
        &self,
        position: usize,
        row: &StashRow,
        icons: &FileIcons,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let node = &row.node;
        let stash_index = row.stash;
        let stash = &self.stashes[stash_index];
        let file = node.file;
        let selected = node.kind != NodeKind::Folder
            && self.stash_selected == Some(stash_index)
            && match file {
                Some(index) => self.stash_file == Some(index),
                None => self.stash_file.is_none(),
            };
        let hover = theme.selection_hover;
        let indent = node.depth as f32 * change_tree::INDENT;
        let selector = match node.kind {
            NodeKind::Folder => format!("stash-folder-{stash_index}-{}", node.path),
            NodeKind::File => format!("stash-file-{stash_index}-{}", file.unwrap_or_default()),
            _ => format!("stash-row-{stash_index}"),
        };
        let arrow_selector = format!("{selector}-arrow");
        let icon_selector = format!("{selector}-icon");
        let name_selector = format!("{selector}-name");
        let branch_selector = format!("{selector}-branch");
        let date_selector = format!("{selector}-date");

        let arrow = match node.kind {
            NodeKind::File => div().size(px(16.)).flex_none().into_any_element(),
            _ => {
                let key = node.key.clone();
                let (label, arrow_icon): (SharedString, &'static str) = if node.open {
                    ("Collapse".into(), "general/chevronDown")
                } else {
                    ("Expand".into(), "general/chevronRight")
                };
                div()
                    .id(("stash-arrow", position))
                    .debug_selector(move || arrow_selector.clone())
                    .size(px(16.))
                    .flex_none()
                    .tooltip(move |_, cx| tooltip(label.clone(), None, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // The arrow opens or closes the row; the row itself only selects it.
                        cx.stop_propagation();
                        this.toggle_stash_node(&key, cx);
                    }))
                    .child(icon(arrow_icon, theme))
                    .into_any_element()
            }
        };
        let (icon_name, name_color) = match (node.kind, file) {
            (NodeKind::Folder, _) => (Some(FOLDER_ICON), theme.text),
            (NodeKind::File, Some(index)) => (
                Some(icons.icon_for(Path::new(&node.path))),
                self.stash_files
                    .get(stash_index)
                    .and_then(|files| files.get(index))
                    .map_or(Kind::Modified, |(_, kind)| *kind)
                    .color(theme),
            ),
            _ => (Some("general/stash"), theme.text),
        };
        let branch = (node.kind == NodeKind::Group)
            .then(|| stash.branch.clone())
            .flatten();
        let date = (node.kind == NodeKind::Group).then(|| stash.date.clone());
        let heading = node.kind == NodeKind::Group;
        let base = div()
            .id(("stash-tree-row", position))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .h(px(ROW_HEIGHT))
            .pl(px(indent + ROW_PADDING_X))
            .pr(px(ROW_PADDING_X))
            .rounded(px(ROW_RADIUS))
            .when(selected, |this| this.bg(theme.selection_inactive))
            .when(!selected, |this| this.hover(move |style| style.bg(hover)))
            .child(arrow)
            .children(icon_name.map(|name| {
                div()
                    .flex_none()
                    .ml(px(SPACE_S))
                    .debug_selector(move || icon_selector.clone())
                    .child(icon(name, theme))
            }))
            .child(
                div()
                    .flex_none()
                    .when(icon_name.is_some(), |this| this.ml(px(TREE_ICON_GAP)))
                    .debug_selector(move || name_selector.clone())
                    .text_color(name_color)
                    .when(heading, |this| this.font_weight(FontWeight::MEDIUM))
                    .child(node.label.clone()),
            )
            .children(branch.map(|text| {
                div()
                    .ml(px(SPACE_M))
                    .flex_none()
                    .text_color(theme.text_secondary)
                    .debug_selector(move || branch_selector.clone())
                    .child(text)
            }))
            .children(date.map(|text| {
                div()
                    .ml(px(SPACE_M))
                    .flex_none()
                    .text_color(theme.text_secondary)
                    .debug_selector(move || date_selector.clone())
                    .child(text)
            }));
        let base = match (node.kind, file) {
            (NodeKind::File, Some(index)) => {
                let open_diff = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.select_stash_file(stash_index, index, cx);
                });
                let open_menu = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.show_stash_file_menu(stash_index, index, event.position, cx)
                });
                base.on_click(open_diff)
                    .on_mouse_down(MouseButton::Right, open_menu)
            }
            (NodeKind::Folder, _) => {
                let key = node.key.clone();
                base.on_click(cx.listener(move |this, _, _, cx| this.toggle_stash_node(&key, cx)))
            }
            _ => {
                let open_menu = cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.show_stash_menu(stash_index, event.position, cx)
                });
                base.on_click(cx.listener(move |this, _, _, cx| this.select_stash(stash_index, cx)))
                    .on_mouse_down(MouseButton::Right, open_menu)
            }
        };
        div()
            .id(("stash-row-wrap", position))
            .w_full()
            .px(px(ROW_MARGIN))
            .child(base)
            .into_any_element()
    }

    /// The diff of the selected file of the stash, under the tree. With no file selected the
    /// pane says how to select one.
    fn stash_preview_pane(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut lines: Vec<AnyElement> = Vec::new();
        match (self.stash_file, &self.stash_preview) {
            (None, _) => lines.push(
                div()
                    .debug_selector(|| "stash-hint".to_owned())
                    .text_color(theme.text_secondary)
                    .child("Select a file to see its changes")
                    .into_any_element(),
            ),
            // The diff of the file is read in the background, so the pane waits for it.
            (Some(_), None) => {}
            (Some(_), Some(preview)) if preview.hunks.is_empty() => lines.push(
                div()
                    .debug_selector(|| "stash-no-changes".to_owned())
                    .text_color(theme.text_secondary)
                    .child("No changes")
                    .into_any_element(),
            ),
            (Some(_), Some(preview)) => {
                for hunk in &preview.hunks {
                    let rows = crate::diff_view::code_hunk_lines(
                        &preview.base,
                        &preview.current,
                        &preview.colours,
                        hunk,
                        theme,
                    );
                    lines.push(rows.into_any_element());
                }
            }
        }
        scrollable(
            "stash-diff",
            &self.scroll_stash_diff,
            div()
                .id("stash-diff")
                .debug_selector(|| "stash-diff".to_owned())
                .flex()
                .flex_col()
                .px(px(SPACE_M))
                .pt(px(SPACE_S))
                .overflow_y_scroll()
                .track_scroll(&self.scroll_stash_diff)
                .children(lines),
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    /// The Stash tab: the icons, the tree of the stashes and their files, and the diff of the
    /// selected file under the tree, which share the height of the tab.
    fn stash_body(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.stashes.is_empty() {
            return stash_empty(theme).into_any_element();
        }
        let icons = self
            .workspace
            .read_with(cx, |workspace, _| workspace.icons().clone())
            .unwrap_or_default();
        let rows = stash_rows(&self.stashes, &self.stash_files, &self.stash_collapsed);
        let elements: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(position, row)| self.stash_tree_row(position, row, &icons, theme, cx))
            .collect();
        let preview = self.stash_preview_pane(theme, window, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.stash_toolbar(theme, cx))
            .child(
                scrollable(
                    "stash-list",
                    &self.scroll_stashes,
                    div()
                        .id("stash-list")
                        .flex()
                        .flex_col()
                        .pt(px(SPACE_S))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll_stashes)
                        .children(elements),
                    theme,
                    window,
                    cx,
                )
                .flex_1()
                .min_h_0(),
            )
            .child(div().h(px(1.)).flex_none().bg(theme.popup_border))
            .child(preview)
            .into_any_element()
    }

    /// The menu of a stash: Apply, Pop, Drop and Clear. The row is selected first, as the
    /// menu acts on the selected stash.
    fn show_stash_menu(&mut self, index: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.select_stash(index, cx);
        let me = cx.weak_entity();
        let mut entries = Vec::new();
        for (label, icon, pop) in [
            ("Apply", "general/download", false),
            ("Pop", "general/arrowUp", true),
        ] {
            let me = me.clone();
            entries.push(
                MenuEntry::new(label, move |_, cx| {
                    me.update(cx, |this, cx| this.apply_selected_stash(pop, cx))
                        .ok();
                })
                .icon(icon),
            );
        }
        entries.push(MenuEntry::separator());
        let me = cx.weak_entity();
        entries.push(
            MenuEntry::new("Drop", move |window, cx| {
                me.update(cx, |this, cx| this.ask_drop_stash(window, cx))
                    .ok();
            })
            .icon("general/delete"),
        );
        let me = cx.weak_entity();
        entries.push(
            MenuEntry::new("Clear", move |window, cx| {
                me.update(cx, |this, cx| this.ask_clear_stashes(window, cx))
                    .ok();
            })
            .icon("general/clear"),
        );
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
    }

    /// The menu of a file of a stash: Apply of the stash the file belongs to.
    fn show_stash_file_menu(
        &mut self,
        stash: usize,
        file: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.select_stash_file(stash, file, cx);
        let me = cx.weak_entity();
        let entries = vec![
            MenuEntry::new("Apply", move |_, cx| {
                me.update(cx, |this, cx| this.apply_selected_stash(false, cx))
                    .ok();
            })
            .icon("general/download"),
        ];
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
    }

    /// The menu of a shelf: Unshelve, Rename and Delete. The row is selected first, as the menu
    /// acts on the selected shelf.
    fn show_shelf_menu(&mut self, index: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.select_shelf(index, cx);
        let me = cx.weak_entity();
        let mut entries = Vec::new();
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Unshelve...", move |window, cx| {
                    me.update(cx, |this, cx| this.ask_unshelve(window, cx)).ok();
                })
                .icon("general/download"),
            );
        }
        {
            let me = me.clone();
            entries.push(MenuEntry::new("Rename...", move |window, cx| {
                me.update(cx, |this, cx| this.ask_rename_shelf(window, cx))
                    .ok();
            }));
        }
        entries.push(MenuEntry::separator());
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Delete", move |window, cx| {
                    me.update(cx, |this, cx| this.delete_shelf(window, cx)).ok();
                })
                .icon("general/delete"),
            );
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
        cx.notify();
    }

    /// The menu of a file of a shelf: Show Diff, Unshelve and Delete.
    fn show_shelf_file_menu(
        &mut self,
        shelf: usize,
        file: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.select_shelf_file(shelf, file, cx);
        let me = cx.weak_entity();
        let mut entries = Vec::new();
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Show Diff", move |window, cx| {
                    me.update(cx, |this, cx| this.show_diff(window, cx)).ok();
                })
                .icon("general/diff")
                .shortcut("Ctrl+D")
                .keys("ctrl-d"),
            );
        }
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Unshelve...", move |window, cx| {
                    me.update(cx, |this, cx| this.ask_unshelve(window, cx)).ok();
                })
                .icon("general/download"),
            );
        }
        entries.push(MenuEntry::separator());
        {
            let me = me.clone();
            entries.push(
                MenuEntry::new("Delete", move |window, cx| {
                    me.update(cx, |this, cx| this.delete_shelf_file(file, window, cx))
                        .ok();
                })
                .icon("general/delete"),
            );
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.show_menu(position, entries, cx)
            })
            .ok();
        cx.notify();
    }

    /// Takes one file out of the selected shelf after a question. The other files stay in the
    /// shelf, and the shelf goes away with its last file.
    fn delete_shelf_file(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shelf) = self.selected_shelf() else {
            return;
        };
        let Some(path) = shelf.files.get(index).cloned() else {
            return;
        };
        let id = shelf.id.clone();
        let store = self.shelf_store.clone();
        let me = cx.weak_entity();
        let question = format!("Delete {path} from shelf {}?", shelf.name);
        self.workspace
            .update(cx, |workspace, cx| {
                Prompt::ask(
                    "Delete File",
                    &question,
                    move |cx| {
                        if let Err(error) = store.remove_applied(&id, std::slice::from_ref(&path)) {
                            eprintln!("file is not deleted from the shelf: {error}");
                        }
                        me.update(cx, |this, cx| this.reload_shelves(false, cx))
                            .ok();
                    },
                    workspace,
                    window,
                    cx,
                );
            })
            .ok();
    }
}

/// The Shelf tab without shelves: the title and a hint, in the middle of the tab.
fn shelf_empty(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(SPACE_S))
        .child(
            div()
                .debug_selector(|| "shelf-empty".to_owned())
                .child("No shelved changes"),
        )
        .child(
            div()
                .text_color(theme.text_secondary)
                .child("Shelve changes from the Commit tab"),
        )
}

/// The Stash tab with no stash: the words in the middle of the tab.
fn stash_empty(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(SPACE_S))
        .child(
            div()
                .debug_selector(|| "stash-empty".to_owned())
                .child("No stashed changes"),
        )
        .child(
            div()
                .text_color(theme.text_secondary)
                .child("Stash changes from the Commit tab"),
        )
}

/// The creation time of a shelf for its heading, such as `Today 15:40`. When the system cannot
/// give the zone of the time, the heading shows the date alone, in UTC.
fn shelf_created_text(shelf: &Shelf) -> Option<String> {
    let seconds = shelf.created_seconds()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64);
    Some(match ::platform::zone_minutes_at(seconds) {
        Some(zone) => created_label(seconds, zone, now),
        None => ui_kit::time::date_of(seconds),
    })
}

/// The question after Inspect Code found errors: look at them, or commit anyway.
type DialogAction = Rc<dyn Fn(&mut Window, &mut App)>;

struct AnalysisDialog {
    errors: usize,
    focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
    review: DialogAction,
    commit: DialogAction,
}

impl AnalysisDialog {
    fn show(
        errors: usize,
        review: impl Fn(&mut Window, &mut App) + 'static,
        commit: impl Fn(&mut Window, &mut App) + 'static,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let view = cx.new(|cx| Self {
            errors,
            focus: cx.focus_handle(),
            workspace: weak,
            review: Rc::new(review),
            commit: Rc::new(commit),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" => {
                self.confirm(window, cx);
                cx.stop_propagation();
            }
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let review = self.review.clone();
        self.close(window, cx);
        (review)(window, cx);
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commit = self.commit.clone();
        self.close(window, cx);
        (commit)(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
    }
}

impl Render for AnalysisDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let width = px(420.);
        let left = (window.viewport_size().width - width) / 2.;
        let top = window.viewport_size().height * 0.32;
        let shell = surface(&theme)
            .id("analysis-dialog")
            .debug_selector(|| "analysis-dialog".to_owned())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)));
        let contents = div()
            .flex()
            .flex_col()
            .gap(px(DIALOG_GAP))
            .p(px(DIALOG_PADDING))
            .child(div().text_color(theme.text_secondary).child(format!(
                "{} error(s) in the chosen files. Review them or commit anyway?",
                self.errors
            )))
            .child(
                DialogButtons::new()
                    .primary(
                        dialog_button(
                            "analysis-commit",
                            "analysis-commit".to_owned(),
                            "Commit anyway",
                            true,
                            true,
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    )
                    .other(
                        dialog_button(
                            "analysis-review",
                            "analysis-review".to_owned(),
                            "Review",
                            false,
                            true,
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.review(window, cx))),
                    )
                    .into_row(),
            );
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "analysis",
                title: "Code analysis found problems".into(),
                extra: None,
                place: DialogPlace {
                    left: f32::from(left),
                    top: f32::from(top),
                    width: f32::from(width),
                    height: None,
                },
                min: (320., 120.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
    }
}

impl Render for CommitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        workspace::note_view_render(cx, "commit");
        let theme = *cx.global::<Theme>();
        let visible = self.visible_files(cx).len();
        let checked = self.checked_paths(cx);
        let can_commit = self.can_commit(&checked);
        let idle_hint = if self.amend {
            "Change the message or tick a file"
        } else {
            "Tick at least one file"
        };
        let workspace = self.workspace.clone();
        let shelving = cx.weak_entity();
        let options =
            crate::tool_menu::options_menu(workspace.clone(), workspace::COMMIT_TOOL, move |_| {
                let shelving = shelving.clone();
                vec![
                    MenuEntry::new("Shelve Changes...", move |_, cx| {
                        shelving.update(cx, |this, cx| this.shelve(cx)).ok();
                    })
                    .icon("general/vcs"),
                ]
            });
        let hide = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.toggle_tool(COMMIT_TOOL, window, cx)
                })
                .ok();
        };
        let icons = self
            .workspace
            .read_with(cx, |workspace, _| workspace.icons().clone())
            .unwrap_or_default();
        let rows = self.tree_elements(&icons, &theme, cx);
        let message_empty = self.message.text.is_empty();
        let message_shown = !self.files_focused;
        // Without a repository the header names the window and has no tabs.
        let missing = self.git.read(cx).repository_missing();
        let head = if missing {
            div().text_color(theme.text).child("Commit")
        } else {
            self.tab_row(&theme, cx)
        };
        // A primary button that cannot act is drawn as a plain one with grey text, not as a
        // faded accent.
        let commit_button = self.button("commit-go", "Commit", can_commit, &theme);
        let commit_button = if can_commit {
            commit_button.on_click(cx.listener(|this, _, _, cx| this.commit(false, cx)))
        } else {
            commit_button
                .text_color(theme.text_secondary)
                .tooltip(move |_, cx| tooltip(idle_hint, None, cx))
                .child(
                    div()
                        .debug_selector(|| "commit-go-disabled".to_owned())
                        .size(px(1.)),
                )
        };
        let push_button = self.button("commit-push", "Commit and Push", false, &theme);
        let push_button = if can_commit {
            push_button.on_click(cx.listener(|this, _, _, cx| this.commit(true, cx)))
        } else {
            push_button
                .text_color(theme.text_secondary)
                .tooltip(move |_, cx| tooltip(idle_hint, None, cx))
        };
        let body = match self.tab {
            _ if missing => self.no_repository_body(&theme, cx),
            Tab::Shelf => self.shelf_body(&theme, window, cx),
            Tab::Stash => self.stash_body(&theme, window, cx),
            Tab::Commit => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(self.changelist_row(&theme, cx))
                .child(self.tree_toolbar(&theme, cx))
                .child(
                    scrollable(
                        "commit-files",
                        &self.scroll_files,
                        div()
                            .id("commit-files")
                            .flex()
                            .flex_col()
                            .pt(px(SPACE_S))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll_files)
                            .children(rows)
                            .when(visible == 0, |this| {
                                this.items_center()
                                    .justify_center()
                                    .text_color(theme.text_secondary)
                                    .child("No changes")
                            }),
                        &theme,
                        window,
                        cx,
                    )
                    .flex_1()
                    .min_h_0(),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .gap(px(SPACE_M))
                        .p(px(SPACE_M))
                        .child(
                            div()
                                .h(px(MESSAGE_HEIGHT))
                                .p(px(SPACE_M))
                                .rounded(px(CONTROL_RADIUS))
                                .border_1()
                                .border_color(theme.popup_border)
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .text_color(if message_empty {
                                    theme.text_secondary
                                } else {
                                    theme.text
                                })
                                .children(text_field_lines_hinted(
                                    FieldMouse::with_edit(
                                        cx,
                                        |this| Some(&mut this.message),
                                        |this, cx| this.flush_message(cx),
                                    ),
                                    "commit-message",
                                    &self.message,
                                    theme.text,
                                    theme.text,
                                    theme.selection,
                                    theme.caret,
                                    MESSAGE_LINE_HEIGHT,
                                    message_shown,
                                    FieldHint {
                                        text: "Commit Message",
                                        color: theme.text_secondary,
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(commit_button.flex_none())
                                .child(push_button.flex_none()),
                        ),
                )
                .into_any_element(),
        };
        island(&theme)
            .id(if self.embedded {
                "commit-panel-local"
            } else {
                "commit-panel"
            })
            .debug_selector(|| {
                if self.embedded {
                    "commit-panel-local".to_owned()
                } else {
                    "commit-panel".to_owned()
                }
            })
            .key_context("CommitPanel ToolWindow")
            .track_focus(&self.focus)
            .group(GROUP)
            .h_full()
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)))
            .on_action(
                cx.listener(|this, _: &RevertSelected, window, cx| {
                    this.revert_selected(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleAmend, _, cx| this.toggle_amend(cx)))
            .on_action(cx.listener(|this, _: &MessageHistory, window, cx| {
                this.show_message_history(this.popup_anchor(window), cx)
            }))
            .on_action(cx.listener(|this, _: &MoveToChangelist, window, cx| {
                this.show_move_menu(this.popup_anchor(window), cx)
            }))
            .on_action(cx.listener(|this, _: &SetActiveChangelist, window, cx| {
                this.show_changelist_menu(this.popup_anchor(window), cx)
            }))
            .on_action(
                cx.listener(|this, _: &Rename, window, cx| this.ask_rename_changelist(window, cx)),
            )
            .on_action(cx.listener(|this, _: &GroupByDirectory, _, cx| {
                this.set_grouping(Grouping::Directory, cx)
            }))
            .on_action(
                cx.listener(|this, _: &GroupByModule, _, cx| {
                    this.set_grouping(Grouping::Module, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ShowCommitOptions, window, cx| {
                this.show_commit_options(this.popup_anchor(window), cx)
            }))
            .on_action(cx.listener(|this, _: &Shelve, _, cx| this.shelve(cx)))
            .on_action(cx.listener(|this, _: &AddToVcs, _, cx| this.add_selected_to_vcs(cx)))
            .on_action(cx.listener(|this, _: &Unshelve, window, cx| this.ask_unshelve(window, cx)))
            .on_action(cx.listener(|this, _: &ShowDiff, window, cx| this.show_diff(window, cx)))
            .children((!self.embedded).then(|| {
                tool_header(head, div(), GROUP, "commit", options, hide, &theme)
                    .debug_selector(|| "commit-header".to_owned())
            }))
            .child(body)
    }
}

/// The diff of a changed submodule pointer: the commits of the submodule between the
/// commit the parent records and the one its working tree has.
struct PointerView {
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    title: String,
    commits: Vec<vcs::Commit>,
    scroll: ScrollHandle,
}

impl PointerView {
    fn open(
        title: String,
        commits: Vec<vcs::Commit>,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let view = cx.new(|cx| Self {
            workspace: weak,
            focus: cx.focus_handle(),
            title,
            commits,
            scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
    }
}

impl Render for PointerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let viewport = window.viewport_size();
        let width = px(620.).min(viewport.width - px(40.));
        let left = (viewport.width - width) / 2.;
        let top = viewport.height * 0.2;
        let rows: Vec<AnyElement> = self
            .commits
            .iter()
            .enumerate()
            .map(|(index, commit)| {
                div()
                    .id(("pointer-commit", index))
                    .debug_selector(move || format!("pointer-commit-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .flex_none()
                    .h(px(ROW_HEIGHT))
                    .px(px(ROW_PADDING_X))
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .font_family(MONO_FONT)
                            .text_color(theme.link)
                            .child(short_commit(&commit.id)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(commit.subject.clone()),
                    )
                    .child(
                        div()
                            .w(px(120.))
                            .flex_none()
                            .text_color(theme.text_secondary)
                            .child(commit.author.clone()),
                    )
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        let shell = surface(&theme)
            .id("submodule-pointer")
            .debug_selector(|| "submodule-pointer".to_owned())
            .key_context("SubmodulePointer")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close(window, cx);
                    cx.stop_propagation();
                }
            }));
        let contents = div()
            .flex()
            .flex_col()
            .gap(px(SPACE_S))
            .p(px(POPUP_PADDING))
            .child(
                scrollable(
                    "pointer-commits",
                    &self.scroll,
                    div()
                        .id("pointer-commits")
                        .flex()
                        .flex_col()
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(rows)
                        .when(empty, |this| {
                            this.text_color(theme.text_secondary).child("No commits")
                        }),
                    &theme,
                    window,
                    cx,
                )
                .max_h(px(420.)),
            );
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "submodule-pointer",
                title: self.title.clone().into(),
                extra: None,
                place: DialogPlace {
                    left: f32::from(left),
                    top: f32::from(top),
                    width: f32::from(width),
                    height: None,
                },
                min: (360., 160.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{CommitProblem, OpenFile, prepare_commit, prepare_commit_with};

    fn open(path: &str, relative: &str, dirty: bool) -> OpenFile {
        OpenFile {
            path: PathBuf::from(path),
            relative: relative.into(),
            dirty,
        }
    }

    #[test]
    fn unsaved_files_of_the_commit_are_saved_before_it() {
        let paths = vec!["src/a.txt".to_string(), "src/b.txt".to_string()];
        let open = vec![
            open("C:/repo/src/a.txt", "src/a.txt", true),
            open("C:/repo/src/b.txt", "src/b.txt", false),
            open("C:/repo/src/c.txt", "src/c.txt", true),
        ];
        let mut saved = Vec::new();

        let request = prepare_commit("  Fix the build  ", &paths, open, |path| {
            saved.push(path.to_path_buf());
            Ok(())
        })
        .unwrap();

        assert_eq!(saved, [PathBuf::from("C:/repo/src/a.txt")]);
        assert_eq!(request.message, "Fix the build");
        assert_eq!(request.paths, paths);
        assert!(!request.amend);
    }

    #[test]
    fn a_failed_save_stops_the_commit_before_git() {
        let paths = vec!["src/a.txt".to_string(), "src/b.txt".to_string()];
        let open = vec![
            open("C:/repo/src/a.txt", "src/a.txt", true),
            open("C:/repo/src/b.txt", "src/b.txt", true),
        ];
        let mut saved = Vec::new();

        let result = prepare_commit("Fix the build", &paths, open, |path| {
            saved.push(path.to_path_buf());
            Err("disk is full".into())
        });

        assert_eq!(result, Err(CommitProblem::Save("disk is full".into())));
        assert_eq!(saved, [PathBuf::from("C:/repo/src/a.txt")]);
    }

    #[test]
    fn an_empty_message_or_no_files_saves_nothing() {
        let mut no_save = |_: &Path| -> Result<(), String> { panic!("nothing may be saved") };

        assert_eq!(
            prepare_commit("  ", &["a".to_string()], Vec::new(), &mut no_save),
            Err(CommitProblem::NoMessage)
        );
        assert_eq!(
            prepare_commit(
                "Done",
                &[],
                vec![open("C:/repo/a", "a", true)],
                &mut no_save
            ),
            Err(CommitProblem::NoFiles)
        );
        assert_eq!(
            CommitProblem::NoMessage.text(),
            "Write a commit message first"
        );
        assert_eq!(CommitProblem::NoFiles.text(), "Tick at least one file");
    }

    #[test]
    fn amend_without_files_needs_a_message_that_differs() {
        let mut no_save = |_: &Path| -> Result<(), String> { panic!("nothing may be saved") };

        assert_eq!(
            prepare_commit_with("base", &[], Vec::new(), true, Some("base"), &mut no_save),
            Err(CommitProblem::NothingToAmend)
        );
        assert_eq!(
            prepare_commit_with("base", &[], Vec::new(), true, None, &mut no_save),
            Err(CommitProblem::NothingToAmend),
            "a message of the last commit that is not known changes nothing"
        );
        let request =
            prepare_commit_with(" new ", &[], Vec::new(), true, Some("base"), &mut no_save)
                .unwrap();
        assert_eq!(request.message, "new");
        assert!(request.amend && request.paths.is_empty());
        assert_eq!(
            prepare_commit_with("new", &[], Vec::new(), false, Some("base"), &mut no_save),
            Err(CommitProblem::NoFiles)
        );
        assert_eq!(
            CommitProblem::NothingToAmend.text(),
            "Change the message or tick a file"
        );
    }
}
