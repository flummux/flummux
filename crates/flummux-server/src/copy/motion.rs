//! How copy mode's cursor and view move.

use super::words::Classes;
use super::{CopyMode, Ctx, Pos, is_blank};

/// One movement of the cursor or the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// One character left; from a line's first, the end of the line above.
    CursorLeft,
    /// One character right; from the end of a line, or in a rectangle the edge
    /// of the screen, the start of the next.
    CursorRight,
    /// One line up, keeping the column.
    CursorUp,
    /// One line down, keeping the column.
    CursorDown,
    /// The start of the logical line.
    StartOfLine,
    /// The end of the logical line; in a rectangle, the edge of the screen.
    EndOfLine,
    /// The first character of the logical line that is not blank.
    BackToIndentation,
    /// The start of the next word.
    NextWord,
    /// The end of the next word; under emacs keys, of the word under the
    /// cursor, if any.
    NextWordEnd,
    /// The start of this or the previous word.
    PreviousWord,
    /// The start of the next run of characters that are not blank.
    NextSpace,
    /// The end of the next run of characters that are not blank; under
    /// emacs keys, of the run under the cursor, if any.
    NextSpaceEnd,
    /// The start of this or the previous run of characters that are not
    /// blank.
    PreviousSpace,
    /// The first column of the view's top row.
    TopLine,
    /// The first column of the view's middle row.
    MiddleLine,
    /// The first column of the view's bottom row.
    BottomLine,
    /// The view one line back.
    ScrollUp,
    /// The view one line forward.
    ScrollDown,
    /// The view a page back.
    PageUp,
    /// The view a page forward.
    PageDown,
    /// The view half a page back.
    HalfpageUp,
    /// The view half a page forward.
    HalfpageDown,
    /// The first line of the copy.
    HistoryTop,
    /// The view at the bottom, the cursor at the end of its last row.
    HistoryBottom,
}

/// The word classes `ctx`'s separators make.
fn words<'a>(ctx: &Ctx<'a>) -> Classes<'a> {
    Classes::Words(ctx.separators)
}

/// Lines a page moves on a view of `rows` rows.
fn page(rows: u16) -> i64 {
    i64::from(rows.saturating_sub(2).max(1))
}

/// Lines half a page moves on a view of `rows` rows.
fn half_page(rows: u16) -> i64 {
    i64::from((rows / 2).max(1))
}

impl CopyMode {
    /// Makes one `motion`.
    pub(crate) fn motion(&mut self, motion: Motion, ctx: &Ctx<'_>) {
        match motion {
            Motion::CursorLeft => self.step_col(false, ctx),
            Motion::CursorRight => self.step_col(true, ctx),
            Motion::CursorUp => self.step_line(false, ctx),
            Motion::CursorDown => self.step_line(true, ctx),
            Motion::StartOfLine => self.start_of_line(ctx),
            Motion::EndOfLine => self.end_of_line(ctx),
            Motion::BackToIndentation => self.back_to_indentation(ctx),
            Motion::NextWord => self.word_forward(words(ctx), false, ctx),
            Motion::NextWordEnd => self.word_forward(words(ctx), true, ctx),
            Motion::PreviousWord => self.word_back(words(ctx), ctx),
            Motion::NextSpace => self.word_forward(Classes::Spaces, false, ctx),
            Motion::NextSpaceEnd => self.word_forward(Classes::Spaces, true, ctx),
            Motion::PreviousSpace => self.word_back(Classes::Spaces, ctx),
            Motion::TopLine => self.view_row(0, ctx),
            Motion::MiddleLine => self.view_row(ctx.rows.saturating_sub(1) / 2, ctx),
            Motion::BottomLine => self.view_row(ctx.rows.saturating_sub(1), ctx),
            Motion::ScrollUp => self.scroll_view(1, ctx),
            Motion::ScrollDown => self.scroll_view(-1, ctx),
            Motion::PageUp => self.scroll_view(page(ctx.rows), ctx),
            Motion::PageDown => self.scroll_view(-page(ctx.rows), ctx),
            Motion::HalfpageUp => self.scroll_view(half_page(ctx.rows), ctx),
            Motion::HalfpageDown => self.scroll_view(-half_page(ctx.rows), ctx),
            Motion::HistoryTop => self.history_top(ctx),
            Motion::HistoryBottom => self.history_bottom(ctx),
        }
    }

