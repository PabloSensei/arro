//! The selection of the text of a console: a place in a line, the two ends of the
//! selection, the word and the line under the pointer, and the place of the rows on the
//! window. The Run, Debug and Services consoles draw, copy and clear the same way. A drag
//! that leaves the console keeps extending while its rows scroll toward the pointer.

use std::ops::Range;
use std::time::Duration;

use keymap::Platform;
use ui_kit::metrics::{CODE_LINE_HEIGHT, CODE_SIZE, MONO_FONT};
use ui_kit::*;
use workspace::KeyRow;

use crate::ansi::Line;

/// The action of Ctrl+C and Ctrl+Insert, and the one of Ctrl+A.
const COPY_ACTION: &str = "run_panel::CopyConsole";
const SELECT_ALL_ACTION: &str = "run_panel::SelectAllConsole";

/// How often the console moves its rows while a drag holds the pointer past their edge.
pub const AUTOSCROLL_TICK: Duration = Duration::from_millis(30);

/// The keys of the consoles, one table for the keymap check. The same rows are bound in
/// the context of every console that shows text: Run, Debug and Services.
pub(crate) const KEYS: &[KeyRow] = &[
    row("ctrl-c", COPY_ACTION, "RunPanel", "$Copy"),
    row("ctrl-insert", COPY_ACTION, "RunPanel", "$Copy"),
    row("ctrl-a", SELECT_ALL_ACTION, "RunPanel", "$SelectAll"),
    row("ctrl-c", COPY_ACTION, "DebugPanel", "$Copy"),
    row("ctrl-insert", COPY_ACTION, "DebugPanel", "$Copy"),
    row("ctrl-a", SELECT_ALL_ACTION, "DebugPanel", "$SelectAll"),
    row("ctrl-c", COPY_ACTION, "ServicesPanel", "$Copy"),
    row("ctrl-insert", COPY_ACTION, "ServicesPanel", "$Copy"),
    row("ctrl-a", SELECT_ALL_ACTION, "ServicesPanel", "$SelectAll"),
];

const fn row(
    keys: &'static str,
    action: &'static str,
    context: &'static str,
    idea: &'static str,
) -> KeyRow {
    KeyRow {
        keys,
        mac: None,
        action,
        context: Some(context),
        idea: Some(idea),
    }
}

/// Binds the keys of the console of `context` on one platform, so that a test reads the
/// macOS table on every runner.
pub(crate) fn bind_keys(cx: &mut App, platform: Platform, context: &'static str) {
    for row in KEYS.iter().filter(|row| row.context == Some(context)) {
        for key in row.keys_for(platform) {
            if row.action == COPY_ACTION {
                cx.bind_keys([KeyBinding::new(key, crate::run::CopyConsole, Some(context))]);
            } else {
                cx.bind_keys([KeyBinding::new(
                    key,
                    crate::run::SelectAllConsole,
                    Some(context),
                )]);
            }
        }
    }
}

/// A place in the text of a console: a line and a byte in that line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub byte: usize,
}

impl Position {
    pub fn new(line: usize, byte: usize) -> Self {
        Self { line, byte }
    }
}

/// What the user selected, by its ends. Both ends name a place between two characters,
/// and both include the byte at the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Position,
    pub head: Position,
}

impl Selection {
    pub fn new(anchor: Position, head: Position) -> Self {
        Self { anchor, head }
    }

    /// The ends in the order of the text.
    pub fn ordered(&self) -> (Position, Position) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// The selection of one console: its ends and whether a press still extends it with the
/// pointer. A drag keeps the last place of the pointer, so the console can scroll toward
/// it while the pointer waits past an edge.
#[derive(Clone, Copy, Debug, Default)]
pub struct ConsoleSelection {
    selection: Option<Selection>,
    dragging: bool,
    /// The line of the anchor of a press, which the wrapped console selects as a whole.
    press: Option<Position>,
    /// Where the pointer was at the last move of the drag.
    pointer: Option<Point<Pixels>>,
    /// Counts presses and releases, so the timer of an older drag stops by itself.
    generation: u64,
    /// A timer scrolls the console toward the pointer past its edge.
    scrolling: bool,
}

impl ConsoleSelection {
    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// Whether the selection covers text, which Copy acts on.
    pub fn has_text(&self) -> bool {
        self.selection
            .is_some_and(|selection| !selection.is_empty())
    }

