//! Setting, resetting and asking about modes: the ANSI ones (SM, RM) and the
//! DEC private ones (DECSET, DECRST), and DECRQM's answers about both.
//!
//! The modes a program must be told its input depends on live in
//! [`Modes`](crate::Modes). The rest are here, whether or not they change
//! anything the emulator does, because a program can ask after any of them.

use flummux_protocol::{CursorStyle, MouseReport};
use vte::Params;

use crate::alt::{self, Switch};
use crate::reply;
use crate::terminal::Emulator;
use crate::{cursor, edit, sync};

/// Insert mode (IRM).
const INSERT: u16 = 4;
/// Line feed/new line mode (LNM).
const LINE_FEED_NEW_LINE: u16 = 20;

/// Cursor keys send application sequences (DECCKM).
const APP_CURSOR: u16 = 1;
/// Column mode (DECCOLM).
const COLUMN: u16 = 3;
/// Origin mode (DECOM).
const ORIGIN: u16 = 6;
/// Auto-wrap mode (DECAWM).
const WRAP: u16 = 7;
/// The cursor blinks.
const BLINK: u16 = 12;
/// The cursor is shown (DECTCEM).
const SHOW_CURSOR: u16 = 25;
/// The alternate screen, without saving the cursor.
const ALT_SCREEN: u16 = 47;
/// Presses, releases and the wheel are reported.
const MOUSE_CLICK: u16 = 1000;
/// Movement while a button is held is reported too.
const MOUSE_DRAG: u16 = 1002;
/// All movement is reported.
const MOUSE_MOTION: u16 = 1003;
/// Focus changes are reported.
const FOCUS_EVENTS: u16 = 1004;
/// Mouse reports use UTF-8 coordinates.
const UTF8_MOUSE: u16 = 1005;
/// Mouse reports use the SGR form.
const SGR_MOUSE: u16 = 1006;
/// The wheel sends cursor keys on the alternate screen.
const ALTERNATE_SCROLL: u16 = 1007;
/// The alternate screen, cleared when left.
const ALT_SCREEN_CLEARING: u16 = 1047;
/// Bells ask for attention.
const URGENCY_HINTS: u16 = 1042;
/// The alternate screen, with the cursor saved and the screen cleared.
const ALT_SCREEN_SAVING: u16 = 1049;
/// Pastes are bracketed.
const BRACKETED_PASTE: u16 = 2004;
/// Updates are synchronized.
const SYNCHRONIZED: u16 = 2026;

/// What DECRQM says about a mode.
#[derive(Debug, Clone, Copy)]
enum State {
    /// The terminal does not know the mode.
    Unsupported = 0,
    /// The mode is set.
    Set = 1,
    /// The mode is reset.
    Reset = 2,
}

impl From<bool> for State {
    fn from(set: bool) -> State {
        if set { State::Set } else { State::Reset }
    }
}

/// The modes the emulator keeps itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate mode the program sets or resets on its own"
)]
pub(crate) struct DecModes {
    /// Column mode (DECCOLM) was last set. The width never changes (X25).
    column: bool,
    /// Row positions count from the scroll region's top, and a move to one
    /// stays inside the region. Moves up or down by a count ignore this mode
    /// (X45).
    pub(crate) origin: bool,
    /// Printing past the last column wraps to the next row. When off, the
    /// last column is overwritten instead.
    pub(crate) wrap: bool,
    /// Bells ask for attention.
    urgency_hints: bool,
    /// Line feeds also return the carriage. Nothing acts on it.
    line_feed_new_line: bool,
    /// An update is being drawn that is not to be shown until it is done.
    pub(crate) synchronized: bool,
}

impl Default for DecModes {
    fn default() -> DecModes {
        DecModes {
            column: false,
            origin: false,
            wrap: true,
            urgency_hints: true,
            line_feed_new_line: false,
            synchronized: false,
        }
    }
}

/// SM and RM: sets or resets each listed mode. Insert mode is the only one
/// that changes anything; line feed mode (20) leaves line feeds as they are.
pub(crate) fn set_ansi(emu: &mut Emulator, params: &Params, on: bool) {
    for mode in params.iter().filter_map(|p| p.first()) {
        match *mode {
            INSERT => emu.insert = on,
            LINE_FEED_NEW_LINE => emu.dec.line_feed_new_line = on,
            _ => {}
        }
    }
}

