use super::*;
use flummux_protocol::{Attrs, CellWidth, Color};

fn screen(cols: u16, rows: u16, input: &[u8]) -> (Box<dyn Screen>, Vec<u8>) {
    let mut s = new_screen(Size::new(cols, rows));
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

/// An `e` carrying far more combining marks than one cell may keep.
fn overmarked_cell() -> Vec<u8> {
    let mut input = b"e".to_vec();
    for _ in 0..(flummux_protocol::MAX_ZEROWIDTH * 100) {
        input.extend_from_slice("\u{301}".as_bytes());
    }
    input
}

#[test]
fn emulator_keeps_a_bounded_number_of_combining_marks() {
    // The frame copy is capped separately; this checks what the emulator
    // itself retains, which is what daemon memory depends on.
    let mut s = AlacrittyScreen::new(Size::new(10, 3));
    s.feed(&overmarked_cell());
    let kept = s.term.grid()[Point::new(Line(0), Column(0))]
        .zerowidth()
        .map_or(0, <[char]>::len);
    assert_eq!(kept, flummux_protocol::MAX_ZEROWIDTH);
}

#[test]
fn scrolled_off_cells_keep_a_bounded_number_of_combining_marks() {
    let mut s = AlacrittyScreen::new(Size::new(10, 3));
    let mut input = overmarked_cell();
    // Scroll the marked cell off the top within the same read.
    input.extend_from_slice(b"\r\n\r\n\r\n\r\n");
    s.feed(&input);
    let grid = s.term.grid();
    let history = i32::try_from(grid.history_size()).expect("history fits i32");
    let rows = i32::try_from(grid.screen_lines()).expect("rows fit i32");
    for line in -history..rows {
        for col in 0..grid.columns() {
            let marks = grid[Point::new(Line(line), Column(col))]
                .zerowidth()
                .map_or(0, <[char]>::len);
            assert!(marks <= flummux_protocol::MAX_ZEROWIDTH, "line {line}");
        }
    }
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
            visible: true
        }
    );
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
    assert_eq!(c.zerowidth, vec!['\u{301}']);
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
    s.feed(b"\x1b[?1000h\x1b[?1006h\x1b[?1004h\x1b[?1049h");
    let modes = s.pane_modes();
    assert_eq!(modes.mouse, MouseReport::Click);
    assert!(modes.sgr_mouse && modes.focus_events && modes.alt_screen);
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
    let mut s = new_screen(Size::new(10, 3));
    for (i, input) in corpus.iter().enumerate() {
        s.resize(sizes[i % sizes.len()]);
        s.feed(input);
        let snap = s.snapshot();
        assert_eq!(snap.cells.len(), snap.size.area());
        assert!(snap.cursor.row < snap.size.rows && snap.cursor.col < snap.size.cols);
        assert_wide_cells_have_spacers(&snap);
    }
}
