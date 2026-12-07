//! The window of Arro Data: a workspace without a project. The Database tool sits on the
//! left, its SQL consoles and table views open as editor tabs. Nothing of the project
//! tooling starts here: no Git panel, no terminal, no agents, no language server, no IDE
//! lock file.

use std::sync::Arc;

use editor_view::Languages;
use futures_util::StreamExt;
use ui_kit::{AppContext, Context, Window};
use workspace::{DATABASE_RESULTS_TOOL, DATABASE_TOOL, DockSide, Launch, OpenRequests, Workspace};

use crate::database_panel;
use crate::index::{ProjectIndex, SearchSetup};
use crate::invalidate::CacheLocations;
use crate::settings_templates::TemplatesSetup;
use crate::trust::ProjectTrust;
use crate::window_popups::{ScratchFileTypes, ScratchText};

/// The command that opens the page the runtime comes from.
const DOWNLOAD_RUNTIME: &str = "data.download-runtime";
/// The command that searches the machine for the runtime again.
const CHECK_RUNTIME: &str = "data.check-runtime";
/// The label of the button and the command that searches for the runtime again.
const CHECK_AGAIN: &str = "Check Again";
/// The text of the notice that the runtime is there after a second search.
const RUNTIME_FOUND_TEXT: &str = "The runtime is available. Database connections can start.";

/// The runtime the window itself cannot work without: the database helper and the driver
/// files need one, and the window asks the application whether the machine has it. The
/// search reads the machine, so it never runs on the thread of the window.
pub struct RuntimeCheck {
    /// Whether the runtime is there. Runs on a thread of its own.
    pub available: Arc<dyn Fn() -> bool + Send + Sync>,
    /// The title of the notice that the runtime is missing.
    pub missing_title: &'static str,
    /// The text of that notice.
    pub missing_detail: &'static str,
    /// The button that opens the page the runtime comes from.
    pub download_label: &'static str,
    /// The page that button opens.
    pub download_url: &'static str,
    /// The title of the notice that a second search found the runtime.
    pub found_title: &'static str,
}

/// Runs the window of Arro Data. `languages` says what a file is, `scratch` what a new
/// scratch file holds, `runtime_check` asks for the runtime the window needs, `script`
/// drives the window without real input, see `script.rs`.
#[allow(clippy::too_many_arguments)]
pub fn run_data(
    launch: Launch,
    requests: OpenRequests,
    languages: Languages,
    scratch: ScratchFileTypes,
    search_setup: SearchSetup,
    runtime_check: Option<RuntimeCheck>,
    script: Option<String>,
    near: Option<(f32, f32)>,
) {
    workspace::run(launch, near, requests, move |workspace, window, cx| {
        install_data(
            workspace,
            languages,
            scratch,
            search_setup,
            runtime_check,
            window,
            cx,
        );
        if let Some(script) = script {
            crate::script::start(&script, window, cx);
        }
    });
}

