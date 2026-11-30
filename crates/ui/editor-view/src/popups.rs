//! The popups of the editor and the rules that keep them from covering each other.
//!
//! The completion list, Alt+Enter, Parameter Info and the note under the caret are
//! windows over the same place of the text, so they follow one order: a newer popup
//! hides the older one that would stand in its way, Escape closes the topmost, and
//! Parameter Info keeps to the other side of the line than the completion list. The
//! pointer popup of the documentation never opens over a list. These rules live here
//! rather than at every place that opens a popup.

use text_core::TextStore;
use ui_kit::metrics::{CODE_LINE_HEIGHT, SPACE_M, SPACE_S, SPACE_XL};
use ui_kit::prelude::*;
use ui_kit::*;

use crate::element::TEXT_INSET;
use crate::semantic::{CompletionDoc, MAX_SHOWN, completion_doc_rows, is_word};
use crate::view::EditorView;

/// A popup of the editor that stands over the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Popup {
    /// The completion list.
    Completion,
    /// The overloads of the call around the caret, Ctrl+P.
    ParameterInfo,
    /// Alt+Enter: the intentions and the quick fixes of the place.
    Actions,
    /// Ctrl+B found several places: the list to pick one from.
    Navigation,
    /// The documentation of a name, from Ctrl+Q or the pointer.
    QuickDoc,
    /// The note under the caret: the problem of the place or a failed navigation.
    Note,
}

/// The `(` of the call around `at`, when it is on the same line: Parameter Info stands
/// at the opening bracket of the call rather than where the caret happens to be.
fn call_open_paren(store: &text_core::RopeStore, at: usize) -> Option<usize> {
    let mut depth = 0;
    let mut offset = at.min(store.len());
    while offset > 0 {
        let previous = store.prev_boundary(offset);
        let character = store.char_at(previous)?;
        match character {
            ')' | ']' | '}' => depth += 1,
            '(' => {
                if depth == 0 {
                    return Some(previous);
                }
                depth -= 1;
            }
            '\n' | ';' | '{' => return None,
            _ => {}
        }
        offset = previous;
    }
    None
}

/// Whether two rectangles of the window share at least a pixel.
fn boxes_overlap(left: Bounds<Pixels>, right: Bounds<Pixels>) -> bool {
    left.right() > right.left()
        && right.right() > left.left()
        && left.bottom() > right.top()
        && right.bottom() > left.top()
}

/// The word around `offset`: a caret inside that range belongs to the same place.
fn word_span(store: &text_core::RopeStore, offset: usize) -> std::ops::Range<usize> {
    let start = crate::semantic::word_start(store, offset);
    let mut end = start;
    while end < store.len() {
        let Some(character) = store.char_at(end) else {
            break;
        };
        if !is_word(character) {
            break;
        }
        end = store.next_boundary(end);
    }
    start..end
}

/// The width of the completion list and of the documentation window beside it. The two
/// windows stand side by side, so the place of the documentation is known before the first
/// frame lays them out.
pub(crate) const COMPLETION_WIDTH: f32 = 460.;
pub(crate) const COMPLETION_DOC_WIDTH: f32 = 360.;
/// The gap between the list and the documentation.
const COMPLETION_GAP: f32 = 4.;
/// The height of the list besides its rows: a padding of one row above and below them, and the
/// border of one pixel on each side.
pub(crate) const COMPLETION_CHROME: f32 = 10.;
/// The least the documentation window stands tall above or below the list: a few lines of
/// text. A window with no room for them shows no documentation.
const COMPLETION_DOC_MIN_HEIGHT: f32 = 80.;

/// Where the documentation of the selected row stands: the point that `anchor` sits on, and
/// the tallest the window may be. Text taller than that scrolls inside the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DocPlace {
    pub origin: Point<Pixels>,
    pub anchor: Anchor,
    pub max_height: Pixels,
}

/// The rectangle of a box that `anchored` puts into the window: a box that runs past the right
/// or the bottom edge moves back onto it with `margin` to spare, and a box that runs past the
/// left or the top edge moves to the margin. The order of the checks is the order of `anchored`.
fn snapped_into_window(
    list: Bounds<Pixels>,
    viewport: Size<Pixels>,
    margin: Pixels,
) -> Bounds<Pixels> {
    let mut origin = list.origin;
    if list.right() > viewport.width {
        origin.x -= list.right() - (viewport.width - margin);
    }
    if origin.x < px(0.) {
        origin.x = margin;
    }
    if list.bottom() > viewport.height {
        origin.y -= list.bottom() - (viewport.height - margin);
    }
    if origin.y < px(0.) {
        origin.y = margin;
    }
    Bounds::new(origin, list.size)
}

