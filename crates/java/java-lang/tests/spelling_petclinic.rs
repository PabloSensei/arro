//! Spelling of the PetClinic corpus: the words of the code are no typos, the names of
//! people stay ones.
//!
//! The first test needs no corpus. The second needs `IDE_CORPUS` with `src/petclinic`
//! and a dictionary of English on the machine; run it with `--ignored`:
//!
//! `IDE_CORPUS=<folder> cargo test -p java-lang --test spelling_petclinic -- --ignored`

use std::path::Path;

use spelling::{Region, Speller};

/// The places the spelling check reads in a source file: comments, strings and the
/// names of declarations.
fn regions(source: &str) -> Vec<Region> {
    java_syntax::spelling_places(source)
        .into_iter()
        .map(|place| Region {
            range: place.range,
            declaration: place.declaration,
        })
        .collect()
}

#[test]
fn a_petclinic_test_has_no_typos_besides_the_author_name() {
    let source = r#"/**
 * Test class for the {@link PetController}
 *
 * @author Colin But
 * @author Wick Dynex
 */
class PetControllerTests {
    private MockMvc mockMvc;

    @Test
    void initCreationForm() throws Exception {
        mockMvc.perform(get("/owners/{ownerId}/pets/new"));
    }
}
"#;
    // The ordinary English of the snippet, as a prose dictionary of the machine knows
    // it. The words of the code itself come from the built-in dictionaries.
    let speller = Speller::with_words(
        [
            "test",
            "class",
            "for",
            "the",
            "link",
            "pet",
            "controller",
            "author",
            "colin",
            "but",
            "wick",
            "tests",
            "private",
            "mock",
            "void",
            "creation",
            "form",
            "owners",
            "owner",
            "pets",
            "new",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    let found = speller.check(source, &regions(source));
    let words: Vec<&str> = found.iter().map(|miss| miss.word.as_str()).collect();
    assert_eq!(words, ["Dynex"], "only the family name stays a typo");
}

#[test]
#[ignore = "needs IDE_CORPUS with src/petclinic and a dictionary of English"]
fn the_petclinic_sources_have_no_typos_besides_author_names() {
    let root =
        std::env::var("IDE_CORPUS").expect("IDE_CORPUS names the folder that holds src/petclinic");
    let root = Path::new(&root);
    let settings = test_support::scratch("spelling-petclinic-settings");
    let speller = Speller::load(spelling::LANGUAGE, &settings, root);
    assert!(
        speller.enabled(),
        "the machine has no dictionary of English, so the check would accept every word"
    );
    // The authors of the files: their names are no typos of the code.
    let authors = ["dynex", "hoeller", "isvy", "poutsma", "syer"];
    let files = [
        "src/petclinic/src/test/java/org/springframework/samples/petclinic/owner/PetControllerTests.java",
        "src/petclinic/src/main/java/org/springframework/samples/petclinic/owner/OwnerController.java",
        "src/petclinic/src/main/java/org/springframework/samples/petclinic/PetClinicApplication.java",
    ];
    for file in files {
        let path = root.join(file);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let found = speller.check(&text, &regions(&text));
        let words: Vec<String> = found.iter().map(|miss| miss.word.to_lowercase()).collect();
        if file.ends_with("PetControllerTests.java") {
            assert_eq!(words, ["dynex"], "only the family name stays a typo");
        }
        for word in words {
            assert!(
                authors.contains(&word.as_str()),
                "{file}: the word of the code `{word}` is a typo"
            );
        }
    }
}
