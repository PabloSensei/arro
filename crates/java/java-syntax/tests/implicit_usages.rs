//! The declarations a framework calls: the controller of a web application as it looks
//! in a real project, and a plain class where an unused method stays unused.

use java_syntax::implicit_use_spans;

/// The line of the first place of `needle`, from zero.
fn line_of(text: &str, needle: &str) -> u32 {
    let at = text
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} is in the text"));
    text[..at].bytes().filter(|byte| *byte == b'\n').count() as u32
}

fn covers(spans: &[std::ops::Range<u32>], line: u32) -> bool {
    spans.iter().any(|span| span.contains(&line))
}

/// A bean that the framework starts and calls through its constructor, with the methods
/// of a controller around it. All of them are implicit; a plain method is not.
#[test]
fn a_controller_and_its_constructor_and_handlers_are_implicit() {
    let text = r#"import org.springframework.stereotype.Controller;

@Controller
public class OwnerController {
    private final OwnerRepository owners;

    public OwnerController(OwnerRepository owners) {
        this.owners = owners;
    }

    @InitBinder
    public void setAllowedFields(WebDataBinder dataBinder) {
        dataBinder.setDisallowedFields("id");
    }

    @ModelAttribute("owner")
    public Owner findOwner(int id) {
        return null;
    }

    @GetMapping("/owners/{ownerId}")
    public String showOwner(int id) {
        return "";
    }

    public void plain() {
    }
}
"#;
    let spans = implicit_use_spans(text);
    assert!(
        covers(&spans, line_of(text, "class OwnerController")),
        "a controller is implicit: {spans:?}"
    );
    assert!(
        covers(&spans, line_of(text, "public OwnerController")),
        "the constructor of a bean is implicit: {spans:?}"
    );
    assert!(
        covers(&spans, line_of(text, "public void setAllowedFields")),
        "@InitBinder is implicit: {spans:?}"
    );
    assert!(
        spans.iter().any(|span| {
            span.start == line_of(text, "@InitBinder")
                && span.contains(&line_of(text, "public void setAllowedFields"))
        }),
        "the span starts at the annotation: {spans:?}"
    );
    assert!(
        covers(&spans, line_of(text, "public Owner findOwner")),
        "@ModelAttribute is implicit: {spans:?}"
    );
    assert!(
        covers(&spans, line_of(text, "public String showOwner")),
        "a handler mapping is implicit: {spans:?}"
    );
    assert!(
        !covers(&spans, line_of(text, "public void plain")),
        "a plain method is not implicit: {spans:?}"
    );
    assert!(!covers(&spans, 0), "an import is not implicit: {spans:?}");
}

/// An ordinary class of the project keeps the count of no usages above its members.
#[test]
fn a_plain_class_and_its_constructor_and_methods_are_not_implicit() {
    let text = "\
class Plain {
    Plain() {
    }

    void run() {
    }

    @Deprecated
    void old() {
    }
}
";
    let spans = implicit_use_spans(text);
    for needle in ["class Plain", "Plain()", "void run", "void old"] {
        assert!(
            !covers(&spans, line_of(text, needle)),
            "{needle:?} is not implicit: {spans:?}"
        );
    }
}

/// The annotations of the framework and of Jackson make a member called by them implicit
/// even outside a class a stereotype starts.
#[test]
fn annotated_constructors_and_methods_are_implicit() {
    let text = "\
class Wiring {
    @Autowired
    Wiring(Clock clock) {
    }

    @JsonCreator
    static Wiring of(String text) {
        return null;
    }

    @ExceptionHandler
    void handle() {
    }
}
";
    let spans = implicit_use_spans(text);
    for needle in ["Wiring(Clock", "static Wiring of", "void handle"] {
        assert!(
            covers(&spans, line_of(text, needle)),
            "{needle:?} is implicit: {spans:?}"
        );
    }
}

/// A test runner starts the class of tests through its constructor too.
#[test]
fn the_constructor_of_a_test_class_is_implicit() {
    let text = "\
class OwnerTests {
    OwnerTests(OwnerRepository owners) {
    }

    @Test
    void adds() {
    }
}
";
    let spans = implicit_use_spans(text);
    assert!(
        covers(&spans, line_of(text, "OwnerTests(OwnerRepository")),
        "a test class constructor is implicit: {spans:?}"
    );
}
