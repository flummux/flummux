//! The alternate screen: a second grid with no history that a program draws
//! on and then leaves, so the screen it found comes back as it was.
//!
//! Each screen has its own cursor, pen, character sets and saved cursor;
//! the scroll region, tab stops, shift state and every mode are shared.
//! Swapping puts the screen on show in the emulator's own fields and the
//! other one in the [`Stash`].

use std::mem;

use crate::cell::Pen;
use crate::charset::Charset;
use crate::cursor::{self, Saved};
use crate::grid::{Grid, History};
use crate::reflow;
use crate::terminal::{CursorState, Emulator, Size};

/// The screen that is not on show.
#[derive(Debug, Clone)]
pub(crate) struct Stash {
    grid: Grid,
    cursor: CursorState,
    pen: Pen,
    charsets: [Charset; 4],
    saved: Saved,
}

impl Stash {
    /// A blank screen of `size`.
    pub(crate) fn new(size: Size) -> Stash {
        Stash {
            grid: Grid::new(size.cols, size.rows),
            cursor: CursorState::default(),
            pen: Pen::default(),
            charsets: [Charset::Ascii; 4],
            saved: Saved::default(),
        }
    }

    /// The hidden screen's grid.
    pub(crate) fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Changes the hidden screen to `size`, with `history` above it. It
    /// reflows when it is the primary screen.
    pub(crate) fn resize(&mut self, size: Size, history: &mut History, reflow: bool) {
        let mut screen = reflow::Screen {
            grid: &mut self.grid,
            cursor: &mut self.cursor,
            saved: &mut self.saved.cursor,
            history,
            reflow,
        };
        reflow::resize(&mut screen, size);
    }
}

/// How a program asked to change screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch {
    /// `?1049`: entering saves the cursor and clears the alternate screen,
    /// and leaving brings back the cursor from before, with the origin mode
    /// and shift it saved, as DECRC would (X22).
    SaveCursor,
    /// `?47`: the screens swap and the cursor stays where it is.
    Plain,
    /// `?1047`: as `?47`, and the alternate screen is cleared when left.
    ClearOnLeave,
}

/// Switches to the alternate screen, unless it is already on show.
pub(crate) fn enter(emu: &mut Emulator, switch: Switch) {
    if emu.modes.alt_screen {
        return;
    }
    if switch == Switch::SaveCursor {
        cursor::save(emu);
    }
    carry_cursor(emu);
    if switch == Switch::SaveCursor {
        let area = emu.stash.grid.clear(emu.pen.bg);
        emu.wrote(area);
    }
    swap(emu);
    emu.modes.alt_screen = true;
}

/// Switches back to the primary screen, unless it is already on show.
pub(crate) fn leave(emu: &mut Emulator, switch: Switch) {
    if !emu.modes.alt_screen {
        return;
    }
    if switch == Switch::ClearOnLeave {
        let area = emu.grid.clear(emu.pen.bg);
        emu.wrote(area);
    }
    if switch != Switch::SaveCursor {
        carry_cursor(emu);
    }
    swap(emu);
    emu.modes.alt_screen = false;
    if switch == Switch::SaveCursor {
        cursor::restore_modes(emu);
    }
}

/// Gives the screen that is not on show the cursor, pen and character sets
/// of the one that is.
fn carry_cursor(emu: &mut Emulator) {
    emu.stash.cursor = emu.cursor;
    emu.stash.pen = emu.pen;
    emu.stash.charsets = emu.charsets;
}

