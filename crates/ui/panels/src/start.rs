//! The window without a project: the Projects tab with the recent projects, their search and
//! their menu, the Customize tab with the theme and the interface scale, and the windows of
//! New Project and Get from VCS. A project opens in a window of its own, a program of its own.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use ::base::Cancel;

use project_model::scaffold::{self, Generator};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
use workspace::{
    OpenRequests, Request, Settings, StartContext, UI_SCALE_STEP, spawn_path_taking_over,
};

use crate::new_project::{NewProject, Plan, Step};
use crate::prompt::TextField;
use crate::tree_ops::check_name;

/// The generators of the wizard, made when the form opens: the application supplies
/// them, because a neutral crate knows no language and no build tool.
pub type Generators = Arc<dyn Fn() -> Vec<Arc<dyn Generator>> + Send + Sync>;

static GENERATORS: OnceLock<Generators> = OnceLock::new();

/// Registers the generators the application offers in New Project.
pub fn set_generators(generators: Generators) {
    let _ = GENERATORS.set(generators);
}

fn registered_generators() -> Vec<Arc<dyn Generator>> {
    GENERATORS.get().map(|make| make()).unwrap_or_default()
}

/// A kind of new project. The application gives the list: neutral crates know no build tool.
#[derive(Clone)]
pub struct ProjectTemplate {
    pub label: &'static str,
    /// The files of a project of that name, as paths inside its folder and their text.
    pub files: fn(&str) -> Vec<(String, String)>,
}

/// The folder a clone goes into: the last part of the address without `.git`.
pub fn clone_folder_name(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches(['/', '\\']);
    let last = url.rsplit(['/', '\\', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    check_name(name).ok().map(|()| name.to_string())
}

/// The folder a clone of `url` goes into under `directory`: the last part of the address.
pub fn clone_target(url: &str, directory: &str) -> Option<PathBuf> {
    let name = clone_folder_name(url)?;
    Some(PathBuf::from(directory.trim()).join(name))
}

/// Writes the files of a new project into `folder`, which must not exist. Blocks.
pub fn write_project(folder: &Path, files: &[(String, String)]) -> std::io::Result<()> {
    if folder.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("{} already exists", folder.display()),
        ));
    }
    for (relative, text) in files {
        let path = folder.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)?;
    }
    Ok(())
}

/// Writes the layout the window of a new project opens with: the first file and the place
/// of its caret. The program of the project reads it as the saved layout of the project,
/// so the file is open in the first frame. Blocks, so the start screen calls it off its
/// own thread, before the program starts.
fn write_opening(state_dir: &Path, folder: &Path, file: &Path, line: usize, column: usize) {
    let Ok(store) = store::Store::open(&state_dir.join(workspace::STATE_DATABASE)) else {
        return;
    };
    let mut layout = workspace::Layout::default();
    layout.panes.push(workspace::PaneState {
        tabs: vec![file.to_path_buf()],
        active: 0,
        carets: vec![(line, column)],
        pinned: Vec::new(),
    });
    let Ok(json) = serde_json::to_string(&layout) else {
        return;
    };
    let _ = workspace::save_layout(&store, &project_root(folder), &json);
}

/// The folder of a project as the program that opens it spells the path: the canonical
/// path without the prefix of Windows. That is the key of the saved layout.
fn project_root(folder: &Path) -> PathBuf {
    let full = std::fs::canonicalize(folder)
        .or_else(|_| std::path::absolute(folder))
        .unwrap_or_else(|_| folder.to_path_buf());
    let text = full.to_string_lossy();
    text.strip_prefix("\\\\?\\")
        .map_or(full.clone(), PathBuf::from)
}

/// The name of a project: the last part of its folder.
fn project_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The letters of a project badge: the first letter of the first two words of the name.
fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => name.chars().take(1).collect(),
        [one] => one.chars().take(2).collect(),
        [first, second, ..] => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect(),
    };
    letters.to_uppercase()
}

/// The background of a project badge. A name has the same colour every time it is shown.
fn badge_color(name: &str) -> Hsla {
    let hash = name.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    hsla((hash % 360) as f32 / 360., 0.45, 0.42, 1.)
}

/// The folder as the list shows it: under the home folder it starts with `~`.
fn shown_path(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
    }
}

/// Whether a project stays in the list while the search holds `query`: its name or its
/// folder holds the text, whatever the case.
fn matches(path: &Path, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || project_name(path).to_lowercase().contains(&query)
        || path.display().to_string().to_lowercase().contains(&query)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Home,
    New,
    Clone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Active {
    Name,
    Location,
    Url,
}

/// The pages of the welcome window, one per tab of its left column.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Projects,
    Customize,
}

/// The rows of the menu of a project, in the order they stand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuPick {
    Open,
    Reveal,
    CopyPath,
    Remove,
}

const MENU_PICKS: [MenuPick; 4] = [
    MenuPick::Open,
    MenuPick::Reveal,
    MenuPick::CopyPath,
    MenuPick::Remove,
];

fn pick_label(pick: MenuPick) -> &'static str {
    match pick {
        MenuPick::Open => "Open",
        MenuPick::Reveal if cfg!(target_os = "macos") => "Show in Finder",
        MenuPick::Reveal => "Show in Explorer",
        MenuPick::CopyPath => "Copy Path",
        MenuPick::Remove => "Remove from Recent Projects",
    }
}

/// The menu of a project, opened by its button or by a right click under the pointer.
struct ProjectMenu {
    path: PathBuf,
    position: Point<Pixels>,
    state: MenuState,
    geometry: MenuGeometry,
}

/// The width of the column with the tabs of the welcome window.
const LEFT_COLUMN: f32 = 184.;
/// One row of a recent project: the badge, the name and the folder.
const RECENT_HEIGHT: f32 = 44.;
const BADGE_SIZE: f32 = 32.;

pub struct StartScreen {
    recent: Vec<PathBuf>,
    state_dir: PathBuf,
    /// The folder of the settings file. `None` for a screen that writes no settings.
    settings_dir: Option<PathBuf>,
    templates: Vec<ProjectTemplate>,
    generators: Vec<Arc<dyn Generator>>,
    pub(crate) wizard: NewProject,
    mode: Mode,
    template: usize,
    active: Active,
    pub(crate) name: TextField,
    pub(crate) location: TextField,
    url: TextField,
    message: Option<SharedString>,
    busy: bool,
    /// A window opened for a dialog closes instead of showing the start screen.
    standalone: bool,
    /// The welcome window a dialog was opened from: it closes too once a project opens.
    parent: Option<WindowHandle<StartScreen>>,
    /// The dialogs this welcome window opened, by mode: a click on New Project or Get from
    /// VCS focuses the dialog that is open already.
    dialogs: Vec<(Mode, AnyWindowHandle)>,
    focus: FocusHandle,
    /// The look of the system while Sync with OS is on.
    appearance: Option<Subscription>,
    page: Page,
    /// The search of the Projects tab.
    query: TextField,
    /// The row the keys are on, among the projects the search shows.
    selected: usize,
    menu: Option<ProjectMenu>,
    /// The list of themes of the Customize tab is open.
    themes_open: bool,
    /// The list of icon sets of the Customize tab is open.
    icons_open: bool,
    /// Tests create projects without starting a program of their own.
    #[cfg(test)]
    no_spawn: bool,
}

