use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::rebase;
use crate::temp::{TempFolder, write_private};
use crate::{
    BlobReader, Change, GitRunner, Hunk, RebasePlan, RebaseReport, SegmentKind, Status, line_hunks,
    merge, parse_ignored, parse_status,
};

const FIELD: char = '\u{1f}';
const RECORD: char = '\u{1e}';
pub(crate) const LOG_FORMAT: &str = "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%s%x1f%cn%x1e";
const BRANCH_FORMAT: &str =
    "--format=%(HEAD)%1f%(refname)%1f%(objectname)%1f%(upstream:short)%1f%(upstream:track)%1e";
const LABEL_FORMAT: &str = "--format=%(HEAD)%1f%(refname)%1f%(objectname)%1f%(*objectname)%1e";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// `main` or `origin/main`.
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub head: String,
    pub upstream: Option<String>,
    /// Commits the branch has that the upstream does not, as `%(upstream:track)` counts.
    pub ahead: u32,
    pub behind: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// Seconds since 1970.
    pub time: i64,
    pub subject: String,
    /// The name of the person who made the commit, which differs from the author after
    /// an amend or a rebase by another person.
    pub committer: String,
}

/// A file a commit changed and the change the commit made to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitChange {
    /// Relative to the repository root, with `/`. A renamed file has its new name.
    pub path: String,
    pub change: Change,
}

/// What the details pane of the log shows about one commit besides the fields of
/// [`Commit`]: the whole message, the person who committed it and the branches the commit
/// belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitDetails {
    /// The message without its trailing line ends.
    pub message: String,
    /// The name of the person who committed it, which differs from the author after an
    /// amend or a rebase by another person.
    pub committer: String,
    pub committer_email: String,
    /// Seconds since 1970, the time the commit itself was made.
    pub committer_time: i64,
    /// The local and remote branches whose history contains the commit.
    pub branches: Vec<String>,
}

/// A reference the log shows as a label: a local branch, a remote branch or a tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefLabel {
    /// The commit the reference points at.
    pub commit: String,
    /// `main`, `origin/main` or `v0.1.12`.
    pub name: String,
    pub kind: RefKind,
    /// HEAD points at this branch.
    pub current: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitRequest {
    pub message: String,
    /// Relative to the root. Empty means every change.
    pub paths: Vec<String>,
    pub amend: bool,
}

/// A file whose changes the user split into hunks: the hunks listed here stay out of the
/// commit and in the working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialFile {
    /// Relative to the root.
    pub path: String,
    pub excluded: Vec<Hunk>,
}

/// Where Push sends the current branch and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushRequest {
    pub remote: String,
    pub branch: String,
    /// The branch of the remote the commits go to.
    pub destination: String,
    /// The branch gets this remote branch as its upstream, as `-u` does.
    pub set_upstream: bool,
    pub tags: bool,
    pub force: bool,
}

/// Two branches side by side: the commits only one of them has, and the files they
/// differ in. `base` is the branch the user compares with the current one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compare {
    pub only_base: Vec<Commit>,
    pub only_current: Vec<Commit>,
    pub files: Vec<String>,
}

/// The extra switches of the commit options popup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitOptions {
    pub sign_off: bool,
    /// `Name <email>` as `--author` takes it.
    pub author: Option<String>,
}

/// The three versions of a file git left in conflict: the stages of the index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictVersions {
    /// `:1:path`, the common ancestor. `None` when both sides added the file.
    pub base: Option<Vec<u8>>,
    /// The version of the user: `:2:path` (ours) in a merge, `:3:path` in a rebase, where git
    /// stages the commit being replayed as theirs. `None` when the user deleted the file.
    pub yours: Option<Vec<u8>>,
    /// The other side: `:3:path` (theirs) in a merge, `:2:path` in a rebase, where that stage
    /// is the upstream. `None` when the other side deleted the file.
    pub theirs: Option<Vec<u8>>,
}

/// The current text of a file against the last commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    /// Empty for a file the last commit does not have.
    pub base: String,
    /// The version the diff compares against `base`.
    pub current: String,
    pub hunks: Vec<Hunk>,
}

/// One entry of `git stash list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// The number in `stash@{0}`.
    pub index: usize,
    /// The message git wrote, with the branch it names.
    pub message: String,
    /// The branch the changes were stashed on, when the message names it.
    pub branch: Option<String>,
    /// When the stash was made, as git words it: `2 hours ago`.
    pub date: String,
}

/// A command that git left unfinished and that the user has to end or abort.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Operation {
    #[default]
    None,
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

/// What Reset Current Branch to Here does with the index and the working tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResetMode {
    /// Keeps the changes, staged for commit.
    #[default]
    Soft,
    /// Keeps the changes, not staged.
    Mixed,
    /// Throws the changes away.
    Hard,
    /// Keeps the changes and leaves them not staged.
    Keep,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            Self::Soft => "--soft",
            Self::Mixed => "--mixed",
            Self::Hard => "--hard",
            Self::Keep => "--keep",
        }
    }

    /// The line the Reset dialog shows under the name of the mode.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Soft => "Keep all local changes. Changes will be staged for commit.",
            Self::Mixed => "Keep all local changes. Changes will not be staged for commit.",
            Self::Hard => "Discard all local changes.",
            Self::Keep => "Keep all local changes. Staged changes will be unstaged and kept.",
        }
    }

    /// The name of the mode in the menu of git.
    pub fn label(self) -> &'static str {
        match self {
            Self::Soft => "Soft",
            Self::Mixed => "Mixed",
            Self::Hard => "Hard",
            Self::Keep => "Keep",
        }
    }
}

/// How Update Project brings the upstream in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateMode {
    #[default]
    Merge,
    Rebase,
}

/// What Update Project left behind: the operation still going, the files in conflict and
/// the message git wrote for a merge commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateReport {
    pub operation: Operation,
    pub conflicts: Vec<String>,
    pub merge_message: String,
    /// Git is holding the local changes and puts them back when the operation ends.
    pub autostash: bool,
    /// Local changes git could not put back; they wait in this stash.
    pub stash: Option<Stash>,
}

/// Which side of a conflict a file takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictSide {
    Yours,
    Theirs,
}

/// What Revert of a file of a commit left behind, see [`Repository::revert_file_of_commit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRevert {
    /// The working file has the changes of the commit taken back, or had them already.
    Reverted,
    /// Later changes meet the changes of the commit in the same lines. The working file keeps
    /// its text, and the index holds the three versions as the stages of a conflict.
    Conflict,
}

pub struct Repository {
    pub(crate) git: GitRunner,
    pub(crate) root: PathBuf,
    /// Reads of the status, so a test tells the read of the window from the reads of an event.
    pub(crate) status_reads: AtomicU64,
}

impl Repository {
    /// The repository that holds `directory`.
    pub fn open(git: GitRunner, directory: &Path) -> io::Result<Self> {
        let output = git.run(directory, ["rev-parse", "--show-toplevel"])?;
        let root = PathBuf::from(String::from_utf8_lossy(&output).trim());
        Ok(Self {
            git,
            root,
            status_reads: AtomicU64::new(0),
        })
    }