/// Where the documentation of the selected row goes beside the completion list. `list` is the
/// list as it was asked to stand, `line` the row of the caret and `full` the height of a list
/// of [`MAX_SHOWN`] rows. The window takes the list where it snaps it, then looks for room in
/// the window itself, with `SPACE_M` to spare: right of the list, else left of it. Only when
/// neither side has the width does the documentation stand above or below the list, on the
/// side away from the caret row, so it never covers the list nor the text being typed. The
/// window is never taller than a full list plus a little, nor taller than the room it has.
pub(crate) fn completion_doc_position(
    list: Bounds<Pixels>,
    line: Bounds<Pixels>,
    viewport: Size<Pixels>,
    full: Pixels,
) -> Option<DocPlace> {
    let gap = px(COMPLETION_GAP);
    let width = px(COMPLETION_DOC_WIDTH);
    let margin = px(SPACE_M);
    let list = snapped_into_window(list, viewport, margin);
    let cap = full + px(SPACE_XL);
    let right_edge = viewport.width - margin;
    let bottom_edge = viewport.height - margin;
    let minimum = px(COMPLETION_DOC_MIN_HEIGHT);
    // Beside the list the window hangs from the top of the list when all of it fits below
    // that. Otherwise its bottom sits on the bottom of the list, and it grows up from there.
    // A caret row under the list is a floor for the documentation beside it: hanging from the
    // top of the list it would cover the line being typed, so it sits on the bottom of the
    // list instead, as long as that leaves it a useful height.
    let floor = if line.top() + px(1.) >= list.bottom() {
        line.top().min(bottom_edge)
    } else {
        bottom_edge
    };
    let beside = |x: Pixels, right: bool| {
        let top = list.top().max(margin);
        let hang = |max_height: Pixels| DocPlace {
            origin: point(x, top),
            anchor: if right {
                Anchor::TopLeft
            } else {
                Anchor::TopRight
            },
            max_height,
        };
        if top + cap <= floor {
            return hang(cap);
        }
        // A list taller than the window has its bottom below the window's: the window of the
        // documentation stops at the edge instead.
        let bottom = list.bottom().min(bottom_edge);
        let sitting = DocPlace {
            origin: point(x, bottom),
            anchor: if right {
                Anchor::BottomLeft
            } else {
                Anchor::BottomRight
            },
            max_height: cap.min(bottom - margin),
        };
        if sitting.max_height >= minimum || top + cap > bottom_edge {
            sitting
        } else {
            hang(cap)
        }
    };
    let right = list.right() + gap;
    if right + width <= right_edge {
        return Some(beside(right, true)).filter(|place| place.max_height >= minimum);
    }
    let left = list.left() - gap;
    if left - width >= margin {
        return Some(beside(left, false)).filter(|place| place.max_height >= minimum);
    }
    // Above or below the list, the window keeps its left edge under the list's, inside the
    // window. The caret row is the line the list stands on: the window goes to the other side.
    let x = list.left().min(right_edge - width).max(margin);
    let above = DocPlace {
        origin: point(x, list.top() - gap),
        anchor: Anchor::BottomLeft,
        max_height: cap.min(list.top() - gap - margin),
    };
    let below = DocPlace {
        origin: point(x, list.bottom() + gap),
        anchor: Anchor::TopLeft,
        max_height: cap.min(bottom_edge - (list.bottom() + gap)),
    };
    let place = if list.bottom() <= line.top() {
        above
    } else if list.top() >= line.bottom() || below.max_height > above.max_height {
        below
    } else {
        above
    };
    Some(place).filter(|place| place.max_height >= minimum)
}

impl EditorView {
    /// Whether the popup is on screen.
    pub(crate) fn popup_open(&self, popup: Popup) -> bool {
        let Some(lsp) = &self.lsp else {
            return false;
        };
        match popup {
            Popup::Completion => lsp.completion.is_some(),
            Popup::ParameterInfo => lsp.signatures.is_some(),
            Popup::Actions => lsp.actions.is_some(),
            Popup::Navigation => lsp.navigation_list.is_some(),
            Popup::QuickDoc => lsp.quick.is_some(),
            Popup::Note => lsp.note.is_some(),
        }
    }