/// Opens the start window and runs until it closes. `requests` brings the paths the
/// system opens and the requests of a second start: a path becomes a project of its own.
/// `near` is the middle of the window that asked for this one, such as the project that
/// File > Close Project closed: the screen opens on that display.
pub fn run(
    context: StartContext,
    state_dir: PathBuf,
    templates: Vec<ProjectTemplate>,
    generators: Vec<Arc<dyn Generator>>,
    background: bool,
    requests: OpenRequests,
    near: Option<(f32, f32)>,
) {
    let opened = requests.clone();
    let application = ui_kit::app();
    application.on_open_urls(move |urls| {
        for url in urls {
            if let Some(path) = ::platform::file_url_path(&url) {
                opened.push(Request::Open(path));
            }
        }
    });
    application.run(move |cx| {
        ui_kit::init(context.dark, cx);
        let ui_scale = context.settings.ui_scale;
        cx.set_global(context.themes.clone());
        cx.set_global(context.theme);
        cx.set_global(context.settings);
        // The icon sets of the settings folder are the ones Settings lists, so Customize
        // chooses from the same list and a set of the user draws on this window too.
        cx.set_global(IconCatalog::load(&context.settings_dir));
        ui_kit::set_ui_scale(ui_scale);
        // The size on screen stays the same as the interface grows. The welcome window is
        // 800 by 650 logical pixels, centred on the display that asked for it.
        let scale = ui_kit::window_scale(ui_scale);
        let size_on_screen = size(px(800.), px(650.));
        let (bounds, display_id) = match workspace::bounds_near(near, size_on_screen, cx) {
            Some((bounds, display)) => (WindowBounds::Windowed(bounds), Some(display)),
            None => {
                let window_size = size(size_on_screen.width / scale, size_on_screen.height / scale);
                let bounds = Bounds::centered(None, window_size, cx);
                (WindowBounds::Windowed(bounds), None)
            }
        };
        let options = WindowOptions {
            window_bounds: Some(bounds),
            display_id,
            focus: !background,
            app_id: Some(workspace::app_id(::base::app::product_title())),
            ..Default::default()
        };
        let recent = context.recent;
        let settings_dir = context.settings_dir;
        let window = cx
            .open_window(options, move |window, cx| {
                window.set_window_title(&format!("Welcome to {}", ::base::app::product_title()));
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    let mut screen = StartScreen::new(
                        recent,
                        state_dir,
                        templates,
                        generators,
                        focus,
                        Mode::Home,
                    );
                    screen.settings_dir = Some(settings_dir);
                    screen.watch_appearance(window, cx);
                    screen
                })
            })
            .expect("open window");
        // The listener of the platform cannot touch the window, so the queue wakes the
        // screen and it hands the paths over until the first one closes it.
        cx.spawn(async move |cx| {
            while requests.wait_for_push().await {
                for request in requests.take() {
                    let opened = match request {
                        Request::Focus => {
                            cx.update(|cx| cx.activate(true));
                            Ok(())
                        }
                        Request::Open(path) => {
                            window.update(cx, |screen, window, cx| screen.open(path, window, cx))
                        }
                    };
                    if opened.is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
    });
}

impl StartScreen {
    fn new(
        recent: Vec<PathBuf>,
        state_dir: PathBuf,
        templates: Vec<ProjectTemplate>,
        generators: Vec<Arc<dyn Generator>>,
        focus: FocusHandle,
        mode: Mode,
    ) -> Self {
        let home = ::base::program::home_dir().unwrap_or_else(std::env::temp_dir);
        let projects = home.join("ArroProjects");
        Self {
            recent,
            state_dir,
            settings_dir: None,
            templates,
            wizard: NewProject::new(generators.clone(), projects.clone()),
            generators,
            mode,
            template: 0,
            active: if mode == Mode::Clone {
                Active::Url
            } else {
                Active::Name
            },
            name: TextField::default(),
            location: TextField::from_text(projects.display().to_string()),
            url: TextField::default(),
            message: None,
            busy: false,
            standalone: false,
            parent: None,
            dialogs: Vec::new(),
            focus,
            appearance: None,
            page: Page::Projects,
            query: TextField::default(),
            selected: 0,
            menu: None,
            themes_open: false,
            icons_open: false,
            #[cfg(test)]
            no_spawn: false,
        }
    }

    /// Takes the theme the settings give the system, and keeps following the system while
    /// Sync with OS is on.
    fn watch_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        workspace::follow_system_theme(window, cx);
        self.appearance = Some(cx.observe_window_appearance(window, |_, window, cx| {
            workspace::follow_system_theme(window, cx);
        }));
    }

    /// Builds the screen in a window of the test platform, without starting a project.
    #[cfg(test)]
    pub fn new_for_test(
        recent: Vec<PathBuf>,
        state_dir: PathBuf,
        templates: Vec<ProjectTemplate>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        workspace::follow_system_theme(window, cx);
        Self::new(recent, state_dir, templates, Vec::new(), focus, Mode::Home)
    }

    /// Hands the wizard the generators of the application, for a test of the form.
    #[cfg(test)]
    pub fn set_generators_for_test(&mut self, generators: Vec<Arc<dyn Generator>>) {
        self.generators = generators.clone();
        let location = PathBuf::from(self.location.text.trim());
        self.wizard = NewProject::new(generators, location);
    }

    /// Fills the fields of the wizard, for tests without a keyboard.
    #[cfg(test)]
    pub fn set_new_project_fields_for_test(&mut self, name: &str, location: &str) {
        self.wizard.set_fields_for_test(name, location);
    }

    /// The wizard of the form, for a test.
    #[cfg(test)]
    pub fn wizard_for_test(&self) -> &NewProject {
        &self.wizard
    }

    /// The line under the form, for a test without pixels.
    #[cfg(test)]
    pub fn message_for_test(&self) -> Option<String> {
        self.message.as_ref().map(|text| text.to_string())
    }

    /// The address of the clone, for a test without pixels.
    #[cfg(test)]
    pub fn url_text(&self) -> &str {
        &self.url.text
    }

    /// The folder the clone goes into, for a test without pixels.
    #[cfg(test)]
    pub fn clone_target_for_test(&self) -> Option<String> {
        clone_target(&self.url.text, &self.location.text).map(|target| target.display().to_string())
    }

    /// The mode the screen shows, for tests.
    #[cfg(test)]
    pub fn mode_name(&self) -> &'static str {
        match self.mode {
            Mode::Home => "home",
            Mode::New => "new",
            Mode::Clone => "clone",
        }
    }

    /// Fills the fields of the screen, for tests without a keyboard.
    #[cfg(test)]
    pub fn set_fields_for_test(&mut self, name: &str, location: &str, url: &str) {
        self.name.text = name.to_owned();
        self.location.text = location.to_owned();
        self.url.text = url.to_owned();
    }

    /// Lets a test see the folder that would be opened instead of starting a program.
    #[cfg(test)]
    pub fn keep_window_for_test(&mut self) {
        self.no_spawn = true;
    }

    /// Points the screen at a folder of settings, so that a test sees what the screen writes.
    #[cfg(test)]
    pub fn set_settings_dir_for_test(&mut self, dir: PathBuf) {
        self.settings_dir = Some(dir);
    }

    /// The names of the projects the search shows, for a test.
    #[cfg(test)]
    pub fn shown_names_for_test(&self) -> Vec<String> {
        self.shown_projects()
            .iter()
            .map(|path| project_name(path))
            .collect()
    }

    /// The state folder of the screen, where the saved list of the projects lives.
    #[cfg(test)]
    pub fn state_dir_for_test(&self) -> PathBuf {
        self.state_dir.clone()
    }

    /// The labels of the menu of a project, while it is open, for a test.
    #[cfg(test)]
    pub fn menu_labels_for_test(&self) -> Vec<&'static str> {
        if self.menu.is_some() {
            MENU_PICKS.map(pick_label).to_vec()
        } else {
            Vec::new()
        }
    }

    /// The tab of the welcome window, for a test.
    #[cfg(test)]
    pub fn page_name(&self) -> &'static str {
        match self.page {
            Page::Projects => "projects",
            Page::Customize => "customize",
        }
    }

    fn field(&mut self) -> &mut TextField {
        match self.active {
            Active::Name => &mut self.name,
            Active::Location => &mut self.location,
            Active::Url => &mut self.url,
        }
    }

    /// The projects the search shows, the latest first.
    fn shown_projects(&self) -> Vec<PathBuf> {
        self.recent
            .iter()
            .filter(|path| matches(path, &self.query.text))
            .cloned()
            .collect()
    }

    fn show(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        self.message = None;
        self.active = if mode == Mode::Clone {
            Active::Url
        } else {
            Active::Name
        };
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Cancel and Esc: a dialog window closes, and the welcome window shows its list again.
    pub(crate) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.standalone {
            window.remove_window();
        } else {
            self.show(Mode::Home, window, cx);
        }
    }

    fn fail(&mut self, text: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.message = Some(text.into());
        cx.notify();
    }

    /// A project that Arro created or cloned at the request of the user is trusted: its
    /// code came from the user, not from a folder that the user only opened.
    fn remember_trust(&self, folder: &Path) {
        if let Err(error) = store::TrustList::new(&self.state_dir).trust(folder) {
            eprintln!("the project {} is not trusted: {error}", folder.display());
        }
    }

    /// Starts the program of the project and leaves this window.
    fn open(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_at(folder, None, window, cx);
    }

    /// Starts the program of the project and leaves this window. `at` is the file the
    /// window shows first, with the place of its caret; the layout of the new window is
    /// written before the program starts, so the program opens it as a saved layout.
    fn open_at(
        &mut self,
        folder: PathBuf,
        at: Option<(PathBuf, usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        if self.no_spawn {
            self.busy = false;
            self.message = Some(format!("Would open {}", folder.display()).into());
            cx.notify();
            return;
        }
        let state_dir = self.state_dir.clone();
        let near = Some(workspace::window_center(window, cx));
        let start = cx.background_executor().spawn(async move {
            if let Some((file, line, column)) = at {
                write_opening(&state_dir, &folder, &file, line, column);
            }
            spawn_path_taking_over(&state_dir, &folder, near)
        });
        cx.spawn_in(window, async move |this, cx| match start.await {
            Ok(()) => {
                this.update_in(cx, |this, window, cx| {
                    // The dialogs of this window close with it. A dialog also closes the
                    // welcome window it came from, with the dialogs that window opened.
                    this.close_dialogs(cx);
                    if let Some(parent) = this.parent.take() {
                        cx.defer(move |cx| {
                            parent
                                .update(cx, |welcome, window, cx| {
                                    welcome.close_dialogs(cx);
                                    window.remove_window();
                                })
                                .ok();
                        });
                    }
                    window.remove_window();
                })
                .ok();
            }
            Err(error) => {
                let text = format!("Cannot open the project: {error}");
                this.update(cx, |this, cx| this.fail(text, cx)).ok();
            }
        })
        .detach();
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let chosen = paths.await.ok().and_then(Result::ok).flatten();
            if let Some(folder) = chosen.and_then(|paths| paths.into_iter().next()) {
                this.update_in(cx, |this, window, cx| this.open(folder, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Asks the system for a folder and puts it into the Location field, without opening
    /// the folder: the button of New Project and of Get from VCS.
    pub(crate) fn choose_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Directory".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let chosen = paths.await.ok().and_then(Result::ok).flatten();
            let Some(folder) = chosen.and_then(|paths| paths.into_iter().next()) else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.mode == Mode::New && !this.generators.is_empty() {
                    this.wizard.take_location(&folder);
                } else {
                    this.location = TextField::from_text(folder.display().to_string());
                    this.active = Active::Location;
                }
                this.message = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.text.trim().to_string();
        if let Err(error) = check_name(&name) {
            return self.fail(error, cx);
        }
        let Some(template) = self.templates.get(self.template).cloned() else {
            return self.fail("There is no template".into(), cx);
        };
        let folder = PathBuf::from(self.location.text.trim()).join(&name);
        let files = (template.files)(&name);
        self.busy = true;
        self.message = Some("Creating...".into());
        let target = folder.clone();
        let write = cx
            .background_executor()
            .spawn(async move { write_project(&target, &files) });
        cx.spawn_in(window, async move |this, cx| match write.await {
            Ok(()) => {
                this.update_in(cx, |this, window, cx| {
                    this.remember_trust(&folder);
                    this.open(folder, window, cx)
                })
                .ok();
            }
            Err(error) => {
                this.update(cx, |this, cx| this.fail(error.to_string(), cx))
                    .ok();
            }
        })
        .detach();
        cx.notify();
    }

    fn clone_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url.text.trim().to_string();
        let Some(name) = clone_folder_name(&url) else {
            return self.fail("Give the address of a repository".into(), cx);
        };
        let parent = PathBuf::from(self.location.text.trim());
        let folder = parent.join(&name);
        if folder.exists() {
            return self.fail(format!("{} already exists", folder.display()), cx);
        }
        self.busy = true;
        self.message = Some("Cloning...".into());
        // A password in the address would reach the command line of git and the configuration
        // of the clone, which keeps the address. Git asks for the credentials through its own
        // credential helper, so the address goes without them.
        let remote = vcs::url_without_credentials(&url);
        let task = cx.background_executor().spawn(async move {
            std::fs::create_dir_all(&parent)?;
            let git = vcs::GitRunner::from_env()
                .ok_or_else(|| std::io::Error::other("git is not found"))?;
            git.run(
                &parent,
                ["clone", "--end-of-options", remote.as_str(), name.as_str()],
            )
            .map(|_| ())
        });
        cx.spawn_in(window, async move |this, cx| match task.await {
            Ok(()) => {
                this.update_in(cx, |this, window, cx| {
                    this.remember_trust(&folder);
                    this.open(folder, window, cx)
                })
                .ok();
            }
            Err(error) => {
                this.update(cx, |this, cx| {
                    this.fail(format!("Clone failed: {error}"), cx)
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }

    /// Keys of the Projects tab: typed letters go to the search at once, the arrows move the
    /// row, Enter opens it, Delete takes it out of the list. Returns whether a key was used.
    fn key_projects(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        // The list keeps the keys of the Projects tab. While the menu of a project is open, only
        // Escape reaches it: the other keys would act on a row the menu does not name.
        if self.page != Page::Projects || (self.menu.is_some() && key != "escape") {
            return false;
        }
        let shown = self.shown_projects();
        let last = shown.len().saturating_sub(1);
        match key {
            "escape" if self.menu.is_some() => self.menu = None,
            "escape" if !self.query.text.is_empty() => {
                self.query = TextField::default();
                self.selected = 0;
            }
            "escape" => return false,
            "down" => self.selected = (self.selected + 1).min(last),
            "up" => self.selected = self.selected.saturating_sub(1),
            "enter" => {
                if let Some(path) = shown.get(self.selected).cloned() {
                    self.open(path, window, cx);
                }
            }
            "delete" => {
                if let Some(path) = shown.get(self.selected).cloned() {
                    self.remove_recent(&path, cx);
                }
            }
            _ => {
                let before = self.query.text.clone();
                if !self.query.key_with_clipboard(event, false, cx) {
                    return false;
                }
                if self.query.text != before {
                    self.selected = 0;
                }
            }
        }
        true
    }

    /// Remove from Recent Projects: the row leaves the list and the saved list of the state.
    fn remove_recent(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.recent.retain(|project| project != path);
        self.menu = None;
        let last = self.shown_projects().len().saturating_sub(1);
        self.selected = self.selected.min(last);
        // The saved list is written here and not in the background: two quick removals would
        // read the same list, and the second write would bring the first project back.
        let state = self.state_dir.join(workspace::STATE_DATABASE);
        match store::Store::open(&state) {
            Ok(store) => {
                if let Err(error) = workspace::forget_recent(&store, path) {
                    eprintln!("recent projects are not saved: {error}");
                }
            }
            Err(error) => eprintln!("recent projects are not saved: {error}"),
        }
        cx.notify();
    }

    /// Closes the dialogs this window opened, as the window closes or a project opens.
    fn close_dialogs(&mut self, cx: &mut App) {
        for (_, dialog) in std::mem::take(&mut self.dialogs) {
            cx.defer(move |cx| {
                dialog
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            });
        }
    }

    fn show_menu(&mut self, path: PathBuf, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some(ProjectMenu {
            path,
            position,
            state: MenuState::default(),
            geometry: MenuGeometry::default(),
        });
        cx.notify();
    }

    /// Runs the row of the menu of a project that was picked.
    fn menu_pick(
        &mut self,
        path: &Path,
        pick: MenuPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        match pick {
            MenuPick::Open => self.open(path.to_path_buf(), window, cx),
            MenuPick::Reveal => ui_kit::reveal_path(cx, path),
            MenuPick::CopyPath => {
                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
            }
            MenuPick::Remove => self.remove_recent(path, cx),
        }
        cx.notify();
    }

    /// Opens the dialog of New Project or Get from VCS in a window of its own, over this
    /// window. A second click focuses the dialog that is open already.
    fn open_dialog(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let open = self
            .dialogs
            .iter()
            .find(|(open_mode, _)| *open_mode == mode)
            .map(|(_, handle)| *handle);
        if let Some(handle) = open
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let setup = DialogSetup {
            mode,
            state_dir: self.state_dir.clone(),
            settings_dir: self.settings_dir.clone(),
            templates: self.templates.clone(),
            generators: self.generators.clone(),
            parent: window.window_handle().downcast::<StartScreen>(),
        };
        let near = Some(workspace::window_center(window, cx));
        let weak = cx.weak_entity();
        #[cfg(test)]
        let no_spawn = self.no_spawn;
        cx.defer(move |cx| {
            let Some(handle) = open_dialog_window(setup, near, cx) else {
                return;
            };
            #[cfg(test)]
            handle
                .update(cx, |screen, _, _| screen.no_spawn = no_spawn)
                .ok();
            weak.update(cx, |this, _| {
                this.dialogs.retain(|(open_mode, _)| *open_mode != mode);
                this.dialogs.push((mode, handle.into()));
            })
            .ok();
        });
        cx.notify();
    }

    /// Writes the changes of the settings: the window takes them at once, and the file gets
    /// the keys that changed.
    fn write_settings(&self, before: Settings, after: Settings, cx: &mut Context<Self>) {
        if before == after {
            return;
        }
        cx.set_global(after.clone());
        if let Some(dir) = &self.settings_dir
            && let Err(error) = workspace::save_settings_changes(dir, &before, &after)
        {
            eprintln!("settings are not saved: {error}");
        }
    }

    /// A theme of the list becomes the theme of the window and of the settings: the same
    /// choice Settings makes for a window that does not follow the system.
    fn choose_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let catalog = match cx.try_global::<ThemeCatalog>() {
            Some(catalog) => catalog.clone(),
            None => ThemeCatalog::builtin(),
        };
        let Some(dark) = catalog
            .library()
            .themes()
            .iter()
            .find(|theme| theme.id == id)
            .map(|theme| theme.dark)
        else {
            return;
        };
        let before = cx.try_global::<Settings>().cloned().unwrap_or_default();
        let mut after = before.clone();
        after.theme_sync_with_os = false;
        after.theme = id.to_owned();
        let theme = catalog.theme(id).with_icon_set(&after.icon_set);
        self.write_settings(before, after, cx);
        cx.set_global(theme);
        self.themes_open = false;
        self.save_theme_choice(id, dark);
        cx.notify();
    }

    /// Remembers the theme by its id, as the window of a project does, so that the next
    /// window without a choice of its own opens with it.
    fn save_theme_choice(&self, id: &str, dark: bool) {
        // Written here and not in the background, so that the last choice is the one saved.
        let state = self.state_dir.join(workspace::STATE_DATABASE);
        match store::Store::open(&state) {
            Ok(store) => {
                if let Err(error) = workspace::save_theme(&store, id, dark) {
                    eprintln!("theme is not saved: {error}");
                }
            }
            Err(error) => eprintln!("theme is not saved: {error}"),
        }
    }

    /// An icon set of the list becomes the set of the window and of the settings, as the
    /// Icons page of Settings does for a project window.
    fn choose_icon_set(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = cx.try_global::<Settings>().cloned().unwrap_or_default();
        let mut after = before.clone();
        after.icon_set = id.to_owned();
        self.write_settings(before, after.clone(), cx);
        let theme = cx.global::<Theme>().with_icon_set(&after.icon_set);
        cx.set_global(theme);
        self.icons_open = false;
        cx.notify();
    }

    /// Sync with OS follows the look of the system at once, or takes the theme the settings
    /// chose while it was on.
    fn toggle_sync_with_os(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = cx.try_global::<Settings>().cloned().unwrap_or_default();
        let mut after = before.clone();
        after.theme_sync_with_os = !before.theme_sync_with_os;
        self.write_settings(before, after.clone(), cx);
        if after.theme_sync_with_os {
            workspace::follow_system_theme(window, cx);
        } else {
            let theme = match cx.try_global::<ThemeCatalog>() {
                Some(catalog) => catalog.theme(&after.theme).with_icon_set(&after.icon_set),
                None => ThemeCatalog::builtin()
                    .theme(&after.theme)
                    .with_icon_set(&after.icon_set),
            };
            cx.set_global(theme);
        }
        cx.notify();
    }

    /// Import Settings from IntelliJ IDEA: the reader of T-0356 reads the folder or the
    /// archive of the other IDE, and the welcome window takes the parts it can apply
    /// without a project: the editor settings, the theme, the keymap and the templates.
    fn import_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings_dir) = self.settings_dir.clone() else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Import Settings".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let chosen = paths.await.ok().and_then(Result::ok).flatten();
            let Some(source) = chosen.and_then(|paths| paths.into_iter().next()) else {
                return;
            };
            let read = cx.background_executor().spawn(async move {
                crate::idea_import::read(
                    &source,
                    crate::idea_import::Choices::default(),
                    &settings_dir,
                )
            });
            let answer = read.await;
            this.update_in(cx, |this, _window, cx| match answer {
                Ok(prepared) => this.take_import(prepared, cx),
                Err(error) => this.fail(format!("Settings are not imported: {error}"), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Applies what the import read into the settings of the window and the files of the
    /// settings folder, and shows the summary of the reader under the page.
    fn take_import(&mut self, prepared: crate::idea_import::Prepared, cx: &mut Context<Self>) {
        let before = cx.try_global::<Settings>().cloned().unwrap_or_default();
        let mut after = before.clone();
        if let Some(font) = &prepared.font {
            if let Some(family) = &font.family {
                after.editor_font_family = family.clone();
            }
            if let Some(size) = font.size {
                after.font_size = size;
            }
            if let Some(spacing) = font.line_spacing {
                after.line_spacing = spacing;
            }
        }
        if let Some(style) = &prepared.style {
            after.use_tabs = style.use_tabs;
            after.indent_size = style.indent_size;
            after.tab_size = style.tab_size;
            if let Some(margin) = style.right_margin {
                after.right_margin = margin;
            }
        }
        self.write_settings(before, after, cx);
        if let Some(name) = &prepared.theme_name
            && let Some(id) = crate::idea_import::theme_id(cx, name)
        {
            self.choose_theme(&id, cx);
        }
        if let Some(dir) = &self.settings_dir {
            if let Some(text) = &prepared.keymap_text
                && let Err(error) = std::fs::write(dir.join(keymap::KEYMAP_FILE), text)
            {
                eprintln!("the keymap is not written: {error}");
            }
            if let Some(text) = &prepared.templates_text
                && let Err(error) = std::fs::write(dir.join(templates::TEMPLATES_FILE), text)
            {
                eprintln!("the templates are not written: {error}");
            }
        }
        self.message = Some(prepared.summary.join(" ").into());
        cx.notify();
    }

    /// The interface scale goes up or down by one step, and the windows follow it.
    fn change_scale(&mut self, step: f32, cx: &mut Context<Self>) {
        let before = cx.try_global::<Settings>().cloned().unwrap_or_default();
        let after = before.with_ui_scale_step(step);
        if after.ui_scale != before.ui_scale {
            ui_kit::set_ui_scale(after.ui_scale);
            cx.refresh_windows();
        }
        self.write_settings(before, after, cx);
        cx.notify();
    }

    /// Asks the generator for the choices that come from outside, away from this thread.
    fn load_generator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.wizard.begin_load();
        let values = self.wizard.values_for_load();
        let Some(generator) = self.generators.get(self.wizard.generator_index()) else {
            return;
        };
        let generator = Arc::clone(generator);
        let answer = cx
            .background_executor()
            .spawn(async move { generator.load(&values, &Cancel::new()) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.wizard.loaded(generation, answer);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Home {
            if self.key_projects(event, window, cx) {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.busy {
            return;
        }
        let key = event.keystroke.key.as_str();
        if self.mode == Mode::New && !self.generators.is_empty() {
            if key == "escape" {
                self.dismiss(window, cx);
                cx.stop_propagation();
                return;
            }
            match self.wizard.key(event, cx) {
                Step::None => return,
                step => {
                    cx.stop_propagation();
                    self.run_wizard_step(step, window, cx);
                }
            }
            return;
        }
        if key == "tab" {
            self.active = match (self.mode, self.active) {
                (Mode::New, Active::Name) | (Mode::Clone, Active::Url) => Active::Location,
                (Mode::New, _) => Active::Name,
                _ => Active::Url,
            };
        } else if key == "enter"
            && event.keystroke.modifiers.shift
            && self.active == Active::Location
        {
            self.choose_location(window, cx);
        } else if key == "enter" {
            match self.mode {
                Mode::New => self.create(window, cx),
                _ => self.clone_repository(window, cx),
            }
        } else if key == "escape" {
            self.dismiss(window, cx);
        } else if !self.field().key_with_clipboard(event, false, cx) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Runs what the wizard asked for: a frame, the metadata of a server, or the project.
    pub(crate) fn run_wizard_step(
        &mut self,
        step: Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match step {
            Step::None => {}
            Step::Changed => {
                self.message = None;
                cx.notify();
            }
            Step::Load => self.load_generator(window, cx),
            Step::Browse => self.choose_location(window, cx),
            Step::Create(plan) => self.create_planned(plan, window, cx),
        }
    }

    /// Writes the project away from this thread and opens it in a window of its own.
    fn create_planned(&mut self, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        let Plan { generator, request } = plan;
        let folder = request.folder.clone();
        let opened = folder.clone();
        let git = request.git;
        self.busy = true;
        self.message = Some("Creating...".into());
        let write = cx.background_executor().spawn(async move {
            let cancel = Cancel::new();
            scaffold::prepare(&folder)?;
            let created = generator.create(&request, &cancel)?;
            scaffold::apply_created(&folder, &created)?;
            let mut note = match generator.finish(&request, &folder, &cancel) {
                Ok(note) => note.or(created.note.clone()),
                Err(error) => Some(error),
            };
            let at = generator.opening(&folder);
            if git {
                let started = vcs::GitRunner::from_env()
                    .is_some_and(|git| git.run(&folder, ["init"]).is_ok());
                if !started {
                    note = Some(match note {
                        Some(note) => format!("{note} Git did not start in the folder."),
                        None => "The project is created, but Git did not start in the folder."
                            .to_owned(),
                    });
                }
            }
            Ok::<_, String>((note.unwrap_or_default(), at))
        });
        cx.spawn_in(window, async move |this, cx| match write.await {
            Ok((note, at)) => {
                this.update(cx, |this, _cx| {
                    if !note.is_empty() {
                        this.message = Some(note.into());
                    }
                })
                .ok();
                this.update_in(cx, |this, window, cx| {
                    this.remember_trust(&opened);
                    this.open_at(opened, at, window, cx)
                })
                .ok();
            }
            Err(error) => {
                this.update(cx, |this, cx| {
                    this.fail(format!("The project is not created: {error}"), cx)
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }
}

/// What a dialog window of the start screen needs from the screen that opens it.
struct DialogSetup {
    mode: Mode,
    state_dir: PathBuf,
    settings_dir: Option<PathBuf>,
    templates: Vec<ProjectTemplate>,
    generators: Vec<Arc<dyn Generator>>,
    /// The welcome window the dialog was opened from, if any.
    parent: Option<WindowHandle<StartScreen>>,
}

/// Opens New Project or Get from VCS in a window of its own, on the display of `near`.
fn open_dialog_window(
    setup: DialogSetup,
    near: Option<(f32, f32)>,
    cx: &mut App,
) -> Option<WindowHandle<StartScreen>> {
    let DialogSetup {
        mode,
        state_dir,
        settings_dir,
        templates,
        generators,
        parent,
    } = setup;
    let (title, window_size) = match mode {
        // The dialogs stand on their content, as IDEA's do, rather than on a size that
        // leaves a band of empty window under the buttons.
        Mode::Clone => ("Get from VCS", size(px(640.), px(248.))),
        _ => ("New Project", size(px(1000.), px(640.))),
    };
    // The window keeps its size in the pixels of the interface: a larger interface draws
    // larger fields, and the window grows with them so that Create stays in sight.
    let scale = workspace::interface_scale(cx);
    let size_on_screen = size(window_size.width * scale, window_size.height * scale);
    let (bounds, display_id) = match workspace::bounds_near(near, size_on_screen, cx) {
        Some((bounds, display)) => (bounds, Some(display)),
        None => (Bounds::centered(None, window_size, cx), None),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        window.set_window_title(title);
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let mut screen =
                StartScreen::new(Vec::new(), state_dir, templates, generators, focus, mode);
            screen.standalone = true;
            screen.settings_dir = settings_dir;
            screen.parent = parent;
            screen.watch_appearance(window, cx);
            screen
        })
    })
    .ok()
}

/// Opens the New Project wizard in a window of its own, as File > New > Project does.
/// The window opens on the display of the window that asked for it.
pub fn open_window(state_dir: PathBuf, near: Option<(f32, f32)>, cx: &mut App) {
    let setup = DialogSetup {
        mode: Mode::New,
        state_dir,
        settings_dir: None,
        templates: Vec::new(),
        generators: registered_generators(),
        parent: None,
    };
    let _ = open_dialog_window(setup, near, cx);
}

/// Opens Get from VCS in a window of its own, as VCS > Get from Version Control... does in a
/// project. The window opens on the display of the window that asked for it.
pub fn open_clone_window(state_dir: PathBuf, near: Option<(f32, f32)>, cx: &mut App) {
    let setup = DialogSetup {
        mode: Mode::Clone,
        state_dir,
        settings_dir: None,
        templates: Vec::new(),
        generators: registered_generators(),
        parent: None,
    };
    let _ = open_dialog_window(setup, near, cx);
}

/// The button of a dialog or of the welcome window, by its selector: the primary one is
/// filled with the accent.
fn dialog_action(
    id: &'static str,
    label: &'static str,
    primary: bool,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    dialog_button(id, id.to_owned(), label, primary, enabled, theme)
}

/// The press of a field moves the input there, before any click event: a double or a
/// triple press may lose its click, but the press itself always reaches the field.
fn activate(at: Active) -> impl Fn(&mut StartScreen, &mut Context<StartScreen>) -> bool + 'static {
    move |this, _| {
        let changed = this.active != at;
        this.active = at;
        changed
    }
}

/// The grey line under Directory: the folder the clone goes into.
fn clone_summary(folder: &Path, theme: &Theme) -> Div {
    div()
        .debug_selector(|| "start-clone-target".to_owned())
        .text_size(px(TEXT_SMALL))
        .text_color(theme.text_secondary)
        .child(format!("Clone into: {}", folder.display()))
}

fn text_field(
    mouse: FieldMouse,
    id: &'static str,
    label: &'static str,
    field: &TextField,
    active: bool,
    browse: Option<AnyElement>,
    theme: &Theme,
) -> Div {
    let frame = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .h(px(32.))
        .pl(px(SPACE_M))
        .pr(px(if browse.is_some() { SPACE_XS } else { SPACE_M }))
        .rounded(px(CONTROL_RADIUS))
        .border_2()
        .border_color(if active {
            theme.accent
        } else {
            theme.control_border
        })
        .overflow_hidden()
        .children(text_field_children_named(
            mouse,
            "start-field",
            field,
            theme.text,
            theme.text,
            theme.selection,
            theme.caret,
            18.,
            active,
        ));
    let frame = match browse {
        Some(action) => frame.child(div().flex_1().min_w(px(0.))).child(action),
        None => frame,
    };
    div()
        .flex()
        .flex_col()
        .gap(px(SPACE_S))
        .child(div().text_color(theme.text_secondary).child(label))
        .child(frame)
}

/// The badge of a project: its first letters on a colour of its own.
fn project_badge(name: &str, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(BADGE_SIZE))
        .rounded(px(PROJECT_BADGE_RADIUS))
        .bg(badge_color(name))
        .text_color(theme.over_accent)
        .font_weight(FontWeight::SEMIBOLD)
        .child(initials(name))
}

impl StartScreen {
    /// The left column: the logo and the name with the version, the tabs of the window.
    fn side_column(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let tabs = [
            (Page::Projects, "start-tab-projects", "Projects"),
            (Page::Customize, "start-tab-customize", "Customize"),
        ];
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LEFT_COLUMN))
            .h_full()
            .gap(px(SPACE_M))
            .p(px(SPACE_L))
            .border_r_1()
            .border_color(theme.control_border)
            .child(
                img("brand/arro.svg")
                    .size(px(40.))
                    .flex_none()
                    .debug_selector(|| "start-logo".to_owned()),
            )
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(::base::app::product_title()),
            )
            .child(
                div()
                    .text_size(px(TEXT_SMALL))
                    .text_color(theme.text_secondary)
                    .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
            )
            .children(
                tabs.into_iter()
                    .map(|(page, id, label)| self.tab_item(page, id, label, theme, cx)),
            )
    }

    fn tab_item(
        &self,
        page: Page,
        id: &'static str,
        label: &'static str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let on = self.page == page;
        let hover = theme.hover;
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .flex()
            .items_center()
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .cursor_pointer()
            .when(on, |tab| tab.bg(theme.selection))
            .when(!on, |tab| tab.hover(move |style| style.bg(hover)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                this.menu = None;
                cx.notify();
            }))
    }

    /// The welcome window: the tabs on the left, the page of the tab on the right.
    fn welcome(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let page = match self.page {
            Page::Projects => self.projects_page(theme, cx),
            Page::Customize => self.customize_page(theme, cx),
        };
        let message = self.message.clone().map(|text| {
            div()
                .px(px(SPACE_XL))
                .pb(px(SPACE_XL))
                .text_color(theme.text_secondary)
                .child(text)
        });
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.side_column(theme, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(page)
                    .children(message),
            )
    }

    /// The buttons that start a project: New Project is the primary one.
    fn project_buttons(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            dialog_action("start-new", "New Project", true, true, theme)
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_dialog(Mode::New, window, cx)),
                )
                .into_any_element(),
            dialog_action("start-open", "Open", false, true, theme)
                .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx)))
                .into_any_element(),
            dialog_action("start-clone", "Get from VCS", false, true, theme)
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_dialog(Mode::Clone, window, cx)),
                )
                .into_any_element(),
        ]
    }

    /// The Projects tab: the search with the buttons above the list, or the greeting when
    /// no project was opened before.
    fn projects_page(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let body: AnyElement = if self.recent.is_empty() {
            self.empty_state(theme, cx).into_any_element()
        } else {
            let shown = self.shown_projects();
            let rows: Vec<Stateful<Div>> = shown
                .iter()
                .enumerate()
                .map(|(index, path)| {
                    self.recent_row(index, path, index == self.selected, theme, cx)
                })
                .collect();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(SPACE_M))
                .child(self.toolbar(theme, cx))
                .child(div().flex().flex_col().gap(px(SPACE_XS)).children(rows))
                .children(shown.is_empty().then(|| {
                    div()
                        .text_color(theme.text_secondary)
                        .child("No projects match the search")
                }))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(px(SPACE_XL))
            .child(body)
    }

    /// The search field, which takes the typing of the page at once, and the buttons.
    fn toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let mouse = FieldMouse::new(cx, |this| Some(&mut this.query));
        let search = div()
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .gap(px(SPACE_S))
            .h(px(CONTROL_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(theme.control_border)
            .child(icon("general/search", theme))
            .children(text_field_children_hinted(
                mouse,
                "start-search",
                &self.query,
                theme.text,
                theme.text,
                theme.selection,
                theme.caret,
                18.,
                true,
                FieldHint {
                    text: "Search projects",
                    color: theme.text_secondary,
                },
            ));
        div()
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .child(search)
            .children(self.project_buttons(theme, cx))
    }

    /// The greeting of the window without a project: the logo, the title, one line and the
    /// three buttons in a row.
    fn empty_state(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(SPACE_XL))
            .child(img("brand/arro.svg").size(px(96.)).flex_none())
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Welcome to {}", ::base::app::product_title())),
            )
            .child(
                div()
                    .text_color(theme.text_secondary)
                    .child("Create a project, open a folder or get one from version control."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .children(self.project_buttons(theme, cx)),
            )
    }

    /// One project of the list: the badge, the name, the folder, and the button of its menu
    /// that shows under the pointer. A right click opens the same menu.
    fn recent_row(
        &self,
        index: usize,
        path: &Path,
        selected: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = project_name(path);
        let home = ::base::program::home_dir();
        let shown = shown_path(path, home.as_deref());
        let hover = theme.hover;
        let open_path = path.to_path_buf();
        let button_path = path.to_path_buf();
        let right_path = path.to_path_buf();
        div()
            .id(("recent", index))
            .debug_selector(move || format!("start-recent-{index}"))
            .group("start-recent")
            .flex()
            .items_center()
            .gap(px(SPACE_M))
            .h(px(RECENT_HEIGHT))
            .px(px(SPACE_M))
            .rounded(px(ROW_RADIUS))
            .cursor_pointer()
            .when(selected, |row| row.bg(theme.selection))
            .hover(move |style| style.bg(hover))
            .child(project_badge(&name, theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_SMALL))
                            .text_color(theme.text_secondary)
                            .truncate()
                            .child(shown),
                    ),
            )
            .child(
                icon_button(
                    format!("start-recent-menu-{index}"),
                    "general/moreVertical",
                    "Project actions",
                    None,
                    theme,
                )
                .flex_none()
                .debug_selector(move || format!("start-recent-menu-{index}"))
                .opacity(0.)
                .group_hover("start-recent", |style| style.opacity(1.))
                .on_click(cx.listener(move |this, _, window, cx| {
                    // The button takes the click: the row does not open the project.
                    cx.stop_propagation();
                    this.show_menu(button_path.clone(), window.mouse_position(), cx);
                })),
            )
            .on_click(
                cx.listener(move |this, _, window, cx| this.open(open_path.clone(), window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.show_menu(right_path.clone(), event.position, cx);
                }),
            )
    }

    /// The Customize tab, as IDEA draws it: the colour theme, Sync with OS, the interface
    /// scale, the icon set, and the import of the settings of another IDE. The keymap of
    /// this build has no named layouts to choose from, and the Settings window needs a
    /// project, so neither stands here.
    fn customize_page(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let settings = cx.try_global::<Settings>().cloned().unwrap_or_default();
        let themes: Vec<(String, String)> = match cx.try_global::<ThemeCatalog>() {
            Some(catalog) => theme_names(catalog),
            None => theme_names(&ThemeCatalog::builtin()),
        };
        let current = cx.global::<Theme>().id();
        let current_name = themes
            .iter()
            .find(|(id, _)| id == current)
            .map_or_else(|| current.to_owned(), |(_, name)| name.clone());
        let icons: Vec<(String, String)> = IconCatalog::sets_of(cx)
            .iter()
            .map(|set| (set.id.clone(), set.name.clone()))
            .collect();
        let current_icon = icons
            .iter()
            .find(|(id, _)| *id == settings.icon_set)
            .map_or_else(|| settings.icon_set.clone(), |(_, name)| name.clone());
        let label_width = |text: &'static str| {
            div()
                .w(px(160.))
                .flex_none()
                .text_color(theme.text_secondary)
                .child(text)
        };
        let theme_list = self.themes_open.then(|| {
            select_menu(theme).children(themes.iter().map(|(id, name)| {
                let chosen = id == current;
                let picked = id.clone();
                select_option(
                    format!("start-theme-{id}"),
                    name.clone(),
                    chosen,
                    false,
                    theme,
                )
                .debug_selector({
                    let selector = format!("start-theme-{id}");
                    move || selector
                })
                .on_click(cx.listener(move |this, _, _, cx| this.choose_theme(&picked, cx)))
            }))
        });
        let theme_row = div()
            .flex()
            .items_start()
            .gap(px(SPACE_XL))
            .child(label_width("Color theme"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_S))
                    .child(
                        select_field("start-theme", current_name, self.themes_open, theme)
                            .debug_selector(|| "start-theme".to_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.themes_open = !this.themes_open;
                                cx.notify();
                            })),
                    )
                    .children(theme_list),
            );
        // Sync with OS follows the look of the system, as the same setting of the Settings
        // window does; a theme chosen by hand turns it off.
        let sync_row = div()
            .flex()
            .items_center()
            .gap(px(SPACE_XL))
            .child(label_width(""))
            .child(
                checkbox_row(
                    "start-sync-os",
                    "Sync with OS",
                    settings.theme_sync_with_os,
                    theme,
                )
                .debug_selector(|| "start-sync-os".to_owned())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_sync_with_os(window, cx))),
            );
        let scale = settings.ui_scale;
        let scale_row = div()
            .flex()
            .items_center()
            .gap(px(SPACE_XL))
            .child(label_width("Interface scale"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SPACE_S))
                    .child(
                        icon_button(
                            "start-scale-down",
                            "general/minus",
                            "Smaller interface",
                            None,
                            theme,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.change_scale(-UI_SCALE_STEP, cx)),
                        ),
                    )
                    .child(
                        div()
                            .min_w(px(56.))
                            .flex()
                            .justify_center()
                            .child(format!("{:.0}%", scale * 100.)),
                    )
                    .child(
                        icon_button(
                            "start-scale-up",
                            "general/add",
                            "Larger interface",
                            None,
                            theme,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.change_scale(UI_SCALE_STEP, cx)),
                        ),
                    ),
            );
        let icon_list = self.icons_open.then(|| {
            select_menu(theme).children(icons.iter().map(|(id, name)| {
                let chosen = *id == settings.icon_set;
                let picked = id.clone();
                select_option(
                    format!("start-icons-{id}"),
                    name.clone(),
                    chosen,
                    false,
                    theme,
                )
                .debug_selector({
                    let selector = format!("start-icons-{id}");
                    move || selector
                })
                .on_click(cx.listener(move |this, _, _, cx| this.choose_icon_set(&picked, cx)))
            }))
        });
        let icons_row = div()
            .flex()
            .items_start()
            .gap(px(SPACE_XL))
            .child(label_width("Icons"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_S))
                    .child(
                        select_field("start-icons", current_icon, self.icons_open, theme)
                            .debug_selector(|| "start-icons".to_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.icons_open = !this.icons_open;
                                cx.notify();
                            })),
                    )
                    .children(icon_list),
            );
        let import = self.settings_dir.as_ref().map(|_| {
            let hover = theme.hover;
            div()
                .id("start-import-settings")
                .debug_selector(|| "start-import-settings".to_owned())
                .flex()
                .items_center()
                .h(px(CONTROL_HEIGHT))
                .cursor_pointer()
                .text_color(theme.accent)
                .hover(move |style| style.text_color(hover).underline())
                .child("Import Settings\u{2026}")
                .on_click(cx.listener(|this, _, window, cx| this.import_settings(window, cx)))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(SPACE_XL))
            .p(px(SPACE_XL))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Customize"))
            .child(theme_row)
            .child(sync_row)
            .child(scale_row)
            .child(icons_row)
            .children(import)
    }

    /// The menu of the project under the pointer, drawn over the window. A click outside it
    /// closes it.
    fn project_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open_menu = self.menu.as_ref()?;
        let theme = *cx.global::<Theme>();
        let weak = cx.weak_entity();
        let path = open_menu.path.clone();
        let entries: Vec<MenuEntry> = MENU_PICKS
            .into_iter()
            .map(|pick| {
                let weak = weak.clone();
                let path = path.clone();
                MenuEntry::new(
                    pick_label(pick),
                    move |window: &mut Window, cx: &mut App| {
                        let weak = weak.clone();
                        let path = path.clone();
                        window.defer(cx, move |window, cx| {
                            weak.update(cx, |this, cx| this.menu_pick(&path, pick, window, cx))
                                .ok();
                        });
                    },
                )
            })
            .collect();
        let close: MenuAction = {
            let weak = weak.clone();
            Rc::new(move |_, cx| {
                weak.update(cx, |this, cx| {
                    this.menu = None;
                    cx.notify();
                })
                .ok();
            })
        };
        let hover: MenuHover = {
            let weak = weak.clone();
            Rc::new(move |path, entered, _, cx| {
                if entered {
                    weak.update(cx, |this, cx| {
                        if let Some(open_menu) = &mut this.menu {
                            open_menu.state.hover(path);
                        }
                        cx.notify();
                    })
                    .ok();
                }
            })
        };
        let open: MenuOpen = Rc::new(|_, _, _| {});
        let callbacks = MenuCallbacks {
            on_pick: close,
            on_hover: hover,
            on_open: open,
        };
        let list = menu(
            &entries,
            &open_menu.state,
            &open_menu.geometry,
            &callbacks,
            &theme,
            window,
            cx,
        );
        let viewport = window.viewport_size();
        let outside_left = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.menu = None;
            cx.notify();
        });
        let outside_right = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.menu = None;
            cx.notify();
        });
        let backdrop = deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("start-menu-backdrop")
                    .w(viewport.width)
                    .h(viewport.height)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, outside_left)
                    .on_mouse_down(MouseButton::Right, outside_right),
            ),
        )
        .with_priority(0);
        let popup = deferred(
            anchored()
                .position(open_menu.position)
                .snap_to_window_with_margin(px(SPACE_M))
                .child(list),
        )
        .with_priority(1);
        Some(div().child(backdrop).child(popup).into_any_element())
    }

    /// The page of a dialog window: New Project from a template or the wizard, or Get from VCS.
    fn dialog_page(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.mode {
            Mode::Home => div().into_any_element(),
            Mode::New if !self.generators.is_empty() => self.wizard.render(window, cx),
            Mode::New => {
                let templates = self.templates.iter().enumerate().map(|(index, template)| {
                    let on = index == self.template;
                    div()
                        .id(("template", index))
                        .px(px(SPACE_M))
                        .h(px(CONTROL_HEIGHT))
                        .flex()
                        .items_center()
                        .rounded(px(CONTROL_RADIUS))
                        .when(on, |this| {
                            this.bg(theme.accent).text_color(theme.over_accent)
                        })
                        .when(!on, |this| this.bg(theme.pressed))
                        .child(template.label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.template = index;
                            cx.notify();
                        }))
                });
                let create = dialog_action("start-create", "Create", true, !self.busy, theme)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.busy {
                            this.create(window, cx);
                        }
                    }));
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(DIALOG_GAP))
                    .child(div().flex().gap(px(SPACE_M)).children(templates))
                    .child(text_field(
                        FieldMouse::new(cx, |this| Some(&mut this.name))
                            .starting(cx, activate(Active::Name)),
                        "start-name",
                        "Name",
                        &self.name,
                        self.active == Active::Name,
                        None,
                        theme,
                    ))
                    .child(text_field(
                        FieldMouse::new(cx, |this| Some(&mut this.location))
                            .starting(cx, activate(Active::Location)),
                        "start-location",
                        "Location",
                        &self.location,
                        self.active == Active::Location,
                        Some(
                            field_button(
                                "start-new-location-browse",
                                "general/folder",
                                "Browse\u{2026} (Shift+Enter)",
                                None,
                                theme,
                            )
                            .debug_selector(|| "start-new-location-browse".to_owned())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_location(window, cx)),
                            )
                            .into_any_element(),
                        ),
                        theme,
                    ))
                    .child(div().flex_1())
                    .child(self.dialog_buttons(create, cx))
                    .into_any_element()
            }
            Mode::Clone => {
                let target = clone_target(&self.url.text, &self.location.text);
                let clone = dialog_action("start-do-clone", "Clone", true, !self.busy, theme)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.busy {
                            this.clone_repository(window, cx);
                        }
                    }));
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(DIALOG_GAP))
                    .child(text_field(
                        FieldMouse::new(cx, |this| Some(&mut this.url))
                            .starting(cx, activate(Active::Url)),
                        "start-url",
                        "URL",
                        &self.url,
                        self.active == Active::Url,
                        None,
                        theme,
                    ))
                    .child(text_field(
                        FieldMouse::new(cx, |this| Some(&mut this.location))
                            .starting(cx, activate(Active::Location)),
                        "start-location",
                        "Directory",
                        &self.location,
                        self.active == Active::Location,
                        Some(
                            field_button(
                                "start-directory-browse",
                                "general/folder",
                                "Browse\u{2026} (Shift+Enter)",
                                None,
                                theme,
                            )
                            .debug_selector(|| "start-directory-browse".to_owned())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_location(window, cx)),
                            )
                            .into_any_element(),
                        ),
                        theme,
                    ))
                    .children(target.map(|folder| clone_summary(&folder, theme)))
                    .child(div().flex_1())
                    .child(self.dialog_buttons(clone, cx))
                    .into_any_element()
            }
        }
    }

    /// The bottom row of a dialog: the primary button at the right, then Cancel.
    fn dialog_buttons(&self, primary: Stateful<Div>, cx: &mut Context<Self>) -> Div {
        let theme = *cx.global::<Theme>();
        let cancel = dialog_action("start-cancel", "Cancel", false, true, &theme)
            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)));
        DialogButtons::new()
            .primary(primary)
            .other(cancel)
            .into_row()
    }
}