    /// Moves the view `lines` back (negative: forward), stopping at the ends
    /// of the copy. The cursor keeps its row in the view and its column,
    /// clamped.
    pub(crate) fn scroll_view(&mut self, lines: i64, ctx: &Ctx<'_>) {
        let max_top = i64::try_from(self.max_top(ctx.rows)).unwrap_or(i64::MAX);
        let top = i64::try_from(self.top).unwrap_or(i64::MAX);
        let row = self.cursor.line.saturating_sub(self.top);
        self.top = usize::try_from((top - lines).clamp(0, max_top)).unwrap_or(0);
        let line = self.top + row.min(usize::from(ctx.rows.saturating_sub(1)));
        self.move_to(
            Pos {
                line,
                col: self.cursor.col,
            },
            ctx,
        );
    }

    /// One character left (`forward` false) or right, crossing to the end of
    /// the line above or the start of the line below at a line's ends. A step
    /// from either half of a wide character leaves the whole character.
    fn step_col(&mut self, forward: bool, ctx: &Ctx<'_>) {
        let Pos { line, col } = self.cursor;
        let col = self.off_spacer(line, col);
        let last = self.col_limit(line, ctx.keys);
        let to = match (forward, col) {
            (false, 0) if line > 0 => Pos {
                line: line - 1,
                col: self.text_len(line - 1),
            },
            (false, col) => Pos {
                line,
                col: col.saturating_sub(1),
            },
            (true, col) => match self.past_spacer(line, col.saturating_add(1)) {
                next if next <= last => Pos { line, col: next },
                _ if line < self.last_line() => Pos {
                    line: line + 1,
                    col: 0,
                },
                _ => return,
            },
        };
        self.move_to(to, ctx);
    }

    /// `col`, or the column after it when it is the right half of a wide
    /// character.
    fn past_spacer(&self, line: usize, col: u16) -> u16 {
        if self.off_spacer(line, col) == col {
            col
        } else {
            col.saturating_add(1)
        }
    }

    /// One line up (`down` false) or down, keeping the column, clamped.
    fn step_line(&mut self, down: bool, ctx: &Ctx<'_>) {
        let Pos { line, col } = self.cursor;
        let line = if down {
            (line + 1).min(self.last_line())
        } else {
            line.saturating_sub(1)
        };
        self.move_to(Pos { line, col }, ctx);
    }

    fn start_of_line(&mut self, ctx: &Ctx<'_>) {
        let line = self.logical(self.cursor.line).start;
        self.move_to(Pos { line, col: 0 }, ctx);
    }

    fn end_of_line(&mut self, ctx: &Ctx<'_>) {
        let line = self.logical(self.cursor.line).end - 1;
        let col = self.col_limit(line, ctx.keys);
        self.move_to(Pos { line, col }, ctx);
    }

    fn back_to_indentation(&mut self, ctx: &Ctx<'_>) {
        let lines = self.logical(self.cursor.line);
        let start = Pos {
            line: lines.start,
            col: 0,
        };
        let first = lines.clone().find_map(|line| {
            let col = self.lines.cells(line).iter().position(|c| !is_blank(c))?;
            let col = u16::try_from(col).ok()?;
            Some(Pos { line, col })
        });
        self.move_to(first.unwrap_or(start), ctx);
    }

    /// The first column of row `row` of the view.
    fn view_row(&mut self, row: u16, ctx: &Ctx<'_>) {
        let line = self.top + usize::from(row);
        self.move_to(Pos { line, col: 0 }, ctx);
    }

    fn history_top(&mut self, ctx: &Ctx<'_>) {
        self.top = 0;
        self.move_to(Pos { line: 0, col: 0 }, ctx);
    }

    fn history_bottom(&mut self, ctx: &Ctx<'_>) {
        self.top = self.max_top(ctx.rows);
        let line = (self.top + usize::from(ctx.rows.saturating_sub(1))).min(self.last_line());
        let col = self.off_spacer(line, self.last_col(line, ctx.keys));
        self.move_to(Pos { line, col }, ctx);
    }
}