    /// Whether a popup that holds the focus of the editor is open: the lists and the
    /// note go away with the focus, the pointer popup stays as it is.
    pub(crate) fn list_popups_open(&self) -> bool {
        self.crumb_menu.is_some()
            || [
                Popup::Completion,
                Popup::ParameterInfo,
                Popup::Actions,
                Popup::Navigation,
                Popup::Note,
            ]
            .into_iter()
            .any(|popup| self.popup_open(popup))
    }

    /// Takes the completion list and everything its request brought away: the
    /// documentation of a row and the questions that are still in flight. A stale answer
    /// must not open the list again, and the documentation goes with its list.
    pub(crate) fn close_completion(&mut self) {
        if let Some(lsp) = &mut self.lsp {
            lsp.completion = None;
            lsp.completion_doc = None;
            lsp.completion_doc_wanted = false;
        }
        self.completion_task = None;
        self.completion_doc_task = None;
    }

    /// Alt+Enter takes the screen: the completion list, Parameter Info, the note under
    /// the caret, the list of navigation places and the documentation popup would cover
    /// the rows of its menu.
    pub(crate) fn before_actions_popup(&mut self, cx: &mut Context<Self>) {
        let open = self.popup_open(Popup::Completion)
            || self.popup_open(Popup::ParameterInfo)
            || self.popup_open(Popup::Navigation)
            || self.popup_open(Popup::Note);
        let quick = self.popup_open(Popup::QuickDoc);
        if let Some(lsp) = &mut self.lsp {
            lsp.signatures = None;
            lsp.parameter_walk = None;
            lsp.navigation_list = None;
            lsp.note = None;
        }
        self.close_completion();
        if quick {
            self.close_quick_doc(cx);
        } else if open {
            cx.notify();
        }
    }

    /// A list takes the screen: the menu of Alt+Enter, the note, the list of navigation
    /// places and the documentation give way. Parameter Info stays, it stands on the
    /// other side of the line.
    pub(crate) fn before_completion_popup(&mut self, cx: &mut Context<Self>) {
        let open = self.popup_open(Popup::Actions)
            || self.popup_open(Popup::Navigation)
            || self.popup_open(Popup::Note);
        let quick = self.popup_open(Popup::QuickDoc);
        if let Some(lsp) = &mut self.lsp {
            lsp.actions = None;
            lsp.navigation_list = None;
            lsp.note = None;
        }
        if quick {
            self.close_quick_doc(cx);
        } else if open {
            cx.notify();
        }
    }

    /// Ctrl+Q takes the screen: the lists and the note give way.
    pub(crate) fn before_quick_doc_popup(&mut self, cx: &mut Context<Self>) {
        self.dismiss_list_popups(cx);
    }

    /// Parameter Info takes its place beside the completion list: the menu of Alt+Enter,
    /// the list of navigation places and the documentation give way.
    pub(crate) fn before_parameter_info_popup(&mut self, cx: &mut Context<Self>) {
        let open = self.popup_open(Popup::Actions) || self.popup_open(Popup::Navigation);
        let quick = self.popup_open(Popup::QuickDoc);
        if let Some(lsp) = &mut self.lsp {
            lsp.actions = None;
            lsp.navigation_list = None;
        }
        if quick {
            self.close_quick_doc(cx);
        } else if open {
            cx.notify();
        }
    }

    /// The list of places of Ctrl+B takes the screen: the completion list, Parameter
    /// Info, the note and the documentation would cover it.
    pub(crate) fn before_navigation_popup(&mut self, cx: &mut Context<Self>) {
        let quick = self.popup_open(Popup::QuickDoc);
        self.dismiss_list_popups(cx);
        if quick {
            self.close_quick_doc(cx);
        }
    }

    /// The note under the caret takes the screen: the lists would cover it.
    pub(crate) fn before_note_popup(&mut self, cx: &mut Context<Self>) {
        self.dismiss_list_popups(cx);
    }

    /// Hides the completion list, Parameter Info, Alt+Enter, the list of navigation
    /// places and the note. A completion question that is still on its way is dropped
    /// too: its answer belongs to a list nobody waits for now.
    pub(crate) fn dismiss_list_popups(&mut self, cx: &mut Context<Self>) {
        let open = self.list_popups_open();
        self.crumb_menu = None;
        self.close_completion();
        if !open {
            return;
        }
        if let Some(lsp) = &mut self.lsp {
            lsp.signatures = None;
            lsp.parameter_walk = None;
            lsp.actions = None;
            lsp.navigation_list = None;
            lsp.note = None;
        }
        cx.notify();
    }

