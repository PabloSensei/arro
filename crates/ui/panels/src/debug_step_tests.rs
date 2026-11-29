//! The frames of the hidden classes of the runtime, which a debugger gets without a
//! source and a line: a lambda, a proxy, a generated accessor or a class named only by
//! its address. They belong to the group of the libraries, unlike a frame of the project.

use std::path::{Path, PathBuf};

use dap_client::Frame;

use super::is_library_frame;

fn frame(name: &str, source: Option<&str>, line: u32) -> Frame {
    Frame {
        id: 1,
        name: name.to_owned(),
        source: source.map(PathBuf::from),
        line,
        column: 0,
    }
}

#[test]
fn a_hidden_or_lambda_frame_joins_the_library_group() {
    let root = Path::new("C:/work/demo");
    let hidden = [
        frame("0x0000024bad112448.apply", None, 0),
        frame("demo.Controller$$Lambda$12.0x00000008000a1c40.run", None, 0),
        frame("com.example.Proxy$Proxy3.invoke", None, 0),
        frame(
            "jdk.internal.reflect.GeneratedMethodAccessor7.invoke",
            None,
            0,
        ),
    ];
    for frame in hidden {
        assert!(
            is_library_frame(&frame, root),
            "{} belongs to the libraries",
            frame.name
        );
    }
}

#[test]
fn a_project_frame_stays_out_of_the_library_group() {
    let root = Path::new("C:/work/demo");
    // A frame of the project with a source.
    assert!(!is_library_frame(
        &frame(
            "demo.PetControllerTests.initCreationForm()",
            Some("C:/work/demo/src/demo/PetControllerTests.sample"),
            91
        ),
        root
    ));
    // A project frame that the adapter gave no source for keeps its line.
    assert!(!is_library_frame(
        &frame("demo.PetControllerTests.initCreationForm()", None, 91),
        root
    ));
    // A name that is no hidden class stays even without a source and a line.
    assert!(!is_library_frame(&frame("run", None, 0), root));
    // A frame of the project is not a library even when its name looks generated.
    assert!(!is_library_frame(
        &frame(
            "demo.Outer$$Lambda$1.run",
            Some("C:/work/demo/src/demo/Outer.sample"),
            12
        ),
        root
    ));
}
