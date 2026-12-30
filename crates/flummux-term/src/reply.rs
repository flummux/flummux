//! What the terminal writes back to the program: status and attribute
//! reports, and the answers to the version, window size and colour queries.

use crate::cursor;
use crate::terminal::Emulator;

/// The device status report that says the terminal is working.
const STATUS_OK: &str = "\x1b[0n";
/// Primary device attributes: a VT102 with the advanced video option.
const PRIMARY_ATTRIBUTES: &str = "\x1b[?6c";
/// Secondary device attributes: the terminal type, its firmware version and
/// the ROM cartridge number, answered as tmux answers them (84 is `T`,
/// version 0) because flummux sits where tmux sits. The reply is fixed, so
/// programs that compare the version with xterm patch levels see the same
/// value in every release; alacritty answers with its crate version (X34).
const SECONDARY_ATTRIBUTES: &str = "\x1b[>84;0;0c";
/// XTVERSION's answer: flummux's name and version, in the form tmux gives its
/// own. alacritty gives none (X54).
const VERSION: &str = concat!("\x1bP>|flummux ", env!("CARGO_PKG_VERSION"), "\x1b\\");

/// The device status request that asks whether the terminal is working.
const DEVICE_STATUS: u16 = 5;
/// The device status request that asks for the cursor position.
const CURSOR_POSITION: u16 = 6;
/// The window operation that asks for the size in characters.
const TEXT_AREA_CHARS: u16 = 18;

/// Queues `text` to be written back to the program.
pub(crate) fn send(emu: &mut Emulator, text: &str) {
    emu.replies.extend_from_slice(text.as_bytes());
}

/// DSR: answers 5 with the all-clear and 6 with the cursor's row and column
/// counted from 1. In origin mode the row counts from the region's top
/// margin, as the VT100 and xterm count it, where alacritty counts from the
/// screen (X32); a cursor above the region, which only DECRC or leaving
/// 1049 can leave there, reports row 1. With no left and right margins the
/// column counts from the screen's edge. Other requests get no answer.
pub(crate) fn device_status(emu: &mut Emulator, request: u16) {
    match request {
        DEVICE_STATUS => send(emu, STATUS_OK),
        CURSOR_POSITION => {
            let row = emu.cursor.row.saturating_sub(cursor::origin_row(emu)) + 1;
            let col = emu.cursor.col + 1;
            send(emu, &format!("\x1b[{row};{col}R"));
        }
        _ => {}
    }
}

/// DA: answers `CSI c` with the primary attributes and `CSI > c` with the
/// secondary ones, when the request's first parameter is 0 or absent. Any
/// other mark gets no answer.
pub(crate) fn device_attributes(emu: &mut Emulator, request: u16, mark: Option<u8>) {
    if request != 0 {
        return;
    }
    match mark {
        None => send(emu, PRIMARY_ATTRIBUTES),
        Some(b'>') => send(emu, SECONDARY_ATTRIBUTES),
        Some(_) => {}
    }
}

/// XTVERSION: answers `CSI > q` with the name and version, when the request
/// is 0 or absent. Other requests get no answer.
pub(crate) fn version(emu: &mut Emulator, request: u16) {
    if request == 0 {
        send(emu, VERSION);
    }
}

/// ESC Z: the same as `CSI c`.
pub(crate) fn identify(emu: &mut Emulator) {
    send(emu, PRIMARY_ATTRIBUTES);
}

/// XTWINOPS: answers the size in characters. Every other window operation,
/// the size in pixels and the title stack included, is ignored.
pub(crate) fn window_operation(emu: &mut Emulator, operation: u16) {
    if operation == TEXT_AREA_CHARS {
        let size = emu.size();
        send(emu, &format!("\x1b[8;{};{}t", size.rows, size.cols));
    }
}

/// OSC 10 and 11: answers a query, `?` alone, with the host terminal's
/// foreground or background, each byte written twice, as tmux does. The answer
/// ends as the query did: in BEL if `bell`, in `ESC \` otherwise. A colour not
/// known gets no answer, and setting one is ignored.
pub(crate) fn host_color(emu: &mut Emulator, params: &[&[u8]], bell: bool) {
    let (code, color) = match params {
        [b"10", b"?"] => (10, emu.host_colors.fg),
        [b"11", b"?"] => (11, emu.host_colors.bg),
        _ => return,
    };
    if let Some([r, g, b]) = color {
        let end = if bell { "\x07" } else { "\x1b\\" };
        let answer = format!("\x1b]{code};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}");
        send(emu, &answer);
    }
}

