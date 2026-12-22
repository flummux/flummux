use super::*;
use flummux_protocol::{Attrs, CellWidth, Color, CursorShape, CursorStyle};

fn screen(cols: u16, rows: u16, input: &[u8]) -> (Box<dyn Screen>, Vec<u8>) {
    let mut s = new_screen(Size::new(cols, rows), 2000);
    let reply = s.feed(input);
    (s, reply)
}

fn cell(s: &Snapshot, row: u16, col: u16) -> &Cell {
    &s.cells[usize::from(row) * usize::from(s.size.cols) + usize::from(col)]
}

fn text_row(s: &Snapshot, row: u16) -> String {
    (0..s.size.cols)
        .map(|c| cell(s, row, c).ch)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// A 10 by 3 screen with room for history.
fn small_screen() -> Box<dyn Screen> {
    new_screen(Size::new(10, 3), 2000)
}

/// An `e` carrying far more combining marks than one cell may keep.
fn overmarked_cell() -> Vec<u8> {
    let mut input = b"e".to_vec();
    for _ in 0..(MAX_ZEROWIDTH * 100) {
        input.extend_from_slice("\u{301}".as_bytes());
    }
    input
}

#[test]
fn emulator_keeps_a_bounded_number_of_combining_marks() {
    // The frame copy is capped separately; this checks what the emulator
    // itself retains, which is what daemon memory depends on.
    let mut s = small_screen();
    s.feed(&overmarked_cell());
    assert_eq!(cell(&s.snapshot(), 0, 0).zerowidth.len(), MAX_ZEROWIDTH);
}

#[test]
fn scrolled_off_cells_keep_a_bounded_number_of_combining_marks() {
    let mut s = small_screen();
    let mut input = overmarked_cell();
    // Scroll the marked cell off the top within the same read.
    input.extend_from_slice(b"\r\n\r\n\r\n\r\n");
    s.feed(&input);
    assert!(s.scroll_position().1 > 0);
    assert!(most_marks(&mut *s) <= MAX_ZEROWIDTH);
}

/// `count` lines `l0`, `l1`, …, each ended by a newline except the last.
fn numbered_lines(count: usize) -> Vec<u8> {
    (0..count)
        .map(|n| format!("l{n}"))
        .collect::<Vec<_>>()
        .join("\r\n")
        .into_bytes()
}

/// A screen of `rows` rows keeping `history` lines, fed `count` numbered
/// lines.
fn scrolled_screen(rows: u16, history: usize, count: usize) -> Box<dyn Screen> {
    let mut s = new_screen(Size::new(10, rows), history);
    s.feed(&numbered_lines(count));
    s
}

/// The most combining marks on any cell of the grid, history included. The
/// view is left where it was.
fn most_marks(s: &mut dyn Screen) -> usize {
    let (offset, _) = s.scroll_position();
    let rows = i32::from(s.size().rows);
    s.scroll(i32::MAX);
    let mut most = 0;
    loop {
        let top = s.scroll_position().0;
        let snap = s.snapshot();
        most = most.max(
            snap.cells
                .iter()
                .map(|c| c.zerowidth.len())
                .max()
                .unwrap_or(0),
        );
        if top == 0 {
            break;
        }
        s.scroll(-rows);
    }
    s.reset_scroll();
    s.scroll(i32::try_from(offset).expect("offset fits i32"));
    most
}

#[test]
fn history_keeps_scrolled_lines_up_to_limit() {
    let mut s = scrolled_screen(3, 5, 20);
    assert_eq!(s.scroll_position(), (0, 5));
    s.scroll(100);
    assert_eq!(
        s.scroll_position(),
        (5, 5),
        "the view stops at the oldest line"
    );
    assert_eq!(text_row(&s.snapshot(), 0), "l12");
}

#[test]
fn a_screen_without_history_never_scrolls() {
    let mut s = scrolled_screen(3, 0, 20);
    s.scroll(5);
    assert_eq!(s.scroll_position(), (0, 0));
    assert_eq!(text_row(&s.snapshot(), 0), "l17");
}

#[test]
fn history_rows_respect_zerowidth_cap() {
    let mut s = small_screen();
    let mut input = b"e".to_vec();
    while input.len() < 60 * 1024 {
        input.extend_from_slice("\u{301}".as_bytes());
    }
    input.resize(64 * 1024, b'\n');
    s.feed(&input);
    assert!(s.scroll_position().1 > 0, "the marked row scrolled off");
    let marks = most_marks(&mut *s);
    assert!(marks <= MAX_ZEROWIDTH, "{marks} marks");
}

#[test]
fn a_long_ascii_read_scrolls_into_history_whole() {
    let mut s = small_screen();
    s.feed(&numbered_lines(1000));
    assert_eq!(s.scroll_position().1, 997);
    assert_eq!(text_row(&s.snapshot(), 2), "l999");
}

#[test]
fn scrolling_by_the_extreme_counts_stays_within_history() {
    let mut s = scrolled_screen(3, 100, 20);
    s.scroll(1);
    s.scroll(i32::MAX);
    assert_eq!(s.scroll_position(), (17, 17));
    s.scroll(i32::MIN);
    assert_eq!(s.scroll_position(), (0, 17));
    s.scroll(5);
    s.scroll(i32::MIN);
    assert_eq!(s.scroll_position(), (0, 17));
}

#[test]
fn scroll_and_snapshot_show_history() {
    let mut s = scrolled_screen(3, 100, 20);
    assert_eq!(text_row(&s.snapshot(), 0), "l17");
    s.scroll(2);
    let snap = s.snapshot();
    assert_eq!(s.scroll_position(), (2, 17));
    assert_eq!(
        [0, 1, 2].map(|row| text_row(&snap, row)),
        ["l15", "l16", "l17"]
    );
    assert!(
        !snap.cursor.visible,
        "the cursor belongs to the live screen"
    );
    s.scroll(-1);
    assert_eq!(text_row(&s.snapshot(), 0), "l16");
    s.scroll(-10);
    assert_eq!(s.scroll_position().0, 0);
    s.scroll(4);
    s.reset_scroll();
    assert_eq!(s.scroll_position(), (0, 17));
    assert_eq!(text_row(&s.snapshot(), 0), "l17");
}

#[test]
fn scrolled_view_stays_on_its_line_while_output_arrives() {
    let mut s = small_screen();
    s.feed(&numbered_lines(20));
    s.scroll(2);
    let before = s.snapshot();
    let (offset, history) = s.scroll_position();
    let mut flood = overmarked_cell();
    flood.extend_from_slice(b"\r\n\r\n\r\n\r\n");
    flood.extend_from_slice(&numbered_lines(30));
    s.feed(&flood);
    let after = s.snapshot();
    assert_eq!(
        after.cells, before.cells,
        "the view is still on the same lines"
    );
    let (now_offset, now_history) = s.scroll_position();
    assert!(now_history > history);
    assert_eq!(now_offset - offset, now_history - history);
    assert!(most_marks(&mut *s) <= MAX_ZEROWIDTH);
}

#[test]
fn plain_text_lands_in_grid() {
    let (s, _) = screen(10, 3, b"hello");
    let snap = s.snapshot();
    assert_eq!(text_row(&snap, 0), "hello");
    assert_eq!(
        snap.cursor,
        Cursor {
            row: 0,
            col: 5,
            visible: true,
            style: CursorStyle::default(),
        }
    );
}

#[test]
fn a_snapshot_carries_the_cursors_style() {
    let (s, _) = screen(10, 3, b"\x1b[5 q");
    let blinking_bar = CursorStyle::Shaped {
        shape: CursorShape::Bar,
        blinking: true,
    };
    assert_eq!(s.snapshot().cursor.style, blinking_bar);
    assert_eq!(s.cursor(), s.snapshot().cursor);
}

/// Feeds `input` to a `cols`x3 screen and checks the first rows' text.
fn assert_rows(cols: u16, input: &[u8], expected: &[&str]) {
    let snap = screen(cols, 3, input).0.snapshot();
    for (row, text) in (0..).zip(expected) {
        assert_eq!(text_row(&snap, row), *text, "row {row}");
    }
}

#[test]
fn newline_moves_down() {
    assert_rows(10, b"a\r\nb", &["a", "b"]);
}

#[test]
fn sgr_sets_colour_and_bold() {
    let snap = screen(10, 3, b"\x1b[1;31mX").0.snapshot();
    let c = cell(&snap, 0, 0);
    assert_eq!(c.fg, Color::Indexed(1));
    assert!(c.attrs.contains(Attrs::BOLD));
}

#[test]
fn truecolor_is_rgb() {
    let snap = screen(10, 3, b"\x1b[38;2;1;2;3mX").0.snapshot();
    assert_eq!(cell(&snap, 0, 0).fg, Color::Rgb(1, 2, 3));
}

#[test]
fn wide_char_has_spacer() {
    let snap = screen(10, 3, "界".as_bytes()).0.snapshot();
    assert_eq!(cell(&snap, 0, 0).width, CellWidth::Wide);
    assert_eq!(cell(&snap, 0, 1).width, CellWidth::WideSpacer);
}

#[test]
fn combining_char_is_zerowidth() {
    let snap = screen(10, 3, "e\u{301}".as_bytes()).0.snapshot();
    let c = cell(&snap, 0, 0);
    assert_eq!(c.ch, 'e');
    assert_eq!(c.zerowidth.as_slice(), ['\u{301}']);
}

#[test]
fn cursor_position_report_is_returned() {
    let (_, reply) = screen(10, 3, b"ab\x1b[6n");
    assert_eq!(reply, b"\x1b[1;3R");
}

#[test]
fn modes_are_reported() {
    let (mut s, _) = screen(10, 3, b"\x1b[?1h\x1b=\x1b[?2004h");
    let on = TermModes {
        app_cursor: true,
        app_keypad: true,
        bracketed_paste: true,
    };
    assert_eq!(s.snapshot().modes, on);
    s.feed(b"\x1b[?25l");
    assert!(!s.snapshot().cursor.visible);
}

#[test]
fn pane_modes_report_mouse_focus_and_alt_screen() {
    let (mut s, _) = screen(10, 3, b"");
    assert_eq!(s.pane_modes(), PaneModes::default());
    assert!(s.pane_modes().alternate_scroll);
    s.feed(b"\x1b[?1007l");
    assert!(!s.pane_modes().alternate_scroll);
    s.feed(b"\x1bc");
    assert!(s.pane_modes().alternate_scroll);
    s.feed(b"\x1b[?1000h\x1b[?1006h\x1b[?1004h\x1b[?1049h");
    let modes = s.pane_modes();
    assert_eq!(modes.mouse, MouseReport::Click);
    assert_eq!(modes.mouse_encoding, MouseEncoding::Sgr);
    assert!(modes.focus_events && modes.alt_screen);
    s.feed(b"\x1b[?1002h");
    assert_eq!(s.pane_modes().mouse, MouseReport::Drag);
    s.feed(b"\x1b[?1003h");
    assert_eq!(s.pane_modes().mouse, MouseReport::Motion);
}

#[test]
fn resize_changes_size_and_cells_len() {
    let (mut s, _) = screen(10, 3, b"");
    s.resize(Size::new(20, 5));
    let snap = s.snapshot();
    assert_eq!(s.size(), Size::new(20, 5));
    assert_eq!(snap.size, Size::new(20, 5));
    assert_eq!(snap.cells.len(), 100);
}

/// Protocol invariant: every `Wide` cell is followed, in its row, by a
/// `WideSpacer`.
fn assert_wide_cells_have_spacers(s: &Snapshot) {
    for row in 0..s.size.rows {
        for col in 0..s.size.cols {
            if cell(s, row, col).width == CellWidth::Wide {
                assert!(col + 1 < s.size.cols, "Wide in last column, row {row}");
                assert_eq!(cell(s, row, col + 1).width, CellWidth::WideSpacer);
            }
            if cell(s, row, col).width == CellWidth::WideSpacer {
                assert!(col > 0 && cell(s, row, col - 1).width == CellWidth::Wide);
            }
        }
    }
}

#[test]
fn wrapped_wide_char_leaves_no_orphan_spacer() {
    let snap = screen(2, 2, "a界".as_bytes()).0.snapshot();
    assert_wide_cells_have_spacers(&snap);
}

#[test]
fn wide_char_in_one_column_screen_is_shown_as_a_question_mark() {
    let snap = screen(1, 2, "界".as_bytes()).0.snapshot();
    assert_eq!(snap.cells.len(), snap.size.area());
    assert_wide_cells_have_spacers(&snap);
    assert_eq!(text_row(&snap, 0), "?");
}

#[test]
fn text_wraps_in_a_one_column_screen() {
    assert_rows(1, b"ab", &["a", "b"]);
}

#[test]
fn erasing_the_spacer_leaves_no_orphan_wide_cell() {
    let snap = screen(10, 2, "界\x1b[1;2H\x1b[X".as_bytes()).0.snapshot();
    assert_wide_cells_have_spacers(&snap);
    assert_eq!(cell(&snap, 0, 0).ch, ' ');
}

#[test]
fn erasing_the_wide_half_leaves_no_orphan_spacer() {
    let snap = screen(10, 2, "界\x1b[1;1H\x1b[X".as_bytes()).0.snapshot();
    assert_wide_cells_have_spacers(&snap);
    assert_eq!(cell(&snap, 0, 1).width, CellWidth::Normal);
}

fn first(input: &[u8]) -> Cell {
    cell(&screen(10, 3, input).0.snapshot(), 0, 0).clone()
}

#[test]
fn named_and_indexed_colours_convert() {
    assert_eq!(first(b"\x1b[91mX").fg, Color::Indexed(9));
    assert_eq!(first(b"\x1b[38;5;200mX").fg, Color::Indexed(200));
    assert_eq!(first(b"\x1b[44mX").bg, Color::Indexed(4));
}

#[test]
fn default_colours_stay_default_and_reset() {
    let c = first(b"X");
    assert_eq!((c.fg, c.bg), (Color::Default, Color::Default));
    let c = first(b"\x1b[1;31;44m\x1b[0mX");
    assert_eq!(
        (c.fg, c.bg, c.attrs),
        (Color::Default, Color::Default, Attrs::EMPTY)
    );
}

#[test]
fn each_sgr_attribute_sets_its_own_flag() {
    for (sgr, attr) in [
        ("1", Attrs::BOLD),
        ("2", Attrs::DIM),
        ("3", Attrs::ITALIC),
        ("4", Attrs::UNDERLINE),
        ("7", Attrs::REVERSE),
        ("8", Attrs::HIDDEN),
        ("9", Attrs::STRIKE),
    ] {
        let c = first(format!("\x1b[{sgr}mX").as_bytes());
        assert_eq!(c.attrs, attr, "SGR {sgr}");
    }
}

#[test]
fn hostile_input_never_panics() {
    let mut corpus: Vec<Vec<u8>> = vec![
        b"\x1b[999999999;999999999H".to_vec(),
        b"\x1b[999999999A\x1b[999999999B\x1b[999999999C\x1b[999999999D".to_vec(),
        b"\x1b[999999999L\x1b[999999999M\x1b[999999999@\x1b[999999999P".to_vec(),
        b"\x1b[999999999S\x1b[999999999T\x1b[999999999X".to_vec(),
        b"\x1b[999999999;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1r".to_vec(),
        vec![0xff, 0xfe, 0xc0, 0x80, 0xe2, 0x82, b'a', 0xf0, 0x9f],
        b"\x1b]0;unterminated title".to_vec(),
        b"\x1bP1$rno terminator".to_vec(),
        "界界界a".as_bytes().to_vec(),
        b"\x1b[".to_vec(),
        b"\x1b[38;2;1".to_vec(),
        b"\x1b[?1049h\x1b[?1049l\x1b[?1049h".to_vec(),
        b"\x1b[6n\x1b[c\x1b[>c\x1b[5n".to_vec(),
    ];
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    for _ in 0..64 {
        let chunk = (0..256)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                state.to_be_bytes()[0]
            })
            .collect();
        corpus.push(chunk);
    }
    let sizes = [
        Size::new(1, 1),
        Size::new(2, 1),
        Size::new(1, 5),
        Size::new(40, 10),
        Size::new(3, 3),
    ];
    let mut s = new_screen(Size::new(10, 3), 2000);
    for (i, input) in corpus.iter().enumerate() {
        s.resize(sizes[i % sizes.len()]);
        s.feed(input);
        let snap = s.snapshot();
        assert_eq!(snap.cells.len(), snap.size.area());
        assert!(snap.cursor.row < snap.size.rows && snap.cursor.col < snap.size.cols);
        assert_wide_cells_have_spacers(&snap);
    }
}

