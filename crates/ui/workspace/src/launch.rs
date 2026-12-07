//! Opening the application: state, theme, the window and its saved placement.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use store::Store;
use ui_kit::*;

use crate::editor::FileIcons;
use crate::external::{OpenRequests, Request};
use crate::layout::{
    Layout, WindowPlacement, load_layout, load_recent, load_theme, remember_project,
};
use crate::settings::{SETTINGS_FILE, Settings};
use crate::settings_file;
use crate::window::{Workspace, bind_keys};

const DEFAULT_SIZE: (f32, f32) = (1600., 1000.);
/// The SQLite file of the window state and the recent projects, next to the settings.
pub const STATE_DATABASE: &str = "state.sqlite";
const DATABASE: &str = STATE_DATABASE;

/// What the About window and the title bar know about this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub commit: &'static str,
    pub date: &'static str,
    pub channel: &'static str,
    /// Whether the program looks for its own updates. A product that updates some other way
    /// turns this off: no update task starts and no menu row asks for a release.
    pub updates: bool,
    /// The logo of the product in the assets, shown by the About window.
    pub logo: &'static str,
    /// The page a bug report goes to. A product without a tracker of its own has none, and
    /// then neither the Help menu nor the commands offer a report.
    pub report_problem_url: Option<&'static str>,
}

impl Default for AppInfo {
    fn default() -> Self {
        Self {
            name: "Arro",
            version: env!("CARGO_PKG_VERSION"),
            commit: "unknown",
            date: "unknown",
            channel: "dev",
            updates: true,
            logo: "brand/arro.svg",
            report_problem_url: Some("https://github.com/PabloSensei/arro/issues/new"),
        }
    }
}

/// The application id of the windows: the name of the product in lower case without spaces,
/// `arro` for the Arro IDE and `arrodata` for Arro Data.
pub fn app_id(name: &str) -> String {
    name.split_whitespace().collect::<String>().to_lowercase()
}

impl AppInfo {
    /// Whether this product asks for updates of itself at all.
    pub fn offers_updates(&self) -> bool {
        self.updates
    }

    /// The short label next to the project name.
    pub fn channel_label(&self) -> &'static str {
        if self.channel == "dev" {
            "Dev"
        } else {
            "Preview"
        }
    }

    /// One line for a bug report.
    pub fn report_line(&self) -> String {
        format!(
            "{} {} ({}), commit {}, built {}, on {} {}",
            self.name,
            self.version,
            self.channel,
            self.commit,
            self.date,
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    }
}

pub struct Launch {
    /// The project folder.
    pub root: PathBuf,
    /// A file to open on top of the saved layout.
    pub open: Option<PathBuf>,
    /// Folder of the state database.
    pub state_dir: PathBuf,
    /// Folder of the settings file the user edits.
    pub settings_dir: PathBuf,
    pub icons: FileIcons,
    /// Shows the window without activating it: scripted runs must not take the focus.
    pub background: bool,
    /// Version and channel of this build.
    pub info: AppInfo,
}

/// What a window without a project needs: the saved theme, the recent projects and the
/// settings.
pub struct StartContext {
    pub dark: bool,
    /// The theme the first frame shows, by the name the settings save.
    pub theme: Theme,
    /// The themes the settings folder offers.
    pub themes: ThemeCatalog,
    pub recent: Vec<PathBuf>,
    pub settings: Settings,
    /// The folder of the settings file, where the welcome screen writes the choices of its
    /// Customize tab.
    pub settings_dir: PathBuf,
}

pub fn start_context(state_dir: &std::path::Path, settings_dir: &std::path::Path) -> StartContext {
    let store = Store::open(&state_dir.join(DATABASE)).ok();
    let theme = store.as_ref().map_or_else(Default::default, load_theme);
    let settings = settings_at(settings_dir, theme.chosen);
    let themes = ThemeCatalog::load(settings_dir);
    let id = if settings.theme_sync_with_os {
        settings.theme_for(theme.dark).to_owned()
    } else if settings.theme.is_empty() {
        if theme.dark { "dark" } else { "light" }.to_owned()
    } else {
        settings.theme.clone()
    };
    let shown = Theme::from_library(themes.library(), &id).with_icon_set(&settings.icon_set);
    StartContext {
        dark: theme.dark,
        theme: shown,
        themes,
        recent: store.as_ref().map_or_else(Vec::new, load_recent),
        settings,
        settings_dir: settings_dir.to_path_buf(),
    }
}

