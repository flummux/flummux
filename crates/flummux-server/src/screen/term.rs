//! The `flummux-term` emulator behind the [`Screen`] trait, and the
//! conversion of its types to protocol types.

use flummux_protocol::{Attrs, Cell, CellWidth, Color, Cursor, MAX_ZEROWIDTH, Size, TermModes};
use flummux_term as term;

use super::{MouseReport, PaneModes, Screen, Snapshot};

/// A pane's screen kept by `flummux-term`.
pub(super) struct TermScreen {
    term: term::Terminal,
}

impl TermScreen {
    /// A blank screen of `size` keeping `history` lines.
    pub(super) fn new(size: Size, history: usize) -> TermScreen {
        let config = term::Config {
            history,
            max_marks: MAX_ZEROWIDTH,
        };
        TermScreen {
            term: term::Terminal::new(term_size(size), config),
        }
    }
}

fn term_size(size: Size) -> term::Size {
    term::Size::new(size.cols, size.rows)
}

fn size(s: term::Size) -> Size {
    Size::new(s.cols, s.rows)
}

fn color(c: term::Color) -> Color {
    match c {
        term::Color::Default => Color::Default,
        term::Color::Indexed(i) => Color::Indexed(i),
        term::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

/// The protocol attributes named like the ones set in `$a`. The two sets
/// give their flags the same names, but not the same bits.
macro_rules! same_named_attrs {
    ($a:expr; $($flag:ident),+) => {{
        let mut out = Attrs::EMPTY;
        $(
            if $a.contains(term::Attrs::$flag) {
                out.insert(Attrs::$flag);
            }
        )+
        out
    }};
}

fn attrs(a: term::Attrs) -> Attrs {
    same_named_attrs!(a; BOLD, DIM, ITALIC, UNDERLINE, REVERSE, HIDDEN, STRIKE)
}

fn width(w: term::Width) -> CellWidth {
    match w {
        term::Width::Normal => CellWidth::Normal,
        term::Width::Wide => CellWidth::Wide,
        term::Width::WideSpacer => CellWidth::WideSpacer,
    }
}

fn cell(c: &term::Cell) -> Cell {
    Cell {
        ch: c.ch,
        zerowidth: c.marks().to_vec(),
        width: width(c.width),
        fg: color(c.fg),
        bg: color(c.bg),
        attrs: attrs(c.attrs),
    }
}

fn modes(m: term::Modes) -> PaneModes {
    PaneModes {
        term: TermModes {
            app_cursor: m.app_cursor,
            app_keypad: m.app_keypad,
            bracketed_paste: m.bracketed_paste,
        },
        mouse: match m.mouse {
            term::MouseMode::Off => MouseReport::Off,
            term::MouseMode::Click => MouseReport::Click,
            term::MouseMode::Drag => MouseReport::Drag,
            term::MouseMode::Motion => MouseReport::Motion,
        },
        sgr_mouse: m.sgr_mouse,
        focus_events: m.focus_events,
        alt_screen: m.alt_screen,
    }
}

impl Screen for TermScreen {
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.term.feed(bytes)
    }

    fn resize(&mut self, size: Size) {
        self.term.resize(term_size(size));
    }

    fn size(&self) -> Size {
        size(self.term.size())
    }

    fn snapshot(&self) -> Snapshot {
        let size = self.size();
        let mut cells = Vec::with_capacity(size.area());
        for row in 0..size.rows {
            cells.extend(self.term.view_row(row).iter().map(cell));
        }
        let cursor = self.term.cursor();
        Snapshot {
            size,
            cells,
            cursor: Cursor {
                row: cursor.row,
                col: cursor.col,
                visible: cursor.visible,
            },
            modes: modes(self.term.modes()).term,
        }
    }

    fn scroll(&mut self, lines: i32) {
        self.term.scroll(lines);
    }

    fn scroll_position(&self) -> (usize, usize) {
        self.term.scroll_position()
    }

    fn reset_scroll(&mut self) {
        self.term.reset_scroll();
    }

    fn pane_modes(&self) -> PaneModes {
        modes(self.term.modes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_map_by_name_not_by_bit() {
        let mut a = term::Attrs::EMPTY;
        a.insert(term::Attrs::REVERSE);
        a.insert(term::Attrs::STRIKE);
        let out = attrs(a);
        assert_eq!(out, Attrs::REVERSE | Attrs::STRIKE);
        assert!(!out.contains(Attrs::BLINK));
    }

    #[test]
    fn a_resize_changes_the_size_and_the_snapshot() {
        let mut s = TermScreen::new(Size::new(4, 2), 0);
        s.resize(Size::new(6, 3));
        assert_eq!(s.size(), Size::new(6, 3));
        assert_eq!(s.snapshot().cells.len(), 18);
    }
}