#[cfg(test)]
mod tests {
    use flummux_types::HostColors;

    use crate::testing::{CONFIG, at, replies, term};
    use crate::{Size, Terminal};

    const COLORS: HostColors = HostColors {
        fg: Some([0x12, 0x56, 0x9a]),
        bg: Some([0, 0xff, 0x0a]),
    };

    /// What a terminal told `colors` writes back when fed `bytes`.
    fn told(colors: HostColors, bytes: &[u8]) -> String {
        let mut t = Terminal::new(Size::new(10, 4), CONFIG);
        t.set_host_colors(colors);
        String::from_utf8(t.feed(bytes)).unwrap()
    }

    #[test]
    fn device_status_answers_5_with_the_all_clear() {
        assert_eq!(replies(10, 4, b"\x1b[5n"), "\x1b[0n");
    }

    #[test]
    fn device_status_6_reports_the_cursor_from_one() {
        assert_eq!(replies(10, 4, b"\x1b[6n"), "\x1b[1;1R");
        assert_eq!(replies(10, 4, b"\x1b[3;4H\x1b[6n"), "\x1b[3;4R");
    }

    #[test]
    fn the_cursor_report_without_origin_mode_counts_from_the_screen() {
        assert_eq!(replies(10, 6, b"\x1b[3;5r\x1b[4;2H\x1b[6n"), "\x1b[4;2R");
    }

    /// X32: alacritty reports the row counted from the top of the screen
    /// whatever origin mode says. flummux-term counts it, in origin mode,
    /// from the region's top margin, as the VT100 and xterm count it. There
    /// are no left and right margins, so the column counts from the screen's
    /// edge, a pending wrap's included.
    #[test]
    fn x32_the_cursor_report_in_origin_mode_counts_from_the_region() {
        assert_eq!(
            replies(10, 6, b"\x1b[3;5r\x1b[?6h\x1b[2;2H\x1b[6n"),
            "\x1b[2;2R"
        );
        assert_eq!(
            replies(10, 6, b"\x1b[3;5r\x1b[?6h\x1b[3;1Habcdefghij\x1b[6n"),
            "\x1b[3;10R"
        );
    }

    /// X32: alacritty reports the row counted from the top of the screen
    /// whatever origin mode says. flummux-term reports 1;1 after homing in
    /// origin mode, by setting it, by CUP or by DECSTBM.
    #[test]
    fn x32_home_in_origin_mode_reports_one_one() {
        for bytes in [
            &b"\x1b[3;5r\x1b[?6h\x1b[6n"[..],
            b"\x1b[3;5r\x1b[?6h\x1b[2;2H\x1b[H\x1b[6n",
            b"\x1b[?6h\x1b[3;5r\x1b[6n",
        ] {
            assert_eq!(replies(10, 6, bytes), "\x1b[1;1R", "{bytes:?}");
        }
    }

    /// X32: alacritty reports the row counted from the top of the screen
    /// whatever origin mode says. DECRC can restore origin mode with the
    /// cursor outside a region set since, as can leaving 1049. flummux-term
    /// reports the row as 1 above the region, and below it lets the count run
    /// on past the region's bottom, as xterm's does. The report moves
    /// nothing.
    #[test]
    fn x32_a_cursor_outside_the_region_in_origin_mode() {
        let above = b"\x1b[?6h\x1b[2;2H\x1b7\x1b[4;6r\x1b8\x1b[6n";
        assert_eq!(replies(10, 6, above), "\x1b[1;2R");
        assert_eq!(at(&term(10, 6, above)), (1, 1));
        let restored = b"\x1b[?6h\x1b[2;2H\x1b[?1049h\x1b[4;6r\x1b[?1049l\x1b[6n";
        assert_eq!(replies(10, 6, restored), "\x1b[1;2R");
        assert_eq!(at(&term(10, 6, restored)), (1, 1));
        let below = b"\x1b[?6h\x1b[6;3H\x1b7\x1b[2;3r\x1b8\x1b[6n";
        assert_eq!(replies(10, 6, below), "\x1b[5;3R");
        assert_eq!(at(&term(10, 6, below)), (5, 2));
    }