/// DECSET and DECRST: sets or resets each listed mode. Setting or resetting
/// origin mode homes the cursor, and column mode clears the screen and homes
/// the cursor.
pub(crate) fn set_private(emu: &mut Emulator, params: &Params, on: bool) {
    for mode in params.iter().filter_map(|p| p.first()) {
        private(emu, *mode, on);
    }
}

fn private(emu: &mut Emulator, mode: u16, on: bool) {
    match mode {
        APP_CURSOR => emu.modes.app_cursor = on,
        COLUMN => {
            emu.dec.column = on;
            edit::column_mode(emu);
        }
        ORIGIN => {
            emu.dec.origin = on;
            cursor::goto_origin(emu, 0, 0);
        }
        WRAP => emu.dec.wrap = on,
        BLINK => emu.cursor_style = emu.cursor_style.with_blinking(on),
        SHOW_CURSOR => emu.show_cursor = on,
        ALT_SCREEN => switch_screen(emu, on, Switch::Plain),
        ALT_SCREEN_CLEARING => switch_screen(emu, on, Switch::ClearOnLeave),
        ALT_SCREEN_SAVING => switch_screen(emu, on, Switch::SaveCursor),
        MOUSE_CLICK => mouse(emu, MouseReport::Click, on),
        MOUSE_DRAG => mouse(emu, MouseReport::Drag, on),
        MOUSE_MOTION => mouse(emu, MouseReport::Motion, on),
        FOCUS_EVENTS => emu.modes.focus_events = on,
        UTF8_MOUSE => {
            emu.modes.utf8_mouse = on;
            emu.modes.sgr_mouse &= !on;
        }
        SGR_MOUSE => {
            emu.modes.sgr_mouse = on;
            emu.modes.utf8_mouse &= !on;
        }
        ALTERNATE_SCROLL => emu.modes.alternate_scroll = on,
        URGENCY_HINTS => emu.dec.urgency_hints = on,
        BRACKETED_PASTE => emu.modes.bracketed_paste = on,
        SYNCHRONIZED => sync::set(emu, on),
        _ => {}
    }
}

/// Enters or leaves the alternate screen.
fn switch_screen(emu: &mut Emulator, on: bool, switch: Switch) {
    if on {
        alt::enter(emu, switch);
    } else {
        alt::leave(emu, switch);
    }
}

/// Setting a mouse mode replaces the one before. Resetting one that is not
/// the current mode changes nothing.
fn mouse(emu: &mut Emulator, mode: MouseReport, on: bool) {
    if on {
        emu.modes.mouse = mode;
    } else if emu.modes.mouse == mode {
        emu.modes.mouse = MouseReport::Off;
    }
}

/// DECSCUSR: sets the cursor's shape and blink, and 0 returns to the
/// terminal's own cursor. A number it does not know changes nothing.
pub(crate) fn cursor_style(emu: &mut Emulator, ps: u16) {
    if let Some(style) = CursorStyle::from_decscusr(ps) {
        emu.cursor_style = style;
    }
}

/// DECRQM for an ANSI mode: `CSI mode ; state $ y`.
pub(crate) fn report_ansi(emu: &mut Emulator, mode: u16) {
    let state = match mode {
        INSERT => emu.insert.into(),
        LINE_FEED_NEW_LINE => emu.dec.line_feed_new_line.into(),
        _ => State::Unsupported,
    };
    reply::send(emu, &format!("\x1b[{mode};{}$y", state as u8));
}

/// DECRQM for a private mode: `CSI ? mode ; state $ y`.
pub(crate) fn report_private(emu: &mut Emulator, mode: u16) {
    let state = private_state(emu, mode);
    reply::send(emu, &format!("\x1b[?{mode};{}$y", state as u8));
}

