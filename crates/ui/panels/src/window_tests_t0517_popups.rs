//! The popups of IDEA as the window draws them, without a real window: the File Structure
//! selects the declaration the caret is in, folds a declaration with its arrow and keeps a gap
//! under its last row; Recent Files has its checkbox in the title row, the tool windows in a
//! column left of the files, and the search field when one types; the groups of Settings are
//! closed except the one of the page in force, and a search opens the group of its match.

use std::fs;
use std::path::PathBuf;

use ui_kit::gpui;
use ui_kit::gpui::{TestAppContext, VisualTestContext, WindowHandle, point};
use ui_kit::metrics::POPUP_PADDING;
use ui_kit::px;
use workspace::{LOG_TOOL, Workspace};

use crate::outline::SymbolsFor;
use crate::settings::SettingsView;
use crate::settings_catalog::{self, SettingsPage};
use crate::structure::ActiveStructure;
use crate::window_tests::{
    bounds_of, click, draw, editor_of, open_path, open_sample_window, open_window, press, scratch,
    type_text,
};
use crate::window_tests_file_structure_signatures::palette;
use crate::window_tests_ui::wait_for;

const OUTER: &str = r#"package demo;

public class Outer {
    public void first() {}

    static class Inner {
        void nested() {}
    }

    public void last() {}
}
"#;

/// A window on the source file of `class` with the text `text`, read by the language of the
/// application, with its outline read.
fn source_window(
    cx: &mut TestAppContext,
    name: &str,
    class: &str,
    text: &str,
) -> (PathBuf, WindowHandle<Workspace>) {
    let root = scratch(name);
    let source = root.join("src").join(window_language::source_name(class));
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, text).unwrap();
    let window = open_window(cx, root);
    cx.update(|cx| cx.set_global(SymbolsFor(window_language::symbols_for)));
    cx.run_until_parked();
    draw(cx, window);
    open_path(cx, window, &source);
    let structure = cx.update(|cx| cx.global::<ActiveStructure>().0.clone());
    wait_for(cx, "the outline of the file", |cx| {
        !structure
            .read_with(cx, |panel, cx| panel.lines(cx))
            .is_empty()
    });
    (source, window)
}

/// Whether an element with the debug selector is on screen.
fn on_screen(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.debug_bounds(selector).is_some()
}

/// A debug selector built at run time: the tests keep the selectors of the popup by index.
fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// The selector of the row of the Settings tree that holds `page`.
fn page_row(title: &str) -> &'static str {
    selector(format!(
        "settings-page-{}",
        title.to_lowercase().replace(' ', "-")
    ))
}

/// The selector of the arrow of a group of the Settings tree.
fn group_arrow(group: SettingsPage) -> &'static str {
    selector(format!(
        "settings-page-arrow-{}",
        group.title().to_lowercase().replace(' ', "-")
    ))
}

/// Opens the groups above `page` in the Settings tree with their arrows, outermost first, so that
/// the row of `page` is on screen. A group whose next row is on screen is open already.
pub(crate) fn reveal_settings_page(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    page: SettingsPage,
) {
    let mut groups = settings_catalog::groups_above(page);
    groups.reverse();
    for (index, group) in groups.iter().enumerate() {
        let next = groups.get(index + 1).copied().unwrap_or(page);
        if !on_screen(cx, window, page_row(next.title())) {
            click(cx, window, group_arrow(*group));
            draw(cx, window);
        }
    }
}

/// Opens the groups above the page whose row has the debug selector `row`, as
/// [`reveal_settings_page`] does. A selector that names no page changes nothing.
pub(crate) fn reveal_settings_row(
    cx: &mut TestAppContext,
    window: WindowHandle<Workspace>,
    row: &str,
) {
    let found = SettingsPage::ALL.into_iter().find(|page| {
        row == format!(
            "settings-page-{}",
            page.title().to_lowercase().replace(' ', "-")
        )
    });
    if let Some(page) = found {
        reveal_settings_page(cx, window, page);
    }
}