/// The settings file of a start. A file written before Sync with OS existed keeps a theme
/// the user already chose; a start without one follows the system.
fn settings_at(settings_dir: &std::path::Path, theme_chosen: bool) -> Settings {
    Settings::load_with_theme_choice(&settings_dir.join(SETTINGS_FILE), theme_chosen)
}

/// Starts the program of a project in a window of its own. Blocks only for the start.
pub fn spawn_project(state_dir: &std::path::Path, folder: &std::path::Path) -> std::io::Result<()> {
    spawn_project_after(state_dir, folder, None)
}

/// [`spawn_project`] with the process this one replaces. The new program waits for it
/// to end before it opens the project, so that the same files and folders are free.
pub fn spawn_project_after(
    state_dir: &std::path::Path,
    folder: &std::path::Path,
    replaced: Option<u32>,
) -> std::io::Result<()> {
    spawn_project_from(std::env::current_exe()?, state_dir, folder, replaced)
}

/// [`spawn_project_after`] with the program to start. An update renames the running
/// executable or replaces the bundle around it, so the new process is started from the
/// path the update itself wrote.
pub fn spawn_project_from(
    program: PathBuf,
    state_dir: &std::path::Path,
    folder: &std::path::Path,
    replaced: Option<u32>,
) -> std::io::Result<()> {
    let mut command = spawn_command(program, state_dir);
    command.args(project_arguments(folder, replaced));
    command.spawn().map(|_| ())
}

/// The arguments of a start that opens a project in a window of its own. Such a start
/// does not hand the folder to the program that already listens: that one would start a
/// second process for the folder and leave, a whole start too late. A start after an
/// update is the program that listens next: the old one is on its way out.
fn project_arguments(folder: &std::path::Path, replaced: Option<u32>) -> Vec<std::ffi::OsString> {
    let mut arguments = Vec::with_capacity(3);
    match replaced {
        Some(process_id) => {
            arguments.push("--after-update".into());
            arguments.push(process_id.to_string().into());
        }
        None => arguments.push("--new-instance".into()),
    }
    arguments.push(folder.into());
    arguments
}

/// Starts a program of its own for a path: a project folder, or a file, which opens in
/// the folder that holds it. The path is not handed to a running program: this start is
/// the window of its own. `near` is the middle of the window that opened it: the new
/// window opens on that display while the project has no saved place.
pub fn spawn_path(state_dir: &Path, path: &Path, near: Option<(f32, f32)>) -> std::io::Result<()> {
    let mut command = spawn_command(std::env::current_exe()?, state_dir);
    command.arg("--new-instance");
    command.args(near_arguments(near));
    command.arg(path).spawn().map(|_| ())
}

/// [`spawn_path`] for the start screen, which closes after it: this program listens for
/// the next start as soon as the start screen lets the state folder go.
pub fn spawn_path_taking_over(
    state_dir: &Path,
    path: &Path,
    near: Option<(f32, f32)>,
) -> std::io::Result<()> {
    let mut command = spawn_command(std::env::current_exe()?, state_dir);
    command.arg("--take-over");
    command.args(near_arguments(near));
    command.arg(path).spawn().map(|_| ())
}

/// Starts the welcome screen of a closed project in a program of its own. The screen
/// takes the state folder over instead of asking the program that listens there: that
/// program is the window that is closing, and a request would leave no screen behind.
pub fn spawn_start_screen(state_dir: &Path, near: Option<(f32, f32)>) -> std::io::Result<()> {
    #[cfg(any(test, feature = "test-support"))]
    {
        // A window test has no program to start; it checks the command itself.
        let _command = start_screen_command(PathBuf::new(), state_dir, near);
        Ok(())
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        start_screen_command(std::env::current_exe()?, state_dir, near)
            .spawn()
            .map(|_| ())
    }
}

