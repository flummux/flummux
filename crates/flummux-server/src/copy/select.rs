//! Copy mode's selection: an anchor and the cursor, by character, by line
//! or as a rectangle.

use flummux_config::ModeKeys;

use super::words::Classes;
use super::{CopyMode, Ctx, Pos};

/// The selection: an anchor, with the cursor as its other end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    /// The end that stays put while the cursor moves.
    pub(crate) anchor: Pos,
    /// Whether whole logical lines are selected.
    pub(crate) lines: bool,
    /// Whether the cursor is on the end the selection began at, and the
    /// anchor on the other.
    swapped: bool,
}

/// How a selection's cells are chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// Every cell from the start to the end, in reading order.
    Chars,
    /// Every cell of the logical lines from the start's to the end's.
    Lines,
    /// The columns from the start's to the end's, on every line between.
    Rect,
}

/// A selection put in order: its first and last places, and how the cells
/// between them are chosen.
#[derive(Debug, Clone, Copy)]
pub(super) struct Span {
    /// The first place; for a rectangle, its top line and left column.
    pub(super) start: Pos,
    /// The last place; for a rectangle, its bottom line and right column.
    pub(super) end: Pos,
    /// Whether the end's own cell is selected: under vi keys, and in a
    /// rectangle whose cursor is not right of its anchor.
    pub(super) inclusive: bool,
    /// How the cells are chosen.
    pub(super) shape: Shape,
}

impl Span {
    /// The column just past the end's: where the selection stops on its
    /// last line, or on every line of a rectangle.
    pub(super) fn end_col(&self) -> u16 {
        self.end.col.saturating_add(u16::from(self.inclusive))
    }

    /// Whether the cell at `pos` is selected.
    pub(super) fn contains(&self, pos: Pos) -> bool {
        let lines = self.start.line..=self.end.line;
        match self.shape {
            Shape::Rect => {
                lines.contains(&pos.line) && pos.col >= self.start.col && pos.col < self.end_col()
            }
            Shape::Chars | Shape::Lines => {
                pos >= self.start
                    && (pos.line < self.end.line
                        || (pos.line == self.end.line && pos.col < self.end_col()))
            }
        }
    }
}

impl CopyMode {
    /// Starts a selection by character at the cursor, in place of any
    /// selection there was.
    pub(crate) fn begin_selection(&mut self) {
        self.select(self.cursor, false);
    }

    /// Starts a selection of whole lines at the cursor, and turns the
    /// rectangle setting off.
    pub(crate) fn select_line(&mut self) {
        self.rect = false;
        self.select(self.cursor, true);
    }

    /// Selects the run of cells under the cursor: the anchor at its start,
    /// the cursor at its end. Turns the rectangle setting off.
    pub(crate) fn select_word(&mut self, ctx: &Ctx<'_>) {
        self.rect = false;
        let (start, end) = self.run_at(self.cursor, Classes::Words(ctx.separators));
        self.select(start, false);
        let end = match ctx.keys {
            ModeKeys::Vi => end,
            ModeKeys::Emacs => self.after(end),
        };
        self.move_to(end, ctx);
    }

    /// Drops the selection, and moves a cursor past the text back to it, or
    /// one on the right half of a wide character to its left. The rectangle
    /// setting stays.
    pub(crate) fn clear_selection(&mut self, ctx: &Ctx<'_>) {
        self.selection = None;
        self.selections += 1;
        self.return_to_text(ctx);
    }

    /// How many times a selection was started or dropped in this copy
    /// mode: it names the current selection, which moving its ends does
    /// not change.
    pub(crate) fn selections(&self) -> u64 {
        self.selections
    }

    /// Turns the rectangle setting on or off. It lasts, with a selection or
    /// without, until copy mode ends or a word or a line is selected.
    pub(crate) fn set_rect(&mut self, on: bool) {
        self.rect = on;
    }

    /// Whether a selection is a rectangle.
    pub(crate) fn rect(&self) -> bool {
        self.rect
    }

    /// Swaps the anchor and the cursor, and shows the cursor. A swap that
    /// moves the cursor leaves the last search's place, as any cursor move
    /// does. With no rectangle selected the cursor is kept to the text.
    pub(crate) fn other_end(&mut self, ctx: &Ctx<'_>) {
        let Some(selection) = &mut self.selection else {
            return;
        };
        let anchor = std::mem::replace(&mut selection.anchor, self.cursor);
        selection.swapped = !selection.swapped;
        self.move_to(anchor, ctx);
    }