/// What a program sends to repeat the character before the cursor `count`
/// times.
fn repeat(count: u32) -> Vec<u8> {
    format!("\x1b[{count}b").into_bytes()
}

#[test]
fn repeating_a_mark_cannot_overfill_history() {
    assert_bounded_after(&repeat(65535).repeat(60));
}

#[test]
fn a_repeat_split_across_reads_is_still_capped() {
    let mut s = small_screen();
    s.feed("e\u{301}\x1b[655".as_bytes());
    s.feed(b"35b");
    let marks = most_marks(&mut *s);
    assert!(marks <= MAX_ZEROWIDTH, "{marks}");
    s.feed(b"\x1b[65535b\x1b");
    s.feed(b"[65535b\n\n\n\n");
    let marks = most_marks(&mut *s);
    assert!(marks <= MAX_ZEROWIDTH, "{marks}");
}

#[test]
fn an_ascii_flood_of_repeats_is_bounded_on_the_visible_grid() {
    let mut s = small_screen();
    s.feed("e\u{301}".as_bytes());
    let mut flood = Vec::new();
    while flood.len() < 2 * 1024 {
        flood.extend_from_slice(&repeat(65535));
    }
    assert!(flood.is_ascii());
    s.feed(&flood);
    let marks = most_marks(&mut *s);
    assert!(marks <= MAX_ZEROWIDTH, "{marks}");
}

