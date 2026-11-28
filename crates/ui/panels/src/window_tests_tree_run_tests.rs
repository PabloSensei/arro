//! Run and Debug of the tests of a folder in the project tree, and Go to Test with one
//! test: the tree passes the package to the test runner, and a single test opens at once.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base::Cancel;
use editor_view::Semantic;
use lang_api::{
    Answer, Confidence, LanguageId, LanguageSupport, Provider, Reply, SourceId, TestFolder,
    TestForm, TestFormProvider, TestFormQuery, TestFramework,
};
use proc_sup::ProcessSpec;
use project_model::{
    BuildSystem, EnvironmentProvider, MAIN_UNIT, Module, ProjectEnvironmentInfo, ProjectModel,
    RuntimeInfo, TEST_UNIT, Unit,
};
use runner::{RunPlan, TestListen, TestProvider, TestRequest, TestSite};
use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, WindowHandle};
use workspace::{PROJECT_TOOL, Workspace};

use crate::project::ActiveProjectPanel;
use crate::window_tests::{
    active_path, draw, open_path, open_window_with, press, project_setup, sample_project, scratch,
    wait_for_file_index, wait_for_signal, with_window,
};
use crate::window_tests_lang::FakeLanguage;
use crate::window_tests_menus::click_menu_row;

/// A build tool that answers at once with the model of the scratch project.
struct StaticTool(ProjectModel);

impl BuildSystem for StaticTool {
    fn detect(&self, _: &Path) -> bool {
        true
    }

    fn scan(&self, _: &Path) -> base::Result<ProjectModel> {
        Ok(self.0.clone())
    }

    fn sync(&self, _: &Path, _: &Cancel) -> base::Result<ProjectModel> {
        Ok(self.0.clone())
    }

    fn assemble(&self, _: &Path) -> base::Result<ProcessSpec> {
        Ok(ProcessSpec::new("cmd").args(["/d", "/c", "exit", "0"]))
    }
}

/// The model of the project, with its test source root, for the tree and the runner.
struct ModelEnvironment(Arc<ProjectModel>);

impl EnvironmentProvider for ModelEnvironment {
    fn describe(&self) -> ProjectEnvironmentInfo {
        ProjectEnvironmentInfo::default()
    }

    fn runtime_at(&self, _: &Path) -> Result<RuntimeInfo, String> {
        Err("the test environment has no runtimes".to_owned())
    }

    fn apply(&self, _: Option<&Path>, _: &[PathBuf]) -> Result<ProjectEnvironmentInfo, String> {
        Ok(ProjectEnvironmentInfo::default())
    }

    fn model(&self) -> Option<Arc<ProjectModel>> {
        Some(self.0.clone())
    }
}

/// A test runner that keeps every request and runs nothing.
struct RecordingTests {
    requests: Arc<Mutex<Vec<TestRequest>>>,
}

impl TestProvider for RecordingTests {
    fn plan(
        &self,
        _: &ProjectModel,
        request: &TestRequest,
        _: &TestListen,
    ) -> base::Result<RunPlan> {
        self.requests
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(request.clone());
        Err("the test runner of the test is a stand-in".into())
    }
}

fn test_site(_: &str, _: &Path) -> Vec<TestSite> {
    vec![TestSite {
        suite: "com.shop.OwnerTest".to_owned(),
        case: None,
        line: 1,
    }]
}

fn model(root: &Path) -> ProjectModel {
    let module = Module {
        id: "root".to_owned(),
        name: "demo".to_owned(),
        dir: root.to_path_buf(),
        units: vec![
            Unit {
                name: MAIN_UNIT.to_owned(),
                source_roots: vec![root.join("src/main/code")],
                ..Unit::default()
            },
            Unit {
                name: TEST_UNIT.to_owned(),
                source_roots: vec![root.join("src/test/code")],
                ..Unit::default()
            },
        ],
        ..Module::default()
    };
    ProjectModel {
        root: root.to_path_buf(),
        tool: "fixture".to_owned(),
        resolved: true,
        modules: vec![module],
        ..ProjectModel::default()
    }
}