/// Puts the screen on show in the stash and the stashed one on show.
fn swap(emu: &mut Emulator) {
    let stash = &mut emu.stash;
    mem::swap(&mut emu.grid, &mut stash.grid);
    mem::swap(&mut emu.cursor, &mut stash.cursor);
    mem::swap(&mut emu.pen, &mut stash.pen);
    mem::swap(&mut emu.charsets, &mut stash.charsets);
    mem::swap(&mut emu.saved, &mut stash.saved);
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Cell, Color};

    use crate::testing::{at, cell, rows, term, text};

    #[test]
    fn the_alternate_screen_has_its_own_text() {
        let t = term(10, 3, b"main\x1b[?1049h\x1b[Halt");
        assert_eq!(rows(&t), ["alt", "", ""]);
        assert!(t.modes().alt_screen);
        let t = term(10, 3, b"main\x1b[?1049h\x1b[Halt\x1b[?1049l");
        assert_eq!(rows(&t), ["main", "", ""]);
        assert!(!t.modes().alt_screen);
    }

    #[test]
    fn entering_clears_the_alternate_screen_each_time() {
        let t = term(10, 3, b"\x1b[?1049hxyz\x1b[?1049l\x1b[?1049h");
        assert_eq!(rows(&t), ["", "", ""]);
    }

    #[test]
    fn entering_clears_with_the_pen_background() {
        let t = term(4, 2, b"\x1b[42m\x1b[?1049h");
        assert_eq!(cell(&t, 1, 3).bg, Color::Indexed(2));
    }

    #[test]
    fn leaving_restores_the_cursor_and_the_pen_of_entry() {
        let t = term(
            10,
            4,
            b"\x1b[31m\x1b[3;4H\x1b[?1049h\x1b[44m\x1b[1;1H\x1b[?1049lx",
        );
        assert_eq!(text(&t, 2), "   x");
        let x = cell(&t, 2, 3);
        assert_eq!((x.fg, x.bg), (Color::Indexed(1), Color::Default));
    }

    #[test]
    fn the_alternate_screen_starts_where_the_cursor_was() {
        let t = term(10, 4, b"\x1b[2;5H\x1b[?1049hx");
        assert_eq!(text(&t, 1), "    x");
    }

    #[test]
    fn each_screen_has_its_own_saved_cursor() {
        let mut t = term(
            10,
            4,
            b"\x1b[2;3H\x1b7\x1b[4;1H\x1b[?1049h\x1b8x\x1b[3;3H\x1b7\x1b[?1049l\x1b8y",
        );
        assert_eq!(rows(&t), ["", "", "", "y"]);
        t.feed(b"\x1b[?1049h\x1b8z");
        assert_eq!(rows(&t), ["", "", "  z", ""]);
    }

    /// X12 with 1049: entering saves origin mode with the cursor, so a restore
    /// on the primary screen after leaving brings origin mode back.
    #[test]
    fn x12_entering_saves_origin_mode_for_a_restore_on_the_primary_screen() {
        let t = term(
            10,
            5,
            b"\x1b[2;4r\x1b[?6h\x1b[?1049h\x1b[?6l\x1b[?1049l\x1b8\x1b[1;1Hx",
        );
        assert_eq!(rows(&t), ["", "x", "", "", ""]);
    }

    /// X22: leaving 1049 restores origin mode as DECRC would, with no `ESC 8`
    /// of its own.
    #[test]
    fn x22_leaving_1049_restores_origin_mode() {
        let t = term(
            10,
            5,
            b"\x1b[2;4r\x1b[?6h\x1b[?1049h\x1b[?6l\x1b[?1049l\x1b[1;1Hx",
        );
        assert_eq!(rows(&t), ["", "x", "", "", ""]);
    }

    /// X22: after entering with `?47`, which saves nothing, leaving with 1049
    /// takes origin mode from the primary screen's last save, as DECRC would:
    /// with none, origin mode is off.
    #[test]
    fn x22_leaving_1049_after_47_takes_the_primary_save() {
        let t = term(10, 5, b"\x1b[2;4r\x1b[?6h\x1b[?47h\x1b[?1049l\x1b[1;1Hx");
        assert_eq!(rows(&t), ["x", "", "", "", ""]);
        let t = term(
            10,
            5,
            b"\x1b[2;4r\x1b[?6h\x1b7\x1b[?6l\x1b[?47h\x1b[?1049l\x1b[1;1Hx",
        );
        assert_eq!(rows(&t), ["", "x", "", "", ""]);
    }

    /// X22: leaving 1049 brings back the shift saved on entering.
    #[test]
    fn x22_leaving_1049_restores_the_shift() {
        let t = term(10, 4, b"\x1b)0\x0e\x1b[?1049h\x0f\x1b[?1049lq");
        assert_eq!(text(&t, 0), "\u{2500}");
    }

    #[test]
    fn entering_saves_the_cursor_over_a_save_of_the_primary_screen() {
        let t = term(
            10,
            4,
            b"\x1b[2;3H\x1b7\x1b[4;5H\x1b[?1049h\x1b[?1049l\x1b8x",
        );
        assert_eq!(text(&t, 3), "    x");
    }

    #[test]
    fn the_region_and_tab_stops_are_shared() {
        let bytes =
        b"\x1b[2;4r\x1b[?1049h\x1b[1;1Hx\x1b[2;1Hb\x1b[3;1Hc\x1b[4;1Hd\x1b[5;1He\x1b[2;1H\x1b[S";
        assert_eq!(rows(&term(10, 5, bytes)), ["x", "c", "d", "", "e"]);
        let t = term(20, 2, b"\x1b[3g\x1b[1;5H\x1bH\x1b[?1049h\x1b[Hx\ty");
        assert_eq!(cell(&t, 0, 4).ch, 'y');
    }

    #[test]
    fn character_sets_belong_to_each_screen() {
        let t = term(6, 2, b"\x1b(0\x1b[?1049h\x1b(B\x1b[?1049lq");
        assert_eq!(text(&t, 0), "─");
        let t = term(6, 2, b"\x1b[?1049h\x1b(0\x1b[?1049lq");
        assert_eq!(text(&t, 0), "q");
    }

    #[test]
    fn a_pending_wrap_goes_to_the_alternate_screen_and_back() {
        let t = term(5, 3, b"abcde\x1b[?1049hx\x1b[?1049l\x1b[?1049h\x1b[?1049ly");
        assert_eq!(text(&t, 0), "abcde");
        assert_eq!(text(&t, 1), "y");
    }

    #[test]
    fn entering_while_on_the_alternate_screen_does_nothing() {
        let t = term(10, 3, b"main\x1b[?1049h\x1b[Halt\x1b[?1049hmore");
        assert_eq!(text(&t, 0), "altmore");
    }

    #[test]
    fn leaving_while_on_the_primary_screen_does_nothing() {
        let t = term(10, 3, b"a\x1b[?1049l\x1b[2;2Hb\x1b[?1049lc");
        assert_eq!(rows(&t), ["a", " bc", ""]);
    }

    #[test]
    fn a_full_reset_on_the_alternate_screen_returns_to_a_blank_primary_screen() {
        let t = term(8, 3, b"main\x1b[?1049halt\x1bcx\x1b[?1049lz");
        assert!(!t.modes().alt_screen);
        assert_eq!(rows(&t), ["xz", "", ""]);
    }

    #[test]
    fn a_resize_cuts_the_alternate_screen_and_reflows_the_primary() {
        let mut t = term(6, 3, b"abcdef\x1b[?1049h\x1b[Hghijkl");
        t.resize(crate::Size::new(3, 2));
        assert_eq!(rows(&t), ["ghi", ""]);
        t.feed(b"\x1b[?1049l");
        assert_eq!(rows(&t), ["def", ""]);
        assert_eq!(t.scroll_position(), (0, 1));
        let blank = Cell::default();
        assert_eq!(*cell(&t, 1, 2), blank);
    }

    /// X15: the oracle does not know `?47` and `?1047`, so it ignores them and
    /// stays on the primary screen. flummux-term switches screens.
    #[test]
    fn x15_47_switches_screens_and_keeps_the_cursor_and_the_alternate_text() {
        let t = term(10, 3, b"main\x1b[?47h\x1b[Halt\x1b[?47l");
        assert_eq!(text(&t, 0), "main");
        assert_eq!(at(&t), (0, 3));
        let t = term(10, 3, b"main\x1b[?47h\x1b[Halt\x1b[?47l\x1b[?47h");
        assert_eq!(text(&t, 0), "alt");
        assert_eq!(at(&t), (0, 3));
    }

    #[test]
    fn x15_1047_clears_the_alternate_screen_when_left() {
        let t = term(10, 3, b"main\x1b[?1047h\x1b[Halt\x1b[?1047l\x1b[?1047h");
        assert_eq!(rows(&t), ["", "", ""]);
        let t = term(10, 3, b"main\x1b[?1047h\x1b[Halt\x1b[?1047l");
        assert_eq!(text(&t, 0), "main");
    }

    #[test]
    fn x15_the_three_modes_report_the_same_state() {
        let mut t = crate::Terminal::new(crate::Size::new(10, 3), crate::testing::CONFIG);
        assert_eq!(
            t.feed(b"\x1b[?47$p\x1b[?1047$p\x1b[?1049$p"),
            b"\x1b[?47;2$y\x1b[?1047;2$y\x1b[?1049;2$y"
        );
        assert_eq!(
            t.feed(b"\x1b[?47h\x1b[?47$p\x1b[?1047$p\x1b[?1049$p"),
            b"\x1b[?47;1$y\x1b[?1047;1$y\x1b[?1049;1$y"
        );
    }
}