    /// Takes hold of the selection if `pos` is on it, so that a drag from
    /// there adjusts it: the end nearer `pos` in reading order becomes the
    /// cursor, moved to `pos` as [`Self::move_to`] does, and the other the
    /// anchor. From midway the end the selection began at moves, or the
    /// first end of selected lines, whichever way they were extended. Both
    /// ends' own cells are on the selection, and so is every column between
    /// the sides of a rectangle. Selected lines run from the start of the
    /// first to just past the text of the last. From then on they are
    /// selected by character, or as a rectangle if that setting is on. It
    /// stays the same selection. Returns whether it took hold; if not,
    /// nothing changed.
    pub(super) fn take_hold(&mut self, pos: Pos, ctx: &Ctx<'_>) -> bool {
        let (Some(selection), Some(mut span)) = (self.selection, self.span(ctx.keys)) else {
            return false;
        };
        span.inclusive = true;
        let (began, other) = if selection.lines {
            span.end.col = self.text_len(span.end.line);
            span.shape = if self.rect { Shape::Rect } else { Shape::Chars };
            (span.start, span.end)
        } else if selection.swapped {
            (self.cursor, selection.anchor)
        } else {
            (selection.anchor, self.cursor)
        };
        let cols = self.lines.cols();
        let at = Pos {
            line: pos.line.min(self.last_line()),
            col: pos.col.min(cols.saturating_sub(1)),
        };
        if !span.contains(at) {
            return false;
        }
        let place = |pos: Pos| pos.line * (usize::from(cols) + 1) + usize::from(pos.col);
        let distance = |end: Pos| place(end).abs_diff(place(at));
        let swapped = distance(began) <= distance(other);
        self.selection = Some(Selection {
            anchor: if swapped { other } else { began },
            lines: false,
            swapped,
        });
        self.move_to(pos, ctx);
        true
    }

    /// The selection, if there is one.
    #[cfg(test)]
    pub(crate) fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// The selection put in order under `keys`; `None` with no selection.
    /// A selection of lines is one whatever the rectangle setting.
    pub(super) fn span(&self, keys: ModeKeys) -> Option<Span> {
        let selection = self.selection?;
        let first = selection.anchor.min(self.cursor);
        let last = selection.anchor.max(self.cursor);
        let inclusive = keys == ModeKeys::Vi;
        let span = if selection.lines {
            Span {
                start: Pos {
                    line: self.logical(first.line).start,
                    col: 0,
                },
                end: Pos {
                    line: self.logical(last.line).end - 1,
                    col: u16::MAX,
                },
                inclusive: false,
                shape: Shape::Lines,
            }
        } else if self.rect {
            let cols = (selection.anchor.col, self.cursor.col);
            Span {
                start: Pos {
                    line: first.line,
                    col: cols.0.min(cols.1),
                },
                end: Pos {
                    line: last.line,
                    col: cols.0.max(cols.1),
                },
                inclusive: inclusive || self.cursor.col <= selection.anchor.col,
                shape: Shape::Rect,
            }
        } else {
            Span {
                start: first,
                end: last,
                inclusive,
                shape: Shape::Chars,
            }
        };
        Some(span)
    }

