//! Reloading a file that changed its encoding and line ends on disk takes the format of
//! the disk, so a later save writes the file as it was changed instead of restoring the
//! old legacy encoding and CRLF.

use std::fs;

use editor_view::EditorState;
use text_core::{Eol, EolStyle, FileFormat};

#[test]
fn a_reload_takes_the_encoding_and_line_ends_of_the_file_on_disk() {
    let directory = test_support::TempDir::new("editor-view-reload-format");
    let path = directory.path().join("Legacy.txt");
    let legacy_text = [
        "// Класс хранит заказы покупателей",
        "class Legacy {",
        "}",
        "",
    ]
    .join("\n");
    let legacy = FileFormat::default()
        .with_encoding_name("windows-1251")
        .unwrap()
        .with_eol(Eol::CrLf);
    fs::write(&path, text_core::encode(&legacy_text, &legacy)).unwrap();

    let mut state = EditorState::load(&path, None, None).unwrap();
    assert_eq!(state.encoding_name(), "windows-1251");
    assert_eq!(state.eol_name(), "CRLF");

    // Another tool rewrites the file as UTF-8 with LF, and with new text.
    let utf8_text = [
        "// Класс хранит заказы",
        "// Новая строка",
        "class Legacy {",
        "}",
        "",
    ]
    .join("\n");
    fs::write(&path, utf8_text.as_bytes()).unwrap();
    let decoded = text_core::read_file(&path).unwrap();
    assert!(state.reload(decoded).is_ok());
    assert_eq!(state.encoding_name(), "UTF-8");
    assert_eq!(state.eol_name(), "LF");

    // The save after the reload keeps the format the file has now.
    state.prepare_save();
    let saved = EditorState::save_snapshot(&path, state.snapshot_for_save());
    assert!(saved.result.is_ok(), "{:?}", saved.result);
    assert_eq!(fs::read(&path).unwrap(), utf8_text.as_bytes());
    assert_eq!(state.format(), FileFormat::default());
    assert_eq!(state.format().eol, EolStyle::Uniform(Eol::Lf));
}