    /// `git init` in `directory`: the folder becomes a repository with no commit yet. Opening
    /// it afterwards is [`Repository::open`]. Blocks, like every call of the runner.
    pub fn init(git: GitRunner, directory: &Path) -> io::Result<()> {
        git.run(directory, ["init"]).map(|_| ())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn git(&self) -> &GitRunner {
        &self.git
    }

    /// How many times the status was read. A test uses it to prove that an idle window does
    /// not ask git at all.
    pub fn status_reads(&self) -> u64 {
        self.status_reads.load(Ordering::Relaxed)
    }

    pub(crate) fn run<const N: usize>(&self, args: [&str; N]) -> io::Result<String> {
        let output = self.git.run(&self.root, args)?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    pub fn status(&self) -> io::Result<Status> {
        self.status_with_ignored(false)
    }

    /// The status of the working tree. With `include_ignored`, the files `.gitignore`
    /// leaves out are listed too, with the `!` code of `git status`.
    pub fn status_with_ignored(&self, include_ignored: bool) -> io::Result<Status> {
        self.status_reads.fetch_add(1, Ordering::Relaxed);
        let mut args = vec![
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
        ];
        if include_ignored {
            args.push("--ignored=traditional");
        }
        Ok(parse_status(&self.git.run(&self.root, args)?))
    }

    /// The files and folders that `.gitignore` leaves out, relative to the root with `/`. A
    /// folder that is ignored as a whole is one path with its slash. This read is apart from
    /// [`Repository::status`]: `--untracked-files=normal` lists an ignored folder once, while the
    /// status with every untracked file would list each file of it.
    pub fn ignored_paths(&self) -> io::Result<Vec<String>> {
        let args = [
            "status",
            "--porcelain=v2",
            "-z",
            "--ignored=traditional",
            "--untracked-files=normal",
        ];
        let output = self.git.run(&self.root, args)?;
        Ok(parse_ignored(&output))
    }

    /// Starts a reader for [`Repository::file_diff`], one per thread that asks.
    pub fn blobs(&self) -> io::Result<BlobReader> {
        BlobReader::start(&self.git, &self.root)
    }

    /// `current` is the text as the editor holds it, with `\n` only.
    pub fn file_diff(
        &self,
        blobs: &mut BlobReader,
        path: &str,
        current: &str,
    ) -> io::Result<FileDiff> {
        self.file_diff_with(blobs, "HEAD", path, current)
    }

    /// Like [`Repository::file_diff`], against `revision` instead of the last commit.
    pub fn file_diff_with(
        &self,
        blobs: &mut BlobReader,
        revision: &str,
        path: &str,
        current: &str,
    ) -> io::Result<FileDiff> {
        let base = blobs
            .read(&format!("{revision}:{path}"))?
            .unwrap_or_default();
        let base = text_core::decode(&base).text;
        let hunks = line_hunks(&base, current);
        Ok(FileDiff {
            base,
            current: current.to_owned(),
            hunks,
        })
    }

    /// The text of `path` at `right` against the same file at `left`, for Compare
    /// Revisions: both sides come from the blobs, so the working tree is not involved.
    pub fn revision_file_diff(
        &self,
        blobs: &mut BlobReader,
        left: &str,
        right: &str,
        path: &str,
    ) -> io::Result<FileDiff> {
        let base = blobs.read(&format!("{left}:{path}"))?.unwrap_or_default();
        let base = text_core::decode(&base).text;
        let current = blobs.read(&format!("{right}:{path}"))?.unwrap_or_default();
        let current = text_core::decode(&current).text;
        let hunks = line_hunks(&base, &current);
        Ok(FileDiff {
            base,
            current,
            hunks,
        })
    }

    /// Takes the chosen files as they are on disk, new and deleted ones too, and nothing
    /// else, whatever the index held before. Returns the new commit.
    pub fn commit(&self, request: &CommitRequest) -> io::Result<String> {
        self.commit_with(request, &CommitOptions::default())
    }

    /// Like [`Repository::commit`], with the switches of the commit options popup.
    pub fn commit_with(
        &self,
        request: &CommitRequest,
        options: &CommitOptions,
    ) -> io::Result<String> {
        let mut add = vec!["add", "-A", "--"];
        add.extend(request.paths.iter().map(String::as_str));
        self.git.run(&self.root, &add)?;
        let mut commit = vec!["commit", "-F", "-"];
        if request.amend {
            commit.push("--amend");
        }
        if options.sign_off {
            commit.push("--signoff");
        }
        let author = options
            .author
            .as_deref()
            .map(str::trim)
            .filter(|author| !author.is_empty());
        if let Some(author) = author {
            commit.push("--author");
            commit.push(author);
        }
        if !request.paths.is_empty() {
            commit.push("--");
            commit.extend(request.paths.iter().map(String::as_str));
        }
        let message = request.message.as_bytes();
        self.git
            .run_with_input(&self.root, &commit, Some(message))?;
        Ok(self.run(["rev-parse", "HEAD"])?.trim().to_owned())
    }

    /// Like [`Repository::commit`], but the files in `partial` take only the hunks the
    /// user left ticked: the patch of those hunks goes into a temporary index, so the
    /// hunks left out stay in the working tree and nothing else is staged. A hunk that no
    /// longer matches the file stops the commit before git writes anything.
    pub fn commit_partial(
        &self,
        request: &CommitRequest,
        options: &CommitOptions,
        partial: &[PartialFile],
    ) -> io::Result<String> {
        if partial.is_empty() {
            return self.commit_with(request, options);
        }
        let head = self.status()?.head.is_some();
        let folder = TempFolder::create("commit")?;
        let index = folder.join("index");
        let env = [("GIT_INDEX_FILE", index.as_os_str())];
        let result = self.commit_partial_with(request, options, partial, head, &env);
        drop(folder);
        result?;
        // The real index follows the new commit for the chosen files: what went into the
        // commit stops showing as a change there, and the hunks left out stay unstaged.
        let mut reset = vec!["reset", "-q", "HEAD", "--"];
        reset.extend(request.paths.iter().map(String::as_str));
        let _ = self.git.run(&self.root, &reset);
        Ok(self.run(["rev-parse", "HEAD"])?.trim().to_owned())
    }

    /// The body of [`Repository::commit_partial`] with the temporary index in `env`.
    fn commit_partial_with(
        &self,
        request: &CommitRequest,
        options: &CommitOptions,
        partial: &[PartialFile],
        head: bool,
        env: &[(&str, &std::ffi::OsStr)],
    ) -> io::Result<()> {
        if head {
            self.run_env_check(&["read-tree", "HEAD"], env)?;
        } else {
            self.run_env_check(&["read-tree", "--empty"], env)?;
        }
        let partial_paths: HashSet<&str> = partial.iter().map(|file| file.path.as_str()).collect();
        let mut add = vec!["add", "-A", "--"];
        for path in &request.paths {
            if !partial_paths.contains(path.as_str()) {
                add.push(path);
            }
        }
        if add.len() > 3 {
            self.run_env_check(&add, env)?;
        }
        let mut blobs = self.blobs()?;
        let mut patch = Vec::new();
        for file in partial {
            if !request.paths.contains(&file.path) || file.excluded.is_empty() {
                continue;
            }
            let base_bytes = blobs.read(&format!("HEAD:{}", file.path))?;
            let base = base_bytes
                .as_ref()
                .map(|bytes| text_core::decode(bytes).text)
                .unwrap_or_default();
            let current = text_core::read_file(&self.root.join(&file.path))?.text;
            let hunks = line_hunks(&base, &current);
            if file
                .excluded
                .iter()
                .any(|excluded| !hunks.contains(excluded))
            {
                return Err(io::Error::other(format!(
                    "the changes of {} changed since the diff was opened; open the diff again",
                    file.path
                )));
            }
            let selected: Vec<Hunk> = hunks
                .iter()
                .filter(|hunk| !file.excluded.contains(hunk))
                .cloned()
                .collect();
            if selected.len() == hunks.len() {
                self.run_env_check(&["add", "-A", "--", file.path.as_str()], env)?;
                continue;
            }
            if selected.is_empty() {
                continue;
            }
            let target = partial_text(&base, &current, &hunks, &selected);
            patch.extend(unified_patch(
                &file.path,
                base_bytes.is_some(),
                &base,
                &target,
            ));
        }
        if !patch.is_empty() {
            let args = ["apply", "--cached", "--whitespace=nowarn"];
            self.run_env_with_input(&args, env, Some(&patch))
                .map_err(|error| {
                    io::Error::other(format!("the chosen changes do not apply: {error}"))
                })?;
        }
        let mut commit = vec!["commit", "-F", "-"];
        if request.amend {
            commit.push("--amend");
        }
        if options.sign_off {
            commit.push("--signoff");
        }
        let author = options
            .author
            .as_deref()
            .map(str::trim)
            .filter(|author| !author.is_empty());
        if let Some(author) = author {
            commit.push("--author");
            commit.push(author);
        }
        self.run_env_with_input(&commit, env, Some(request.message.as_bytes()))
            .map(drop)
    }

    /// Gives the last commit the new message, as an Amend without files does: its tree and
    /// its parents stay, and the index and the working tree are not touched, so a change
    /// that is only there stays out of the commit. Returns the new commit.
    pub fn amend_message(&self, message: &str, options: &CommitOptions) -> io::Result<String> {
        let folder = TempFolder::create("amend")?;
        let index = folder.join("index");
        let env = [("GIT_INDEX_FILE", index.as_os_str())];
        let result = self.amend_message_with(message, options, &env);
        drop(folder);
        result?;
        Ok(self.run(["rev-parse", "HEAD"])?.trim().to_owned())
    }

    /// The body of [`Repository::amend_message`] with the temporary index in `env`.
    fn amend_message_with(
        &self,
        message: &str,
        options: &CommitOptions,
        env: &[(&str, &std::ffi::OsStr)],
    ) -> io::Result<()> {
        self.run_env_check(&["read-tree", "HEAD"], env)?;
        let mut commit = vec!["commit", "--amend", "-F", "-"];
        if options.sign_off {
            commit.push("--signoff");
        }
        let author = options
            .author
            .as_deref()
            .map(str::trim)
            .filter(|author| !author.is_empty());
        if let Some(author) = author {
            commit.push("--author");
            commit.push(author);
        }
        self.run_env_with_input(&commit, env, Some(message.as_bytes()))
            .map(drop)
    }

    /// The whole message of the last commit of the current branch: the subject, the blank
    /// line and the body, without the line ends after it. `None` on a branch with no commit.
    pub fn last_commit_message(&self) -> io::Result<Option<String>> {
        if self.status()?.head.is_none() {
            return Ok(None);
        }
        let message = self.run(["log", "-1", "--format=%B"])?;
        Ok(Some(message.trim_end_matches(['\r', '\n']).to_owned()))
    }

    /// Whether the commit belongs to the user of the repository.
    pub fn is_own_commit(&self, commit: &str) -> io::Result<bool> {
        let email = self.run(["show", "-s", "--format=%ae", commit])?;
        let email = email.trim();
        let configured = self
            .run(["config", "user.email"])
            .map(|email| email.trim().to_owned())
            .unwrap_or_default();
        Ok(!email.is_empty() && email == configured)
    }

    /// Whether the commit is already on a remote branch.
    pub fn is_pushed(&self, commit: &str) -> io::Result<bool> {
        let branches = self.run(["branch", "-r", "--contains", commit])?;
        Ok(!branches.trim().is_empty())
    }

    /// Whether HEAD is the upstream of the current branch or one of its ancestors: the commit
    /// is on the remote branch Push sends it to. Nothing is fetched, and a branch with no
    /// upstream has nothing on a remote through it.
    pub fn head_on_upstream(&self) -> io::Result<bool> {
        Ok(self
            .git
            .run(
                &self.root,
                ["merge-base", "--is-ancestor", "HEAD", "@{upstream}"],
            )
            .is_ok())
    }

    /// Gives the commit another message, as F2 of the log does. The author and the tree
    /// stay; the index of the repository does not take part. Only a commit of the user on
    /// the current branch that no remote has is allowed.
    pub fn reword(&self, commit: &str, message: &str) -> io::Result<()> {
        let message = message.trim();
        if message.is_empty() {
            return Err(io::Error::other("the message is empty"));
        }
        if !self.is_own_commit(commit)? {
            return Err(io::Error::other("the commit belongs to another author"));
        }
        if self.is_pushed(commit)? {
            return Err(io::Error::other("the commit is already pushed"));
        }
        if self
            .git
            .run(&self.root, ["merge-base", "--is-ancestor", commit, "HEAD"])
            .is_err()
        {
            return Err(io::Error::other("the commit is not on the current branch"));
        }
        // A short id from the log is compared with HEAD and named in the todo list in full.
        let full = self
            .run(["rev-parse", "--verify", &format!("{commit}^{{commit}}")])?
            .trim()
            .to_owned();
        let commit = full.as_str();
        let head = self.run(["rev-parse", "HEAD"])?.trim().to_owned();
        if head == commit {
            let folder = TempFolder::create("reword")?;
            let index = folder.join("index");
            let env = [("GIT_INDEX_FILE", index.as_os_str())];
            let base = self.run_env_check(&["read-tree", "HEAD"], &env);
            let result = base.and_then(|()| {
                self.run_env_with_input(
                    &["commit", "--amend", "-F", "-"],
                    &env,
                    Some(message.as_bytes()),
                )
            });
            drop(folder);
            return result.map(drop);
        }
        // A rebase of the user stays theirs: the abort below would throw it away.
        for state in ["rebase-merge", "rebase-apply"] {
            let path = self.run(["rev-parse", "--git-path", state])?;
            if self.root.join(path.trim()).exists() {
                return Err(io::Error::other("a rebase is in progress"));
            }
        }
        // The todo list below is flat, so a merge after the commit would be lost.
        let merges = self.run(["rev-list", "--merges", &format!("{commit}..HEAD")])?;
        if !merges.trim().is_empty() {
            return Err(io::Error::other(
                "a merge commit follows the commit, reword it with git itself",
            ));
        }
        let parent = self.run(["rev-parse", &format!("{commit}^")]);
        let descendants = self.run(["rev-list", "--reverse", &format!("{commit}..HEAD")])?;
        let mut ids = vec![commit.to_owned()];
        ids.extend(
            descendants
                .lines()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
        );
        let mut todo = String::new();
        for (index, id) in ids.iter().enumerate() {
            let subject = self.run(["show", "-s", "--format=%s", id])?;
            let subject = subject.trim().replace(['\r', '\n'], " ");
            let verb = if index == 0 { "reword" } else { "pick" };
            todo.push_str(&format!("{verb} {id} {subject}\n"));
        }
        let folder = TempFolder::create("reword")?;
        let todo_file = folder.join("todo.txt");
        let message_file = folder.join("message.txt");
        write_private(&todo_file, todo.as_bytes())?;
        write_private(&message_file, message.as_bytes())?;
        let mut command = self.git.command(&self.root);
        match &parent {
            Ok(_) => {
                command.args(["rebase", "-i", &format!("{commit}^")]);
            }
            Err(_) => {
                command.args(["rebase", "-i", "--root"]);
            }
        }
        let output = command
            .env("GIT_SEQUENCE_EDITOR", rebase::copy_command(&todo_file))
            .env("GIT_EDITOR", rebase::copy_command(&message_file))
            .output();
        drop(folder);
        match output {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => {
                let _ = self.git.run(&self.root, ["rebase", "--abort"]);
                let stderr = String::from_utf8_lossy(&output.stderr);
                Err(io::Error::other(format!("git: {}", stderr.trim())))
            }
            Err(error) => {
                let _ = self.git.run(&self.root, ["rebase", "--abort"]);
                Err(error)
            }
        }
    }

    fn run_env_check(&self, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> io::Result<()> {
        let mut command = self.git.command(&self.root);
        command.args(args);
        for (name, value) in env {
            command.env(name, value);
        }
        crate::GitRunner::checked(command).map(drop)
    }

    fn run_env_with_input(
        &self,
        args: &[&str],
        env: &[(&str, &std::ffi::OsStr)],
        input: Option<&[u8]>,
    ) -> io::Result<Vec<u8>> {
        let mut command = self.git.command(&self.root);
        command.args(args);
        for (name, value) in env {
            command.env(name, value);
        }
        crate::GitRunner::checked_with_input(command, input).map(|output| output.stdout)
    }

    /// Sends the current branch. A branch with no upstream gets one on the first remote.
    pub fn push(&self) -> io::Result<()> {
        if self.status()?.upstream.is_some() {
            self.run(["push"])?;
            return Ok(());
        }
        let remotes = self.run(["remote"])?;
        let remote = remotes
            .lines()
            .next()
            .ok_or_else(|| io::Error::other("no remote"))?;
        self.git
            .run(&self.root, ["push", "--set-upstream", remote, "HEAD"])?;
        Ok(())
    }

    /// Sends the current branch to its upstream with a lease: the remote branch is replaced
    /// only if it is still where this repository last saw it. Amend uses it for a commit the
    /// upstream already has, after the user agreed to the force push.
    pub fn push_with_lease(&self) -> io::Result<()> {
        self.run(["push", "--force-with-lease"]).map(drop)
    }

    /// The names of the remotes of the repository.
    pub fn remotes(&self) -> io::Result<Vec<String>> {
        let output = self.run(["remote"])?;
        Ok(output
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// The commits of the current branch the remote does not have: what Push sends.
    pub fn outgoing_commits(&self, limit: usize) -> io::Result<Vec<Commit>> {
        let status = self.status()?;
        if status.head.is_none() {
            return Ok(Vec::new());
        }
        match &status.upstream {
            Some(upstream) => self.commits_in(&format!("{upstream}..HEAD"), limit),
            // A branch with no upstream has no remote history to compare with: every
            // commit of the branch that no remote has is on its way.
            None => {
                let limit = format!("--max-count={limit}");
                let output = self.git.run(
                    &self.root,
                    ["log", LOG_FORMAT, &limit, "HEAD", "--not", "--remotes"],
                )?;
                Ok(commits_of(&String::from_utf8_lossy(&output)))
            }
        }
    }

    /// Sends the current branch to the chosen remote branch, with the switches of the
    /// Push window.
    pub fn push_to(&self, request: &PushRequest) -> io::Result<()> {
        let mut args = vec!["push"];
        if request.force {
            args.push("--force-with-lease");
        }
        if request.tags {
            args.push("--tags");
        }
        if request.set_upstream {
            args.push("--set-upstream");
        }
        args.push("--end-of-options");
        args.push(request.remote.as_str());
        let refspec;
        if request.set_upstream && request.destination == request.branch {
            args.push(request.branch.as_str());
        } else {
            refspec = format!(
                "refs/heads/{}:refs/heads/{}",
                request.branch, request.destination
            );
            args.push(refspec.as_str());
        }
        self.git.run(&self.root, &args).map(drop)
    }

    /// Ctrl+T: fetch, then merge the upstream in. Kept for callers that want the default.
    pub fn update(&self) -> io::Result<UpdateReport> {
        self.update_with(UpdateMode::Merge)
    }

    /// Fetches the remote branches without touching the working tree.
    pub fn fetch(&self) -> io::Result<()> {
        self.run(["fetch", "--prune"]).map(drop)
    }

    /// Fetches and brings the upstream in. Git hides the local changes itself
    /// (`--autostash`) and puts them back when the operation ends, even after a restart. A
    /// conflict is not an error: it is in the report with the operation that waits for the
    /// user. Local changes that cannot be put back wait in the reported stash.
    pub fn update_with(&self, mode: UpdateMode) -> io::Result<UpdateReport> {
        self.fetch()?;
        let status = self.status()?;
        if status.upstream.is_none() {
            return Ok(UpdateReport::default());
        }
        let stashes = self.stash_ids()?;
        let result = match mode {
            UpdateMode::Merge => self.run(["merge", "--autostash", "@{upstream}"]),
            UpdateMode::Rebase => self.run(["rebase", "--autostash", "@{upstream}"]),
        };
        self.report_update(result, stashes)
    }

    /// Merges `branch` into the current one, with the local changes stashed around it.
    /// A conflict is in the report with the operation that waits for the user.
    pub fn merge_branch(&self, branch: &str) -> io::Result<UpdateReport> {
        let stashes = self.stash_ids()?;
        let result = self.run(["merge", "--autostash", "--end-of-options", branch]);
        self.report_update(result, stashes)
    }

    /// Replays the current branch onto `branch`, with the local changes stashed around it.
    pub fn rebase_onto(&self, branch: &str) -> io::Result<UpdateReport> {
        let stashes = self.stash_ids()?;
        let result = self.run(["rebase", "--autostash", "--end-of-options", branch]);
        self.report_update(result, stashes)
    }

    /// What a merge or a rebase left behind, whichever way git ended.
    fn report_update(
        &self,
        result: io::Result<String>,
        before: HashSet<String>,
    ) -> io::Result<UpdateReport> {
        let operation = self.operation()?;
        let conflicts = self.conflicts()?;
        // A failed apply of the autostash is a new stash entry, not a failure of git.
        let stash = self.stash_since(&before)?;
        if let Err(error) = result
            && operation == Operation::None
        {
            return Err(match stash {
                Some(stash) => stash_error(error, &stash),
                None => error,
            });
        }
        let merge_message = match operation {
            Operation::Merge => self.merge_message()?,
            _ => String::new(),
        };
        Ok(UpdateReport {
            operation,
            conflicts,
            merge_message,
            autostash: operation != Operation::None && self.autostash()?,
            stash,
        })
    }

    /// Stashes the tracked changes with `message`; an empty message leaves git's own.
    pub fn stash_push(&self, message: &str) -> io::Result<()> {
        let message = message.trim();
        if message.is_empty() {
            self.run(["stash", "push"]).map(drop)
        } else {
            self.run(["stash", "push", "-m", message]).map(drop)
        }
    }

    /// Newest first.
    pub fn stash_list(&self) -> io::Result<Vec<Stash>> {
        Ok(self
            .stash_entries()?
            .into_iter()
            .map(|(_, stash)| stash)
            .collect())
    }

    /// The stashes with the ids of their commits, newest first.
    fn stash_entries(&self) -> io::Result<Vec<(String, Stash)>> {
        let output = self.run([
            "stash",
            "list",
            "--format=%gd%x1f%H%x1f%s%x1f%cr%x1f%gs%x1e",
        ])?;
        let mut entries = Vec::new();
        for record in output.split(RECORD) {
            let mut fields = record.trim_start_matches('\n').split(FIELD);
            let Some(reference) = fields.next().filter(|text| !text.is_empty()) else {
                continue;
            };
            let Some(id) = fields.next().filter(|text| !text.is_empty()) else {
                continue;
            };
            let Some(message) = fields.next() else {
                continue;
            };
            let date = fields.next().unwrap_or_default();
            let reflog = fields.next().unwrap_or_default();
            let Some(index) = stash_index(reference) else {
                continue;
            };
            entries.push((
                id.to_owned(),
                Stash {
                    index,
                    message: message.to_owned(),
                    branch: stash_branch(reflog),
                    date: date.to_owned(),
                },
            ));
        }
        Ok(entries)
    }

    fn stash_ids(&self) -> io::Result<HashSet<String>> {
        Ok(self
            .stash_entries()?
            .into_iter()
            .map(|(id, _)| id)
            .collect())
    }

    /// The newest stash that was not in `before`, if any.
    fn stash_since(&self, before: &HashSet<String>) -> io::Result<Option<Stash>> {
        Ok(self
            .stash_entries()?
            .into_iter()
            .find(|(id, _)| !before.contains(id))
            .map(|(_, stash)| stash))
    }

    /// The stash with this commit id, when git left it behind.
    fn stash_with_id(&self, id: Option<String>) -> io::Result<Option<Stash>> {
        let Some(id) = id else {
            return Ok(None);
        };
        Ok(self
            .stash_entries()?
            .into_iter()
            .find(|(entry, _)| *entry == id)
            .map(|(_, stash)| stash))
    }

    pub fn stash_apply(&self, index: usize) -> io::Result<()> {
        let reference = stash_ref(index);
        self.run(["stash", "apply", reference.as_str()]).map(drop)
    }

    pub fn stash_pop(&self, index: usize) -> io::Result<()> {
        let reference = stash_ref(index);
        self.run(["stash", "pop", reference.as_str()]).map(drop)
    }

    pub fn stash_drop(&self, index: usize) -> io::Result<()> {
        let reference = stash_ref(index);
        self.run(["stash", "drop", reference.as_str()]).map(drop)
    }

    /// Drops every stash of the repository.
    pub fn stash_clear(&self) -> io::Result<()> {
        self.run(["stash", "clear"]).map(drop)
    }

    /// The files a stash holds, against the commit it was made on.
    pub fn stash_changes(&self, index: usize) -> io::Result<Vec<CommitChange>> {
        self.commit_changes(&stash_ref(index))
    }

    /// The text of one file of a stash against the commit it was made on.
    pub fn stash_file_diff(
        &self,
        blobs: &mut BlobReader,
        index: usize,
        path: &str,
    ) -> io::Result<FileDiff> {
        self.commit_file_diff(blobs, &stash_ref(index), path)
    }

    /// Whether git is holding local changes it puts back when the operation ends.
    pub fn autostash(&self) -> io::Result<bool> {
        Ok(self.autostash_id()?.is_some())
    }

    /// The stash commit git keeps for the operation it waits to end.
    fn autostash_id(&self) -> io::Result<Option<String>> {
        for name in [
            "MERGE_AUTOSTASH",
            "rebase-merge/autostash",
            "rebase-apply/autostash",
        ] {
            let Ok(text) = std::fs::read_to_string(self.git_path(name)?) else {
                continue;
            };
            let id = text.trim();
            if !id.is_empty() {
                return Ok(Some(id.to_owned()));
            }
        }
        Ok(None)
    }

    /// `merge --abort` or `rebase --abort`, whichever is going on. Returns the stash when
    /// the local changes did not apply cleanly and still wait there.
    pub fn abort(&self) -> io::Result<Option<Stash>> {
        let autostash = self.autostash_id()?;
        match self.operation()? {
            Operation::Merge => self.run(["merge", "--abort"]).map(drop)?,
            Operation::Rebase => {
                self.run(["rebase", "--abort"]).map(drop)?;
                self.clean_rebase();
            }
            Operation::CherryPick => self.run(["cherry-pick", "--abort"]).map(drop)?,
            Operation::Revert => self.run(["revert", "--abort"]).map(drop)?,
            Operation::None => return Ok(None),
        }
        self.stash_with_id(autostash)
    }

    /// The files git left in conflict, sorted as the status has them.
    pub fn conflicts(&self) -> io::Result<Vec<String>> {
        let status = self.status()?;
        Ok(status
            .files
            .into_iter()
            .filter(|file| file.index == Change::Conflicted || file.worktree == Change::Conflicted)
            .map(|file| file.path)
            .collect())
    }

    /// Takes one side of a conflict and marks the file resolved, as IDEA does. `Yours` is the
    /// user's version: in a rebase git calls the commit being replayed `--theirs` and the
    /// upstream `--ours`, so the flags swap there.
    pub fn accept_side(&self, path: &str, side: ConflictSide) -> io::Result<()> {
        let flag = match (side, self.operation()?) {
            (ConflictSide::Yours, Operation::Rebase) => "--theirs",
            (ConflictSide::Theirs, Operation::Rebase) => "--ours",
            (ConflictSide::Yours, _) => "--ours",
            (ConflictSide::Theirs, _) => "--theirs",
        };
        self.git.run(&self.root, ["checkout", flag, "--", path])?;
        self.mark_resolved(path)
    }

    /// `git add`: the user edited the file by hand.
    pub fn mark_resolved(&self, path: &str) -> io::Result<()> {
        self.git.run(&self.root, ["add", "--", path]).map(drop)
    }

    /// `git add` of files and folders Git does not track yet: they join the index without a
    /// commit. Paths are relative to the root.
    pub fn add_paths(&self, paths: &[String]) -> io::Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = vec!["add", "--"];
        args.extend(paths.iter().map(String::as_str));
        self.git.run(&self.root, args).map(drop)
    }

    /// The three versions of a conflicted file from the index stages, see
    /// [`ConflictVersions`]. A stage the index has no entry for is `None`, as for a file one
    /// side added or deleted.
    pub fn conflict_versions(
        &self,
        blobs: &mut BlobReader,
        path: &str,
    ) -> io::Result<ConflictVersions> {
        let base = blobs.read(&format!(":1:{path}"))?;
        let ours = blobs.read(&format!(":2:{path}"))?;
        let theirs = blobs.read(&format!(":3:{path}"))?;
        if self.operation()? == Operation::Rebase {
            return Ok(ConflictVersions {
                base,
                yours: theirs,
                theirs: ours,
            });
        }
        Ok(ConflictVersions {
            base,
            yours: ours,
            theirs,
        })
    }

    /// Reads `.git/MERGE_MSG`, the message a merge commit starts with.
    pub fn merge_message(&self) -> io::Result<String> {
        let path = self.git_path("MERGE_MSG")?;
        Ok(std::fs::read_to_string(path)
            .unwrap_or_default()
            .trim()
            .to_owned())
    }

    /// Ends a merge with `message`, or continues a rebase, a cherry-pick or a revert. A
    /// merge has to have no conflicts. Returns the stash when the local changes did not
    /// apply cleanly and still wait there.
    pub fn finish(&self, message: &str) -> io::Result<Option<Stash>> {
        let autostash = self.autostash_id()?;
        // A continue asks for the editor of the user. The runner answers with `true` in the
        // environment, which wins over both `-c core.editor=true` and the inherited variable.
        match self.operation()? {
            Operation::Merge => {
                let message = message.trim();
                if message.is_empty() {
                    self.run(["commit", "--no-edit"]).map(drop)?;
                } else {
                    self.git
                        .run_with_input(&self.root, ["commit", "-F", "-"], Some(message.as_bytes()))
                        .map(drop)?;
                }
            }
            Operation::Rebase => {
                self.run(["-c", "core.editor=true", "rebase", "--continue"])
                    .map(drop)?;
                self.clean_rebase();
            }
            Operation::CherryPick => self
                .run(["-c", "core.editor=true", "cherry-pick", "--continue"])
                .map(drop)?,
            Operation::Revert => self
                .run(["-c", "core.editor=true", "revert", "--continue"])
                .map(drop)?,
            Operation::None => return Ok(None),
        }
        self.stash_with_id(autostash)
    }

    /// The files a commit changed, against its first parent.
    pub fn commit_files(&self, commit: &str) -> io::Result<Vec<String>> {
        let line = self.run(["rev-list", "--parents", "-n", "1", commit])?;
        let fields: Vec<&str> = line.split_whitespace().collect();
        let mut args = vec!["diff-tree", "--no-commit-id", "--name-only", "-r"];
        match fields.get(1) {
            Some(parent) => {
                args.push(parent);
                args.push(commit);
            }
            None => {
                args.push("--root");
                args.push(commit);
            }
        }
        let output = self.git.run(&self.root, &args)?;
        Ok(String::from_utf8_lossy(&output)
            .lines()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// The files a commit changed against its first parent, each with its change. Renames
    /// are found, so a moved file is one entry under its new name.
    pub fn commit_changes(&self, commit: &str) -> io::Result<Vec<CommitChange>> {
        let line = self.run(["rev-list", "--parents", "-n", "1", commit])?;
        let fields: Vec<&str> = line.split_whitespace().collect();
        let mut args = vec![
            "diff-tree",
            "--no-commit-id",
            "--name-status",
            "-r",
            "-M",
            "-z",
        ];
        match fields.get(1) {
            Some(parent) => {
                args.push(parent);
                args.push(commit);
            }
            None => {
                args.push("--root");
                args.push(commit);
            }
        }
        let output = self.git.run(&self.root, &args)?;
        // With -z every field ends with a NUL: the change, then the path. A rename or a copy
        // names the old path before the new one, and the new one is the file's path.
        let mut records = output
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty());
        let mut changes = Vec::new();
        while let Some(status) = records.next() {
            let letter = status.first().copied().unwrap_or_default();
            let path = if matches!(letter, b'R' | b'C') {
                records.next();
                records.next()
            } else {
                records.next()
            };
            let Some(path) = path else {
                break;
            };
            changes.push(CommitChange {
                path: String::from_utf8_lossy(path).into_owned(),
                change: Change::from_letter(letter),
            });
        }
        Ok(changes)
    }

    /// The text of `path` at `commit` against its first parent, for the diff popup.
    pub fn commit_file_diff(
        &self,
        blobs: &mut BlobReader,
        commit: &str,
        path: &str,
    ) -> io::Result<FileDiff> {
        let base = blobs
            .read(&format!("{commit}^:{path}"))?
            .unwrap_or_default();
        let base = text_core::decode(&base).text;
        let current = blobs.read(&format!("{commit}:{path}"))?.unwrap_or_default();
        let current = text_core::decode(&current).text;
        let hunks = line_hunks(&base, &current);
        Ok(FileDiff {
            base,
            current,
            hunks,
        })
    }

    /// The log of one file, newest first.
    pub fn file_log(&self, path: &str, limit: usize, skip: usize) -> io::Result<Vec<Commit>> {
        self.log_with(Some(path), limit, skip)
    }

    fn git_path(&self, name: &str) -> io::Result<PathBuf> {
        let output = self.run(["rev-parse", "--git-path", name])?;
        let path = PathBuf::from(output.trim());
        Ok(if path.is_absolute() {
            path
        } else {
            self.root.join(path)
        })
    }

    /// What git waits for: a merge, a rebase, a cherry-pick, a revert, or nothing.
    pub fn operation(&self) -> io::Result<Operation> {
        let rebase = self.git_path("rebase-merge")?;
        if rebase.exists() || self.git_path("rebase-apply")?.exists() {
            return Ok(Operation::Rebase);
        }
        if self.git_path("MERGE_HEAD")?.exists() {
            return Ok(Operation::Merge);
        }
        if self.git_path("CHERRY_PICK_HEAD")?.exists() {
            return Ok(Operation::CherryPick);
        }
        if self.git_path("REVERT_HEAD")?.exists() {
            return Ok(Operation::Revert);
        }
        Ok(Operation::None)
    }

    pub fn branches(&self) -> io::Result<Vec<Branch>> {
        let output = self.run(["for-each-ref", BRANCH_FORMAT, "refs/heads", "refs/remotes"])?;
        let branches = output.split(RECORD).filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split(FIELD);
            let current = fields.next()? == "*";
            let reference = fields.next()?;
            let head = fields.next()?.to_owned();
            let upstream = fields
                .next()
                .filter(|name| !name.is_empty())
                .map(str::to_owned);
            let (ahead, behind) = track_counts(fields.next().unwrap_or_default());
            let (name, remote) = match reference.strip_prefix("refs/heads/") {
                Some(name) => (name, false),
                None => (reference.strip_prefix("refs/remotes/")?, true),
            };
            // `origin/HEAD` only points at another branch.
            if remote && name.ends_with("/HEAD") {
                return None;
            }
            let name = name.to_owned();
            Some(Branch {
                name,
                remote,
                current,
                head,
                upstream,
                ahead,
                behind,
            })
        });
        Ok(branches.collect())
    }

    /// The branches and tags of the repository in one call, for the labels of the log.
    /// The branch HEAD points at is marked current.
    pub fn labels(&self) -> io::Result<Vec<RefLabel>> {
        let output = self.run([
            "for-each-ref",
            LABEL_FORMAT,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])?;
        let labels = output.split(RECORD).filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split(FIELD);
            let current = fields.next()? == "*";
            let reference = fields.next()?;
            let object = fields.next()?;
            // An annotated tag names the tag object; the peeled field is its commit.
            let peeled = fields.next().unwrap_or_default();
            let commit = if peeled.is_empty() { object } else { peeled }.to_owned();
            let (name, kind) = if let Some(name) = reference.strip_prefix("refs/heads/") {
                (name, RefKind::Local)
            } else if let Some(name) = reference.strip_prefix("refs/remotes/") {
                (name, RefKind::Remote)
            } else {
                (reference.strip_prefix("refs/tags/")?, RefKind::Tag)
            };
            // `origin/HEAD` only points at another branch.
            if kind == RefKind::Remote && name.ends_with("/HEAD") {
                return None;
            }
            let name = name.to_owned();
            Some(RefLabel {
                commit,
                name,
                kind,
                current,
            })
        });
        Ok(labels.collect())
    }

    pub fn switch(&self, branch: &str) -> io::Result<()> {
        self.git
            .run(&self.root, ["switch", "--end-of-options", branch])
            .map(drop)
    }

    /// Checks a remote branch out. A local branch of that name is created to track it,
    /// or, when it exists already, simply checked out.
    pub fn checkout_remote(&self, branch: &str) -> io::Result<()> {
        let local = branch.split_once('/').map_or(branch, |(_, name)| name);
        let reference = format!("refs/heads/{local}");
        if self
            .run(["rev-parse", "--verify", "--quiet", &reference])
            .is_ok()
        {
            return self.switch(local);
        }
        self.run([
            "switch",
            "--create",
            local,
            "--track",
            "--end-of-options",
            branch,
        ])
        .map(drop)
    }

    pub fn create_branch(&self, name: &str, start: &str) -> io::Result<()> {
        self.git
            .run(
                &self.root,
                ["switch", "-c", name, "--end-of-options", start],
            )
            .map(drop)
    }

    /// Only a branch that is merged, as `git branch -d` does.
    pub fn delete_branch(&self, name: &str) -> io::Result<()> {
        self.git
            .run(&self.root, ["branch", "-d", "--end-of-options", name])
            .map(drop)
    }

    /// Deletes a branch that is not merged, as the Force Delete button does.
    pub fn force_delete_branch(&self, name: &str) -> io::Result<()> {
        self.git
            .run(&self.root, ["branch", "-D", "--end-of-options", name])
            .map(drop)
    }

    /// Puts a deleted branch back at the commit it pointed at.
    pub fn restore_branch(&self, name: &str, id: &str) -> io::Result<()> {
        self.git
            .run(&self.root, ["branch", "--end-of-options", name, id])
            .map(drop)
    }

    /// The commit a local branch points at, for the Restore of a deleted one.
    pub fn branch_head(&self, name: &str) -> io::Result<String> {
        Ok(self
            .run(["rev-parse", "--verify", &format!("refs/heads/{name}")])?
            .trim()
            .to_owned())
    }

    /// Whether every commit of the branch is already on the current one.
    pub fn is_branch_merged(&self, name: &str) -> io::Result<bool> {
        Ok(self
            .git
            .run(&self.root, ["merge-base", "--is-ancestor", name, "HEAD"])
            .is_ok())
    }

    /// Deletes a branch on its remote, as Delete of a remote branch does.
    pub fn delete_remote_branch(&self, remote: &str, branch: &str) -> io::Result<()> {
        self.git
            .run(
                &self.root,
                ["push", "--delete", "--end-of-options", remote, branch],
            )
            .map(drop)
    }

    /// Gives a local branch another name, keeping the one checked out current.
    pub fn rename_branch(&self, from: &str, to: &str) -> io::Result<()> {
        self.git
            .run(&self.root, ["branch", "-m", "--end-of-options", from, to])
            .map(drop)
    }

    /// Takes the named files back to the state of the last commit. A file the last
    /// commit does not have is only unstaged and stays on disk, as IDEA's Rollback does
    /// by default. Other files of the working tree stay as they are.
    pub fn revert_paths(&self, paths: &[String]) -> io::Result<()> {
        let status = self.status()?;
        let head = status.head.is_some();
        for path in paths {
            let file = status.files.iter().find(|file| &file.path == path);
            let added = file.is_some_and(|file| {
                file.index == Change::Added || file.worktree == Change::Untracked
            });
            if added {
                // A file the last commit does not have: unstage it, keep its text.
                if head && file.is_some_and(|file| file.index == Change::Added) {
                    self.git.run(&self.root, ["reset", "-q", "--", path])?;
                }
                continue;
            }
            if head {
                self.git.run(&self.root, ["checkout", "HEAD", "--", path])?;
            }
        }
        Ok(())
    }

    /// Newest first, `skip` for the next page.
    pub fn log(&self, limit: usize, skip: usize) -> io::Result<Vec<Commit>> {
        self.log_with(None, limit, skip)
    }

    fn log_with(&self, path: Option<&str>, limit: usize, skip: usize) -> io::Result<Vec<Commit>> {
        if self.status()?.head.is_none() {
            return Ok(Vec::new());
        }
        let limit = format!("--max-count={limit}");
        let skip = format!("--skip={skip}");
        // A parent always follows its children, so the graph of the window has no line
        // that has to go back up.
        let mut args = vec!["log", LOG_FORMAT, "--topo-order", &limit, &skip];
        if let Some(path) = path {
            args.push("--");
            args.push(path);
        }
        let output = self.git.run(&self.root, &args)?;
        Ok(commits_of(&String::from_utf8_lossy(&output)))
    }

    /// The log of one branch or tag, newest first, `skip` for the next page.
    pub fn log_ref(&self, revision: &str, limit: usize, skip: usize) -> io::Result<Vec<Commit>> {
        let limit = format!("--max-count={limit}");
        let skip = format!("--skip={skip}");
        let output = self.run(["log", LOG_FORMAT, "--topo-order", &limit, &skip, revision])?;
        Ok(commits_of(&output))
    }

    /// The whole message of a commit, the person who committed it and the branches whose
    /// history contains it, for the details pane of the log. The message, which may hold
    /// any text, comes after the fields of the committer, so the fields are one record of
    /// their own.
    pub fn commit_details(&self, commit: &str) -> io::Result<CommitDetails> {
        let output = self.run(["show", "-s", "--format=%cn%x1f%ce%x1f%ct%x1e%B", commit])?;
        let (fields, message) = output.split_once(RECORD).unwrap_or(("", output.as_str()));
        let mut fields = fields.split(FIELD);
        let committer = fields.next().unwrap_or_default().to_owned();
        let committer_email = fields.next().unwrap_or_default().to_owned();
        let committer_time = fields.next().and_then(|time| time.trim().parse().ok());
        let branches = self.run([
            "branch",
            "--all",
            "--contains",
            commit,
            "--format=%(refname:short)",
        ])?;
        let mut branches: Vec<String> = branches
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.ends_with("/HEAD"))
            .map(str::to_owned)
            .collect();
        branches.sort();
        branches.dedup();
        Ok(CommitDetails {
            message: message.trim_end_matches(['\r', '\n']).to_owned(),
            committer,
            committer_email,
            committer_time: committer_time.unwrap_or_default(),
            branches,
        })
    }

