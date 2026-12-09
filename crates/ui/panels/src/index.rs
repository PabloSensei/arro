//! The files and symbols of the project, kept current while the window runs. A thread
//! owns the file table: it scans, indexes symbols, watches the disk and tells the window
//! what changed. The window never touches the disk for this.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Instant;

use ::base::perf;
use base::Cancel;
use fs_watch::{FileTable, FsChange, FsWatcher};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use lang_api::SymbolProvider;
use search::{IndexedSymbols, SymbolIndex, SymbolSource, file_symbols, index_files};

/// The folder of the repository metadata, which the file table leaves out.
const GIT_FOLDER: &str = ".git";
/// The loose and packed objects of the repository metadata.
const GIT_OBJECTS_FOLDER: &str = "objects";

/// What the application tells the search about the project: which folders hold build
/// output, which language reads symbols from a file, and further sources of symbols,
/// such as a language server.
#[derive(Clone)]
pub struct SearchSetup {
    pub excludes: Vec<PathBuf>,
    pub symbols_for: fn(&Path) -> Option<&'static dyn SymbolProvider>,
    pub extra_sources: Vec<Arc<SymbolSource>>,
    /// The icons the application reads from the text of the files of one extension. The
    /// index fills them in the background, so a window never reads a file to draw an icon.
    pub content_icons: Option<workspace::ContentIcons>,
}

impl Default for SearchSetup {
    fn default() -> Self {
        Self {
            excludes: Vec::new(),
            symbols_for: |_| None,
            extra_sources: Vec::new(),
            content_icons: None,
        }
    }
}

/// From the index thread to the window.
pub enum IndexEvent {
    /// The list of files is new, after the scan or after changes.
    Files(Arc<Vec<PathBuf>>),
    /// Files that changed on disk, as the table accepted them.
    Disk(Vec<FsChange>),
    /// Every path the watcher reported, including the ones the table leaves out: the
    /// project metadata folder may be ignored by `.gitignore`, and the window still has
    /// to hear about its files.
    Watched(Vec<FsChange>),
    /// The repository metadata under `.git` changed, or the working tree did: the Git
    /// status the window shows is stale. No batch comes with it; the status is one read.
    Repository,
    /// The icons the application reads from the text of files are new, after the scan or
    /// after changes: the tabs and the trees take the icons of their types again.
    Icons,
    /// The keymap file of the settings folder changed on disk.
    Settings,
}

enum Command {
    Disk(Vec<FsChange>),
    /// The settings file the window reads, changed by another program.
    Settings,
    /// The masks of the user changed: walk again with them.
    Ignored(Vec<String>),
    /// Walk again: the window came back to the front.
    Rescan,
    /// The window let the index go: the thread stops and its watchers go with it.
    Stop,
}

/// Held by the window. Cloning shares the same index.
#[derive(Clone)]
pub struct ProjectIndex {
    pub root: Arc<PathBuf>,
    pub symbols: Arc<RwLock<SymbolIndex>>,
    pub sources: Arc<Vec<Arc<SymbolSource>>>,
    commands: Sender<Command>,
    /// Bumped after every new list of files reached the window.
    #[allow(dead_code)]
    files: Arc<AtomicU64>,
    /// Bumped after the symbols of the files in the last list are in the index.
    #[allow(dead_code)]
    symbols_generation: Arc<AtomicU64>,
    /// The last clone stops the thread. Without it the watchers of the closed window
    /// would listen to the folder for the rest of the process.
    _owner: Arc<IndexOwner>,
}

struct IndexOwner(Sender<Command>);

impl Drop for IndexOwner {
    fn drop(&mut self) {
        let _ = self.0.send(Command::Stop);
    }
}

impl ProjectIndex {
    /// Starts the thread without masks, for the tests of the index.
    #[cfg(test)]
    pub fn start(
        root: PathBuf,
        settings: Vec<PathBuf>,
        setup: SearchSetup,
    ) -> (Self, UnboundedReceiver<IndexEvent>) {
        Self::start_with_ignored(root, settings, setup, Vec::new())
    }