    /// Whether a press still extends the selection with the pointer.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// The place of the pointer at the last move of the drag.
    pub fn pointer(&self) -> Option<Point<Pixels>> {
        self.pointer
    }

    pub fn clear(&mut self) {
        self.selection = None;
        self.dragging = false;
        self.press = None;
        self.pointer = None;
        self.scrolling = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// A selection the console computed itself, as a double click does with a word.
    pub fn set(&mut self, selection: Selection) {
        self.selection = Some(selection);
        self.dragging = false;
        self.press = None;
        self.pointer = None;
        self.scrolling = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// A press of the left button: a new selection, or an extension of the old one when
    /// Shift is held. The further moves of the pointer extend from the press.
    pub fn press(&mut self, at: Position, extend: bool) {
        let anchor = match (extend, self.selection) {
            (true, Some(existing)) => existing.anchor,
            _ => at,
        };
        self.selection = Some(Selection::new(anchor, at));
        self.dragging = true;
        self.press = Some(anchor);
        self.pointer = None;
        self.scrolling = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// The line a drag started on, for the console that selects whole lines.
    pub fn press_line(&self) -> Option<usize> {
        self.press.map(|at| at.line)
    }

    /// The pointer moved with the left button held: the head follows it.
    pub fn drag(&mut self, to: Position) {
        if !self.dragging {
            return;
        }
        if let Some(selection) = self.selection {
            self.selection = Some(Selection::new(selection.anchor, to));
        }
    }

    /// The pointer moved with the left button held over a console that selects whole
    /// lines: the lines between the press and the pointer are the selection.
    pub fn drag_lines(&mut self, from: usize, from_len: usize, to: usize, to_len: usize) {
        if !self.dragging {
            return;
        }
        self.selection = Some(whole_lines(from, from_len, to, to_len));
    }

    /// The pointer moved with the left button held, even outside the console: its place
    /// is kept for the scroll that waits for it past an edge.
    pub fn move_pointer(&mut self, at: Point<Pixels>) {
        if self.dragging {
            self.pointer = Some(at);
        }
    }

    /// Starts the timer of the next drag that holds the pointer past an edge, when none
    /// runs yet. The generation it returns says which drag the timer serves.
    pub fn begin_scroll(&mut self) -> Option<u64> {
        if !self.dragging || self.scrolling {
            return None;
        }
        self.scrolling = true;
        Some(self.generation)
    }

    /// Whether the timer of `generation` still serves a drag that goes on.
    pub fn scrolling_for(&self, generation: u64) -> bool {
        self.dragging && self.scrolling && self.generation == generation
    }

    /// The pointer came back among the rows or the drag ended: the timer of the scroll
    /// stops.
    pub fn stop_scroll(&mut self) {
        self.scrolling = false;
    }

    pub fn release(&mut self) {
        self.dragging = false;
        self.press = None;
        self.pointer = None;
        self.scrolling = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

/// The bytes of a line a selection covers on that line, with the last one left out.
pub fn line_span(selection: Selection, line: usize, len: usize) -> Option<Range<usize>> {
    let (start, end) = selection.ordered();
    if line < start.line || line > end.line {
        return None;
    }
    let from = if line == start.line { start.byte } else { 0 };
    let to = if line == end.line { end.byte } else { len };
    let from = from.min(len);
    let to = to.min(len);
    (from < to).then_some(from..to)
}

/// The byte of `text` at or before `at`, so that a range never splits a character.
fn boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The text of a selection over the lines of a console. A line the console does not show
/// is an empty piece, so the breaks between the lines it does show stay in place.
pub fn selection_text(lines: &[&Line], selection: Selection) -> String {
    let (start, end) = selection.ordered();
    let mut pieces = Vec::new();
    for index in start.line..=end.line {
        let text = lines.get(index).map_or("", |line| line.text.as_str());
        let from = if index == start.line { start.byte } else { 0 };
        let to = if index == end.line {
            end.byte
        } else {
            text.len()
        };
        let from = boundary(text, from);
        let to = boundary(text, to).max(from);
        pieces.push(&text[from..to]);
    }
    pieces.join("\n")
}

/// The text of a selection over the lines a console shows, in the order of `visible`. A
/// line the filter hides is left out of the text, so a drag over two kept lines copies
/// those two lines and none of the lines between them.
pub fn selection_text_visible(lines: &[&Line], visible: &[usize], selection: Selection) -> String {
    let (start, end) = selection.ordered();
    let mut pieces = Vec::new();
    for &index in visible {
        if index < start.line || index > end.line {
            continue;
        }
        let text = lines.get(index).map_or("", |line| line.text.as_str());
        let from = if index == start.line { start.byte } else { 0 };
        let to = if index == end.line {
            end.byte
        } else {
            text.len()
        };
        let from = boundary(text, from);
        let to = boundary(text, to).max(from);
        pieces.push(&text[from..to]);
    }
    pieces.join("\n")
}

/// The whole output of a console, without the empty lines the unfinished output leaves
/// at its end. `None` when the console shows no text at all.
pub fn all_selection(lines: &[&Line]) -> Option<Selection> {
    let last = lines.iter().rposition(|line| !line.text.is_empty())?;
    Some(Selection::new(
        Position::new(0, 0),
        Position::new(last, lines[last].text.len()),
    ))
}

/// The word at `at` on a line: an identifier or the run of punctuation around it. An
/// offset on a blank names no word.
pub fn word_at(line: &Line, index: usize, at: usize) -> Option<Selection> {
    let text = &line.text;
    let at = boundary(text, at);
    let ch = text.get(at..)?.chars().next()?;
    if ch.is_whitespace() {
        return None;
    }
    let identifier = is_word_char(ch);
    let mut start = at;
    while start > 0 {
        let previous = text[..start].chars().next_back()?;
        if previous.is_whitespace() || is_word_char(previous) != identifier {
            break;
        }
        start -= previous.len_utf8();
    }
    let mut end = at + ch.len_utf8();
    while end < text.len() {
        let next = text[end..].chars().next()?;
        if next.is_whitespace() || is_word_char(next) != identifier {
            break;
        }
        end += next.len_utf8();
    }
    Some(Selection::new(
        Position::new(index, start),
        Position::new(index, end),
    ))
}

/// Whether a character belongs to an identifier, which a double click takes as a word.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

/// The whole line a triple click picks.
pub fn line_selection(index: usize, len: usize) -> Selection {
    Selection::new(Position::new(index, 0), Position::new(index, len))
}

/// The selection of whole lines from `from` to `to`, whichever of them stands first. The
/// wrapped console selects whole lines, because the breaks of its rows are not the breaks
/// of its text.
pub fn whole_lines(from: usize, from_len: usize, to: usize, to_len: usize) -> Selection {
    if to >= from {
        Selection::new(Position::new(from, 0), Position::new(to, to_len))
    } else {
        Selection::new(Position::new(from, from_len), Position::new(to, 0))
    }
}

/// The rows of a console of equal height as the last frame laid them out: where the first
/// visible row starts and how high a row is.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
    pub bounds: Bounds<Pixels>,
    pub top: Pixels,
    pub height: Pixels,
    pub count: usize,
}

impl Rows {
    /// The rows of a uniform list scrolled to the place of its handle.
    pub fn of_list(handle: &UniformListScrollHandle, count: usize) -> Option<Self> {
        let state = handle.0.borrow();
        let bounds = state.base_handle.bounds();
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return None;
        }
        Some(Self {
            bounds,
            top: bounds.top() + state.base_handle.offset().y,
            height: px(CODE_LINE_HEIGHT),
            count,
        })
    }

    /// The row under the pointer, `None` outside the rows.
    pub fn row(&self, at: Point<Pixels>) -> Option<usize> {
        if !self.bounds.contains(&at) {
            return None;
        }
        let row = f32::from(at.y - self.top) / f32::from(self.height);
        if row < 0. {
            return None;
        }
        let row = row.floor() as usize;
        (row < self.count).then_some(row)
    }

    /// The row nearest to the pointer, clamped to the rows: a drag that leaves the list
    /// still names the first or the last of them.
    pub fn row_clamped(&self, at: Point<Pixels>) -> usize {
        if self.count == 0 {
            return 0;
        }
        let row = f32::from(at.y - self.top) / f32::from(self.height);
        if row < 0. {
            return 0;
        }
        (row.floor() as usize).min(self.count - 1)
    }

    /// The x of the pointer from the left edge of a row.
    pub fn x(&self, at: Point<Pixels>, pad: f32) -> Pixels {
        at.x - self.bounds.left() - px(pad)
    }
}

/// The row of a wrapped console, whose rows differ in height, under the pointer. The rows
/// are laid out before the scroll moves them, so the place of the pointer is read in the
/// text of the console.
pub fn wrapped_row(handle: &ScrollHandle, at: Point<Pixels>, count: usize) -> Option<usize> {
    if !handle.bounds().contains(&at) {
        return None;
    }
    let y = at.y - handle.offset().y;
    (0..count).find(|index| {
        handle
            .bounds_for_item(*index)
            .is_some_and(|bounds| bounds.top() <= y && y <= bounds.bottom())
    })
}

/// The wrapped row nearest to the pointer, clamped to the rows: a drag that leaves the
/// console still names a row, and the scroll brings it into view.
pub fn wrapped_row_clamped(handle: &ScrollHandle, at: Point<Pixels>, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let y = at.y - handle.offset().y;
    let mut nearest = 0;
    for index in 0..count {
        let Some(bounds) = handle.bounds_for_item(index) else {
            continue;
        };
        if y < bounds.top() {
            return index.saturating_sub(1);
        }
        nearest = index;
        if y <= bounds.bottom() {
            return index;
        }
    }
    nearest
}

/// The offset of the rows after one step of a drag that holds the pointer past their top
/// or bottom. `distance` is how far the pointer is past that edge, negative above and
/// positive below; the step grows with it, so the console scrolls faster the further the
/// pointer is, and it stops at the ends. `None` when the pointer is among the rows or the
/// rows cannot move that way.
fn edge_offset(offset: Pixels, max: Pixels, distance: Pixels, height: Pixels) -> Option<Pixels> {
    if distance == px(0.) {
        return None;
    }
    let step = (f32::from(distance.abs()) / f32::from(height))
        .ceil()
        .clamp(1., 4.)
        * f32::from(height);
    let next = if distance < px(0.) {
        (f32::from(offset) + step).min(0.)
    } else {
        (f32::from(offset) - step).max(-f32::from(max))
    };
    (next != f32::from(offset)).then(|| px(next))
}

/// The distance of the pointer past the top or the bottom of the viewport, negative above
/// and positive below, or `None` while it is among the rows.
fn past_edge(bounds: Bounds<Pixels>, at: Point<Pixels>) -> Option<Pixels> {
    if at.y < bounds.top() {
        Some(at.y - bounds.top())
    } else if at.y > bounds.bottom() {
        Some(at.y - bounds.bottom())
    } else {
        None
    }
}

/// Scrolls the rows of a uniform list one step toward the pointer held past their top or
/// bottom. Returns whether the rows moved.
pub fn scroll_list(handle: &UniformListScrollHandle, at: Point<Pixels>, count: usize) -> bool {
    let Some(rows) = Rows::of_list(handle, count) else {
        return false;
    };
    let Some(distance) = past_edge(rows.bounds, at) else {
        return false;
    };
    let state = handle.0.borrow();
    let base = &state.base_handle;
    let offset = base.offset();
    let Some(next) = edge_offset(offset.y, base.max_offset().y, distance, rows.height) else {
        return false;
    };
    base.set_offset(point(offset.x, next));
    true
}

/// Scrolls the rows of a wrapped console, whose rows differ in height, one step toward the
/// pointer held past their top or bottom. Returns whether the rows moved.
pub fn scroll_wrapped(handle: &ScrollHandle, at: Point<Pixels>) -> bool {
    let bounds = handle.bounds();
    if bounds.size.height <= px(0.) {
        return false;
    }
    let Some(distance) = past_edge(bounds, at) else {
        return false;
    };
    let offset = handle.offset();
    let Some(next) = edge_offset(
        offset.y,
        handle.max_offset().y,
        distance,
        px(CODE_LINE_HEIGHT),
    ) else {
        return false;
    };
    handle.set_offset(point(offset.x, next));
    true
}

/// The byte of `text` nearest to `x`, measured in the font of the console.
pub fn byte_at(window: &Window, text: &str, x: Pixels) -> usize {
    if text.is_empty() {
        return 0;
    }
    let run = TextRun {
        len: text.len(),
        font: font(MONO_FONT),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(
        text.to_owned().into(),
        px(CODE_SIZE),
        std::slice::from_ref(&run),
        None,
    );
    shaped.closest_index_for_x(x.max(px(0.)))
}

#[cfg(test)]
mod tests {
    use super::{
        ConsoleSelection, Line, Position, Selection, all_selection, edge_offset, line_selection,
        line_span, selection_text, selection_text_visible, whole_lines, word_at,
    };
    use ui_kit::px;

    use crate::ansi::Style;

    fn line(text: &str) -> Line {
        Line::plain(text, Style::default())
    }

    fn text_of(lines: &[Line], selection: Selection) -> String {
        let refs: Vec<&Line> = lines.iter().collect();
        selection_text(&refs, selection)
    }

    #[test]
    fn a_selection_covers_its_lines_and_stops_at_their_ends() {
        let selection = Selection::new(Position::new(2, 3), Position::new(4, 1));

        assert_eq!(line_span(selection, 1, 20), None);
        assert_eq!(line_span(selection, 2, 20), Some(3..20));
        assert_eq!(line_span(selection, 3, 20), Some(0..20));
        assert_eq!(line_span(selection, 4, 20), Some(0..1));
        assert_eq!(line_span(selection, 5, 20), None);

        let backwards = Selection::new(Position::new(4, 1), Position::new(2, 3));
        assert_eq!(line_span(backwards, 4, 20), Some(0..1));
    }

    #[test]
    fn the_text_of_a_selection_joins_the_lines_it_covers() {
        let lines = [line("alpha beta"), line("second line"), line("third")];
        let selection = Selection::new(Position::new(0, 6), Position::new(1, 6));
        assert_eq!(text_of(&lines, selection), "beta\nsecond");
        let backwards = Selection::new(Position::new(1, 6), Position::new(0, 6));
        assert_eq!(text_of(&lines, backwards), "beta\nsecond");
    }

    #[test]
    fn a_selection_includes_the_break_at_the_start_of_the_last_line() {
        let lines = [line("alpha"), line("beta")];
        let selection = Selection::new(Position::new(0, 0), Position::new(1, 0));
        assert_eq!(text_of(&lines, selection), "alpha\n");
    }

    #[test]
    fn an_empty_line_inside_a_selection_keeps_its_place() {
        let lines = [line("alpha"), line(""), line("beta")];
        let selection = Selection::new(Position::new(0, 0), Position::new(2, 4));
        assert_eq!(text_of(&lines, selection), "alpha\n\nbeta");
        assert_eq!(
            text_of(&lines, line_selection(1, lines[1].text.len())),
            "",
            "the empty line selects no text"
        );
    }

    #[test]
    fn the_word_under_the_pointer_is_an_identifier_or_a_run_of_punctuation() {
        let line = line("  demo.Vitest.fails(Vitest.src:2)  ");
        assert_eq!(
            word_at(&line, 0, 8),
            Some(Selection::new(Position::new(0, 7), Position::new(0, 13)))
        );
        assert_eq!(word_at(&line, 0, 1), None, "a blank names no word");
        assert_eq!(
            word_at(&line, 0, 6),
            Some(Selection::new(Position::new(0, 6), Position::new(0, 7))),
            "the dot is a run of its own"
        );
        assert_eq!(
            line_selection(0, line.text.len()),
            Selection::new(Position::new(0, 0), Position::new(0, line.text.len()))
        );
    }

    #[test]
    fn a_word_with_cyrillic_letters_keeps_its_bytes_together() {
        let line = line("Ошибка: привет мир");
        assert_eq!(
            word_at(&line, 0, 18),
            Some(Selection::new(Position::new(0, 14), Position::new(0, 26))),
            "the byte inside привет takes the whole word"
        );
        let selection = Selection::new(Position::new(0, 14), Position::new(0, 26));
        assert_eq!(text_of(std::slice::from_ref(&line), selection), "привет");
        assert_eq!(line_span(selection, 0, line.text.len()), Some(14..26));
    }

    #[test]
    fn the_whole_output_leaves_its_empty_last_lines_out() {
        let lines = [line("alpha"), line("beta"), line("")];
        assert_eq!(
            all_selection(&lines.iter().collect::<Vec<_>>()),
            Some(Selection::new(Position::new(0, 0), Position::new(1, 4)))
        );
        let empty = [line(""), line("")];
        assert_eq!(all_selection(&empty.iter().collect::<Vec<_>>()), None);
    }

    #[test]
    fn whole_lines_cover_both_directions() {
        assert_eq!(
            whole_lines(1, 5, 3, 4),
            Selection::new(Position::new(1, 0), Position::new(3, 4))
        );
        assert_eq!(
            whole_lines(3, 4, 1, 5),
            Selection::new(Position::new(3, 4), Position::new(1, 0))
        );
    }

    #[test]
    fn a_press_extends_or_starts_the_selection_and_a_drag_moves_its_head() {
        let mut selection = ConsoleSelection::default();
        selection.press(Position::new(1, 2), false);
        assert_eq!(
            selection.selection(),
            Some(Selection::new(Position::new(1, 2), Position::new(1, 2)))
        );
        assert!(!selection.has_text());

        selection.drag(Position::new(2, 4));
        assert_eq!(
            selection.selection(),
            Some(Selection::new(Position::new(1, 2), Position::new(2, 4)))
        );
        assert!(selection.has_text());

        selection.release();
        selection.drag(Position::new(5, 5));
        assert_eq!(
            selection.selection(),
            Some(Selection::new(Position::new(1, 2), Position::new(2, 4))),
            "a released press does not extend"
        );

        selection.press(Position::new(0, 0), true);
        assert_eq!(
            selection.selection(),
            Some(Selection::new(Position::new(1, 2), Position::new(0, 0))),
            "Shift keeps the anchor"
        );
    }

    #[test]
    fn the_text_of_a_filtered_selection_leaves_the_hidden_lines_out() {
        let lines = [line("alpha"), line("hidden"), line("beta"), line("gamma")];
        let selection = Selection::new(Position::new(0, 0), Position::new(3, 5));
        let refs: Vec<&Line> = lines.iter().collect();
        assert_eq!(
            selection_text_visible(&refs, &[0, 2, 3], selection),
            "alpha\nbeta\ngamma",
            "the hidden line takes no line of its own in the copied text"
        );
    }

    #[test]
    fn a_drag_past_an_edge_scrolls_more_the_further_the_pointer_waits() {
        let height = px(20.);
        assert_eq!(
            edge_offset(px(-100.), px(500.), px(-1.), height),
            Some(px(-80.)),
            "a pointer just above the top moves the rows one row"
        );
        assert_eq!(
            edge_offset(px(-100.), px(500.), px(65.), height),
            Some(px(-180.)),
            "a pointer four rows below moves four rows"
        );
        assert_eq!(
            edge_offset(px(-100.), px(500.), px(0.), height),
            None,
            "a pointer among the rows moves nothing"
        );
        assert_eq!(
            edge_offset(px(0.), px(500.), px(-40.), height),
            None,
            "the first row already is the top"
        );
    }

    #[test]
    fn the_timer_of_a_drag_stops_with_an_older_press_or_a_release() {
        let mut selection = ConsoleSelection::default();
        selection.press(Position::new(0, 0), false);
        let first = selection.begin_scroll().expect("the drag asks for a timer");
        assert_eq!(selection.begin_scroll(), None, "one timer per drag");
        assert!(selection.scrolling_for(first));

        selection.release();
        assert!(
            !selection.scrolling_for(first),
            "a release ends the drag of the timer"
        );

        selection.press(Position::new(1, 0), false);
        let second = selection.begin_scroll().expect("the next drag asks again");
        assert!(!selection.scrolling_for(first), "the old timer is over");
        assert!(selection.scrolling_for(second));
    }
}