    /// Takes back the changes `commit` made to `path` in the working tree, as Revert of a
    /// file does. The result is a three-way merge of the working file: the version of the
    /// commit is the base, the version of its parent is theirs and the working file is yours.
    /// Later commits and uncommitted changes in other lines stay. A clean result is written
    /// with the line ends of the file, and the index is left alone. Changes that the commit
    /// and the working file both made leave the file as it is and put the three versions into
    /// the index as the stages of a conflict. A file the commit added, a file that is not text
    /// and a file that is not in the working tree are refused, and nothing is written for them.
    pub fn revert_file_of_commit(&self, commit: &str, path: &str) -> io::Result<FileRevert> {
        let commit = self.run(["rev-parse", "--verify", &format!("{commit}^{{commit}}")])?;
        let commit = commit.trim().to_owned();
        let parent = self
            .run(["rev-parse", "--verify", "--quiet", &format!("{commit}^")])
            .map(|id| id.trim().to_owned())
            .unwrap_or_default();
        if parent.is_empty() {
            return Err(io::Error::other(
                "the first commit has no parent to go back to",
            ));
        }
        let absolute = self.root.join(path);
        let mut blobs = self.blobs()?;
        let base = blobs.read(&format!("{commit}:{path}"))?;
        let theirs = blobs.read(&format!("{parent}:{path}"))?;
        let current = match std::fs::read(&absolute) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        match (base, theirs) {
            (None, None) => Err(io::Error::other(format!(
                "the commit does not change {path}"
            ))),
            (Some(_), None) => Err(io::Error::other(format!(
                "the commit adds {path}, Revert Commit takes it away"
            ))),
            (None, Some(bytes)) => {
                // The commit deleted the file: its text comes back where nothing is in the way.
                if current.is_some() {
                    return Err(io::Error::other(format!(
                        "{path} is in the working tree again, nothing was changed"
                    )));
                }
                let text = text_core::decode(&bytes);
                if !text.lossless {
                    return Err(io::Error::other(format!("{path} is not a text file")));
                }
                text_core::write_file(&absolute, &text.text, &text.format)?;
                Ok(FileRevert::Reverted)
            }
            (Some(base), Some(theirs)) => {
                let Some(yours) = current else {
                    return Err(io::Error::other(format!(
                        "{path} is not in the working tree, nothing was changed"
                    )));
                };
                let base = text_core::decode(&base);
                let theirs = text_core::decode(&theirs);
                let yours_text = text_core::decode(&yours);
                if !(base.lossless && theirs.lossless && yours_text.lossless) {
                    return Err(io::Error::other(format!("{path} is not a text file")));
                }
                let three = merge(&base.text, &yours_text.text, &theirs.text);
                let clean = three
                    .segments
                    .iter()
                    .all(|segment| segment.kind != SegmentKind::Conflict);
                if clean {
                    if three.result != yours_text.text {
                        text_core::write_file(&absolute, &three.result, &yours_text.format)?;
                    }
                    return Ok(FileRevert::Reverted);
                }
                self.stage_conflict(&commit, &parent, path, &yours)?;
                Ok(FileRevert::Conflict)
            }
        }
    }

