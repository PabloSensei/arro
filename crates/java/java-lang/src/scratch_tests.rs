//! The opening text of a Java scratch file, and none for a format of another language.

use std::path::Path;

use crate::scratch_text;

#[test]
fn a_java_scratch_file_opens_with_the_class_of_idea() {
    assert_eq!(
        scratch_text(Path::new("scratch_1.java")).as_deref(),
        Some("class Scratch {\n    public static void main(String[] args) {\n        \n    }\n}\n")
    );
    assert_eq!(
        scratch_text(Path::new("scratch_2.JAVA")).as_deref(),
        Some("class Scratch {\n    public static void main(String[] args) {\n        \n    }\n}\n"),
        "the extension compares without its case"
    );
}

#[test]
fn another_language_has_no_scratch_template() {
    assert_eq!(scratch_text(Path::new("scratch_1.kt")), None);
    assert_eq!(scratch_text(Path::new("scratch_1")), None);
}