/// The command of the welcome screen of a closed project.
fn start_screen_command(
    program: PathBuf,
    state_dir: &Path,
    near: Option<(f32, f32)>,
) -> std::process::Command {
    let mut command = spawn_command(program, state_dir);
    command.arg("--take-over");
    command.args(near_arguments(near));
    command
}

/// The `--near` pair of a start: the middle of the window that opened it. A start
/// without a window, such as a restart after an update, leaves the place to the platform.
fn near_arguments(near: Option<(f32, f32)>) -> Vec<std::ffi::OsString> {
    match near {
        Some((x, y)) => vec!["--near".into(), format!("{x},{y}").into()],
        None => Vec::new(),
    }
}

fn spawn_command(program: PathBuf, state_dir: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.arg("--state-dir").arg(state_dir);
    command
}

/// The middle of `window` on the screen, in the logical pixels of the display. A window
/// that opens from it takes the display of this point.
pub fn window_center(window: &Window, cx: &App) -> (f32, f32) {
    let center = window.bounds().center();
    let scale = ui_scale_of(cx);
    (f32::from(center.x) * scale, f32::from(center.y) * scale)
}

fn open_store(launch: &Launch) -> Option<Arc<Store>> {
    match Store::open(&launch.state_dir.join(DATABASE)) {
        Ok(store) => Some(Arc::new(store)),
        Err(error) => {
            eprintln!("state database is not available: {error}");
            None
        }
    }
}

/// A display of the machine: its whole area and the part that a window may cover.
#[derive(Clone, Copy, Debug)]
struct Screen {
    id: DisplayId,
    bounds: Bounds<Pixels>,
    visible: Bounds<Pixels>,
}

impl Screen {
    fn of(display: &std::rc::Rc<dyn PlatformDisplay>) -> Self {
        Self {
            id: display.id(),
            bounds: display.bounds(),
            visible: display.visible_bounds(),
        }
    }
}

/// The place of a window of `window_size` in the middle of the display that holds
/// `near`, the point of the window that opened it. `None` when no display holds the point.
/// Both the display and the point count in the logical pixels of the display, and the
/// bounds of the window in its own logical pixels, which the interface scale divides.
fn place_near(
    near: Option<(f32, f32)>,
    screens: &[Screen],
    window_size: Size<Pixels>,
    scale: f32,
) -> Option<(Bounds<Pixels>, DisplayId)> {
    let (x, y) = near?;
    let at = point(px(x), px(y));
    let screen = screens.iter().find(|screen| screen.bounds.contains(&at))?;
    let center = screen.visible.center();
    let center = point(
        px(f32::from(center.x) / scale),
        px(f32::from(center.y) / scale),
    );
    let visible = screen.visible.size;
    let visible = size(visible.width / scale, visible.height / scale);
    Some((
        Bounds::centered_at(center, window_size.min(&visible)),
        screen.id,
    ))
}

/// The bounds and the display of a project window. The saved place counts while a
/// connected display holds its middle: GPUI drops bounds that lie outside the display it
/// is given. Without it, the window opens in the middle of the display of the window that
/// opened it. `None` leaves the place to the platform. The layout keeps the saved bounds
/// in the logical pixels of the display at the scale of 1, whatever the interface scale
/// was when they were written, so the window keeps its size on screen after a change of
/// it.
fn place_window(
    saved: Option<WindowPlacement>,
    near: Option<(f32, f32)>,
    screens: &[Screen],
    window_size: Size<Pixels>,
    scale: f32,
) -> Option<(WindowBounds, DisplayId)> {
    if let Some(placement) = saved {
        let stored = Bounds::new(
            point(px(placement.x), px(placement.y)),
            size(px(placement.width), px(placement.height)),
        );
        if let Some(screen) = screens
            .iter()
            .find(|screen| screen.bounds.contains(&stored.center()))
        {
            let bounds = Bounds::new(
                point(stored.left() / scale, stored.top() / scale),
                size(stored.size.width / scale, stored.size.height / scale),
            );
            let bounds = if placement.maximized {
                WindowBounds::Maximized(bounds)
            } else {
                WindowBounds::Windowed(bounds)
            };
            return Some((bounds, screen.id));
        }
    }
    let (bounds, display) = place_near(near, screens, window_size, scale)?;
    Some((WindowBounds::Windowed(bounds), display))
}