/// The names of the themes of a catalog, with their ids, in the order of the folder.
fn theme_names(catalog: &ThemeCatalog) -> Vec<(String, String)> {
    catalog
        .library()
        .themes()
        .iter()
        .map(|theme| (theme.id.clone(), theme.name.clone()))
        .collect()
}

impl Render for StartScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let root = div()
            .id("start-screen")
            .key_context("StartScreen")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)))
            .size_full()
            .flex()
            .bg(theme.main_bg)
            .text_color(theme.text)
            .font_family(UI_FONT)
            .text_size(px(UI_SIZE));
        if self.mode == Mode::Home {
            root.child(self.welcome(&theme, cx))
                .children(self.project_menu(window, cx))
        } else {
            let message = self
                .message
                .clone()
                .map(|text| div().text_color(theme.text_secondary).child(text));
            root.flex_col()
                .gap(px(DIALOG_GAP))
                .p(px(DIALOG_PADDING))
                .child(self.dialog_page(&theme, window, cx))
                .children(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        badge_color, clone_folder_name, clone_target, initials, matches, project_root, shown_path,
        write_opening, write_project,
    };

    #[test]
    fn a_clone_goes_into_the_last_part_of_the_address() {
        let name = |url: &str| clone_folder_name(url);
        assert_eq!(name("https://host/user/shop.git"), Some("shop".into()));
        assert_eq!(name("https://host/user/shop/"), Some("shop".into()));
        assert_eq!(name("git@host:user/shop.git"), Some("shop".into()));
        assert_eq!(name("C:\\work\\shop"), Some("shop".into()));
        assert_eq!(name("   "), None);
        assert_eq!(name("https://host/user/?"), None);
    }

    #[test]
    fn a_clone_goes_into_the_repository_folder_below_the_directory() {
        let it = clone_target("https://host/a/b.git", "E:\\x").expect("a clone target");
        assert_eq!(it.parent(), Some(Path::new("E:\\x")));
        assert_eq!(it.file_name().unwrap(), "b");
        assert_eq!(it, Path::new("E:\\x").join("b"));
        assert_eq!(clone_target("   ", "E:\\x"), None);
    }

    #[test]
    fn a_badge_takes_the_first_letters_and_keeps_its_colour() {
        assert_eq!(initials("shop"), "SH");
        assert_eq!(initials("arro-core"), "AC");
        assert_eq!(initials("a_b_c"), "AB");
        assert_eq!(badge_color("shop"), badge_color("shop"));
    }

    #[test]
    fn the_home_folder_shows_as_a_tilde() {
        let home = Path::new("C:/Users/anna");
        assert_eq!(shown_path(Path::new("C:/Users/anna"), Some(home)), "~");
        let inside = Path::new("C:/Users/anna").join("work").join("shop");
        assert!(shown_path(&inside, Some(home)).starts_with('~'));
        assert_eq!(shown_path(Path::new("E:/shop"), Some(home)), "E:/shop");
    }

    #[test]
    fn the_search_keeps_the_projects_whose_name_or_folder_holds_the_text() {
        let shop = Path::new("E:/work/Shop");
        assert!(matches(shop, ""));
        assert!(matches(shop, "sho"));
        assert!(matches(shop, "WORK"));
        assert!(!matches(shop, "tools"));
    }

    #[test]
    fn a_new_project_is_written_with_its_folders_and_never_over_another() {
        let root = test_support::scratch("start-project");
        let folder = root.join("shop");
        let files = vec![
            ("a.txt".to_string(), "one".to_string()),
            ("src/deep/b.txt".to_string(), "two".to_string()),
        ];
        write_project(&folder, &files).unwrap();
        assert_eq!(
            std::fs::read_to_string(folder.join("src/deep/b.txt")).unwrap(),
            "two"
        );
        assert!(write_project(&folder, &files).is_err(), "the folder exists");
    }

    #[test]
    fn a_new_project_opens_the_file_it_names_at_the_place_of_its_caret() {
        let state = test_support::TempDir::new("start-opening-state");
        let root = test_support::TempDir::new("start-opening-project");
        let file = root.path().join("src/Main.txt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "one\ntwo\n").unwrap();

        write_opening(state.path(), root.path(), &file, 0, 2);

        let store = store::Store::open(&state.path().join(workspace::STATE_DATABASE)).unwrap();
        let layout = workspace::load_layout(&store, &project_root(root.path()));
        assert_eq!(layout.panes.len(), 1);
        assert_eq!(layout.panes[0].tabs, [file]);
        assert_eq!(layout.panes[0].carets, [(0, 2)]);
        assert_eq!(layout.panes[0].active, 0);
    }
}