fn open_project(
    cx: &mut TestAppContext,
    name: &str,
    requests: &Arc<Mutex<Vec<TestRequest>>>,
) -> (PathBuf, WindowHandle<Workspace>) {
    let root = sample_project(name);
    let main = root.join("src/main/code/com/shop");
    let test = root.join("src/test/code/com/shop");
    std::fs::create_dir_all(&main).unwrap();
    std::fs::create_dir_all(&test).unwrap();
    std::fs::write(main.join("Owner.txt"), "class Owner {}\n").unwrap();
    std::fs::write(test.join("OwnerTest.txt"), "class OwnerTest {}\n").unwrap();

    let model = Arc::new(model(&root));
    let mut setup = project_setup(scratch("tree-run-tests-cache"));
    setup.tool = Some(Arc::new(StaticTool((*model).clone())));
    setup.tests = Some(Arc::new(RecordingTests {
        requests: requests.clone(),
    }));
    setup.test_sites = test_site;
    setup.environment = Some(Arc::new(ModelEnvironment(model)));
    let window = open_window_with(cx, root.clone(), setup);
    cx.run_until_parked();
    draw(cx, window);
    window
        .update(cx, |workspace, window, cx| {
            workspace.show_tool(PROJECT_TOOL, window, cx)
        })
        .unwrap();
    draw(cx, window);
    (root, window)
}

fn select(cx: &mut TestAppContext, window: WindowHandle<Workspace>, path: &Path) {
    let panel = cx.update(|cx| cx.global::<ActiveProjectPanel>().0.clone());
    let path = path.to_path_buf();
    with_window(cx, window, |_, cx| {
        panel.update(cx, |panel, cx| panel.select_path(&path, cx))
    });
    draw(cx, window);
}

fn menu_labels(cx: &mut TestAppContext) -> Vec<String> {
    let panel = cx.update(|cx| cx.global::<ActiveProjectPanel>().0.clone());
    let (_, entries) = panel.update(cx, |panel, cx| panel.context_menu_entries(cx));
    entries
        .iter()
        .map(|entry| entry.label.to_string())
        .collect()
}

fn open_menu(cx: &mut TestAppContext, window: WindowHandle<Workspace>) {
    let panel = cx.update(|cx| cx.global::<ActiveProjectPanel>().0.clone());
    let (position, entries) = panel.update(cx, |panel, cx| panel.context_menu_entries(cx));
    window
        .update(cx, |workspace, _window, cx| {
            workspace.show_menu(position, entries, cx)
        })
        .unwrap();
    draw(cx, window);
}

fn runs(requests: &Arc<Mutex<Vec<TestRequest>>>) -> Vec<TestRequest> {
    requests
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

#[gpui::test]
fn a_test_folder_runs_its_package_and_a_main_folder_has_no_test_rows(cx: &mut TestAppContext) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (root, window) = open_project(cx, "tree-run-tests", &requests);
    let test = root.join("src/test/code/com/shop");
    let main = root.join("src/main/code/com/shop");

    select(cx, window, &test);
    let labels = menu_labels(cx);
    assert!(
        labels.iter().any(|label| label == "Run 'Tests in shop'"),
        "the test package has Run: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "Debug 'Tests in shop'"),
        "the test package has Debug: {labels:?}"
    );

    select(cx, window, &main);
    let labels = menu_labels(cx);
    assert!(
        !labels
            .iter()
            .any(|label| label.starts_with("Run 'Tests in")),
        "a folder outside the test roots has no Run: {labels:?}"
    );
    assert!(
        !labels
            .iter()
            .any(|label| label.starts_with("Debug 'Tests in")),
        "a folder outside the test roots has no Debug: {labels:?}"
    );

    select(cx, window, &test);
    open_menu(cx, window);
    click_menu_row(cx, window, "Run 'Tests in shop'");
    wait_for_signal(cx, "the request of the package", |_| {
        !runs(&requests).is_empty()
    });
    let request = runs(&requests).remove(0);
    assert_eq!(request.package.as_deref(), Some("com.shop"));
    assert_eq!(request.suite, None);
    assert_eq!(request.case, None);
}