    /// Puts the three versions of `path` into the index as the stages of a conflict: the
    /// version of `commit` as the base, the working file as the user's version and the
    /// version of `parent` as theirs. The entry of the path is replaced; the working file
    /// is left alone.
    fn stage_conflict(
        &self,
        commit: &str,
        parent: &str,
        path: &str,
        yours: &[u8],
    ) -> io::Result<()> {
        let (Some((mode, base)), Some((_, theirs))) = (
            self.tree_entry(commit, path)?,
            self.tree_entry(parent, path)?,
        ) else {
            return Err(io::Error::other(format!("{path} is not in both versions")));
        };
        let ours =
            self.git
                .run_with_input(&self.root, ["hash-object", "-w", "--stdin"], Some(yours))?;
        let ours = String::from_utf8_lossy(&ours).trim().to_owned();
        let zero = "0000000000000000000000000000000000000000";
        // An entry with mode 0 removes the path from the index, then the three stages follow.
        let stages = format!(
            "0 {zero}\t{path}\n{mode} {base} 1\t{path}\n{mode} {ours} 2\t{path}\n{mode} {theirs} 3\t{path}\n"
        );
        self.git.run_with_input(
            &self.root,
            ["update-index", "--index-info"],
            Some(stages.as_bytes()),
        )?;
        Ok(())
    }