    /// A click in the editor closes the list of entries in the way, as IDEA does.
    pub(crate) fn dismiss_click_popups(&mut self, cx: &mut Context<Self>) {
        let open = self.popup_open(Popup::Completion)
            || self.popup_open(Popup::Actions)
            || self.popup_open(Popup::Navigation)
            || self.popup_open(Popup::Note);
        let crumb = self.crumb_menu.take().is_some();
        if let Some(lsp) = &mut self.lsp {
            lsp.actions = None;
            lsp.navigation_list = None;
            lsp.note = None;
        }
        self.close_completion();
        if open || crumb {
            cx.notify();
        }
    }

    /// Every popup goes away: the tab leaves the screen or the window loses the focus. A
    /// refactoring that waits for the language goes with them.
    pub fn dismiss_popups(&mut self, cx: &mut Context<Self>) {
        self.leave_refactor(cx);
        self.dismiss_list_popups(cx);
        if self.popup_open(Popup::QuickDoc) {
            self.close_quick_doc(cx);
        }
    }

    /// Escape closes the topmost popup and answers whether one was on screen. The menu
    /// of Alt+Enter stands over the note, the note over Parameter Info and the list of
    /// navigation places, and those over the completion list. The documentation popup
    /// closes on any key before this runs.
    pub(crate) fn close_top_popup(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(lsp) = &self.lsp else {
            return false;
        };
        let top = if lsp.actions.is_some() {
            Popup::Actions
        } else if lsp.note.is_some() {
            Popup::Note
        } else if lsp.signatures.is_some() {
            Popup::ParameterInfo
        } else if lsp.navigation_list.is_some() {
            Popup::Navigation
        } else if lsp.completion.is_some() {
            Popup::Completion
        } else {
            return false;
        };
        match top {
            Popup::Actions => {
                if let Some(lsp) = &mut self.lsp {
                    // The mark of a preview goes with the list it belongs to. A usage
                    // highlight of Ctrl+Shift+F7 stays under the other lists.
                    let marked = lsp.actions.as_ref().is_some_and(|menu| {
                        menu.rows
                            .get(menu.selected)
                            .is_some_and(crate::actions::Pick::marks_text)
                    });
                    lsp.actions = None;
                    if marked {
                        lsp.highlights.clear();
                    }
                }
            }
            Popup::Note => {
                if let Some(lsp) = &mut self.lsp {
                    lsp.note = None;
                }
            }
            Popup::ParameterInfo => {
                if let Some(lsp) = &mut self.lsp {
                    lsp.signatures = None;
                    lsp.parameter_walk = None;
                }
            }
            Popup::Navigation => {
                if let Some(lsp) = &mut self.lsp {
                    lsp.navigation_list = None;
                }
            }
            Popup::Completion => self.close_completion(),
            // The documentation closes before this runs; the list never stands alone.
            Popup::QuickDoc => {}
        }
        cx.notify();
        true
    }

    /// The text changed: the menu of Alt+Enter belongs to the text it opened on.
    pub(crate) fn dismiss_actions_popup(&mut self, cx: &mut Context<Self>) {
        if !self.popup_open(Popup::Actions) {
            return;
        }
        if let Some(lsp) = &mut self.lsp {
            lsp.actions = None;
        }
        cx.notify();
    }

    /// The caret moved: the menu of Alt+Enter belongs to the word it opened on and
    /// closes when the caret leaves that word.
    pub(crate) fn follow_actions_popup(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self
            .lsp
            .as_ref()
            .and_then(|lsp| lsp.actions.as_ref())
            .map(|menu| menu.at)
        else {
            return;
        };
        let Some(state) = &self.state else {
            return;
        };
        let head = state.head();
        let store = state.store();
        let word = word_span(&store, at);
        if word.contains(&head) {
            return;
        }
        if let Some(lsp) = &mut self.lsp {
            lsp.actions = None;
        }
        cx.notify();
    }

    /// The pointer must not open the documentation over a list that holds the screen.
    pub(crate) fn hover_popup_blocked(&self) -> bool {
        self.popup_open(Popup::Completion)
            || self.popup_open(Popup::Actions)
            || self.popup_open(Popup::Navigation)
    }