/// The interface scale of the window of this start: the settings of the state folder
/// keep it, and every size on the screen divides by it.
pub fn interface_scale(cx: &App) -> f32 {
    ui_scale_of(cx)
}

fn ui_scale_of(cx: &App) -> f32 {
    window_scale(
        cx.try_global::<Settings>()
            .map_or(1., |settings| settings.ui_scale),
    )
}

/// The bounds and the display of a window with the size `size_on_screen` that a window
/// at the screen point `near` opens, such as the welcome screen of a closed project.
/// `None` when no display holds the point: the platform places the window itself.
pub fn bounds_near(
    near: Option<(f32, f32)>,
    size_on_screen: Size<Pixels>,
    cx: &App,
) -> Option<(Bounds<Pixels>, DisplayId)> {
    let scale = ui_scale_of(cx);
    let screens: Vec<Screen> = cx.displays().iter().map(Screen::of).collect();
    let window_size = size(size_on_screen.width / scale, size_on_screen.height / scale);
    place_near(near, &screens, window_size, scale)
}

/// Tells the keymap and the hints which system this process follows: the Command key of
/// macOS, the Control key of the others. Called once, before the first window opens.
pub fn choose_platform_keymap() {
    keymap::set_platform(keymap::Platform::current());
}

/// Runs the application until the window closes. `setup` adds the panels and must
/// give the workspace its editor factory. `requests` brings the paths the system opens
/// and the paths of a second start to the window. `near` is the middle of the window
/// that opened this start: a project without a saved place opens on that display.
pub fn run(
    launch: Launch,
    near: Option<(f32, f32)>,
    requests: OpenRequests,
    setup: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) {
    // The name of the product in the title and the application id of the windows.
    let product = launch.info.name;
    // The mark stays while the application runs: Close Project of another window reads it.
    let _registration = crate::open_windows::register(&launch.state_dir)
        .inspect_err(|error| eprintln!("the window is not marked as open: {error}"))
        .ok();
    let store = open_store(&launch);
    let layout = store
        .as_ref()
        .map_or_else(Layout::default, |store| load_layout(store, &launch.root));
    let theme = store
        .as_ref()
        .map_or_else(Default::default, |store| load_theme(store));
    let dark = theme.dark;
    let recent = store.as_ref().map_or_else(Vec::new, |store| {
        if let Err(error) = remember_project(store, &launch.root) {
            eprintln!("recent projects are not saved: {error}");
        }
        load_recent(store)
    });
    let focus = !launch.background;
    let settings_path = launch.settings_dir.join(SETTINGS_FILE);
    let reading = settings_file::read(&settings_path, theme.chosen);
    let settings = reading.settings.clone();

    // The Finder hands a document to the delegate of the running application, and the
    // window takes it from the same queue as the paths of a second start.
    let opened = requests.clone();
    let application = ui_kit::app();
    application.on_open_urls(move |urls| {
        for url in urls {
            if let Some(path) = ::platform::file_url_path(&url) {
                opened.push(Request::Open(path));
            }
        }
    });
    let watched = requests;
    application.run(move |cx| {
        ui_kit::init(dark, cx);
        let ui_scale = settings.ui_scale;
        cx.set_global(settings);
        ui_kit::set_ui_scale(ui_scale);
        bind_keys(cx);

        let (width, height) = DEFAULT_SIZE;
        // The default size is the size on screen at the scale of 1, so a larger
        // interface puts fewer logical pixels in the same window.
        let scale = window_scale(ui_scale);
        let window_size = size(px(width / scale), px(height / scale));
        let screens: Vec<Screen> = cx.displays().iter().map(Screen::of).collect();
        let placed = place_window(layout.window, near, &screens, window_size, scale);
        let (window_bounds, display_id) = placed.map_or_else(
            || {
                let bounds = Bounds::centered(None, window_size, cx);
                (WindowBounds::Windowed(bounds), None)
            },
            |(bounds, display)| (bounds, Some(display)),
        );
        #[cfg(target_os = "macos")]
        let (title, decorations) = (Some(product.into()), None);
        #[cfg(all(unix, not(target_os = "macos")))]
        let (title, decorations) = (Some(product.into()), Some(WindowDecorations::Client));
        #[cfg(windows)]
        let (title, decorations) = (None, None);
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            display_id,
            focus,
            titlebar: Some(TitlebarOptions {
                title,
                appears_transparent: true,
                traffic_light_position: None,
            }),
            // Wayland and X11 have no titlebar of their own here: the window keeps the
            // toolbar of the application as its titlebar. The identifier groups the
            // windows under the icon of the desktop entry in the panel and the switcher.
            window_decorations: decorations,
            app_id: Some(app_id(product)),
            #[cfg(unix)]
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let mut workspace = Workspace::new(launch, layout, store, recent, window, cx);
                settings_file::announce(&mut workspace, &settings_path, &reading, cx);
                setup(&mut workspace, window, cx);
                workspace.restore_tabs(window, cx);
                workspace.watch_open_requests(watched, window, cx);
                workspace
            })
        })
        .expect("open window");
    });
}