    /// The mode and the blob id of `path` in `revision`, `None` when the revision has no such
    /// file.
    fn tree_entry(&self, revision: &str, path: &str) -> io::Result<Option<(String, String)>> {
        let listed = self.run(["ls-tree", revision, "--", path])?;
        let mut fields = listed.split_whitespace();
        Ok(match (fields.next(), fields.next(), fields.next()) {
            (Some(mode), Some(_kind), Some(id)) => Some((mode.to_owned(), id.to_owned())),
            _ => None,
        })
    }

    /// The commits of a revision range such as `main..feature`, newest first.
    pub fn commits_in(&self, range: &str, limit: usize) -> io::Result<Vec<Commit>> {
        let limit = format!("--max-count={limit}");
        let output = self
            .git
            .run(&self.root, ["log", LOG_FORMAT, &limit, range])?;
        Ok(commits_of(&String::from_utf8_lossy(&output)))
    }

    /// The commits only one of the two branches has, and the files they differ in.
    pub fn compare_with(&self, branch: &str) -> io::Result<Compare> {
        let only_base = self.commits_in(&format!("HEAD..{branch}"), COMPARE_LIMIT)?;
        let only_current = self.commits_in(&format!("{branch}..HEAD"), COMPARE_LIMIT)?;
        let mut files = Vec::new();
        let base = self.run(["merge-base", branch, "HEAD"]).unwrap_or_default();
        let base = base.trim();
        if base.is_empty() {
            self.collect_files(&mut files, &[branch, "HEAD"])?;
        } else {
            self.collect_files(&mut files, &[base, branch])?;
            self.collect_files(&mut files, &[base, "HEAD"])?;
        }
        files.sort();
        files.dedup();
        Ok(Compare {
            only_base,
            only_current,
            files,
        })
    }