/// Fills a fresh workspace with what the database window needs, and nothing else. The
/// panels of a project (Git, Run, Debug, terminal, agents, TODO, problems, structure)
/// stay away: they would read a project that does not exist and start tools the product
/// does not run.
pub(crate) fn install_data(
    workspace: &mut Workspace,
    languages: Languages,
    scratch: ScratchFileTypes,
    search_setup: SearchSetup,
    runtime_check: Option<RuntimeCheck>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let state_dir = workspace.state_dir().to_path_buf();
    workspace.set_project_chrome(false, cx);
    workspace.set_safe_mode(false, cx);
    cx.set_global(ProjectTrust::trusted());
    cx.set_global(languages);
    cx.set_global(scratch);
    cx.set_global(ScratchText(|_| None));
    cx.set_global(editor_view::CodeStyleLanguages(|_| None));
    cx.set_global(CacheLocations::default());
    cx.set_global(TemplatesSetup::default().initial());

    // The histories of the editors, the clipboard and the file finder keep their files in
    // the state folder of the product.
    crate::history::open(&state_dir, Vec::new(), cx);
    crate::clipboard::open(&state_dir, cx);
    editor_view::install_find_history(&state_dir, cx);
    editor_view::install_completion_usage(&state_dir, cx);
    crate::finder::install_history(&state_dir, cx);

    // The editor draws the icon of a file it shows outside its own text.
    let icons = Arc::new(workspace.icons().clone());
    cx.set_global(editor_view::FileIcon(Arc::new(
        move |path: &std::path::Path| icons.icon_for(path),
    )));
    let project_name = "Arro Data".to_owned();
    let saved = workspace.layout().bookmarks.clone();
    let (groups, default) = crate::bookmarks::groups_from_layout(&saved, &project_name);
    editor_view::install_bookmarks(groups, default, &project_name, cx);
    workspace.set_keymap_listener(editor_view::install_keymap);
    crate::items::bind_keys(cx);
    crate::palette::bind_keys(cx);
    crate::finder::bind_keys(cx);
    crate::usages::bind_keys(cx);
    crate::bookmarks::bind_keys(cx);
    crate::database_panel::bind_keys(cx);

    cx.set_global(crate::project::FileTemplates(
        crate::tree_ops::basic_templates(),
    ));
    crate::spelling::install(workspace, cx);
    cx.set_global(crate::outline::SymbolsFor(search_setup.symbols_for));
    let weak = cx.weak_entity();
    workspace.set_editor_factory(crate::editor_tab::factory(weak.clone(), state_dir.clone()));
    crate::settings::bind_actions(weak.clone(), window.window_handle(), cx);
    if cx
        .try_global::<database_panel::ActiveMigrations>()
        .is_none()
    {
        cx.set_global(database_panel::ActiveMigrations(
            database_panel::migration_support(),
        ));
    }

    // The tree of the sources in the left dock; the results of the console in a dock of
    // their own under the editor, as DataGrip shows them. The left dock is open at the
    // start, the dock of the results opens with the first statement or its stripe button.
    let database = database_panel::DatabasePanel::create(weak.clone(), state_dir.clone(), cx);
    let focus = database.read(cx).focus();
    workspace.set_dock(
        DockSide::Left,
        DATABASE_TOOL,
        database.clone().into(),
        Some(focus),
        cx,
    );
    database.update(cx, |database, _| {
        database.set_results_dock(Some(DATABASE_RESULTS_TOOL))
    });

    let results = database_panel::DatabaseResultsPanel::create(database.clone(), weak, cx);
    let results_focus = results.read(cx).focus();
    workspace.set_dock(
        DockSide::Bottom,
        DATABASE_RESULTS_TOOL,
        results.into(),
        Some(results_focus),
        cx,
    );
    cx.set_global(database_panel::ActiveDatabase(database));
    database_panel::install(state_dir, cx);
    workspace.show_tool(DATABASE_TOOL, window, cx);

    // The file list of the palette over the folder of the window: the console scripts and
    // the table files. No language server stands behind it.
    let root = workspace.root().to_path_buf();
    let (index, _events) =
        ProjectIndex::start_with_ignored(root, Vec::new(), search_setup, Vec::new());
    cx.set_global(crate::index::ActiveIndex(index.clone()));
    let lookup = index.clone();
    cx.set_global(editor_view::SymbolLookup(Some(Arc::new(
        move |name: &str| lookup.locate(name),
    ))));
    let files = cx.new(|_| Arc::new(Vec::<std::path::PathBuf>::new()));
    workspace.set_project_files(files.clone());
    crate::commands::register(workspace, &index, &files);
    crate::window_features::register(workspace, window, cx);
    workspace.set_search({
        let (index, files) = (index.clone(), files.clone());
        move |workspace, window, cx| {
            let mode = crate::palette::Mode::Everywhere(search::Tab::All);
            crate::palette::Palette::show(mode, index.clone(), files.clone(), workspace, window, cx)
        }
    });
    workspace.set_tab_listener(|workspace, path, cx| {
        crate::places::remember_path(workspace, path, cx);
        cx.default_global::<crate::navigation::Navigator>()
            .activated(path);
    });

    if let Some(check) = runtime_check {
        install_runtime_check(workspace, check, cx);
    }
}

/// Searches for the runtime and shows the notice that offers its page and a second
/// search. The search reads the machine and runs on a thread of its own, so a slow disk
/// never holds the window.
fn install_runtime_check(
    workspace: &mut Workspace,
    check: RuntimeCheck,
    cx: &mut Context<Workspace>,
) {
    let url = check.download_url.to_owned();
    workspace.register_hidden_command(DOWNLOAD_RUNTIME, check.download_label, move |_, _, _| {
        ::platform::open_url(&url);
    });
    let check = Arc::new(check);
    let again = Arc::clone(&check);
    workspace.register_hidden_command(CHECK_RUNTIME, CHECK_AGAIN, move |workspace, _, cx| {
        search_runtime(workspace, Arc::clone(&again), true, cx);
    });
    // The first search runs quietly: a runtime that is already installed at the start
    // needs no notice, only a runtime that is missing does.
    search_runtime(workspace, check, false, cx);
}

/// Runs `available` away from the thread of the window and shows the notice its answer
/// calls for. `announce_found` tells whether a runtime that is there deserves a notice:
/// only a second search, which the user asked for, says so.
fn search_runtime(
    workspace: &mut Workspace,
    check: Arc<RuntimeCheck>,
    announce_found: bool,
    cx: &mut Context<Workspace>,
) {
    let available = check.available.clone();
    let (sender, receiver) = futures_channel::mpsc::unbounded();
    let started = std::thread::Builder::new()
        .name("data-runtime-check".into())
        .spawn(move || {
            let _ = sender.unbounded_send(available());
        });
    if started.is_err() {
        // Without the thread no search runs; the window stays honest and says so.
        show_missing_runtime(workspace, &check, cx);
        return;
    }
    cx.spawn(async move |workspace, cx| {
        let mut receiver = receiver;
        if let Some(available) = receiver.next().await {
            workspace
                .update(cx, |workspace, cx| {
                    if !available {
                        show_missing_runtime(workspace, &check, cx);
                    } else if announce_found {
                        workspace.notify_user(check.found_title, RUNTIME_FOUND_TEXT, cx);
                    }
                })
                .ok();
        }
    })
    .detach();
}

/// Shows the notice of a missing runtime: the page to download it from and a second
/// search for a machine where it was installed meanwhile.
fn show_missing_runtime(
    workspace: &mut Workspace,
    check: &RuntimeCheck,
    cx: &mut Context<Workspace>,
) {
    workspace.notify_warning_with_commands(
        check.missing_title,
        check.missing_detail,
        vec![
            ("download", check.download_label.into(), DOWNLOAD_RUNTIME),
            ("check", CHECK_AGAIN.into(), CHECK_RUNTIME),
        ],
        cx,
    );
}
