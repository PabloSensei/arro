//! The breadcrumbs of a settings file from before the revision: their old default, on, takes
//! the new default, off, and the first write that names the revision keeps it there.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{BREADCRUMBS_REVISION_KEY, changes, named_keys, read, save_settings_changes, write};
use crate::settings::{SETTINGS_FILE, Settings};

fn file_with(name: &str, text: &str) -> PathBuf {
    let dir = test_support::scratch(name);
    let path = dir.join(SETTINGS_FILE);
    fs::write(&path, text).unwrap();
    path
}

fn stored(path: &Path) -> Map<String, Value> {
    let text = fs::read_to_string(path).unwrap();
    match serde_json::from_str::<Value>(&text).unwrap() {
        Value::Object(object) => object,
        other => panic!("the file holds {other}"),
    }
}

#[test]
fn a_new_installation_hides_the_breadcrumbs() {
    assert!(!Settings::default().show_breadcrumbs);
}

#[test]
fn an_old_file_with_the_breadcrumbs_on_takes_them_off_and_a_read_writes_nothing() {
    let path = file_with("breadcrumbs-old-default", r#"{"show_breadcrumbs": true}"#);
    assert!(!read(&path, false).settings.show_breadcrumbs);
    assert_eq!(
        stored(&path)["show_breadcrumbs"],
        true,
        "a read leaves the file as it is"
    );
}

#[test]
fn an_old_file_without_the_key_has_them_off() {
    let path = file_with("breadcrumbs-no-key", r#"{"font_size": 14.0}"#);
    assert!(!read(&path, false).settings.show_breadcrumbs);
}

#[test]
fn a_file_with_the_revision_keeps_the_breadcrumbs_the_user_chose() {
    let path = file_with(
        "breadcrumbs-revised",
        r#"{"show_breadcrumbs": true, "breadcrumbs_revision": 1}"#,
    );
    assert!(read(&path, false).settings.show_breadcrumbs);
}

#[test]
fn a_write_of_an_old_file_stores_them_off_with_the_revision() {
    let path = file_with(
        "breadcrumbs-write",
        r#"{"font_size": 14.0, "show_breadcrumbs": true}"#,
    );
    let before = read(&path, false).settings;
    let mut after = before.clone();
    after.font_size = 15.;
    write(&path, &changes(&before, &after), &named_keys(&after)).unwrap();

    let object = stored(&path);
    assert_eq!(object["font_size"], 15.0);
    assert_eq!(object["show_breadcrumbs"], false);
    assert_eq!(object[BREADCRUMBS_REVISION_KEY], 1);
    let again = read(&path, false).settings;
    assert!(
        !again.show_breadcrumbs,
        "the old default does not come back"
    );
    assert_eq!(again.font_size, 15.);
}

#[test]
fn breadcrumbs_turned_on_after_the_migration_stay_on() {
    let path = file_with("breadcrumbs-user-on", r#"{"show_breadcrumbs": true}"#);
    let dir = path.parent().unwrap().to_path_buf();
    let before = read(&path, false).settings;
    assert!(!before.show_breadcrumbs);
    let mut after = before.clone();
    after.show_breadcrumbs = true;
    save_settings_changes(&dir, &before, &after).unwrap();

    assert!(read(&path, false).settings.show_breadcrumbs);
}
