//! A new start of the server clears the import that the old one was running.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use java_server::{ArroJls, ArroJlsConfig};
use serde_json::json;
use sidecar::ServerSpec;

fn server(name: &str) -> (ArroJls, PathBuf) {
    let root = test_support::scratch(name);
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let executable = root.join(base::program::executable("arro-jls"));
    fs::write(&executable, "").unwrap();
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
fn a_start_clears_an_import_that_the_old_server_did_not_finish() {
    let (adapter, _) = server("import-reset");
    let importing = adapter.watch_importing();
    assert!(!*importing.borrow());

    adapter.state_of(
        "$/progress",
        &json!({
            "token": "1",
            "value": {"kind": "begin", "title": "Importing Gradle project(s)"}
        }),
    );
    assert!(*importing.borrow(), "the Gradle import began");

    adapter.starting();
    assert!(
        !*importing.borrow(),
        "a process that starts now imports the project again"
    );
}
