use super::*;
use flummux_protocol::{Attrs, CellWidth, Color, CursorShape, CursorStyle};

fn screen(cols: u16, rows: u16, input: &[u8]) -> Box<dyn Screen> {
    let mut s = new_screen(Size::new(cols, rows), 2000);
    s.feed(input);
    s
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

#[test]
fn a_row_is_shown_at_the_width_of_the_pane() {
    let of = |ch, width| Cell {
        ch,
        width,
        bg: Color::Indexed(4),
        ..Cell::blank()
    };
    let x = of('x', CellWidth::Normal);
    let wide = of('中', CellWidth::Wide);
    let spacer = of(' ', CellWidth::WideSpacer);
    let row = [x.clone(), wide.clone(), spacer.clone()];
    let shown = |row: &[Cell], cols| {
        let mut cells = vec![Cell::blank()];
        push_row(&mut cells, row, cols);
        cells.split_off(1)
    };
    assert_eq!(shown(&row, 3), row);
    assert_eq!(
        shown(&row, 4),
        [x.clone(), wide.clone(), spacer.clone(), Cell::blank()]
    );
    assert_eq!(shown(&row, 2), [x.clone(), Cell::blank()]);
    assert_eq!(shown(&row, 1), [x]);
    let marked = Cell {
        zerowidth: vec!['\u{301}'].into(),
        ..wide
    };
    let whole = [marked, spacer];
    let lone = &whole[..1];
    assert_eq!(shown(&whole, 1), [of('?', CellWidth::Normal)]);
    assert_eq!(shown(lone, 1), [of('?', CellWidth::Normal)]);
    assert_eq!(
        shown(lone, 3),
        [of('?', CellWidth::Normal), Cell::blank(), Cell::blank()]
    );
}

#[test]
fn x2_a_wide_character_shows_as_a_question_mark_in_one_column() {
    let output = "\r\n\r\na\x1b[1;41m中\u{301}\x1b[0mb";
    let mut s = screen(10, 3, output.as_bytes());
    let before = s.snapshot();
    s.resize(Size::new(1, 3));
    let one = s.snapshot();
    assert_eq!([0, 1, 2].map(|row| cell(&one, row, 0).ch), ['a', '?', 'b']);
    let expected = Cell {
        ch: '?',
        bg: Color::Indexed(1),
        attrs: Attrs::BOLD,
        ..Cell::blank()
    };
    assert_eq!(cell(&one, 1, 0), &expected);
    s.resize(Size::new(10, 3));
    assert_eq!(s.snapshot(), before);
}

#[test]
fn x2_a_capture_of_one_column_gives_the_wide_character() {
    let s = screen(1, 2, "\x1b[31m中\u{301}".as_bytes());
    let captured = |escapes| s.capture(0..1, escapes, 100);
    assert_eq!(captured(false), Ok(vec!["中\u{301}".to_owned()]));
    let styled = "\x1b[0;38;5;1m中\u{301}\x1b[0m".to_owned();
    assert_eq!(captured(true), Ok(vec![styled]));
}

#[test]
fn scroll_and_snapshot_show_history() {
    let lines: Vec<String> = (0..20).map(|n| format!("l{n}")).collect();
    let mut s = screen(10, 3, lines.join("\r\n").as_bytes());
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
fn a_snapshot_carries_the_cursors_style() {
    let s = screen(10, 3, b"\x1b[5 q");
    let blinking_bar = CursorStyle::Shaped {
        shape: CursorShape::Bar,
        blinking: true,
    };
    assert_eq!(s.snapshot().cursor.style, blinking_bar);
    assert_eq!(s.cursor(), s.snapshot().cursor);
}

#[test]
fn modes_are_reported() {
    let mut s = screen(10, 3, b"\x1b[?1h\x1b=\x1b[?2004h");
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
    let mut s = screen(10, 3, b"");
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
    let mut s = screen(10, 3, b"");
    s.resize(Size::new(20, 5));
    let snap = s.snapshot();
    assert_eq!(s.size(), Size::new(20, 5));
    assert_eq!(snap.size, Size::new(20, 5));
    assert_eq!(snap.cells.len(), 100);
}

#[test]
fn wide_char_in_one_column_screen_is_shown_as_a_question_mark() {
    let snap = screen(1, 2, "界".as_bytes()).snapshot();
    golden::assert_invariants(&snap, "one column");
    assert_eq!(text_row(&snap, 0), "?");
}

#[test]
fn text_wraps_in_a_one_column_screen() {
    let snap = screen(1, 3, b"ab").snapshot();
    assert_eq!([0, 1].map(|row| text_row(&snap, row)), ["a", "b"]);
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
        golden::assert_invariants(&s.snapshot(), &format!("input {i}"));
    }
}

#[test]
fn the_screen_reads_the_title() {
    let s = screen(10, 3, b"\x1b]2;vim notes\x07");
    assert_eq!(s.title(), "vim notes");
    assert!(s.title().len() <= MAX_TITLE_BYTES);
}

#[test]
fn a_feed_tells_whether_bells_rang_in_it() {
    let mut s = screen(10, 2, b"");
    assert!(s.feed_within(b"\x07", usize::MAX).rang);
    assert!(!s.feed_within(b"a", usize::MAX).rang);
}