    /// The height of the completion list as it stands, its border included. The rows of
    /// the list are shaped at the size of the code font, which may be taller than a row
    /// of the text when the line spacing of the editor is small.
    pub(crate) fn completion_height(&self) -> Option<f32> {
        let lsp = self.lsp.as_ref()?;
        let completion = lsp.completion.as_ref()?;
        let rows = completion.window().len();
        if rows == 0 {
            return None;
        }
        let row = self.style.line_height.max(CODE_LINE_HEIGHT);
        // The documentation stands in a window of its own beside the list and does not
        // add to its height.
        Some(rows as f32 * row + COMPLETION_CHROME)
    }

    /// The place of the documentation of the selected row beside the completion list, from
    /// the list as the window laid it out and the row of the caret, as the last frame drew
    /// them.
    pub(crate) fn completion_doc_place(
        &self,
        list: Bounds<Pixels>,
        viewport: Size<Pixels>,
    ) -> Option<DocPlace> {
        let completion = self.lsp.as_ref()?.completion.as_ref()?;
        let (x, line_top) = self.popup_anchor(completion.start)?;
        let line = Bounds::new(point(x, line_top), size(px(1.), px(self.style.line_height)));
        // The height of a list of the most rows it shows, as `completion_height` measures it.
        let row = self.style.line_height.max(CODE_LINE_HEIGHT);
        let full = px(MAX_SHOWN as f32 * row + COMPLETION_CHROME);
        completion_doc_position(list, line, viewport, full)
    }

    /// The documentation of the selected row in a frame no taller than `max_height`. The
    /// lines past it scroll inside the frame, and the frame takes the wheel that is over it.
    pub(crate) fn completion_doc_window(
        &self,
        doc: &CompletionDoc,
        max_height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = *cx.global::<Theme>();
        let font = self.style.font_family.clone();
        let rows = completion_doc_rows(doc)
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let font = font.clone();
                let code = row.code;
                let runs = row.runs.into_iter().map(|run| {
                    div()
                        .min_w_0()
                        .child(run.text)
                        .when(run.code, |this| {
                            this.font_family(font.clone())
                                .bg(theme.pressed)
                                .px(px(2.))
                                .rounded(px(2.))
                        })
                        .when(run.strong, |this| this.font_weight(FontWeight::MEDIUM))
                        .when(run.emphasis, |this| this.italic())
                });
                div()
                    .debug_selector(move || format!("completion-doc-row-{index}"))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .overflow_hidden()
                    .when(code, |this| this.text_color(theme.text))
                    .pl(px(row.indent as f32 * SPACE_S))
                    .children(runs)
            });
        // The rows sit in one column that takes its natural height: a row with hidden
        // overflow would shrink inside a column with a height limit instead of scrolling.
        let text = div().flex().flex_col().p_2().children(rows);
        // The frame has a border of one pixel on each side, outside the text: the text stops
        // two pixels short of the height the window was given.
        let body = div()
            .id("completion-doc-text")
            .max_h(max_height - px(2.))
            .overflow_y_scroll()
            .track_scroll(&doc.scroll)
            .child(text);
        // The bar is keyed by the documentation: a bar keeps the handle it was made with.
        let body = scrollable(
            format!("completion-doc-scroll-{}", doc.serial),
            &doc.scroll,
            body,
            &theme,
            window,
            cx,
        );
        surface(&theme)
            .id("completion-doc")
            .occlude()
            .debug_selector(|| "completion-doc".to_owned())
            .w(px(COMPLETION_DOC_WIDTH))
            .text_size(px(self.style.font_size))
            .font_family(self.style.font_family.clone())
            .text_color(theme.text_muted)
            .child(body)
            .into_any_element()
    }

    /// The x of a popup at `offset` and the top of its line, as the last frame put
    /// them.
    fn popup_anchor(&self, offset: usize) -> Option<(Pixels, Pixels)> {
        let (layout, state) = (self.layout.as_ref()?, self.state.as_ref()?);
        let at = state.display().to_display(offset);
        let shown = layout.rows.iter().find(|shown| shown.row == at.row)?;
        let x = layout.bounds.left() + px(self.gutter_room() + TEXT_INSET + self.center_inset)
            - px(self.scroll_left)
            + shown.text.x_for_index(at.column);
        Some((x, shown.y))
    }

    /// The place the completion list takes, when it is open.
    fn completion_bounds(&self) -> Option<Bounds<Pixels>> {
        let completion = self.lsp.as_ref()?.completion.as_ref()?;
        let height = self.completion_height()?;
        let (position, anchor) = self.popup_position(completion.start, height)?;
        let top = match anchor {
            Anchor::BottomLeft => position.y - px(height),
            _ => position.y,
        };
        Some(Bounds::new(
            point(position.x, top),
            size(px(1.), px(height)),
        ))
    }

    /// The place of Parameter Info. It stands over the line of the call, at its opening
    /// bracket, and keeps that place while the completion list is open: the list opens
    /// under the line, so the two do not meet. A line with no room above it puts the
    /// window under the line, clear of the list.
    pub(crate) fn parameter_info_position(
        &self,
        at: usize,
        height: f32,
    ) -> Option<(Point<Pixels>, Anchor)> {
        let (layout, state) = (self.layout.as_ref()?, self.state.as_ref()?);
        let anchor = call_open_paren(&state.store(), at).unwrap_or(at);
        let (x, line_top) = self.popup_anchor(anchor)?;
        let editor = layout.bounds;
        let gap = px(2.);
        let limit = px(4.);
        let line_bottom = line_top + px(self.style.line_height);
        let list = self.completion_bounds();
        let clear_of_list =
            |bounds: Bounds<Pixels>| list.is_none_or(|list| !boxes_overlap(bounds, list));
        let above = line_top - gap;
        let above_bounds = Bounds::new(point(x, above - px(height)), size(px(1.), px(height)));
        if above - px(height) >= editor.top() + limit && clear_of_list(above_bounds) {
            return Some((point(x, above), Anchor::BottomLeft));
        }
        let below = line_bottom + gap;
        let below_bounds = Bounds::new(point(x, below), size(px(1.), px(height)));
        if below + px(height) <= editor.bottom() - limit && clear_of_list(below_bounds) {
            return Some((point(x, below), Anchor::TopLeft));
        }
        // Neither side of the line is clear: the list holds the room under it, so the
        // window stands under or over the list rather than covering it.
        if let Some(list) = list {
            let under_list = list.bottom() + gap;
            if under_list + px(height) <= editor.bottom() - limit {
                return Some((point(x, under_list), Anchor::TopLeft));
            }
            let over_list = list.top() - gap;
            if over_list - px(height) >= editor.top() + limit {
                return Some((point(x, over_list), Anchor::BottomLeft));
            }
        }
        let top = below.min((editor.bottom() - limit - px(height)).max(editor.top() + limit));
        Some((point(x, top), Anchor::TopLeft))
    }
}