    /// The commits only one of the two revisions has, and the files they differ in, for
    /// Compare Revisions of the log. The working tree takes no part in it.
    pub fn compare_revisions(&self, left: &str, right: &str) -> io::Result<Compare> {
        let only_base = self.commits_in(&format!("{right}..{left}"), COMPARE_LIMIT)?;
        let only_current = self.commits_in(&format!("{left}..{right}"), COMPARE_LIMIT)?;
        let mut files = Vec::new();
        self.collect_files(&mut files, &[left, right])?;
        files.sort();
        files.dedup();
        Ok(Compare {
            only_base,
            only_current,
            files,
        })
    }

    /// What the working tree changed against `branch`, for Show Diff with Working Tree.
    pub fn working_tree_compare(&self, branch: &str) -> io::Result<Compare> {
        let only_base = self.commits_in(&format!("HEAD..{branch}"), COMPARE_LIMIT)?;
        let mut files = Vec::new();
        self.collect_files(&mut files, &[branch])?;
        files.sort();
        files.dedup();
        Ok(Compare {
            only_base,
            only_current: Vec::new(),
            files,
        })
    }

    /// Adds the files whose text differs between `revisions`, as git diff names them.
    fn collect_files(&self, files: &mut Vec<String>, revisions: &[&str]) -> io::Result<()> {
        let mut args = vec!["diff", "--name-only", "--no-ext-diff", "--no-textconv"];
        args.extend(revisions.iter().copied());
        let output = self.git.run(&self.root, &args)?;
        let output = String::from_utf8_lossy(&output);
        files.extend(
            output
                .lines()
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_owned),
        );
        Ok(())
    }

    /// Checks out the revision itself, leaving HEAD detached, as Checkout Revision of the
    /// log does. Local changes git cannot keep are an error, as they are for a branch.
    pub fn checkout_commit(&self, commit: &str) -> io::Result<()> {
        self.git
            .run(
                &self.root,
                ["switch", "--detach", "--end-of-options", commit],
            )
            .map(drop)
    }

    /// New Tag of the log: a lightweight tag at `commit`.
    pub fn create_tag(&self, name: &str, commit: &str) -> io::Result<()> {
        self.git
            .run(&self.root, ["tag", "--end-of-options", name, commit])
            .map(drop)
    }

    /// New Branch of the log: a branch at `commit`, checked out when `checkout` is set.
    pub fn branch_from(&self, name: &str, commit: &str, checkout: bool) -> io::Result<()> {
        self.git
            .run(&self.root, ["branch", "--end-of-options", name, commit])?;
        if checkout {
            self.switch(name)?;
        }
        Ok(())
    }

    /// Replays `commits` onto the current branch, the oldest first, as Cherry-Pick does.
    /// A conflict is not an error: it is in the report with `Operation::CherryPick`, which
    /// [`Repository::finish`] or [`Repository::abort`] ends.
    pub fn cherry_pick(&self, commits: &[String]) -> io::Result<UpdateReport> {
        if commits.is_empty() {
            return Err(io::Error::other("no commit is chosen"));
        }
        let before = self.stash_ids()?;
        let mut args = vec!["cherry-pick"];
        let order = self.oldest_first(commits)?;
        args.extend(order.iter().map(String::as_str));
        let result = self
            .git
            .run(&self.root, &args)
            .map(|output| String::from_utf8_lossy(&output).into_owned());
        self.report_update(result, before)
    }

    /// Reverts `commit` with the message git writes itself, as Revert Commit does. A
    /// conflict comes back with `Operation::Revert`.
    pub fn revert_commit(&self, commit: &str) -> io::Result<UpdateReport> {
        let before = self.stash_ids()?;
        let result = self.run(["revert", "--no-edit", "--end-of-options", commit]);
        self.report_update(result, before)
    }

    /// Moves the current branch to `commit`, keeping or throwing the changes away as the
    /// Reset dialog chose.
    pub fn reset(&self, commit: &str, mode: ResetMode) -> io::Result<()> {
        self.git
            .run(
                &self.root,
                ["reset", mode.flag(), "--end-of-options", commit],
            )
            .map(drop)
    }

    /// The commits from the oldest to the newest: the log lists them the other way, and
    /// cherry-pick replays them in this order.
    fn oldest_first(&self, commits: &[String]) -> io::Result<Vec<String>> {
        let mut dated = Vec::with_capacity(commits.len());
        for (position, commit) in commits.iter().enumerate() {
            let time = self.run(["show", "-s", "--format=%ct", commit])?;
            let time: i64 = time.trim().parse().unwrap_or(0);
            dated.push((time, position, commit.clone()));
        }
        // Two commits made in the same second keep their order in time from the parent
        // relation: the log hands them over newest first.
        dated.sort_by(|left, right| {
            left.0.cmp(&right.0).then_with(|| {
                if self.is_ancestor(&left.2, &right.2).unwrap_or(false) {
                    std::cmp::Ordering::Less
                } else if self.is_ancestor(&right.2, &left.2).unwrap_or(false) {
                    std::cmp::Ordering::Greater
                } else {
                    left.1.cmp(&right.1)
                }
            })
        });
        Ok(dated.into_iter().map(|(_, _, commit)| commit).collect())
    }

    /// Whether `older` is on the way to `newer` in the history.
    fn is_ancestor(&self, older: &str, newer: &str) -> io::Result<bool> {
        Ok(self
            .git
            .run(&self.root, ["merge-base", "--is-ancestor", older, newer])
            .is_ok())
    }

    /// The commits from `commit` to HEAD, oldest first, as the Rebase dialog lists them.
    /// The commit has to be on the current branch and the range has to have no merge.
    pub fn rebase_plan(&self, commit: &str) -> io::Result<RebasePlan> {
        rebase::plan(&self.git, &self.root, commit)
    }

    /// Replays the plan onto the commit it starts after, or onto the root, with the local
    /// changes stashed around it. A stop for an edit or a conflict is in the report, not
    /// an error.
    pub fn rebase(&self, plan: &RebasePlan) -> io::Result<RebaseReport> {
        // A rebase that waits for the user reads its messages and the rest of the todo
        // from the folder below, so a second plan must not replace them.
        if self.operation()? != Operation::None {
            return Err(io::Error::other(
                "git waits for another operation to end, continue or abort it first",
            ));
        }
        let folder = self.git_path(rebase::FOLDER)?;
        let todo = rebase::write_todo(plan, &folder)?;
        let before = self.stash_ids()?;
        let mut command = self.git.command(&self.root);
        command.args(["rebase", "--interactive", "--autostash"]);
        match &plan.base {
            Some(base) => {
                command.arg(base);
            }
            None => {
                command.arg("--root");
            }
        }
        let output = command
            .env("GIT_SEQUENCE_EDITOR", rebase::copy_command(&todo))
            // Squash opens the editor for the combined message; the default one is what
            // git itself writes, and no window may wait for a key of the user.
            .env("GIT_EDITOR", "true")
            .output()?;
        let operation = self.operation()?;
        let conflicts = self.conflicts()?;
        if operation == Operation::None {
            rebase::clean(&folder);
            if output.status.success() {
                return Ok(RebaseReport::default());
            }
            return Err(git_failure(&output.stderr));
        }
        let stopped = if conflicts.is_empty() {
            self.stopped_commit()?
        } else {
            None
        };
        if !output.status.success() && conflicts.is_empty() && stopped.is_none() {
            // An `exec` line failed: git waits, the text says why.
            return Err(git_failure(&output.stderr));
        }
        Ok(RebaseReport {
            operation,
            conflicts,
            autostash: self.autostash()?,
            stash: self.stash_since(&before)?,
            stopped,
        })
    }

    /// The commit git stopped an interactive rebase at for an edit.
    fn stopped_commit(&self) -> io::Result<Option<String>> {
        for name in ["rebase-merge/stopped-sha", "rebase-apply/original-commit"] {
            let Ok(text) = std::fs::read_to_string(self.git_path(name)?) else {
                continue;
            };
            let id = text.trim();
            if !id.is_empty() {
                return Ok(Some(id.to_owned()));
            }
        }
        Ok(None)
    }

    /// Removes the todo list and the messages of a rebase that ended. A rebase that still
    /// waits for the user needs them for the `exec` lines of the rest of the todo.
    fn clean_rebase(&self) {
        if self
            .operation()
            .is_ok_and(|operation| operation == Operation::None)
            && let Ok(folder) = self.git_path(rebase::FOLDER)
        {
            rebase::clean(&folder);
        }
    }
}