#[gpui::test]
fn a_test_file_runs_and_debugs_its_class(cx: &mut TestAppContext) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (root, window) = open_project(cx, "tree-run-tests-file", &requests);
    let test = root.join("src/test/code/com/shop/OwnerTest.txt");
    select(cx, window, &test);
    let labels = menu_labels(cx);
    assert!(
        labels
            .iter()
            .any(|label| label == "Run 'Tests in OwnerTest'"),
        "the test class has Run: {labels:?}"
    );
    assert!(
        labels
            .iter()
            .any(|label| label == "Debug 'Tests in OwnerTest'"),
        "the test class has Debug: {labels:?}"
    );
}

const SOURCE: SourceId = SourceId::new("one-test-language");

unsafe extern "C" fn no_grammar() -> *const () {
    std::ptr::null()
}

struct NoSyntax(lang_api::Queries);

impl lang_api::SyntaxProvider for NoSyntax {
    fn grammar(&self) -> lang_api::LanguageFn {
        unsafe { lang_api::LanguageFn::from_raw(no_grammar) }
    }

    fn queries(&self) -> &lang_api::Queries {
        &self.0
    }
}

/// The fake language of the window with the form of Create Test, so Go to Test knows the
/// project can make a test next to the class.
struct TestFormLanguage {
    fake: Arc<FakeLanguage>,
    syntax: NoSyntax,
    root: PathBuf,
}

impl TestFormLanguage {
    fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            fake: FakeLanguage::new(),
            syntax: NoSyntax(lang_api::Queries::default()),
            root,
        })
    }
}

impl Provider<TestFormQuery, TestForm> for TestFormLanguage {
    fn start(&self, _: TestFormQuery, _: base::Cancel, mut reply: Reply<TestForm>) {
        let form = TestForm {
            source_class: "Owner".to_owned(),
            frameworks: vec![TestFramework {
                handle: "unit".to_owned(),
                name: "Unit".to_owned(),
                available: true,
                note: None,
            }],
            framework: 0,
            class_name: "OwnerTest".to_owned(),
            superclass: String::new(),
            package: "demo".to_owned(),
            folders: vec![TestFolder {
                path: self.root.join("src"),
                name: "src".to_owned(),
            }],
            folder: 0,
            setup: false,
            teardown: false,
            methods: Vec::new(),
            can_fix: false,
            error: None,
        };
        let _ = reply.send(Answer::new(form, Confidence::Certain, SOURCE));
    }
}

impl LanguageSupport for TestFormLanguage {
    fn id(&self) -> LanguageId {
        self.fake.id()
    }

    fn matches(&self, path: &Path) -> bool {
        self.fake.matches(path)
    }

    fn syntax(&self) -> &dyn lang_api::SyntaxProvider {
        &self.syntax
    }

    fn server(&self) -> Option<&dyn lang_api::SemanticServer> {
        self.fake.server()
    }

    fn test_form(&self) -> Option<&TestFormProvider> {
        Some(self)
    }
}

#[gpui::test]
fn one_test_opens_without_the_list(cx: &mut TestAppContext) {
    let root = scratch("one-test");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let class = root.join("src").join("Owner.txt");
    let test = root.join("src").join("OwnerTest.txt");
    std::fs::write(&class, "class Owner {}\n").unwrap();
    std::fs::write(&test, "class OwnerTest {}\n").unwrap();
    let window = open_window_with(cx, root.clone(), project_setup(scratch("one-test-cache")));
    let language = TestFormLanguage::new(root.clone());
    window
        .update(cx, |_, _, cx| {
            cx.set_global(Semantic(language as Arc<dyn LanguageSupport>));
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &class);
    wait_for_file_index(cx);

    press(cx, window, "ctrl-shift-t");
    wait_for_signal(cx, "the one test", |cx| {
        active_path(cx, window).as_deref() == Some(test.as_path())
    });
    assert_eq!(active_path(cx, window), Some(test.clone()));
    assert!(
        !window
            .read_with(cx, |workspace, _| workspace.has_overlay())
            .unwrap(),
        "one test opens without the list of tests"
    );
}
