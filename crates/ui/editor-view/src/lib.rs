//! The code editor view. `EditorState` holds the document and every command and knows
//! nothing about the toolkit; `EditorView` turns events into commands and paints.

#[cfg(test)]
mod action_preview_tests;
mod actions;
mod annotate;
mod bar;
mod blocks;
mod bookmarks;
#[cfg(test)]
mod brace_enter_tests;
mod bundle;
mod code_lens;
mod completion_usage;
mod declaration;
mod decor;
mod delete;
#[cfg(test)]
mod edit_tests;
mod element;
#[cfg(test)]
mod enter_blank_tests;
mod find_history;
mod generate;
mod hierarchy;
mod hippie;
mod input;
mod live;
mod markdown_images;
mod markdown_preview;
mod popups;
mod quick_doc;
mod refactor;
mod regions;
mod rename;
mod rendered_doc;
mod scrollbar;
mod semantic;
mod spelling;
mod state;
mod style;
#[cfg(test)]
mod style_tests;
#[cfg(test)]
mod t0515_tests;
#[cfg(test)]
mod t0536_tests;
mod view;

pub use annotate::BlameNote;
pub use bookmarks::{
    BookmarkEntry, BookmarkGroup, BookmarkPlace, BookmarkRevision, add_bookmark_group,
    bookmark_default_group, bookmark_entries, bookmark_groups, delete_bookmark_group,
    install_bookmarks, make_bookmark_group_default, move_bookmark_to_group, remove_bookmark,
    rename_bookmark_group, set_bookmark_description,
};
pub use bundle::{BundleChanged, BundleHost, BundleMode, BundleModes};
pub use completion_usage::{CompletionUsage, install_completion_usage};
pub use decor::PaneDecor;
pub use element::StripeKind;
#[cfg(any(test, feature = "test-support"))]
pub use element::{reset_widest_row_counts, widest_row_counts};
pub use find_history::{FindHistory, install_find_history};
pub use live::{KeyUse, LiveTemplates, TemplateList};
pub use markdown_preview::PreviewMode;
pub use markdown_preview::PreviewModes;
pub use quick_doc::{
    DocAlign, DocBlock, DocHost, DocImage, DocInline, DocLinkHandler, DocPicture, DocSelectEvent,
    DocSelectHandler, display_text as display_documentation, parse as parse_documentation,
    parse_hover, render_document, split_line_fragment,
};
pub use refactor::FolderMove;
pub use semantic::{
    CompletionCase, CompletionSources, ExternalLinks, ExternalOpener, FileLanguages,
    InspectionProfile, LocalCompletions, Semantic, SymbolLookup, completion_order,
    completion_order_with, completion_parts, expand_snippet, show_location, uri_path,
};
pub use spelling::SpellingMark;
pub use state::{
    ActionsOnSave, Conflict, EditorState, LoadError, SaveOptions, SaveResult, Saved, TrimTrailing,
};
pub use style::{
    EditorStyle, LINE_HEIGHT_RATIO, SemanticLook, line_height_at, line_height_for,
    snapped_font_size,
};
// The language data a caller needs to describe its files to the editor, and to build
// one in a test.
#[cfg(any(test, feature = "test-support"))]
pub use hierarchy::{DefinitionRowView, DefinitionView};
pub use syntax::{FoldStyle, HighlightKind, HighlightSpan, LanguageConfig, StatementRules};
pub use templates::{ANY as TEMPLATE_ANY, Kind as TemplateKind, Template, TemplateLanguage};
pub use view::{
    ActionMark, AiProblem, CodeStyleLanguages, CoverageMark, CoverageState, DebugValue,
    DetailedUsage, DocumentationQuery, EditorEvent, EditorOptions, EditorView, EndpointMark,
    ExtraTemplates, FileBar, FileIcon, GutterKind, GutterMark, InlayPaint, InlineValue,
    InlineWatchRow, Languages, LineDeclaration, OutlineItem, OutlineKind, PasteText, PlaceMark,
    PlaceTarget, PlainSyntax, ProblemSummary, RowPaint, RunFiles, RunMark, RunMarkState, Spot,
    TemplateSettings, Usage, UsagesUpdate, bookmarks, clipboard_history, highlight_text,
    install_clipboard_history_sink, install_keymap, next_usages_search, set_clipboard_history,
};
