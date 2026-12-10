use flummux_config::ModeKeys;

use super::SearchText;
use super::piece::{Needle, Piece};
use crate::copy::tests::{copy_of, ctx};
use crate::copy::{CopyMode, Ctx, Motion, Pos};

/// A 3-row vi copy of `output` at `cols` columns, every line kept, cursor
/// at the top.
fn vi_at_top(cols: u16, output: &[u8]) -> (CopyMode, Ctx<'static>) {
    let mut c = copy_of(cols, 3, 100, output);
    let vi = ctx(3, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    (c, vi)
}

fn needle(text: &str) -> Needle {
    Needle::new(&SearchText::new(text).unwrap())
}

#[test]
fn search_text_is_bounded_and_has_no_control_character() {
    assert!(SearchText::new("").is_none());
    assert!(SearchText::new(&"x".repeat(257)).is_none());
    assert_eq!(
        SearchText::new(&"x".repeat(256)).map(|t| t.as_str().len()),
        Some(256)
    );
    assert!(SearchText::new("a\tb").is_none());
    assert_eq!(
        SearchText::new("a.b[c]").map(|t| t.as_str().to_owned()),
        Some("a.b[c]".into())
    );
}

#[test]
fn smart_case_folds_only_a_lowercase_needle() {
    assert!(needle("beta").fold);
    assert!(!needle("Beta").fold);
    assert_eq!(super::piece::fold('Ü'), 'ü');
    assert_eq!(
        super::piece::fold('İ'),
        'İ',
        "a letter whose lowercase is two characters stays"
    );
}

#[test]
fn a_piece_joins_wrapped_rows_and_breaks_lines() {
    let (c, _) = vi_at_top(4, b"abcdef\r\nxy");
    let p = Piece::build(&c, 0..3, 0, 0, false);
    assert_eq!(p.text, "abcdef\nxy\n");
    assert_eq!(p.pos_of(4), Pos { line: 1, col: 0 });
    assert_eq!(p.byte_at(Pos { line: 2, col: 1 }), 8);
}

#[test]
fn a_piece_writes_cells_as_a_copy_does() {
    let (c, _) = vi_at_top(20, "a\tb 漢e\u{301}".as_bytes());
    let p = Piece::build(&c, 0..1, 0, 0, false);
    assert_eq!(p.text, "a       b 漢e\u{301}\n");
    let kanji = p.text.find('漢').unwrap();
    assert_eq!(p.pos_of(kanji), Pos { line: 0, col: 10 });
    assert_eq!(p.pos_of(kanji + '漢'.len_utf8()), Pos { line: 0, col: 12 });
}

#[test]
fn folding_keeps_positions_for_multibyte_letters() {
    let (c, _) = vi_at_top(20, "İx ẞÜber".as_bytes());
    let needle = needle("über");
    let p = Piece::build(&c, 0..1, 0, 0, needle.fold);
    let at = p.first_in(&needle, 0, p.len()).unwrap();
    assert_eq!(
        p.cells_of(&c, at, &needle),
        (Pos { line: 0, col: 4 }, Pos { line: 0, col: 8 })
    );
}

#[test]
fn lead_and_tail_reach_into_wrapped_neighbours_only() {
    let (c, _) = vi_at_top(4, b"abcdefghij\r\nkl");
    let p = Piece::build(&c, 1..2, 2, 2, false);
    assert_eq!(p.text, "cdefghij");
    assert_eq!(&p.text[p.own()], "efgh");
    assert_eq!(Piece::build(&c, 1..2, 1, 1, false).text, "defghi");
    let q = Piece::build(&c, 3..4, 3, 3, false);
    assert_eq!(&q.text[..q.own().start], "", "a line end stops the lead");
    assert_eq!(&q.text[q.own()], "kl\n");
    let r = Piece::build(&c, 2..3, 0, 3, false);
    assert_eq!(r.text, "ij\n", "a line end stops the tail");
}

#[test]
fn queries_find_first_last_and_all_in_a_range() {
    let (c, _) = vi_at_top(20, b"aaa ab aa");
    let aa = needle("aa");
    let p = Piece::build(&c, 0..1, 0, 0, false);
    assert_eq!(p.first_in(&aa, 1, p.len()), Some(1));
    assert_eq!(p.last_in(&aa, 0, 7), Some(1));
    assert_eq!(p.last_in(&aa, 0, p.len()), Some(7));
    assert_eq!(p.all(&aa).collect::<Vec<_>>(), [0, 7]);
    let wide = vi_at_top(20, "x漢字".as_bytes()).0;
    let n = needle("字");
    let q = Piece::build(&wide, 0..1, 0, 0, false);
    let at = q.first_in(&n, 0, q.len()).unwrap();
    assert_eq!(
        q.cells_of(&wide, at, &n),
        (Pos { line: 0, col: 3 }, Pos { line: 0, col: 5 })
    );
}