    /// X32: alacritty reports the row counted from the top of the screen
    /// whatever origin mode says. flummux-term's report follows the origin
    /// mode DECRC restores, either way.
    #[test]
    fn x32_the_report_follows_the_origin_mode_decrc_restores() {
        assert_eq!(
            replies(
                10,
                6,
                b"\x1b[3;5r\x1b[?6h\x1b[2;2H\x1b7\x1b[?6l\x1b[6n\x1b8\x1b[6n"
            ),
            "\x1b[1;1R\x1b[2;2R"
        );
        assert_eq!(
            replies(10, 6, b"\x1b[3;5r\x1b[4;2H\x1b7\x1b[?6h\x1b8\x1b[6n"),
            "\x1b[4;2R"
        );
    }

    /// X32: alacritty reports the row counted from the top of the screen
    /// whatever origin mode says. flummux-term's alternate screen shares the
    /// region and origin mode, and its report counts from the region too.
    #[test]
    fn x32_the_cursor_report_on_the_alternate_screen_counts_from_the_region() {
        assert_eq!(
            replies(10, 6, b"\x1b[?1049h\x1b[3;5r\x1b[?6h\x1b[2;2H\x1b[6n"),
            "\x1b[2;2R"
        );
        assert_eq!(
            replies(10, 6, b"\x1b[3;5r\x1b[?6h\x1b[?1049h\x1b[2;2H\x1b[6n"),
            "\x1b[2;2R"
        );
    }

    #[test]
    fn the_cursor_report_with_a_wrap_pending_names_the_last_column() {
        assert_eq!(replies(5, 3, b"abcde\x1b[6n"), "\x1b[1;5R");
    }

    #[test]
    fn other_device_status_requests_get_no_answer() {
        for request in ["\x1b[n", "\x1b[0n", "\x1b[7n", "\x1b[?6n", "\x1b[>5n"] {
            assert_eq!(replies(10, 4, request.as_bytes()), "", "{request:?}");
        }
    }

    #[test]
    fn primary_device_attributes() {
        for request in ["\x1b[c", "\x1b[0c", "\x1bZ"] {
            assert_eq!(
                replies(10, 4, request.as_bytes()),
                "\x1b[?6c",
                "{request:?}"
            );
        }
    }

    /// X34: alacritty answers with its own crate version packed into Pv
    /// (`0;2600;1`); flummux-term answers tmux's fixed `84;0;0` (84 is `T`),
    /// not derived from any version, because flummux sits where tmux sits
    /// so programs that tell terminals apart by this reply treat flummux as
    /// tmux.
    #[test]
    fn x34_secondary_device_attributes_answer_as_tmux_does() {
        for request in ["\x1b[>c", "\x1b[>0c", "\x1b[>00c"] {
            assert_eq!(
                replies(10, 4, request.as_bytes()),
                "\x1b[>84;0;0c",
                "{request:?}"
            );
        }
        assert_eq!(
            replies(10, 4, b"\x1b[5n\x1b[>c\x1b[c"),
            "\x1b[0n\x1b[>84;0;0c\x1b[?6c"
        );
        let mut t = Terminal::new(Size::new(10, 4), CONFIG);
        assert_eq!(t.feed(b"\x1b[>"), b"");
        assert_eq!(t.feed(b"c"), b"\x1b[>84;0;0c");
    }

    /// X54: alacritty leaves XTVERSION unanswered.
    #[test]
    fn x54_the_version_query_gives_the_name_and_version() {
        let answer = concat!("\x1bP>|flummux ", env!("CARGO_PKG_VERSION"), "\x1b\\");
        assert_eq!(replies(10, 4, b"\x1b[>q"), answer);
        assert_eq!(replies(10, 4, b"\x1b[>0q"), answer);
        assert_eq!(replies(10, 4, b"\x1b[>1q\x1b[>2q\x1b[2 q"), "");
    }