#[test]
fn a_region_with_a_top_margin_does_not_move_a_scrolled_view() {
    let mut s = new_screen(Size::new(10, 5), 2000);
    s.feed(&numbered_lines(20));
    s.scroll(2);
    let history = s.scroll_position().1;
    let mut input = b"\x1b[2;4r\x1b[4;1H".to_vec();
    input.extend_from_slice(&b"\n".repeat(25));
    s.feed(&input);
    assert_eq!(s.scroll_position(), (2, history), "no history was made");
}

#[test]
fn a_full_history_keeps_the_view_on_its_line_then_pins_to_the_oldest() {
    let mut s = new_screen(Size::new(10, 3), 5);
    s.feed(&numbered_lines(20));
    s.scroll(2);
    assert_eq!(text_row(&s.snapshot(), 0), "l15");
    s.feed(b"\r\nl20");
    assert_eq!(text_row(&s.snapshot(), 0), "l15");
    assert_eq!(s.scroll_position(), (3, 5));
    s.feed(b"\r\nl21\r\nl22\r\nl23\r\nl24");
    assert_eq!(s.scroll_position(), (5, 5));
    assert_eq!(text_row(&s.snapshot(), 0), "l17");
}

/// Feeds `payload` after a cell with a mark, in one read with line feeds that
/// push the row into history, and checks no cell anywhere holds more than the
/// limit.
fn assert_bounded_after(payload: &[u8]) {
    let mut s = new_screen(Size::new(10, 3), 2000);
    s.feed("e\u{301}".as_bytes());
    let mut read = payload.to_vec();
    read.extend_from_slice(b"\n\n\n\n");
    s.feed(&read);
    assert!(s.scroll_position().1 > 0);
    let marks = most_marks(&mut *s);
    assert!(marks <= MAX_ZEROWIDTH, "{marks}");
}