    fn select(&mut self, anchor: Pos, lines: bool) {
        self.selection = Some(Selection {
            anchor,
            lines,
            swapped: false,
        });
        self.selections += 1;
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::ModeKeys;
    use flummux_protocol::{Cell, Size, TermModes};

    use crate::copy::tests::{copy_of, ctx, rect_of, vi_at_top};
    use crate::copy::{AtCell, Motion, Pos};
    use crate::render::Look;

    #[test]
    fn begin_selection_anchors_at_the_cursor_and_starts_again() {
        let (mut c, vi) = vi_at_top(20, b"abcd\r\nabcd");
        assert_eq!(c.selection(), None);
        c.begin_selection();
        c.motion(Motion::CursorRight, &vi);
        c.begin_selection();
        let selection = c.selection().map(|s| (s.anchor, s.lines));
        assert_eq!(selection, Some((Pos { line: 0, col: 1 }, false)));
        c.clear_selection(&vi);
        assert_eq!(c.selection(), None);
    }

    #[test]
    fn the_rectangle_setting_outlives_the_selection() {
        let mut c = copy_of(20, 3, 0, b"abcd");
        c.set_rect(true);
        c.begin_selection();
        c.clear_selection(&ctx(3, ModeKeys::Emacs));
        assert!(c.rect());
        c.set_rect(false);
        assert!(!c.rect());
    }

    #[test]
    fn selecting_a_word_or_a_line_turns_the_rectangle_setting_off() {
        for keys in [ModeKeys::Vi, ModeKeys::Emacs] {
            let k = ctx(3, keys);
            let mut c = copy_of(4, 3, 0, b"a bcdefg");
            c.move_to(Pos { line: 0, col: 2 }, &k);
            c.set_rect(true);
            c.select_word(&k);
            assert!(!c.rect());
            assert_eq!(c.selection_text(keys, usize::MAX), "bcdefg", "{keys:?}");
            c.set_rect(true);
            c.select_line();
            assert!(!c.rect());
        }
    }

    #[test]
    fn other_end_swaps_anchor_and_cursor() {
        let (mut c, vi) = vi_at_top(20, b"abcd\r\nabcd\r\nabcd");
        c.begin_selection();
        c.move_to(Pos { line: 2, col: 3 }, &vi);
        c.other_end(&vi);
        assert_eq!(c.cursor(), Pos { line: 0, col: 0 });
        let anchor = c.selection().map(|s| s.anchor);
        assert_eq!(anchor, Some(Pos { line: 2, col: 3 }));
    }

    #[test]
    fn select_word_selects_the_run_under_the_cursor() {
        let (mut c, vi) = vi_at_top(20, b"foo bar.baz");
        c.move_to(Pos { line: 0, col: 5 }, &vi);
        c.select_word(&vi);
        let anchor = c.selection().map(|s| s.anchor);
        assert_eq!(anchor, Some(Pos { line: 0, col: 4 }));
        assert_eq!(c.cursor(), Pos { line: 0, col: 6 });
        assert_eq!(c.selection_text(ModeKeys::Vi, usize::MAX), "bar");

        let emacs = ctx(3, ModeKeys::Emacs);
        c.select_word(&emacs);
        assert_eq!(c.selection_text(ModeKeys::Emacs, usize::MAX), "bar");
    }

    #[test]
    fn snapshot_paints_the_selection_in_mode_style() {
        let mut c = copy_of(20, 3, 0, b"alpha beta");
        let vi = ctx(3, ModeKeys::Vi);
        let look = Look::default();
        let style = look.mode;
        c.motion(Motion::HistoryTop, &vi);
        c.begin_selection();
        c.motion(Motion::CursorRight, &vi);
        c.motion(Motion::CursorRight, &vi);
        let snapshot = c.snapshot(Size::new(20, 3), TermModes::default(), &look, ModeKeys::Vi);
        for cell in &snapshot.cells[..3] {
            assert_eq!(
                (cell.fg, cell.bg, cell.attrs),
                (style.fg, style.bg, style.attrs)
            );
        }
        let plain = Cell::blank();
        let after = &snapshot.cells[3];
        assert_eq!((after.ch, after.fg, after.bg), ('h', plain.fg, plain.bg));
    }

    #[test]
    fn snapshot_paints_the_columns_a_rectangle_copies() {
        let painted = |anchor, cursor| -> [Vec<usize>; 2] {
            let output = "abcdefgh\r\na漢defgh".as_bytes();
            let c = rect_of(20, output, ModeKeys::Emacs, anchor, cursor);
            let look = Look::default();
            let size = Size::new(20, 3);
            let snapshot = c.snapshot(size, TermModes::default(), &look, ModeKeys::Emacs);
            [0, 20].map(|row| {
                (0..20)
                    .filter(|col| snapshot.cells[row + col].bg == look.mode.bg)
                    .collect()
            })
        };
        for (anchor, cursor, columns) in [
            ((0, 5), (1, 3), vec![3, 4, 5]),
            ((0, 3), (1, 3), vec![3]),
            ((0, 3), (1, 5), vec![3, 4]),
        ] {
            let want = [columns.clone(), columns];
            assert_eq!(painted(anchor, cursor), want, "{anchor:?} {cursor:?}");
        }
        let wide = painted((1, 1), (1, 0));
        assert_eq!(wide, [vec![], vec![0, 1, 2]], "both halves of 漢");
    }

    #[test]
    fn pos_at_maps_a_view_cell_to_the_copy_and_clamps_a_row_past_the_view() {
        let c = copy_of(20, 3, 100, b"a\r\nb\r\nc\r\nd\r\ne");
        assert_eq!(c.top(), 2, "two lines of history above a three-row view");
        assert_eq!(c.pos_at(4, 1, 3), Pos { line: 3, col: 4 });
        assert_eq!(
            c.pos_at(4, 9, 3),
            Pos { line: 4, col: 4 },
            "pos_at_clamps_a_row_past_the_view"
        );
    }

    #[test]
    fn act_at_moves_then_selects_and_snaps_off_a_wide_right_half() {
        let (mut c, vi) = vi_at_top(20, "a中b".as_bytes());
        c.act_at(Pos { line: 0, col: 2 }, AtCell::BeginSelection, &vi);
        assert_eq!(
            c.selection().map(|s| s.anchor),
            Some(Pos { line: 0, col: 1 })
        );
        c.act_at(Pos { line: 0, col: 3 }, AtCell::Move, &vi);
        assert_eq!(c.selection_text(ModeKeys::Vi, usize::MAX), "中b");
    }
}
