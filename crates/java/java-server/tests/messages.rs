//! The messages of the server reach the log that Show Log opens.
//!
//! cargo test -p java-server --test messages

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use java_server::{ArroJls, ArroJlsConfig};
use serde_json::json;
use sidecar::ServerSpec;

/// A server with its own state folder and project folder.
fn server(name: &str) -> (ArroJls, PathBuf) {
    let root = test_support::scratch(name);
    let executable = root.join(base::program::executable("arro-jls"));
    fs::write(&executable, "").unwrap();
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
fn a_log_message_and_a_balloon_reach_the_log_with_their_levels() {
    let (server, _) = server("messages-levels");
    server.starting();
    server.state_of(
        "window/logMessage",
        &json!({
            "type": 1,
            "message": "Cannot import Gradle project\nCaused by: Task with name 'postRelease' not found"
        }),
    );
    server.state_of(
        "window/showMessage",
        &json!({"type": 2, "message": "Gradle import failed"}),
    );
    server.flush_log();

    let log = server.log_file();
    assert_eq!(
        log.file_name().and_then(|name| name.to_str()),
        Some("arro-jls-messages.log")
    );
    let text = fs::read_to_string(&log).unwrap();
    assert!(
        text.contains(
            "Error: Cannot import Gradle project\nCaused by: Task with name 'postRelease' not found"
        ),
        "{text}"
    );
    assert!(text.contains("Warning: Gradle import failed"), "{text}");
    assert!(text.contains("arro-jls started"), "{text}");
}

#[test]
fn the_server_output_joins_the_log_without_the_warnings() {
    let (server, root) = server("messages-output");
    server.starting();
    fs::write(
        root.join("state").join("arro-jls-stderr.log"),
        "WARNING: Using incubator modules: jdk.incubator.vector\n\
         Exception in thread \"main\" java.lang.RuntimeException: no build tool\n\
         \tat org.example.Main.main(Main.java:1)\n\
         WARNING: A terminally deprecated method in sun.misc.Unsafe has been called\n",
    )
    .unwrap();
    server.append_jvm_output();

    let text = fs::read_to_string(server.log_file()).unwrap();
    assert!(text.contains("--- server output ---"), "{text}");
    assert!(
        text.contains("Exception in thread \"main\" java.lang.RuntimeException: no build tool"),
        "{text}"
    );
    assert!(
        text.contains("\tat org.example.Main.main(Main.java:1)"),
        "{text}"
    );
    assert!(!text.contains("WARNING: Using incubator modules"), "{text}");
    assert!(
        !text.contains("WARNING: A terminally deprecated method"),
        "{text}"
    );
}

#[test]
fn the_log_moves_to_its_previous_name_past_five_mebibytes() {
    let (server, _) = server("messages-rotation");
    server.starting();
    let big = "x".repeat(5 * 1024 * 1024 + 100);
    server.state_of("window/logMessage", &json!({"type": 3, "message": big}));
    server.state_of(
        "window/logMessage",
        &json!({"type": 3, "message": "the next line"}),
    );
    server.flush_log();

    let log = server.log_file();
    let rotated = log.with_file_name("arro-jls-messages.1.log");
    assert!(rotated.is_file(), "{}", rotated.display());
    let previous = fs::metadata(&rotated).unwrap().len();
    let current = fs::metadata(&log).unwrap().len();
    assert!(previous > 5 * 1024 * 1024, "{previous}");
    assert!(current < 5 * 1024 * 1024, "{current}");
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.contains("the next line"), "{text}");
}