#[test]
fn a_repeat_the_byte_scanner_could_not_see_is_still_bounded() {
    for payload in [
        &b"\x1b\r[65535b"[..],
        b"\x1b\x7f[65535b",
        b"\x1b[65535\x7fb",
        b"\x1b[65535\x80b",
    ] {
        assert_bounded_after(payload);
    }
}

#[test]
fn a_repeat_inside_a_synchronized_update_is_bounded() {
    let mut payload = b"\x1b[?2026h\x1b[65535b".to_vec();
    payload.extend_from_slice(b"\x1b[?2026l");
    assert_bounded_after(&payload);
}

#[test]
fn marks_inside_a_synchronized_update_are_bounded() {
    let mut payload = b"\x1b[?2026h".to_vec();
    payload.extend_from_slice("\u{301}".repeat(20_000).as_bytes());
    payload.extend_from_slice(b"\x1b[?2026l");
    assert_bounded_after(&payload);
}

#[test]
fn history_that_fills_mid_read_pins_the_view_to_the_oldest_line() {
    let mut s = new_screen(Size::new(10, 3), 20);
    s.feed(&numbered_lines(10));
    s.scroll(2);
    let mut input = b"\r\n".to_vec();
    input.extend_from_slice(&numbered_lines(30));
    s.feed(&input);
    assert_eq!(s.scroll_position(), (20, 20));
}