/// Opens the Settings window on the page of `setting`, as Find Action does.
fn open_settings(
    cx: &mut TestAppContext,
    name: &str,
    setting: &'static str,
) -> WindowHandle<Workspace> {
    let (_root, window) = open_sample_window(cx, name);
    window
        .update(cx, |workspace, window, cx| {
            SettingsView::show_at(workspace, window, cx, Some(setting));
        })
        .unwrap();
    cx.run_until_parked();
    draw(cx, window);
    bounds_of(cx, window, "settings");
    window
}

#[gpui::test]
fn the_file_structure_selects_the_declaration_the_caret_is_in(cx: &mut TestAppContext) {
    let (source, window) = source_window(cx, "t0517-caret", "Outer", OUTER);
    // Line 3 is `public void first() {}` in the body of the class, the caret is inside it.
    editor_of(cx, window, &source).update(cx, |view, cx| view.restore_caret(3, 22, cx));
    draw(cx, window);
    press(cx, window, "ctrl-f12");
    draw(cx, window);

    let popup = palette(cx, window);
    let (selected, rows) =
        popup.read_with(cx, |popup, _| (popup.selected_row(), popup.rows_text()));
    assert_eq!(
        rows[selected].0, "first",
        "the declaration of the caret is selected: {rows:?}"
    );
}

#[gpui::test]
fn a_declaration_with_declarations_inside_it_folds_with_its_arrow(cx: &mut TestAppContext) {
    let (_, window) = source_window(cx, "t0517-fold", "Outer", OUTER);
    press(cx, window, "ctrl-f12");
    draw(cx, window);

    let popup = palette(cx, window);
    let rows = popup.read_with(cx, |popup, _| popup.rows_text());
    let inner = rows
        .iter()
        .position(|(title, _)| title == "Inner")
        .unwrap_or_else(|| panic!("Inner is listed: {rows:?}"));
    assert!(
        on_screen(cx, window, selector(format!("palette-fold-{inner}"))),
        "a declaration with declarations inside it has an arrow"
    );
    assert!(
        rows.iter().any(|(title, _)| title == "nested"),
        "the declarations inside are listed while open: {rows:?}"
    );

    click(cx, window, selector(format!("palette-fold-{inner}")));
    draw(cx, window);
    let rows = popup.read_with(cx, |popup, _| popup.rows_text());
    assert!(
        rows.iter().all(|(title, _)| title != "nested"),
        "a folded declaration hides the declarations inside it: {rows:?}"
    );
    assert!(
        rows.iter().any(|(title, _)| title == "Inner")
            && rows.iter().any(|(title, _)| title == "last"),
        "the folded declaration and the ones after it stay listed: {rows:?}"
    );
}

#[gpui::test]
fn the_last_row_of_the_file_structure_keeps_the_gap_of_the_popup(cx: &mut TestAppContext) {
    let methods: String = (0..40)
        .map(|index| format!("    void method{index:02}() {{}}\n"))
        .collect();
    let text = format!("package demo;\n\npublic class Long {{\n{methods}}}\n");
    let (_, window) = source_window(cx, "t0517-bottom", "Long", &text);
    press(cx, window, "ctrl-f12");
    draw(cx, window);

    // Scrolled to its end, the list ends with its last row and the gap under it.
    let popup = palette(cx, window);
    let scroll = popup.read_with(cx, |popup, _| popup.list_scroll().clone());
    scroll.set_offset(point(px(0.), -scroll.max_offset().y));
    draw(cx, window);

    let rows = popup.read_with(cx, |popup, _| popup.rows_text());
    let last = bounds_of(
        cx,
        window,
        selector(format!("palette-row-{}", rows.len() - 1)),
    );
    let popup_frame = bounds_of(cx, window, "palette");
    let gap = f32::from(popup_frame.bottom()) - f32::from(last.bottom());
    assert!(
        gap >= 2. * POPUP_PADDING - 0.5,
        "the last row keeps the gap of the popup under it: gap {gap}"
    );
}

#[gpui::test]
fn recent_files_has_the_checkbox_in_its_title_row(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "t0517-recent-checkbox");
    press(cx, window, "ctrl-e");
    draw(cx, window);

    let header = bounds_of(cx, window, "palette-header");
    let checkbox = bounds_of(cx, window, "palette-edited-only");
    let middle = checkbox.center().y;
    assert!(
        middle >= header.top() && middle <= header.bottom(),
        "the checkbox stands in the title row: {checkbox:?} in {header:?}"
    );
    assert!(
        checkbox.left() > header.center().x,
        "the checkbox stands at the right of the title: {checkbox:?} in {header:?}"
    );
}

