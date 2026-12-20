//! The markdown of an agent reply, read into the blocks of the documentation reader.

use editor_view::DocBlock;

/// The blocks an agent reply is drawn from.
pub(crate) fn parse(text: &str) -> Vec<DocBlock> {
    editor_view::parse_documentation(text)
}

#[cfg(test)]
mod tests {
    use editor_view::{DocBlock, DocInline};

    use super::parse;

    fn plain(inlines: &[DocInline]) -> String {
        inlines
            .iter()
            .map(|inline| match inline {
                DocInline::Text(text) | DocInline::Code(text) => text.clone(),
                DocInline::Strong(children) | DocInline::Emphasis(children) => plain(children),
                DocInline::Link { text, .. } => plain(text),
                DocInline::Image(image) => image.alt.clone(),
            })
            .collect()
    }

    #[test]
    fn headings_keep_their_levels() {
        let blocks = parse("# One\n\n## Two\n\n### Three");
        let levels: Vec<(usize, String)> = blocks
            .iter()
            .filter_map(|block| match block {
                DocBlock::Heading { level, text } => Some((*level, plain(text))),
                _ => None,
            })
            .collect();
        assert_eq!(
            levels,
            vec![
                (1, "One".to_string()),
                (2, "Two".to_string()),
                (3, "Three".to_string()),
            ]
        );
    }

    #[test]
    fn bullet_and_numbered_lists_keep_their_kind() {
        let blocks = parse("- one\n- two\n\n1. first\n2. second");
        let lists: Vec<(bool, Vec<String>)> = blocks
            .iter()
            .filter_map(|block| match block {
                DocBlock::List { ordered, items, .. } => Some((
                    *ordered,
                    items.iter().map(|item| plain(item)).collect::<Vec<_>>(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            lists,
            vec![
                (false, vec!["one".to_string(), "two".to_string()]),
                (true, vec!["first".to_string(), "second".to_string()]),
            ]
        );
    }

    #[test]
    fn inline_markup_keeps_its_kinds() {
        let blocks = parse("Use `code`, **bold**, *italic* and [docs](https://example.com).");
        let DocBlock::Paragraph(inlines) = &blocks[0] else {
            panic!("the line is a paragraph: {blocks:?}");
        };
        assert!(
            inlines
                .iter()
                .any(|inline| matches!(inline, DocInline::Code(text) if text == "code")),
            "{inlines:?}"
        );
        assert!(
            inlines
                .iter()
                .any(|inline| matches!(inline, DocInline::Strong(_))),
            "{inlines:?}"
        );
        assert!(
            inlines
                .iter()
                .any(|inline| matches!(inline, DocInline::Emphasis(_))),
            "{inlines:?}"
        );
        assert!(
            inlines.iter().any(|inline| matches!(
                inline,
                DocInline::Link { url, .. } if url == "https://example.com"
            )),
            "{inlines:?}"
        );
    }

    #[test]
    fn paragraphs_and_line_breaks_stay_separate() {
        let blocks = parse("first line  \nsecond line\n\nnext paragraph");
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        let DocBlock::Paragraph(first) = &blocks[0] else {
            panic!("the first block is a paragraph: {blocks:?}");
        };
        let shown = plain(first);
        assert!(shown.contains("first line"), "{shown:?}");
        assert!(shown.contains("second line"), "{shown:?}");
        assert!(shown.contains('\n'), "{shown:?}");
        let DocBlock::Paragraph(second) = &blocks[1] else {
            panic!("the second block is a paragraph: {blocks:?}");
        };
        assert_eq!(plain(second), "next paragraph");
    }

    #[test]
    fn code_blocks_keep_their_language_and_text() {
        let blocks = parse("```rust\nfn main() {}\n```\n\n```\nplain\n```");
        let codes: Vec<(Option<String>, String)> = blocks
            .iter()
            .filter_map(|block| match block {
                DocBlock::Code { language, text, .. } => Some((language.clone(), text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(codes.len(), 2, "{codes:?}");
        assert_eq!(codes[0].0.as_deref(), Some("rust"));
        assert!(codes[0].1.contains("fn main()"), "{:?}", codes[0]);
        assert_eq!(codes[1].0, None);
        assert!(codes[1].1.contains("plain"), "{:?}", codes[1]);
    }

    #[test]
    fn an_unclosed_code_block_is_still_a_code_block() {
        let blocks = parse("```python\nprint('still open')");
        assert!(
            blocks.iter().any(|block| matches!(
                block,
                DocBlock::Code { language, text, .. }
                    if language.as_deref() == Some("python") && text.contains("still open")
            )),
            "{blocks:?}"
        );
    }
}
