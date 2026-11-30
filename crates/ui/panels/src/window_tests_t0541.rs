//! Tests of a project with several modules run in the module that holds them: the build tool
//! gets the module of the class, so the other modules are not built. The provider here names
//! the module of its own class, and every plan it makes is recorded.
//!
//! cargo test -p panels window_tests_t0541

#![cfg_attr(not(windows), allow(dead_code, unused_imports))]
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base::Cancel;
use proc_sup::ProcessSpec;
use project_model::{BuildSystem, Module, ProjectModel, TEST_UNIT, Unit};
use runner::{RunPlan, TestListen, TestProvider, TestRequest};
use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;

use crate::window_tests::sample_project;
use crate::window_tests_run::{open_with, run_panel, setup, wait_for};

/// The id of the module `core`, as the model names it.
const CORE: &str = "org.jenkins:jenkins-core:1.0";

/// A build tool that answers at once with the model of the project.
struct ModulesTool(ProjectModel);

impl BuildSystem for ModulesTool {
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

type Plans = Arc<Mutex<Vec<TestRequest>>>;

/// Tests of `demo.Probe` lie in the module `core`; every request it plans is recorded.
struct ModuleTests {
    plans: Plans,
}

impl TestProvider for ModuleTests {
    fn plan(
        &self,
        _: &ProjectModel,
        request: &TestRequest,
        _: &TestListen,
    ) -> base::Result<RunPlan> {
        self.plans
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(request.clone());
        Ok(RunPlan {
            before: None,
            program: ProcessSpec::new("cmd").args(["/d", "/c", "exit", "0"]),
            grace: Duration::from_secs(1),
        })
    }

    fn request_module(&self, _: &ProjectModel, request: &TestRequest) -> Option<String> {
        (request.suite.as_deref() == Some("demo.Probe")).then(|| CORE.to_owned())
    }
}

/// The root pom and two modules, `core` and `test`, with their test roots.
fn three_modules(root: &Path) -> ProjectModel {
    let module = |id: &str, folder: &str| Module {
        id: id.into(),
        name: folder.into(),
        dir: root.join(folder),
        units: vec![Unit {
            name: TEST_UNIT.into(),
            source_roots: vec![root.join(folder).join("tests")],
            ..Unit::default()
        }],
        ..Module::default()
    };
    ProjectModel {
        root: root.to_path_buf(),
        tool: "fixture".into(),
        resolved: true,
        modules: vec![
            Module {
                id: "org.jenkins:parent:1.0".into(),
                name: "parent".into(),
                dir: root.to_path_buf(),
                ..Module::default()
            },
            module(CORE, "core"),
            module("org.jenkins:jenkins-test:1.0", "test"),
        ],
        ..ProjectModel::default()
    }
}

fn taken(plans: &Plans) -> Vec<TestRequest> {
    plans
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

#[cfg(windows)]
#[ui_kit::gpui::test]
fn a_class_of_a_module_is_planned_with_the_module_that_holds_it(cx: &mut TestAppContext) {
    let root = sample_project("t0541-module-of-class");
    let plans: Plans = Arc::new(Mutex::new(Vec::new()));
    let mut project = setup(&root);
    project.tool = Some(Arc::new(ModulesTool(three_modules(&root))));
    project.tests = Some(Arc::new(ModuleTests {
        plans: plans.clone(),
    }));
    let _window = open_with(cx, &root, project);
    let panel = run_panel(cx);
    wait_for(cx, "the project to load", |cx| {
        panel.read_with(cx, |panel, _| panel.state().hint.is_none())
    });

    let probe = TestRequest {
        suite: Some("demo.Probe".into()),
        ..TestRequest::default()
    };
    panel.update(cx, |panel, cx| panel.run_tests(probe, cx));
    wait_for(cx, "the run of the class", |cx| {
        taken(&plans).len() == 1 && panel.read_with(cx, |panel, _| panel.idle())
    });
    assert_eq!(
        taken(&plans)[0].module.as_deref(),
        Some(CORE),
        "the build tool gets the module of the class, so the other modules stay unbuilt"
    );
}