    #[test]
    fn device_attributes_with_another_argument_or_mark_get_no_answer() {
        for request in ["\x1b[1c", "\x1b[>1c", "\x1b[?c", "\x1b[=c", "\x1b[ c"] {
            assert_eq!(replies(10, 4, request.as_bytes()), "", "{request:?}");
        }
    }

    #[test]
    fn the_size_in_characters_is_rows_then_columns() {
        assert_eq!(replies(13, 7, b"\x1b[18t"), "\x1b[8;7;13t");
    }

    #[test]
    fn the_pixel_size_and_the_title_stack_get_no_answer() {
        for request in ["\x1b[14t", "\x1b[22t", "\x1b[23t", "\x1b[t", "\x1b[19t"] {
            assert_eq!(replies(10, 4, request.as_bytes()), "", "{request:?}");
        }
    }

    #[test]
    fn strings_and_key_protocol_queries_get_no_answer() {
        let queries = [
            "\x1b]0;?\x07",
            "\x1b]4;1;?\x07",
            "\x1b]10;?\x1b\\",
            "\x1b]11;?\x07",
            "\x1b]52;c;?\x07",
            "\x1bP$qm\x1b\\",
            "\x1b[?u",
            "\x1b[>1u",
            "\x1b[1 q",
        ];
        for query in queries {
            assert_eq!(replies(10, 4, query.as_bytes()), "", "{query:?}");
        }
    }

    #[test]
    fn a_colour_query_gets_the_hosts_colour_and_its_own_terminator() {
        for (query, answer) in [
            ("\x1b]10;?\x1b\\", "\x1b]10;rgb:1212/5656/9a9a\x1b\\"),
            ("\x1b]10;?\x07", "\x1b]10;rgb:1212/5656/9a9a\x07"),
            ("\x1b]11;?\x1b\\", "\x1b]11;rgb:0000/ffff/0a0a\x1b\\"),
            (
                "\x1b[5n\x1b]11;?\x07\x1b[6n",
                "\x1b[0n\x1b]11;rgb:0000/ffff/0a0a\x07\x1b[1;1R",
            ),
        ] {
            assert_eq!(told(COLORS, query.as_bytes()), answer, "{query:?}");
        }
    }

    #[test]
    fn other_colour_strings_get_no_answer() {
        for bytes in [
            "\x1b]10;?;?\x07",
            "\x1b]11;?;?\x07",
            "\x1b]10\x07",
            "\x1b]12;?\x07",
            "\x1b]4;1;?\x07",
            "\x1b]10;rgb:00/00/00\x07",
            "\x1b]11;#ffffff\x07",
            "\x1b]110\x07",
        ] {
            assert_eq!(told(COLORS, bytes.as_bytes()), "", "{bytes:?}");
        }
        let set_then_asked = b"\x1b]10;#000000\x07\x1b]10;?\x07";
        assert_eq!(
            told(COLORS, set_then_asked),
            "\x1b]10;rgb:1212/5656/9a9a\x07"
        );
    }

    #[test]
    fn a_colour_not_known_is_not_answered() {
        let only_bg = HostColors { fg: None, ..COLORS };
        assert_eq!(
            told(only_bg, b"\x1b]10;?\x07\x1b]11;?\x07"),
            "\x1b]11;rgb:0000/ffff/0a0a\x07"
        );
    }

    #[test]
    fn a_reset_keeps_the_hosts_colours() {
        assert_eq!(
            told(COLORS, b"\x1bc\x1b]10;?\x07"),
            "\x1b]10;rgb:1212/5656/9a9a\x07"
        );
    }

    #[test]
    fn a_query_split_across_feeds_is_answered_when_it_ends() {
        let mut t = Terminal::new(Size::new(10, 4), CONFIG);
        assert_eq!(t.feed(b"\x1b["), b"");
        assert_eq!(t.feed(b"6"), b"");
        assert_eq!(t.feed(b"n\x1b[5"), b"\x1b[1;1R");
        assert_eq!(t.feed(b"n"), b"\x1b[0n");
    }

    #[test]
    fn replies_come_in_the_order_asked() {
        assert_eq!(
            replies(10, 4, b"\x1b[5n\x1b[6n\x1b[c"),
            "\x1b[0n\x1b[1;1R\x1b[?6c"
        );
    }
}