#[cfg(test)]
mod tests {
    // The names are listed rather than globbed: the glob of the parent brings the `test`
    // attribute of the UI kit into scope, and it would shadow the `#[test]` of this module.
    use ui_kit::metrics::{CODE_LINE_HEIGHT, SPACE_M, SPACE_XL};
    use ui_kit::{Anchor, Bounds, Pixels, Size, point, px, size};

    use super::{
        COMPLETION_CHROME, COMPLETION_DOC_WIDTH, COMPLETION_GAP, COMPLETION_WIDTH, DocPlace,
        MAX_SHOWN, boxes_overlap, completion_doc_position, snapped_into_window,
    };

    /// A list of the most rows it shows, at the height of the code font.
    fn full_list() -> Pixels {
        px(MAX_SHOWN as f32 * CODE_LINE_HEIGHT + COMPLETION_CHROME)
    }

    fn window() -> Size<Pixels> {
        size(px(1600.), px(1000.))
    }

    fn list_at(x: f32, y: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(COMPLETION_WIDTH), px(height)))
    }

    /// The row of the caret, one line high, at `y`.
    fn line_at(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(1.), px(CODE_LINE_HEIGHT)))
    }

    /// The window of the documentation `height` tall, where `place` puts it.
    fn frame(place: DocPlace, height: Pixels) -> Bounds<Pixels> {
        Bounds::from_anchor_and_size(
            place.anchor,
            place.origin,
            size(px(COMPLETION_DOC_WIDTH), height),
        )
    }

    fn inside(bounds: Bounds<Pixels>, viewport: Size<Pixels>) -> bool {
        bounds.left() >= px(0.)
            && bounds.top() >= px(0.)
            && bounds.right() <= viewport.width
            && bounds.bottom() <= viewport.height
    }

    #[test]
    fn the_documentation_stands_right_of_the_list_when_the_window_has_room() {
        let list = list_at(650., 300., 272.);
        let place = completion_doc_position(list, line_at(650., 270.), window(), full_list())
            .expect("the window has room beside the list");
        assert_eq!(place.anchor, Anchor::TopLeft);
        assert_eq!(
            place.origin,
            point(list.right() + px(COMPLETION_GAP), list.top())
        );
        assert_eq!(place.max_height, full_list() + px(SPACE_XL));
        let doc = frame(place, place.max_height);
        assert!(!boxes_overlap(doc, list) && inside(doc, window()));
    }

    #[test]
    fn the_documentation_stands_left_of_a_list_at_the_right_edge() {
        let list = list_at(1100., 300., 272.);
        let place = completion_doc_position(list, line_at(1100., 270.), window(), full_list())
            .expect("the window has room left of the list");
        assert_eq!(place.anchor, Anchor::TopRight);
        assert_eq!(
            place.origin,
            point(list.left() - px(COMPLETION_GAP), list.top())
        );
        let doc = frame(place, place.max_height);
        assert!(!boxes_overlap(doc, list) && inside(doc, window()));
    }

    #[test]
    fn the_documentation_follows_the_list_where_the_window_snapped_it() {
        // The list runs past the right edge, so the window moves it back inside first.
        let list = list_at(1300., 300., 272.);
        let place = completion_doc_position(list, line_at(1300., 270.), window(), full_list())
            .expect("the window has room left of the snapped list");
        let snapped = snapped_into_window(list, window(), px(SPACE_M));
        assert_eq!(snapped.left(), px(1132.));
        assert_eq!(place.origin.x, snapped.left() - px(COMPLETION_GAP));
        assert!(!boxes_overlap(frame(place, place.max_height), snapped));
    }

    #[test]
    fn a_list_low_in_the_window_bottom_aligns_the_documentation_to_its_bottom() {
        // Top aligned, the documentation would run past the bottom edge, so it hangs from the
        // bottom of the list instead and never moves onto the list.
        let list = list_at(800., 720., 272.);
        let place = completion_doc_position(list, line_at(800., 690.), window(), full_list())
            .expect("the window has room beside the list");
        assert_eq!(place.anchor, Anchor::BottomRight);
        assert_eq!(
            place.origin,
            point(list.left() - px(COMPLETION_GAP), list.bottom())
        );
        let doc = frame(place, place.max_height);
        assert_eq!(doc.bottom(), list.bottom());
        assert!(!boxes_overlap(doc, list) && inside(doc, window()));
    }

    #[test]
    fn a_list_above_the_caret_keeps_the_documentation_above_the_caret_row() {
        // A short list opened over the caret row, with room under it in the window: the
        // documentation beside it still ends at the bottom of the list, so the long text never
        // hangs over the line being typed.
        let list = list_at(945., 610., 120.);
        let line = line_at(755., f32::from(list.bottom()) + 2.);
        let place = completion_doc_position(list, line, window(), full_list())
            .expect("the window has room beside the list");
        let doc = frame(place, place.max_height);
        assert_eq!(doc.bottom(), list.bottom());
        assert!(doc.bottom() <= line.top());
        assert!(!boxes_overlap(doc, list) && inside(doc, window()));
    }

    #[test]
    fn a_narrow_window_puts_the_documentation_below_a_list_below_the_caret() {
        let narrow = size(px(700.), px(1000.));
        let list = list_at(200., 300., 272.);
        let place = completion_doc_position(list, line_at(200., 270.), narrow, full_list())
            .expect("there is room below the list");
        assert_eq!(place.anchor, Anchor::TopLeft);
        assert_eq!(
            place.origin,
            point(list.left(), list.bottom() + px(COMPLETION_GAP))
        );
        assert_eq!(place.max_height, full_list() + px(SPACE_XL));
        let doc = frame(place, place.max_height);
        assert!(!boxes_overlap(doc, list) && inside(doc, narrow));
    }

    #[test]
    fn a_narrow_window_puts_the_documentation_above_a_list_above_the_caret() {
        let narrow = size(px(700.), px(1000.));
        // The room below the list is larger than the room above it, but the caret row is
        // below the list, and the documentation must not cover it.
        let list = list_at(200., 100., 272.);
        let place = completion_doc_position(list, line_at(200., 380.), narrow, full_list())
            .expect("there is room above the list");
        assert_eq!(place.anchor, Anchor::BottomLeft);
        assert_eq!(
            place.origin,
            point(list.left(), list.top() - px(COMPLETION_GAP))
        );
        assert_eq!(place.max_height, px(88.));
        let doc = frame(place, place.max_height);
        assert!(!boxes_overlap(doc, list) && inside(doc, narrow));
    }

    #[test]
    fn a_list_without_room_on_its_far_side_gets_no_documentation() {
        // Above this list there are 48 px, too few for a few lines, and the caret row is below.
        let narrow = size(px(700.), px(1000.));
        let list = list_at(200., 60., 272.);
        assert!(completion_doc_position(list, line_at(200., 340.), narrow, full_list()).is_none());
    }

    #[test]
    fn a_window_with_no_room_for_either_side_shows_no_documentation() {
        let tiny = size(px(300.), px(200.));
        let list = list_at(200., 50., 272.);
        assert!(completion_doc_position(list, line_at(200., 100.), tiny, full_list()).is_none());
    }

    /// The gap between two edges, to the hundredth of a pixel.
    fn assert_gap(found: Pixels, gap: Pixels, side: &str) {
        assert!(
            (f32::from(found) - f32::from(gap)).abs() < 0.01,
            "the documentation stands {found:?} from the list, not a gap {side}"
        );
    }

    /// Checks one place of the documentation for the list and the caret row it stands by: it
    /// covers neither the list nor, when it stands above or below the list, the caret row, and
    /// it stands a gap from the list on the side it is on.
    fn assert_clear(
        place: DocPlace,
        list: Bounds<Pixels>,
        line: Bounds<Pixels>,
        viewport: Size<Pixels>,
    ) {
        let snapped = snapped_into_window(list, viewport, px(SPACE_M));
        let gap = px(COMPLETION_GAP);
        assert!(place.max_height <= full_list() + px(SPACE_XL));
        for doc_height in [place.max_height, px(40.).min(place.max_height)] {
            let doc = frame(place, doc_height);
            assert!(
                !boxes_overlap(doc, snapped),
                "the documentation {doc:?} covers the list {snapped:?}"
            );
            if f32::from(viewport.width) >= 400. {
                assert!(
                    inside(doc, viewport),
                    "the documentation {doc:?} leaves the window {viewport:?}"
                );
            }
            if doc.right() <= snapped.left() {
                assert_gap(snapped.left() - doc.right(), gap, "left of the list");
            } else if doc.left() >= snapped.right() {
                assert_gap(doc.left() - snapped.right(), gap, "right of the list");
            } else {
                // A list the window moved onto the caret row covers that row already.
                assert!(
                    boxes_overlap(snapped, line) || !boxes_overlap(doc, line),
                    "the documentation {doc:?} covers the caret row {line:?}"
                );
                if doc.bottom() <= snapped.top() {
                    assert_gap(snapped.top() - doc.bottom(), gap, "above the list");
                } else {
                    assert_gap(doc.top() - snapped.bottom(), gap, "below the list");
                }
            }
        }
    }

    #[test]
    fn the_documentation_never_covers_the_list_in_any_window_or_caret_position() {
        let mut placed = 0;
        for width in [300., 500., 700., 840., 1000., 1204., 1600., 1920.] {
            for height in [240., 500., 1000.] {
                let viewport = size(px(width), px(height));
                for step in 0..=20 {
                    for row in 0..=20 {
                        let x = width * step as f32 / 20.;
                        let y = height * row as f32 / 20.;
                        for list_height in
                            [CODE_LINE_HEIGHT + COMPLETION_CHROME, f32::from(full_list())]
                        {
                            let list = list_at(x, y, list_height);
                            // The caret row above the list, then below it: the editor puts the
                            // list beside the row of the caret.
                            let above = line_at(x, f32::from(list.top()) - CODE_LINE_HEIGHT);
                            let below = line_at(x, f32::from(list.bottom()) + 2.);
                            for line in [above, below] {
                                let place =
                                    completion_doc_position(list, line, viewport, full_list());
                                if width >= 1204. && height >= 500. {
                                    assert!(place.is_some(), "a wide window has room beside");
                                }
                                if let Some(place) = place {
                                    placed += 1;
                                    assert_clear(place, list, line, viewport);
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(placed > 0, "some positions have room for the documentation");
    }
}