/// A cell full of marks, then `rest`, on a screen 10 columns wide.
fn full_of_marks_then(prefix: &str, rest: &str) -> Box<dyn Screen> {
    let mut s = new_screen(Size::new(10, 3), 2000);
    s.feed(prefix.as_bytes());
    s.feed("\u{301}".repeat(MAX_ZEROWIDTH).as_bytes());
    s.feed(rest.as_bytes());
    s
}

#[test]
fn a_character_after_a_cursor_move_is_not_skipped_for_the_old_cell() {
    let s = full_of_marks_then("e", "\x1b[?7l\x1b[1;10Hxx\x1b[1;2Hx");
    assert_eq!(text_row(&s.snapshot(), 0), "ex       x");
}

#[test]
fn a_character_after_a_mode_change_is_not_skipped_for_the_old_cell() {
    let s = full_of_marks_then("\x1b[?7l\x1b[1;10He", "中\x1b[?7h中");
    assert_eq!(text_row(&s.snapshot(), 1), "中");
}

#[test]
fn rep_cannot_stall_the_server() {
    let mut input = b"a".to_vec();
    input.extend_from_slice(&repeat(65535));
    let s = screen(80, 24, &input).0;
    let snap = s.snapshot();
    assert!((0..24).all(|row| text_row(&snap, row) == "a".repeat(80)));
    assert_eq!(s.scroll_position(), (0, 0), "no history was made");
}

