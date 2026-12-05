//! What the terminal writes back to the program: status and attribute
//! reports, and the answer to the window size query.

use vte::Params;

use crate::terminal::Emulator;

/// The device status report that says the terminal is working.
const STATUS_OK: &str = "\x1b[0n";
/// Primary device attributes: a VT102 with the advanced video option.
const PRIMARY_ATTRIBUTES: &str = "\x1b[?6c";
/// Secondary device attributes: the terminal type, its firmware version and
/// the ROM cartridge number. The version is the one `alacritty_terminal`
/// 0.26.0 reports, kept so replies stay byte for byte what they were.
const SECONDARY_ATTRIBUTES: &str = "\x1b[>0;2600;1c";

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
/// counted from 1 on the screen, whatever origin mode says. Other requests
/// get no answer.
pub(crate) fn device_status(emu: &mut Emulator, request: u16) {
    match request {
        DEVICE_STATUS => send(emu, STATUS_OK),
        CURSOR_POSITION => {
            let (row, col) = (emu.cursor.row + 1, emu.cursor.col + 1);
            send(emu, &format!("\x1b[{row};{col}R"));
        }
        _ => {}
    }
}

/// DA: answers `CSI c` with the primary attributes and `CSI > c` with the
/// secondary ones, when the request's first parameter is 0 or absent. Any
/// other mark gets no answer.
pub(crate) fn device_attributes(emu: &mut Emulator, params: &Params, mark: Option<u8>) {
    let first = params.iter().next().and_then(|p| p.first()).copied();
    if first.is_some_and(|p| p != 0) {
        return;
    }
    match mark {
        None => send(emu, PRIMARY_ATTRIBUTES),
        Some(b'>') => send(emu, SECONDARY_ATTRIBUTES),
        Some(_) => {}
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

#[cfg(test)]
mod tests {
    use crate::testing::replies;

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
    fn the_cursor_report_is_on_the_screen_not_in_the_region() {
        let bytes = b"\x1b[3;5r\x1b[?6h\x1b[2;2H\x1b[6n";
        assert_eq!(replies(10, 6, bytes), "\x1b[4;2R");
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

    #[test]
    fn secondary_device_attributes_name_the_version_alacritty_reports() {
        assert_eq!(replies(10, 4, b"\x1b[>c"), "\x1b[>0;2600;1c");
        assert_eq!(replies(10, 4, b"\x1b[>0c"), "\x1b[>0;2600;1c");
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
            "\x1b[>0q",
            "\x1b[1 q",
        ];
        for query in queries {
            assert_eq!(replies(10, 4, query.as_bytes()), "", "{query:?}");
        }
    }

    #[test]
    fn a_query_split_across_feeds_is_answered_when_it_ends() {
        let mut t = crate::Terminal::new(crate::Size::new(10, 4), crate::testing::CONFIG);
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
