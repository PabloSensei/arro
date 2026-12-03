//! Quick documentation stays within a small stack: the blocks of a rich answer and of an
//! artificially deep one are read and walked in a thread of 256 KB, as the thread of the
//! window is close to its own limit in a debug build.

use crate::quick_doc::{
    DocBlock, DocInline, MAX_NESTING, display_text, parse, parse_with_lines, plain_inlines,
};

/// The answer of the server for `OwnerRepository.findById`, as the language writes it: a
/// signature, paragraphs with links and `<p>`, and the sections under their labels.
const ANSWER: &str = "\
```text
Optional<Owner> findById(Integer id)
```

Retrieve an [Owner](file:///owner/Owner.txt) from the data store by id.

<p>
This method returns an [Optional](file:///util/Optional.txt) containing the \
[Owner](file:///owner/Owner.txt) if found. If no [Owner](file:///owner/Owner.txt) is \
found with the provided id, it will return an empty \
[Optional](file:///util/Optional.txt).
</p>

**Parameters:**
`id` - the id to search for

**Returns:**
an [Optional](file:///util/Optional.txt) containing the \
[Owner](file:///owner/Owner.txt) if found, or an empty \
[Optional](file:///util/Optional.txt) if not found.

**Throws:**
`IllegalArgumentException` - if the id is null (assuming null is not a valid
input for id)
";

/// Runs `body` in a thread whose stack is as small as the one the task names.
fn in_a_small_stack<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .name("quick-doc-small-stack".into())
        .stack_size(256 * 1024)
        .spawn(body)
        .expect("the small thread starts")
        .join()
        .expect("the small thread finishes without overflowing its stack")
}

/// How deep the blocks nest, counted the way the readers and the renderer recurse.
fn nesting(blocks: &[DocBlock]) -> usize {
    blocks
        .iter()
        .map(|block| match block {
            DocBlock::Quote(inner) => 1 + nesting(inner),
            DocBlock::List { nested, .. } => {
                1 + nested
                    .iter()
                    .map(|blocks| nesting(blocks))
                    .max()
                    .unwrap_or(0)
            }
            DocBlock::Details { blocks, .. } => 1 + nesting(blocks),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn a_repository_method_answer_reads_in_a_small_stack() {
    in_a_small_stack(|| {
        let blocks = parse(ANSWER);
        let text = display_text(&blocks, None);
        assert!(
            text.contains("Retrieve an Owner from the data store by id."),
            "{text}"
        );
        assert!(text.contains("Parameters:"), "{text}");
        assert!(text.contains("id \u{2014} the id to search for"), "{text}");
        assert!(
            text.contains("IllegalArgumentException \u{2014} if the id is null"),
            "{text}"
        );
        assert!(!text.contains("**"), "the bold markers are gone: {text}");
        assert!(!text.contains("]("), "the link markers are gone: {text}");
        assert!(!text.contains("<p>"), "the paragraph tag is gone: {text}");
        assert!(nesting(&blocks) <= MAX_NESTING, "{blocks:?}");
    });
}

#[test]
fn a_huge_answer_and_deep_runs_read_in_a_small_stack() {
    in_a_small_stack(|| {
        let mut answer = String::from("```text\nOptional<Owner> findById(Integer id)\n```\n\n");
        for index in 0..300 {
            answer.push_str(&format!(
                "Paragraph {index} with **bold**, *italic*, `code` and \
                 [a link](file:///place/{index}.txt).\n\n"
            ));
            if index % 10 == 0 {
                answer.push_str("<p>An HTML paragraph of the answer.</p>\n\n");
                answer.push_str("> A quoted line of the answer.\n\n");
            }
        }
        // A list that nests deeper than any documentation: the reader stops at its limit and
        // keeps the words instead of growing the stack with the nesting.
        let mut list = String::new();
        for depth in 0..40 {
            list.push_str(&"  ".repeat(depth));
            list.push_str(&format!("- item {depth}\n"));
        }
        answer.push_str(&list);
        answer.push_str("\nThe last paragraph.\n");

        let blocks = parse(&answer);
        let text = display_text(&blocks, None);
        assert!(text.contains("Paragraph 0 with bold"), "{text:.200}");
        assert!(text.contains("The last paragraph."), "{text:.200}");
        assert!(
            nesting(&blocks) <= MAX_NESTING,
            "the answer nests deeper than the reader allows: {}",
            nesting(&blocks)
        );

        // The same list read as a file keeps its structure, and the limit bounds it too.
        let (file_blocks, _) = parse_with_lines(&list);
        assert!(
            nesting(&file_blocks) <= MAX_NESTING,
            "the file nests deeper than the reader allows: {}",
            nesting(&file_blocks)
        );
        let file_text = display_text(&file_blocks, None);
        assert!(file_text.contains("item 0"), "{file_text:.200}");
        assert!(file_text.contains("item 39"), "{file_text:.200}");

        // A run nested far beyond the limit of the parser: the plain text still sums it up
        // without recursion. The run is leaked, so that its own recursive drop does not
        // stand in for the walk this test checks.
        let mut run = DocInline::Text("deep".to_owned());
        for _ in 0..10_000 {
            run = DocInline::Strong(vec![run]);
        }
        let run = Box::leak(Box::new(run));
        assert_eq!(plain_inlines(std::slice::from_ref(run)), "deep");
    });
}