    /// Starts the thread. The receiver gives the events for the window to read. A
    /// settings file is watched in its own folder too, so that an edit of another
    /// program reaches the window without a clock. `ignored` holds the masks of the user.
    pub fn start_with_ignored(
        root: PathBuf,
        settings: Vec<PathBuf>,
        setup: SearchSetup,
        ignored: Vec<String>,
    ) -> (Self, UnboundedReceiver<IndexEvent>) {
        let symbols = Arc::new(RwLock::new(SymbolIndex::new()));
        let mut sources: Vec<Arc<SymbolSource>> =
            vec![Arc::new(IndexedSymbols::new(symbols.clone()))];
        sources.extend(setup.extra_sources.iter().cloned());
        let (commands, inbox) = mpsc::channel();
        let (events, outbox) = unbounded();
        let files = Arc::new(AtomicU64::new(0));
        let symbols_generation = Arc::new(AtomicU64::new(0));
        let index = Self {
            root: Arc::new(root.clone()),
            symbols: symbols.clone(),
            sources: Arc::new(sources),
            commands: commands.clone(),
            files: files.clone(),
            symbols_generation: symbols_generation.clone(),
            _owner: Arc::new(IndexOwner(commands.clone())),
        };
        let spawned = thread::Builder::new()
            .name("project-index".to_owned())
            .spawn(move || {
                run(
                    root,
                    settings,
                    setup,
                    ignored,
                    symbols,
                    commands,
                    inbox,
                    events,
                    files,
                    symbols_generation,
                )
            });
        if let Err(error) = spawned {
            eprintln!("the project index did not start: {error}");
        }
        (index, outbox)
    }

    pub fn rescan(&self) {
        let _ = self.commands.send(Command::Rescan);
    }

    /// Takes the file and folder masks of the user; the thread walks the project again.
    pub fn set_ignored(&self, ignored: Vec<String>) {
        let _ = self.commands.send(Command::Ignored(ignored));
    }

    /// How many lists of files the index has published. A test waits for this to grow
    /// instead of waiting for a clock.
    #[allow(dead_code)]
    pub fn files_generation(&self) -> u64 {
        self.files.load(Ordering::Acquire)
    }

    /// How many times the symbols of the files on disk have reached the index. A test
    /// waits for this to grow instead of waiting for a clock.
    #[allow(dead_code)]
    pub fn symbols_generation(&self) -> u64 {
        self.symbols_generation.load(Ordering::Acquire)
    }

    /// The declaration of `name` in the project, for Ctrl+B while the language server is
    /// not ready. The best match of the index wins; the text is read to give the line and
    /// the column a server speaks.
    pub fn locate(&self, name: &str) -> Option<lang_api::SourceSpan> {
        let index = self.symbols.read().ok()?;
        let found = index
            .search(name, |symbol| symbol.name == name, 8)
            .into_iter()
            .next()?;
        let path = found.item.path.clone();
        let text = text_core::read_file(&path).ok()?.text;
        let offset = found.item.symbol.name_range.start.min(text.len());
        let before = &text[..offset];
        let line = before.bytes().filter(|byte| *byte == b'\n').count() as u32;
        let line_start = before.rfind('\n').map_or(0, |index| index + 1);
        let character = text[line_start..offset].encode_utf16().count() as u32;
        let uri = ::platform::CanonPath::new(&path).ok()?.to_uri();
        let point = lang_api::TextPoint { line, character };
        Some(lang_api::SourceSpan {
            uri,
            span: lang_api::TextSpan {
                start: point,
                end: point,
            },
        })
    }
}

/// The index of the window, for scripts and tests that wait for the project to be read.
#[allow(dead_code)]
pub struct ActiveIndex(pub ProjectIndex);

impl ui_kit::Global for ActiveIndex {}