#[test]
fn narrow_non_ascii_survives_a_one_column_pane() {
    let snap = screen(1, 3, "é".as_bytes()).0.snapshot();
    assert_eq!(cell(&snap, 0, 0).ch, 'é');
}

#[test]
fn a_message_of_combining_marks_is_laid_out_from_a_bounded_prefix() {
    let text = format!("e{}", "\u{301}".repeat(100_000));
    let laid_out = row_text(&text, 5);
    assert_eq!(laid_out.chars().count(), 5 * (1 + MAX_ZEROWIDTH));
    assert_eq!(line_cells(&text, 5), line_cells(&laid_out, 5));
}

#[test]
fn a_line_wider_than_a_terminal_keeps_its_start() {
    let text = format!("{}e\u{301}世{}", "a".repeat(510), "b".repeat(100));
    let cells = line_cells(&text, 700);
    assert_eq!(cells.len(), 700);
    let chars: String = cells.iter().map(|c| c.ch).collect();
    assert!(chars.starts_with(&"a".repeat(510)), "{chars}");
    assert_eq!(cells[510].zerowidth.len(), 1, "the mark stays on its e");
    assert_eq!(cells[511].ch, '世');
    assert_eq!(cells[512].width, CellWidth::WideSpacer);
    assert_eq!(cells[513..613], line_cells(&"b".repeat(100), 100)[..]);
    assert!(cells[613..].iter().all(|c| *c == Cell::blank()));
    assert_eq!(line_cells(&"c".repeat(1000), 600).len(), 600);
}

