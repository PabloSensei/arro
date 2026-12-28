//! Show Log opens the messages of the server, not the warnings of its output.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use java_server::{ArroJls, ArroJlsConfig, ImportFailure};
use serde_json::json;
use sidecar::ServerSpec;
use tokio::sync::watch;

use super::ProjectProblems;

fn server(name: &str) -> (ArroJls, PathBuf) {
    let root = test_support::scratch(name);
    let executable = root.join(base::program::executable("arro-jls"));
    fs::write(&executable, b"").unwrap();
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let config = ArroJlsConfig {
        executable,
        project_root: project,
        state_dir: root.join("state"),
        java_home: root.join("jdk"),
        runtimes: Vec::new(),
        maven_settings: None,
        gradle_user_home: None,
        offline: true,
        environment: HashMap::new(),
    };
    (ArroJls::new(config).unwrap(), root)
}

#[test]
fn a_failed_import_opens_the_messages_without_the_server_warnings() {
    let (spec, root) = server("project-log");
    spec.starting();
    spec.state_of(
        "window/logMessage",
        &json!({
            "type": 1,
            "message": "Cannot import Gradle project\nCaused by: Task with name 'postRelease' not found"
        }),
    );
    fs::write(
        root.join("state").join("arro-jls-stderr.log"),
        "WARNING: Using incubator modules: jdk.incubator.vector\n\
         Exception in thread \"main\" java.lang.RuntimeException: the import ended\n",
    )
    .unwrap();
    let failure = ImportFailure {
        file: root.join("build.gradle"),
        line: 3,
        message: "Cannot import Gradle project\nCaused by: Task with name 'postRelease' not found"
            .to_owned(),
        summary: "Task with name 'postRelease' not found".to_owned(),
        jdk: None,
        tool: Some(java_server::BuildTool::Gradle),
        retry: false,
    };
    let (_sender, failures) = watch::channel(Some(failure));
    let spec = Arc::new(spec);

    let problems = ProjectProblems::list(&failures, &spec);
    let problem = problems.first().expect("the failed import is a problem");
    let log = problem.log.as_ref().expect("the problem names a log");
    assert_eq!(
        log.file_name().and_then(|name| name.to_str()),
        Some("arro-jls-messages.log")
    );

    let text = fs::read_to_string(log).unwrap();
    assert!(
        text.contains("Caused by: Task with name 'postRelease' not found"),
        "{text}"
    );
    assert!(text.contains("--- server output ---"), "{text}");
    assert!(
        text.contains("Exception in thread \"main\" java.lang.RuntimeException: the import ended"),
        "{text}"
    );
    assert!(
        !text.lines().any(|line| line.starts_with("WARNING:")),
        "{text}"
    );
}