fn private_state(emu: &Emulator, mode: u16) -> State {
    let modes = &emu.modes;
    match mode {
        APP_CURSOR => modes.app_cursor.into(),
        COLUMN => emu.dec.column.into(),
        ORIGIN => emu.dec.origin.into(),
        WRAP => emu.dec.wrap.into(),
        BLINK => emu.cursor_style.is_blinking().into(),
        SHOW_CURSOR => emu.show_cursor.into(),
        ALT_SCREEN | ALT_SCREEN_CLEARING | ALT_SCREEN_SAVING => modes.alt_screen.into(),
        MOUSE_CLICK => (modes.mouse == MouseReport::Click).into(),
        MOUSE_DRAG => (modes.mouse == MouseReport::Drag).into(),
        MOUSE_MOTION => (modes.mouse == MouseReport::Motion).into(),
        FOCUS_EVENTS => modes.focus_events.into(),
        UTF8_MOUSE => emu.modes.utf8_mouse.into(),
        SGR_MOUSE => modes.sgr_mouse.into(),
        ALTERNATE_SCROLL => emu.modes.alternate_scroll.into(),
        URGENCY_HINTS => emu.dec.urgency_hints.into(),
        BRACKETED_PASTE => modes.bracketed_paste.into(),
        SYNCHRONIZED => emu.dec.synchronized.into(),
        _ => State::Unsupported,
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{CellWidth, Cursor, CursorShape, CursorStyle, MouseReport};

    use crate::Size;
    use crate::testing::{CONFIG, at, cell, rows, term, text};

    #[test]
    fn with_wrap_off_the_last_column_is_overwritten() {
        let t = term(5, 3, b"\x1b[?7labcdefgh\r\nij");
        assert_eq!(text(&t, 0), "abcdh");
        assert_eq!(text(&t, 1), "ij");
        assert_eq!(at(&t), (1, 2));
    }

    #[test]
    fn wrap_on_again_wraps_from_the_pending_state() {
        let t = term(5, 3, b"\x1b[?7labcdef\x1b[?7hg");
        assert_eq!(text(&t, 0), "abcdf");
        assert_eq!(text(&t, 1), "g");
    }

    #[test]
    fn a_wide_char_at_the_last_column_with_wrap_off_prints_nothing() {
        let t = term(5, 2, "\x1b[?7labcd中x".as_bytes());
        assert_eq!(text(&t, 0), "abcdx");
        assert_eq!(cell(&t, 0, 4).width, CellWidth::Normal);
        assert_eq!(text(&t, 1), "");
    }

    #[test]
    fn a_tab_with_wrap_off_and_a_wrap_pending_does_nothing() {
        let t = term(5, 2, b"\x1b[?7labcde\tf");
        assert_eq!(text(&t, 0), "abcdf");
        assert_eq!(text(&t, 1), "");
    }

    #[test]
    fn modes_are_a_list_and_unknown_ones_are_ignored() {
        let t = term(5, 2, b"\x1b[?7;9999labcdefg");
        assert_eq!(text(&t, 0), "abcdg");
    }

    #[test]
    fn setting_origin_mode_homes_the_cursor_to_the_region() {
        let t = term(10, 5, b"\x1b[2;4r\x1b[4;4H\x1b[?6h");
        assert_eq!(at(&t), (1, 0));
    }

    #[test]
    fn x14_resetting_origin_mode_homes_the_cursor() {
        let t = term(10, 5, b"\x1b[2;4r\x1b[?6h\x1b[3;3H\x1b[?6l");
        assert_eq!(at(&t), (0, 0));
    }

    #[test]
    fn cup_and_vpa_count_from_the_region_and_stop_at_its_edges() {
        let t = term(10, 5, b"\x1b[2;4r\x1b[?6h\x1b[2;3Hx\x1b[99;99Hy\x1b[1dz");
        assert_eq!(text(&t, 2), "  x");
        assert_eq!(text(&t, 3), "         y");
        assert_eq!(text(&t, 1), "         z");
    }

    /// X11: alacritty adds the region's top a second time to a move that
    /// starts from the cursor's own row, so in origin mode these jump to the
    /// region's bottom. flummux-term keeps them inside the region, relative
    /// to where the cursor is.
    #[test]
    fn x11_relative_moves_in_origin_mode_stay_in_the_region() {
        let t = term(10, 6, b"\x1b[3;5r\x1b[?6h\x1b[Ba\x1b[99Bb\x1b[99Ac\x1b[5Gd");
        assert_eq!(text(&t, 3), "a");
        assert_eq!(text(&t, 4), " b");
        assert_eq!(text(&t, 2), "  c d");
        let t = term(10, 6, b"\x1b[3;5r\x1b[?6h\x1b[9Ea\x1b[9Fb");
        assert_eq!(text(&t, 4), "a");
        assert_eq!(text(&t, 2), "b");
    }

    #[test]
    fn origin_mode_applies_to_a_region_set_while_it_is_on() {
        let t = term(10, 5, b"\x1b[?6h\x1b[2;4r\x1b[1;1Hx");
        assert_eq!(text(&t, 1), "x");
    }

    #[test]
    fn each_private_mode_sets_and_resets_its_flag() {
        let modes = |bytes: &str| term(10, 3, bytes.as_bytes()).modes();
        assert!(modes("\x1b[?1h").app_cursor);
        assert!(!modes("\x1b[?1h\x1b[?1l").app_cursor);
        assert!(modes("\x1b[?1004h").focus_events);
        assert!(!modes("\x1b[?1004h\x1b[?1004l").focus_events);
        assert!(modes("\x1b[?1006h").sgr_mouse);
        assert!(!modes("\x1b[?1006h\x1b[?1006l").sgr_mouse);
        assert!(modes("\x1b[?2004h").bracketed_paste);
        assert!(!modes("\x1b[?2004h\x1b[?2004l").bracketed_paste);
    }

    #[test]
    fn the_keypad_follows_escape_equals_and_escape_greater_than() {
        assert!(term(10, 3, b"\x1b=").modes().app_keypad);
        assert!(!term(10, 3, b"\x1b=\x1b>").modes().app_keypad);
    }

    #[test]
    fn the_cursor_hides_and_shows() {
        assert!(!term(10, 3, b"\x1b[?25l").cursor().visible);
        assert!(term(10, 3, b"\x1b[?25l\x1b[?25h").cursor().visible);
    }

    #[test]
    fn setting_a_mouse_mode_replaces_the_one_before() {
        let mouse = |bytes: &[u8]| term(10, 3, bytes).modes().mouse;
        assert_eq!(mouse(b"\x1b[?1000h"), MouseReport::Click);
        assert_eq!(mouse(b"\x1b[?1000h\x1b[?1002h"), MouseReport::Drag);
        assert_eq!(mouse(b"\x1b[?1002h\x1b[?1003h"), MouseReport::Motion);
        assert_eq!(mouse(b"\x1b[?1003h\x1b[?1000h"), MouseReport::Click);
        assert_eq!(mouse(b"\x1b[?1000;1003h"), MouseReport::Motion);
    }

    #[test]
    fn resetting_a_mouse_mode_that_is_not_current_changes_nothing() {
        let mouse = |bytes: &[u8]| term(10, 3, bytes).modes().mouse;
        assert_eq!(
            mouse(b"\x1b[?1003h\x1b[?1000l\x1b[?1002l"),
            MouseReport::Motion
        );
        assert_eq!(mouse(b"\x1b[?1003h\x1b[?1003l"), MouseReport::Off);
    }

    #[test]
    fn the_sgr_and_utf8_mouse_encodings_replace_one_another() {
        let sgr = |bytes: &[u8]| term(10, 3, bytes).modes().sgr_mouse;
        assert!(sgr(b"\x1b[?1006h"));
        assert!(!sgr(b"\x1b[?1006h\x1b[?1005h"));
        assert!(sgr(b"\x1b[?1005h\x1b[?1006h"));
        assert!(!sgr(b"\x1b[?1006h\x1b[?1005h\x1b[?1005l"));
        let utf8 = |bytes: &[u8]| term(10, 3, bytes).modes().utf8_mouse;
        assert!(utf8(b"\x1b[?1005h"));
        assert!(!utf8(b"\x1b[?1005h\x1b[?1006h"));
        assert!(utf8(b"\x1b[?1006h\x1b[?1005h"));
    }

    #[test]
    fn a_full_reset_returns_every_mode_to_its_default() {
        let t = term(
            10,
            3,
            b"\x1b[?1;1000;1004;1006;2004h\x1b=\x1b[?25l\x1b[?1049h\x1bc",
        );
        assert_eq!(t.modes(), crate::Modes::default());
        assert!(t.cursor().visible);
    }

    /// Feeds `bytes` to a fresh 10 by 3 terminal and returns what it wrote
    /// back.
    fn answers(bytes: &[u8]) -> String {
        crate::testing::replies(10, 3, bytes)
    }

    #[test]
    fn mode_queries_answer_set_reset_and_unsupported() {
        assert_eq!(answers(b"\x1b[?25$p"), "\x1b[?25;1$y");
        assert_eq!(answers(b"\x1b[?1$p"), "\x1b[?1;2$y");
        assert_eq!(answers(b"\x1b[?2$p"), "\x1b[?2;0$y");
        assert_eq!(answers(b"\x1b[?9999$p"), "\x1b[?9999;0$y");
        assert_eq!(answers(b"\x1b[$p"), "\x1b[0;0$y");
        assert_eq!(answers(b"\x1b[4$p"), "\x1b[4;2$y");
        assert_eq!(answers(b"\x1b[4h\x1b[4$p"), "\x1b[4;1$y");
        assert_eq!(answers(b"\x1b[20$p"), "\x1b[20;2$y");
        assert_eq!(
            answers(b"\x1b[?1007$p\x1b[?1042$p"),
            "\x1b[?1007;1$y\x1b[?1042;1$y"
        );
    }

    /// X25: alacritty runs DECCOLM but answers DECRQM 3 as unsupported.
    /// flummux-term reports whether it was last set or reset; neither changes
    /// the width.
    #[test]
    fn x25_column_mode_is_reported_as_set_or_reset() {
        assert_eq!(
            answers(b"\x1b[?3$p\x1b[?3h\x1b[?3$p\x1b[?3l\x1b[?3$p"),
            "\x1b[?3;2$y\x1b[?3;1$y\x1b[?3;2$y"
        );
        assert_eq!(answers(b"\x1b[?3h\x1bc\x1b[?3$p"), "\x1b[?3;2$y");
        assert_eq!(term(6, 4, b"\x1b[?3h").size().cols, 6);
    }

    #[test]
    fn the_cursor_style_makes_the_cursor_blink_for_odd_styles() {
        assert_eq!(
            answers(b"\x1b[1 q\x1b[?12$p\x1b[2 q\x1b[?12$p"),
            "\x1b[?12;1$y\x1b[?12;2$y"
        );
        assert_eq!(
            answers(b"\x1b[5 q\x1b[7 q\x1b[?12$p\x1b[0 q\x1b[?12$p"),
            "\x1b[?12;1$y\x1b[?12;2$y"
        );
    }

    /// The cursor's style after `bytes`.
    fn style(bytes: &[u8]) -> CursorStyle {
        term(10, 3, bytes).cursor().style
    }

    fn steady(shape: CursorShape) -> CursorStyle {
        CursorStyle::Shaped {
            shape,
            blinking: false,
        }
    }

    fn blinking(shape: CursorShape) -> CursorStyle {
        CursorStyle::Shaped {
            shape,
            blinking: true,
        }
    }

    #[test]
    fn decscusr_sets_the_cursors_shape_and_blink() {
        assert_eq!(style(b"\x1b[1 q"), blinking(CursorShape::Block));
        assert_eq!(style(b"\x1b[2 q"), steady(CursorShape::Block));
        assert_eq!(style(b"\x1b[3 q"), blinking(CursorShape::Underline));
        assert_eq!(style(b"\x1b[4 q"), steady(CursorShape::Underline));
        assert_eq!(style(b"\x1b[5 q"), blinking(CursorShape::Bar));
        assert_eq!(style(b"\x1b[6 q"), steady(CursorShape::Bar));
        assert_eq!(style(b"\x1b[6 q\x1b[ q"), CursorStyle::Default);
        assert_eq!(style(b"\x1b[6 q\x1b[7 q"), steady(CursorShape::Bar));
    }

    #[test]
    fn mode_12_changes_the_blink_alone() {
        assert_eq!(style(b"\x1b[6 q\x1b[?12h"), blinking(CursorShape::Bar));
        assert_eq!(style(b"\x1b[5 q\x1b[?12l"), steady(CursorShape::Bar));
        for (input, blinking) in [(b"\x1b[?12h", true), (b"\x1b[?12l", false)] {
            assert_eq!(style(input), CursorStyle::DefaultShape { blinking });
        }
        assert_eq!(style(b"\x1b[?12h\x1b[0 q"), CursorStyle::Default);
    }

    #[test]
    fn both_screens_share_the_cursors_style() {
        assert_eq!(
            style(b"\x1b[3 q\x1b[?1049h"),
            blinking(CursorShape::Underline)
        );
        assert_eq!(
            style(b"\x1b[?1049h\x1b[6 q\x1b[?1049l"),
            steady(CursorShape::Bar)
        );
    }

    /// X40: alacritty returns to the default shape. flummux-term keeps it, as
    /// tmux does.
    #[test]
    fn x40_a_reset_keeps_the_cursors_shape_and_ends_its_blink() {
        assert_eq!(style(b"\x1b[5 q\x1bc"), steady(CursorShape::Bar));
        assert_eq!(style(b"\x1b[?12h\x1bc"), CursorStyle::Default);
    }

    #[test]
    fn a_renewed_terminal_keeps_the_cursors_shape_alone() {
        let old = term(10, 3, b"\x1b]2;t\x07\x1b[4 qab\x1b[?25l\x1b[?2026h\x1b[5 q");
        let new = old.renewed(Size::new(8, 2), CONFIG);
        let expected = Cursor {
            row: 0,
            col: 0,
            visible: true,
            style: steady(CursorShape::Bar),
        };
        assert_eq!(new.cursor(), expected, "the live shape, not the held one");
        assert_eq!(new.size(), Size::new(8, 2));
        assert_eq!((text(&new, 0).as_str(), new.title()), ("", ""));
        assert!(!new.sync_open());
    }

    #[test]
    fn column_mode_clears_the_screen_and_the_region_and_homes_the_cursor() {
        let t = term(6, 4, b"abc\r\ndef\x1b[2;3r\x1b[2;2H\x1b[?3h");
        assert_eq!(rows(&t), ["", "", "", ""]);
        assert_eq!(at(&t), (0, 0));
        let t = term(6, 4, b"\x1b[2;3r\x1b[?3l\x1b[4;1H\n\x1b[Hx");
        assert_eq!(text(&t, 0), "x");
        assert_eq!(at(&t), (0, 1));
    }

    /// X28: alacritty resets the region for DECCOLM through DECSTBM, which
    /// ignores a one-row region, so on a one-row screen it clears the row
    /// but leaves the cursor where it was, a pending wrap included.
    /// flummux-term homes it on every screen.
    #[test]
    fn x28_column_mode_homes_the_cursor_on_a_one_row_screen() {
        for mode in [&b"\x1b[?3h"[..], b"\x1b[?3l"] {
            let t = term(10, 1, &[b"abc", mode].concat());
            assert_eq!(rows(&t), [""], "{mode:?}");
            assert_eq!(at(&t), (0, 0), "{mode:?}");
        }
        let t = term(5, 1, b"abcde\x1b[?3hx");
        assert_eq!(rows(&t), ["x"]);
        assert_eq!(at(&t), (0, 1));
        assert_eq!(t.scroll_position(), (0, 0));
        let t = term(10, 1, b"\x1b[?6habc\x1b[?3hx");
        assert_eq!(rows(&t), ["x"]);
        let t = term(10, 1, b"\x1b[?1049habc\x1b[?3lx");
        assert_eq!(rows(&t), ["x"]);
        assert_eq!(at(&t), (0, 1));
        let t = term(6, 4, b"\x1b[2;3r\x1b[?6h\x1b[3;4H\x1b[?3hx\x1b[4;1Hy");
        assert_eq!(rows(&t), ["x", "", "", "y"]);
    }
}