#[allow(clippy::too_many_arguments)]
fn run(
    root: PathBuf,
    settings: Vec<PathBuf>,
    setup: SearchSetup,
    ignored: Vec<String>,
    symbols: Arc<RwLock<SymbolIndex>>,
    commands: Sender<Command>,
    inbox: Receiver<Command>,
    events: UnboundedSender<IndexEvent>,
    files: Arc<AtomicU64>,
    symbols_generation: Arc<AtomicU64>,
) {
    // The watcher starts before the scan: a change made while the project is scanned
    // and indexed waits in the inbox instead of being lost, so an open tab and the
    // tree still see it. A change the scan already saw arrives again, which is harmless.
    let watching = commands.clone();
    let _watcher = FsWatcher::start(&root, move |batch| {
        // A write of a git object is not a change of the working tree: the index and the
        // refs mark the status stale, so these events only add work.
        let batch: Vec<FsChange> = batch
            .into_iter()
            .filter(|change| !is_repository_object(change))
            .collect();
        if !batch.is_empty() {
            let _ = watching.send(Command::Disk(batch));
        }
    })
    .map_err(|error| eprintln!("{} is not watched: {error}", root.display()))
    .ok();
    // The settings folder is outside the project: the files of the user get a watcher of
    // their own, and only those files wake the window.
    let _settings_watcher = settings
        .first()
        .and_then(|file| file.parent())
        .and_then(|folder| {
            // A clean profile has no settings folder yet, and a watcher of a missing
            // folder never starts: the first save would not reach the window until a
            // restart. An empty parent of a relative file is not a folder to make.
            if !folder.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(folder);
            }
            let watched = settings.clone();
            let settings = commands.clone();
            FsWatcher::start(folder, move |batch| {
                let touched: Vec<FsChange> = batch
                    .into_iter()
                    .filter(|change| match change {
                        FsChange::Created(path)
                        | FsChange::Changed(path)
                        | FsChange::Removed(path) => watched.contains(path),
                        // A rescan wakes the keymap and the templates only through a
                        // file that really changed: it must not undo an edit in flight.
                        FsChange::Rescan => false,
                    })
                    .collect();
                if !touched.is_empty() {
                    let _ = settings.send(Command::Settings);
                }
            })
            .map_err(|error| eprintln!("{} is not watched: {error}", folder.display()))
            .ok()
        });
    let started = Instant::now();
    let mut table = match FileTable::scan_with_ignored(&root, setup.excludes.clone(), ignored) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("{} is not scanned: {error}", root.display());
            return;
        }
    };
    perf::observe("index.scan", started.elapsed());
    let publish = |table: &FileTable| {
        perf::set_memory("index.files", table.memory_bytes() as u64);
        let files: Vec<PathBuf> = table
            .files()
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        let _ = events.unbounded_send(IndexEvent::Files(Arc::new(files)));
    };
    publish(&table);
    files.fetch_add(1, Ordering::Release);

    let paths: Vec<PathBuf> = table
        .files()
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    let provider_for = setup.symbols_for;
    let indexed = index_files(&paths, &provider_for, &Cancel::new());
    {
        let mut index = symbols.write().unwrap_or_else(|poison| poison.into_inner());
        for (path, found) in indexed {
            index.update(path, found);
        }
        perf::set_memory("index.symbols", index.memory_bytes() as u64);
    }
    symbols_generation.fetch_add(1, Ordering::Release);
    if let Some(content) = &setup.content_icons {
        read_icons(&table, content);
        let _ = events.unbounded_send(IndexEvent::Icons);
    }

    while let Ok(command) = inbox.recv() {
        // The table drops everything under `.git`, so the raw batch is the only thing that
        // tells the repository metadata changed.
        let metadata = match &command {
            Command::Disk(batch) => batch.iter().any(is_repository_change),
            Command::Settings | Command::Ignored(_) | Command::Rescan | Command::Stop => false,
        };
        let (changes, watched) = match command {
            Command::Disk(batch) => {
                let watched = batch.clone();
                (table.apply(batch), Some(watched))
            }
            Command::Settings => {
                let _ = events.unbounded_send(IndexEvent::Settings);
                continue;
            }
            Command::Ignored(ignored) => (table.set_ignored(ignored), None),
            Command::Rescan => (table.rescan(), Some(vec![FsChange::Rescan])),
            Command::Stop => break,
        };
        if let Some(watched) = watched
            && !watched.is_empty()
        {
            let _ = events.unbounded_send(IndexEvent::Watched(watched));
        }
        let changes = if changes.contains(&FsChange::Rescan) {
            let mut all: Vec<FsChange> = changes
                .into_iter()
                .filter(|change| *change != FsChange::Rescan)
                .collect();
            all.extend(table.rescan());
            all
        } else {
            changes
        };
        if changes.is_empty() {
            if metadata {
                let _ = events.unbounded_send(IndexEvent::Repository);
            }
            continue;
        }
        refresh_symbols(&changes, &symbols, setup.symbols_for);
        let icons_touched = setup.content_icons.as_ref().is_some_and(|content| {
            changes.iter().any(|change| match change {
                FsChange::Created(path) | FsChange::Changed(path) | FsChange::Removed(path) => {
                    content.is_for(path)
                }
                FsChange::Rescan => false,
            })
        });
        if icons_touched && let Some(content) = &setup.content_icons {
            refresh_icons(&changes, content, &root);
            let _ = events.unbounded_send(IndexEvent::Icons);
        }
        {
            let index = symbols.read().unwrap_or_else(|poison| poison.into_inner());
            perf::set_memory("index.symbols", index.memory_bytes() as u64);
        }
        symbols_generation.fetch_add(1, Ordering::Release);
        publish(&table);
        files.fetch_add(1, Ordering::Release);
        let _ = events.unbounded_send(IndexEvent::Disk(changes));
        // A change of the working tree changes the status as well.
        let _ = events.unbounded_send(IndexEvent::Repository);
    }
}

/// Whether the change is a file of `.git/objects`. The working tree and the status do
/// not follow them, and a fetch writes thousands of them.
fn is_repository_object(change: &FsChange) -> bool {
    match change {
        FsChange::Created(path) | FsChange::Changed(path) | FsChange::Removed(path) => {
            let mut parts = path.components();
            while let Some(part) = parts.next() {
                if part.as_os_str() == GIT_FOLDER
                    && parts
                        .next()
                        .is_some_and(|part| part.as_os_str() == GIT_OBJECTS_FOLDER)
                {
                    return true;
                }
            }
            false
        }
        FsChange::Rescan => false,
    }
}