/// The text of git for a command that failed.
fn git_failure(stderr: &[u8]) -> io::Error {
    io::Error::other(format!("git: {}", String::from_utf8_lossy(stderr).trim()))
}

/// How many commits of each side Compare shows.
const COMPARE_LIMIT: usize = 200;

/// The commits of `git log` output in [`LOG_FORMAT`], newest first.
pub(crate) fn commits_of(output: &str) -> Vec<Commit> {
    output
        .split(RECORD)
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split(FIELD);
            Some(Commit {
                id: fields.next().filter(|id| !id.is_empty())?.to_owned(),
                parents: fields
                    .next()?
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                author: fields.next()?.to_owned(),
                email: fields.next()?.to_owned(),
                time: fields.next()?.parse().ok()?,
                subject: fields.next()?.to_owned(),
                committer: fields
                    .next()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect()
}

/// The ahead and behind counts of `%(upstream:track)`: `[ahead 1, behind 2]`, `[gone]`
/// or empty.
fn track_counts(track: &str) -> (u32, u32) {
    let mut ahead = 0;
    let mut behind = 0;
    let track = track.trim();
    if track.is_empty() {
        return (ahead, behind);
    }
    for part in track.trim_matches(['[', ']']).split(',') {
        let part = part.trim();
        if let Some(count) = part.strip_prefix("ahead ") {
            ahead = count.parse().unwrap_or(0);
        } else if let Some(count) = part.strip_prefix("behind ") {
            behind = count.parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

fn stash_ref(index: usize) -> String {
    format!("stash@{{{index}}}")
}

/// The branch of a stash, from the reflog message git writes: `WIP on main: 1234abcd base`
/// or `On main: my work`. None when the message names no branch.
fn stash_branch(reflog: &str) -> Option<String> {
    let rest = reflog
        .strip_prefix("WIP on ")
        .or_else(|| reflog.strip_prefix("On "))?;
    let (branch, _) = rest.split_once(':')?;
    let branch = branch.trim();
    (!branch.is_empty()).then(|| branch.to_owned())
}

/// The text of `current` with only `selected` hunks of `base`: the lines of the other
/// hunks stay as `base` has them.
fn partial_text(base: &str, current: &str, hunks: &[Hunk], selected: &[Hunk]) -> String {
    let before: Vec<&str> = base.split('\n').collect();
    let after: Vec<&str> = current.split('\n').collect();
    let mut out: Vec<&str> = Vec::new();
    let mut at = 0usize;
    for hunk in hunks {
        if !selected.contains(hunk) {
            continue;
        }
        let start = (hunk.before.start as usize).min(before.len());
        let end = (hunk.before.end as usize).min(before.len());
        if start < at {
            continue;
        }
        out.extend_from_slice(&before[at..start]);
        let first = (hunk.after.start as usize).min(after.len());
        let last = (hunk.after.end as usize).min(after.len());
        out.extend_from_slice(&after[first..last]);
        at = end;
    }
    out.extend_from_slice(&before[at..]);
    out.join("\n")
}

/// The lines of `text` without the empty last element a final line end leaves, and
/// whether the text ends with a line end.
fn physical_lines(text: &str) -> (Vec<&str>, bool) {
    if text.is_empty() {
        return (Vec::new(), false);
    }
    let ends = text.ends_with('\n');
    let mut lines: Vec<&str> = text.split('\n').collect();
    if ends {
        lines.pop();
    }
    (lines, ends)
}

fn patch_name(prefix: &str, path: &str) -> String {
    let quoted = path
        .chars()
        .any(|character| character.is_whitespace() || matches!(character, '"' | '\\'));
    if !quoted {
        return format!("{prefix}{path}");
    }
    let mut name = format!("{prefix}\"");
    for character in path.chars() {
        match character {
            '"' | '\\' => {
                name.push('\\');
                name.push(character);
            }
            '\n' => name.push_str("\\n"),
            '\t' => name.push_str("\\t"),
            _ => name.push(character),
        }
    }
    name.push('"');
    name
}

/// One unified diff of the whole file, so that `git apply --cached` puts the text of a
/// partial commit into the index. `base_exists` false makes the patch an added file.
fn unified_patch(path: &str, base_exists: bool, base: &str, target: &str) -> Vec<u8> {
    if base == target {
        return Vec::new();
    }
    let (old, old_ends) = physical_lines(base);
    let (new, new_ends) = physical_lines(target);
    let hunks = line_hunks(base, target);
    let mut patch = String::new();
    patch.push_str("diff --git ");
    patch.push_str(&patch_name("a/", path));
    patch.push(' ');
    patch.push_str(&patch_name("b/", path));
    patch.push('\n');
    if !base_exists {
        patch.push_str("new file mode 100644\n--- /dev/null\n");
    } else {
        patch.push_str(&format!("--- {}\n", patch_name("a/", path)));
    }
    patch.push_str(&format!("+++ {}\n", patch_name("b/", path)));
    let old_start = if old.is_empty() { 0 } else { 1 };
    let new_start = if new.is_empty() { 0 } else { 1 };
    patch.push_str(&format!(
        "@@ -{old_start},{} +{new_start},{} @@\n",
        old.len(),
        new.len()
    ));
    let mut old_at = 0usize;
    let mut new_at = 0usize;
    let mut push_line = |sign: char, text: &str, old_last: bool, new_last: bool| {
        patch.push(sign);
        patch.push_str(text);
        patch.push('\n');
        let no_eol = (old_last && !old_ends) || (new_last && !new_ends);
        if no_eol {
            patch.push_str("\\ No newline at end of file\n");
        }
    };
    for hunk in &hunks {
        let start = (hunk.before.start as usize).min(old.len());
        let end = (hunk.before.end as usize).min(old.len());
        while old_at < start && new_at < new.len() {
            push_line(
                ' ',
                old[old_at],
                old_at + 1 == old.len(),
                new_at + 1 == new.len(),
            );
            old_at += 1;
            new_at += 1;
        }
        while old_at < end {
            push_line('-', old[old_at], old_at + 1 == old.len(), false);
            old_at += 1;
        }
        let first = (hunk.after.start as usize).min(new.len());
        let last = (hunk.after.end as usize).min(new.len());
        new_at = first.max(new_at);
        while new_at < last {
            push_line('+', new[new_at], false, new_at + 1 == new.len());
            new_at += 1;
        }
    }
    while old_at < old.len() && new_at < new.len() {
        push_line(
            ' ',
            old[old_at],
            old_at + 1 == old.len(),
            new_at + 1 == new.len(),
        );
        old_at += 1;
        new_at += 1;
    }
    patch.into_bytes()
}

/// The original failure plus where git kept the local changes, so the window can say it.
fn stash_error(error: io::Error, stash: &Stash) -> io::Error {
    io::Error::other(format!(
        "{error}; local changes are kept in {}: {}",
        stash_ref(stash.index),
        stash.message
    ))
}

fn stash_index(reference: &str) -> Option<usize> {
    reference
        .strip_prefix("stash@{")?
        .strip_suffix('}')?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_makes_a_folder_a_repository_that_open_finds() {
        let git = GitRunner::from_env().expect("git in PATH");
        let folder = test_support::TempDir::new("repo-init");
        let root = folder.path();
        assert!(
            Repository::open(git.clone(), root).is_err(),
            "a plain folder is no repository"
        );

        Repository::init(git.clone(), root).unwrap();

        assert!(
            root.join(".git").is_dir(),
            "init writes the metadata folder"
        );
        let repository = Repository::open(git, root).unwrap();
        assert!(
            repository.root().join(".git").is_dir(),
            "open finds the repository init made: {:?}",
            repository.root()
        );
    }
}