#[cfg(test)]
mod product_tests {
    use super::{AppInfo, app_id};

    #[test]
    fn the_app_id_is_the_name_in_lower_case_without_spaces() {
        assert_eq!(app_id("Arro"), "arro");
        assert_eq!(app_id("Arro Data"), "arrodata");
    }

    #[test]
    fn a_product_without_updates_offers_none() {
        assert!(AppInfo::default().offers_updates());
        let data = AppInfo {
            name: "Arro Data",
            updates: false,
            ..AppInfo::default()
        };
        assert!(!data.offers_updates());
    }

    #[test]
    fn the_default_product_has_the_arro_logo_and_a_report_page() {
        let info = AppInfo::default();
        assert_eq!(info.logo, "brand/arro.svg");
        assert_eq!(
            info.report_problem_url,
            Some("https://github.com/PabloSensei/arro/issues/new")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Screen, place_window, project_arguments, start_screen_command};
    use crate::layout::WindowPlacement;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use ui_kit::{Bounds, DisplayId, WindowBounds, point, px, size};

    /// A display of the tests: the whole area and the part a window may cover are the
    /// same, as they are on a display without a taskbar.
    fn screen(id: u64, x: f32, y: f32, width: f32, height: f32) -> Screen {
        let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
        Screen {
            id: DisplayId::new(id),
            bounds,
            visible: bounds,
        }
    }

    fn placement(x: f32, y: f32, width: f32, height: f32) -> WindowPlacement {
        WindowPlacement {
            x,
            y,
            width,
            height,
            maximized: false,
        }
    }

    /// A project that opens from a window is a window of its own at once: it must not
    /// hand the folder to the program that listens, which would start it again.
    #[test]
    fn a_project_opening_is_a_window_of_its_own() {
        let folder = Path::new("shop");
        let arguments = project_arguments(folder, None);
        assert_eq!(
            arguments,
            [
                OsString::from("--new-instance"),
                folder.as_os_str().to_owned()
            ]
        );
    }

    /// The start after an update waits for the old process and becomes the listener of
    /// the state folder: it must not hand the folder to the process that leaves.
    #[test]
    fn a_start_after_an_update_waits_and_listens() {
        let folder = Path::new("shop");
        let arguments = project_arguments(folder, Some(4242));
        assert_eq!(
            arguments,
            [
                OsString::from("--after-update"),
                OsString::from("4242"),
                folder.as_os_str().to_owned(),
            ]
        );
        assert!(!arguments.contains(&OsString::from("--new-instance")));
    }

    /// The place a project saved itself is used while the display it names is still
    /// there, even when the window that opened this one sits on another display.
    #[test]
    fn a_saved_place_wins_over_the_window_that_opened_this_one() {
        let screens = [
            screen(1, 0., 0., 1000., 800.),
            screen(2, 1000., 0., 1000., 800.),
        ];
        let saved = placement(100., 120., 400., 300.);
        let (bounds, display) = place_window(
            Some(saved),
            Some((1500., 400.)),
            &screens,
            size(px(800.), px(600.)),
            1.,
        )
        .expect("the saved place is on a display");

        assert_eq!(display, DisplayId::new(1));
        assert_eq!(
            bounds,
            WindowBounds::Windowed(Bounds::new(
                point(px(100.), px(120.)),
                size(px(400.), px(300.))
            ))
        );
    }

    /// A project that was never placed opens in the middle of the display of the window
    /// that opened it, not in the middle of the primary display.
    #[test]
    fn a_window_opens_in_the_middle_of_the_display_of_the_window_that_opened_it() {
        let screens = [
            screen(1, 0., 0., 1000., 800.),
            screen(2, 1000., 0., 1000., 800.),
        ];
        let (bounds, display) = place_window(
            None,
            Some((1500., 400.)),
            &screens,
            size(px(800.), px(600.)),
            1.,
        )
        .expect("the point is on the second display");

        assert_eq!(display, DisplayId::new(2));
        assert_eq!(
            bounds,
            WindowBounds::Windowed(Bounds::new(
                point(px(1100.), px(100.)),
                size(px(800.), px(600.))
            ))
        );
    }

    /// The point and the display count in the logical pixels of the display, while the
    /// bounds of the window count in its own pixels: the interface scale divides them.
    #[test]
    fn a_larger_interface_keeps_the_window_in_the_middle_of_the_display() {
        let screens = [screen(1, 0., 0., 1000., 800.)];
        let (bounds, display) = place_window(
            None,
            Some((500., 400.)),
            &screens,
            size(px(400.), px(300.)),
            2.,
        )
        .expect("the point is on the only display");

        assert_eq!(display, DisplayId::new(1));
        assert_eq!(
            bounds,
            WindowBounds::Windowed(Bounds::new(
                point(px(50.), px(50.)),
                size(px(400.), px(300.))
            ))
        );
    }

    /// A point outside every display and a start without one leave the place to the
    /// platform, as before.
    #[test]
    fn a_point_outside_the_displays_leaves_the_place_to_the_platform() {
        let screens = [screen(1, 0., 0., 1000., 800.)];
        let size = size(px(800.), px(600.));
        assert_eq!(
            place_window(None, Some((5000., 400.)), &screens, size, 1.),
            None
        );
        assert_eq!(place_window(None, None, &screens, size, 1.), None);
    }

    /// A saved place on a display that is gone gives way to the point of the window that
    /// opened this one.
    #[test]
    fn a_saved_place_of_a_gone_display_gives_way_to_the_point() {
        let screens = [
            screen(1, 0., 0., 1000., 800.),
            screen(2, 1000., 0., 1000., 800.),
        ];
        let saved = placement(3000., 100., 400., 300.);
        let (_, display) = place_window(
            Some(saved),
            Some((1500., 400.)),
            &screens,
            size(px(800.), px(600.)),
            1.,
        )
        .expect("the point is on the second display");

        assert_eq!(display, DisplayId::new(2));
    }

    /// File > Close Project starts the welcome screen in the same state folder and on
    /// the display of the window that closed; it asks the listening program for nothing.
    #[test]
    fn the_start_screen_of_a_closed_project_gets_its_folder_and_its_point() {
        let command = start_screen_command(
            PathBuf::from("arro.exe"),
            Path::new("C:/state"),
            Some((1500.5, 400.)),
        );
        let arguments: Vec<String> = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();

        assert_eq!(
            arguments,
            [
                "--state-dir",
                "C:/state",
                "--take-over",
                "--near",
                "1500.5,400"
            ]
        );
    }
}