/// Whether a batch touches the metadata of a repository.
fn is_repository_change(change: &FsChange) -> bool {
    match change {
        FsChange::Rescan => true,
        FsChange::Created(path) | FsChange::Changed(path) | FsChange::Removed(path) => {
            path.components().any(|part| part.as_os_str() == GIT_FOLDER)
        }
    }
}

/// Reads the icon of the files the application names by their text, once at the start:
/// the read runs on this thread, never in a frame.
fn read_icons(table: &FileTable, content: &workspace::ContentIcons) {
    for entry in table.files() {
        if !content.is_for(&entry.path) {
            continue;
        }
        match text_core::read_file(&entry.path) {
            Ok(file) => content.set(table.root(), &entry.path, &file.text),
            Err(_) => content.remove(table.root(), &entry.path),
        }
    }
}

/// Reads the icons of the files that changed and forgets the ones that left.
fn refresh_icons(changes: &[FsChange], content: &workspace::ContentIcons, root: &Path) {
    for change in changes {
        match change {
            FsChange::Created(path) | FsChange::Changed(path) => {
                if !content.is_for(path) {
                    continue;
                }
                match text_core::read_file(path) {
                    Ok(file) => content.set(root, path, &file.text),
                    Err(_) => content.remove(root, path),
                }
            }
            FsChange::Removed(path) => content.remove(root, path),
            FsChange::Rescan => {}
        }
    }
}

fn refresh_symbols(
    changes: &[FsChange],
    symbols: &RwLock<SymbolIndex>,
    provider_for: fn(&Path) -> Option<&'static dyn SymbolProvider>,
) {
    for change in changes {
        match change {
            FsChange::Created(path) | FsChange::Changed(path) => {
                // Read first, the lock is only for the swap.
                let found = file_symbols(path, &provider_for);
                if let Some(found) = found {
                    let mut index = symbols.write().unwrap_or_else(|poison| poison.into_inner());
                    index.update(path.clone(), found);
                }
            }
            FsChange::Removed(path) => {
                let mut index = symbols.write().unwrap_or_else(|poison| poison.into_inner());
                index.remove(path);
            }
            FsChange::Rescan => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    #[cfg(windows)]
    use std::path::PathBuf;

    use futures_channel::mpsc::UnboundedReceiver;

    #[cfg(windows)]
    use super::{FsChange, is_repository_object};
    use super::{IndexEvent, ProjectIndex, SearchSetup};

    #[cfg(windows)]
    #[test]
    fn object_files_of_the_metadata_are_left_out() {
        let change = |path: &str| FsChange::Changed(PathBuf::from(path));

        assert!(is_repository_object(&change(
            r"C:\p\.git\objects\ab\cdef0123"
        )));
        assert!(!is_repository_object(&change(r"C:\p\.git\HEAD")));
        assert!(!is_repository_object(&change(r"C:\p\.git\refs\heads\main")));
        assert!(!is_repository_object(&change(r"C:\p\src\objects\Main.txt")));
    }

    /// Runs until `check` accepts an event the index thread sends. The clock only keeps
    /// a broken test from hanging the run.
    fn wait_for_event(
        events: &mut UnboundedReceiver<IndexEvent>,
        what: &str,
        mut check: impl FnMut(&IndexEvent) -> bool,
    ) {
        let started = Instant::now();
        loop {
            while let Ok(event) = events.try_recv() {
                if check(&event) {
                    return;
                }
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "the test waited for {what} in vain"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A clean profile has no settings folder, and the settings watcher of the index
    /// still has to start and see the first save.
    #[test]
    fn a_missing_settings_folder_is_created_and_watched() {
        let root = test_support::TempDir::new("index-settings-root");
        let profile = test_support::TempDir::new("index-settings-profile");
        // The watcher of macOS reports the canonical path, and the folder of a test may
        // sit behind a link, so the settings file is named after the canonical one.
        let profile = std::fs::canonicalize(profile.path()).expect("the profile folder");
        let folder = profile.join("Arro");
        let file = folder.join("settings.json");
        assert!(!folder.exists());

        let (_index, mut events) = ProjectIndex::start(
            root.path().to_path_buf(),
            vec![file.clone()],
            SearchSetup::default(),
        );
        wait_for_event(&mut events, "the file index", |event| {
            matches!(event, IndexEvent::Files(_))
        });
        assert!(folder.is_dir(), "the settings folder is not created");

        std::fs::write(&file, "{}").expect("the settings file");
        wait_for_event(&mut events, "the settings change", |event| {
            matches!(event, IndexEvent::Settings)
        });
    }
}