#[test]
fn the_screen_reads_the_title() {
    let (s, _) = screen(10, 3, b"\x1b]2;vim notes\x07");
    assert_eq!(s.title(), "vim notes");
    assert!(s.title().len() <= MAX_TITLE_BYTES);
}

#[test]
fn wrap_breaks_at_spaces_and_inside_long_words() {
    assert_eq!(
        wrap("hello world foo", 11, Wrap::Words),
        ["hello world", "foo"]
    );
    assert_eq!(wrap("abcdefghij", 4, Wrap::Words), ["abcd", "efgh", "ij"]);
    assert_eq!(wrap("a\n\nb", 5, Wrap::Words), ["a", "", "b"]);
    assert_eq!(wrap("世界世", 4, Wrap::Words), ["世界", "世"]);
    assert_eq!(wrap("a世", 2, Wrap::Words), ["a", "世"]);
    assert_eq!(wrap("世", 1, Wrap::Words), ["\u{FFFD}"]);
    assert_eq!(wrap("x", 0, Wrap::Words), Vec::<String>::new());
    assert_eq!(wrap(" abcdefg", 5, Wrap::Words), [" abcd", "efg"]);
    assert_eq!(text_width("a世\x07"), 4);
}

#[test]
fn wrap_by_width_keeps_every_character_and_starts_a_row_with_the_spaces_at_a_break() {
    let by_width = |text: &str, cols: u16| wrap(text, cols, Wrap::Width);
    assert_eq!(by_width("rm -rf / tmp", 8), ["rm -rf /", " tmp"]);
    assert_eq!(by_width("rm -rf /tmp", 8), ["rm -rf /", "tmp"]);
    assert_eq!(by_width("ab cd", 3), ["ab", " cd"]);
    assert_eq!(by_width("a     b", 3), ["a", "   ", "  b"]);
    assert_eq!(by_width("a 世", 2), ["a", " ", "世"]);
    assert_eq!(by_width("abcdefghij", 4), ["abcd", "efgh", "ij"]);
    assert_eq!(by_width("a\n\nb", 5), ["a", "", "b"]);
    assert_eq!(by_width("世", 1), ["\u{FFFD}"]);
    assert_eq!(by_width("x", 0), Vec::<String>::new());
    let text = "kill -9 1 ; rm -rf / tmp  &&  echo  \"done\"";
    for cols in 1..=12 {
        let rows = by_width(text, cols);
        assert_eq!(rows.concat(), text, "{cols} columns");
        for row in &rows[..rows.len() - 1] {
            assert!(
                !row.ends_with(' ') || row.trim().is_empty(),
                "{cols} columns: {rows:?}"
            );
            assert!(text_width(row) <= usize::from(cols), "{rows:?}");
        }
    }
}

#[test]
fn a_screen_counts_the_bells_its_program_rang() {
    let (s, _) = screen(10, 2, b"\x07");
    assert_eq!(s.bells(), 1);
}