#[gpui::test]
fn recent_files_lists_the_tool_windows_in_a_column_left_of_the_files(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "t0517-recent-columns");
    press(cx, window, "ctrl-e");
    draw(cx, window);

    let tools = palette(cx, window).read_with(cx, |popup, _| popup.tool_shortcuts());
    assert!(
        tools.iter().any(|(title, _)| title == "Git"),
        "the Git window is in the column: {tools:?}"
    );
    let column = bounds_of(cx, window, "palette-tools-column");
    let files = bounds_of(cx, window, "palette-files-column");
    assert!(
        column.right() <= files.left() + px(1.),
        "the tool windows stand left of the files: {column:?} and {files:?}"
    );
}

#[gpui::test]
fn recent_files_enter_on_git_opens_the_git_window(cx: &mut TestAppContext) {
    let (_root, window) = open_sample_window(cx, "t0517-recent-git");
    press(cx, window, "ctrl-e");
    draw(cx, window);
    // Left goes to the column of the tool windows; Down walks it to Git.
    press(cx, window, "left");
    let popup = palette(cx, window);
    for _ in 0..40 {
        let title = popup.read_with(cx, |popup, _| {
            let rows = popup.rows_text();
            rows[popup.selected_row()].0.clone()
        });
        if title == "Git" {
            break;
        }
        press(cx, window, "down");
    }
    let title = popup.read_with(cx, |popup, _| {
        let rows = popup.rows_text();
        rows[popup.selected_row()].0.clone()
    });
    assert_eq!(title, "Git", "Down reaches the Git row of the column");

    press(cx, window, "enter");
    draw(cx, window);
    assert!(
        window
            .read_with(cx, |workspace, _| workspace.tool_open(LOG_TOOL))
            .unwrap(),
        "Enter on Git opens the Git window"
    );
}

#[gpui::test]
fn recent_files_shows_the_search_field_when_typing_and_filters_both_columns(
    cx: &mut TestAppContext,
) {
    let (_root, window) = open_sample_window(cx, "t0517-recent-speed");
    press(cx, window, "ctrl-e");
    draw(cx, window);
    assert!(
        !on_screen(cx, window, "palette-input"),
        "Recent Files has no search field before a letter is typed"
    );

    type_text(cx, window, "git");
    draw(cx, window);
    assert!(
        on_screen(cx, window, "palette-input"),
        "typing shows the search field"
    );
    let tools = palette(cx, window).read_with(cx, |popup, _| popup.tool_shortcuts());
    assert!(
        tools.iter().any(|(title, _)| title == "Git"),
        "the query keeps the Git window: {tools:?}"
    );
    assert!(
        tools.iter().all(|(title, _)| title != "Project"),
        "the query leaves out the windows it does not match: {tools:?}"
    );
}

#[gpui::test]
fn settings_groups_are_closed_except_the_group_of_the_page_in_force(cx: &mut TestAppContext) {
    // Terminal is in Tools: that group is open, and Editor is closed with its pages out of the tree.
    let window = open_settings(cx, "t0517-settings-groups", "terminal_shell");
    assert!(
        on_screen(cx, window, page_row("Editor")),
        "the group is listed"
    );
    assert!(
        !on_screen(cx, window, page_row("Font")),
        "the pages of a closed group are not listed"
    );
    assert!(
        on_screen(cx, window, page_row("Terminal")),
        "the page in force is listed"
    );

    click(cx, window, "settings-page-arrow-editor");
    draw(cx, window);
    assert!(
        on_screen(cx, window, page_row("Font")),
        "the arrow of the group opens its pages"
    );
}

#[gpui::test]
fn settings_search_opens_the_group_that_holds_a_match(cx: &mut TestAppContext) {
    let window = open_settings(cx, "t0517-settings-search", "terminal_shell");
    assert!(
        !on_screen(cx, window, page_row("Memory")),
        "System Settings is closed before the search"
    );

    type_text(cx, window, "Memory");
    draw(cx, window);
    assert!(
        on_screen(cx, window, page_row("Memory")),
        "the search opens the group with the match"
    );
}
