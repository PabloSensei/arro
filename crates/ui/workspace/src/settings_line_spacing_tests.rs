//! The line spacing of a settings file from before the revision: its old default, 1.0, takes
//! the new default once, and the first write that names the revision keeps it there.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{LINE_SPACING_REVISION_KEY, changes, named_keys, read, save_settings_changes, write};
use crate::settings::{DEFAULT_LINE_SPACING, SETTINGS_FILE};

fn file_with(name: &str, text: &str) -> PathBuf {
    let dir = test_support::scratch(name);
    let path = dir.join(SETTINGS_FILE);
    fs::write(&path, text).unwrap();
    path
}

/// The keys of the file as they are written, without any reading of the settings.
fn stored(path: &Path) -> Map<String, Value> {
    let text = fs::read_to_string(path).unwrap();
    match serde_json::from_str::<Value>(&text).unwrap() {
        Value::Object(object) => object,
        other => panic!("the file holds {other}"),
    }
}

#[test]
fn a_file_with_the_old_default_takes_the_new_one_and_a_read_writes_nothing() {
    let path = file_with(
        "spacing-old-default",
        r#"{"font_size": 14.0, "line_spacing": 1.0}"#,
    );
    let reading = read(&path, false);
    assert_eq!(reading.settings.line_spacing, DEFAULT_LINE_SPACING);
    assert_eq!(reading.settings.font_size, 14.);
    assert_eq!(
        stored(&path)["line_spacing"],
        1.0,
        "a read leaves the file as it is"
    );
}

#[test]
fn a_custom_spacing_of_an_old_file_stays_as_it_is() {
    let path = file_with("spacing-custom", r#"{"line_spacing": 1.4}"#);
    assert_eq!(read(&path, false).settings.line_spacing, 1.4);
}

#[test]
fn a_file_with_the_revision_keeps_the_spacing_of_one_the_user_chose() {
    let path = file_with(
        "spacing-revised",
        r#"{"line_spacing": 1.0, "line_spacing_revision": 2}"#,
    );
    assert_eq!(read(&path, false).settings.line_spacing, 1.0);
}

#[test]
fn a_write_of_an_old_file_stores_the_migrated_spacing_with_the_revision() {
    let path = file_with(
        "spacing-write",
        r#"{"font_size": 14.0, "line_spacing": 1.0}"#,
    );
    let before = read(&path, false).settings;
    let mut after = before.clone();
    after.font_size = 15.;
    write(&path, &changes(&before, &after), &named_keys(&after)).unwrap();

    let object = stored(&path);
    assert_eq!(object["font_size"], 15.0);
    assert_eq!(object["line_spacing"], 1.2);
    assert_eq!(object[LINE_SPACING_REVISION_KEY], 2);
    let again = read(&path, false).settings;
    assert_eq!(
        again.line_spacing, DEFAULT_LINE_SPACING,
        "the migration ran once"
    );
    assert_eq!(again.font_size, 15.);
}

#[test]
fn a_spacing_of_one_chosen_after_the_migration_stays_one() {
    let path = file_with("spacing-user-one", r#"{"line_spacing": 1.0}"#);
    let dir = path.parent().unwrap().to_path_buf();
    let before = read(&path, false).settings;
    assert_eq!(before.line_spacing, DEFAULT_LINE_SPACING);
    let mut after = before.clone();
    after.line_spacing = 1.0;
    save_settings_changes(&dir, &before, &after).unwrap();

    assert_eq!(read(&path, false).settings.line_spacing, 1.0);
}
