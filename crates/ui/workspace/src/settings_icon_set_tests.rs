//! The icon set of a settings file from before the revision: its old default, `arro`, takes
//! the set of the IntelliJ New UI once, and the first write that names the revision keeps it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{ICON_SET_REVISION_KEY, changes, named_keys, read, save_settings_changes, write};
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
fn a_new_installation_shows_the_icons_of_the_intellij_new_ui() {
    assert_eq!(Settings::default().icon_set, "intellij");
}

#[test]
fn an_old_file_with_the_old_default_takes_the_new_set() {
    let path = file_with("icons-old-default", r#"{"icon_set": "arro"}"#);
    assert_eq!(read(&path, false).settings.icon_set, "intellij");
    assert_eq!(stored(&path)["icon_set"], "arro", "a read writes nothing");
}

#[test]
fn a_set_of_the_user_stays() {
    let path = file_with("icons-own", r#"{"icon_set": "mine"}"#);
    assert_eq!(read(&path, false).settings.icon_set, "mine");
}

#[test]
fn a_write_stores_the_new_set_with_the_revision_and_arro_chosen_after_stays() {
    let path = file_with("icons-write", r#"{"font_size": 14.0, "icon_set": "arro"}"#);
    let before = read(&path, false).settings;
    let mut after = before.clone();
    after.font_size = 15.;
    write(&path, &changes(&before, &after), &named_keys(&after)).unwrap();
    let object = stored(&path);
    assert_eq!(object["icon_set"], "intellij");
    assert_eq!(object[ICON_SET_REVISION_KEY], 2);

    let dir = path.parent().unwrap().to_path_buf();
    let before = read(&path, false).settings;
    let mut after = before.clone();
    after.icon_set = "arro".to_owned();
    save_settings_changes(&dir, &before, &after).unwrap();
    assert_eq!(read(&path, false).settings.icon_set, "arro");
}
