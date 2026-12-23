use flummux_config::ModeKeys;
use flummux_protocol::{Cell, Size, TermModes};

use super::marks::highlight_budget;
use super::piece::{Needle, Piece};
use super::{
    LastSearch, SEARCH_BUDGET, SearchDirection, SearchEnd, SearchLimits, SearchRun, SearchText,
};
use crate::buffers::MAX_BUFFER_BYTES as MAX;
use crate::copy::tests::{copy_of, ctx};
use crate::copy::{CopyAction, CopyMode, Ctx, Motion, Pos};
use crate::render::Look;

/// A 3-row vi copy of `output` at `cols` columns, every line kept, cursor
/// at the top.
pub(super) fn vi_at_top(cols: u16, output: &[u8]) -> (CopyMode, Ctx<'static>) {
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

/// The first and last cells of the first match of `text` on `c`'s first
/// row.
fn first_match_cells(c: &CopyMode, text: &str) -> (Pos, Pos) {
    let needle = needle(text);
    let p = Piece::build(c, 0..1, 0, 0, needle.fold);
    p.spans(c, &needle).next().unwrap()
}

#[test]
fn x2_a_search_finds_a_wide_character_in_one_column() {
    let (c, _) = vi_at_top(1, "漢字".as_bytes());
    assert_eq!(
        first_match_cells(&c, "漢"),
        (Pos { line: 0, col: 0 }, Pos { line: 0, col: 1 })
    );
}

#[test]
fn folding_keeps_positions_for_multibyte_letters() {
    let (c, _) = vi_at_top(20, "İx ẞÜber".as_bytes());
    assert_eq!(
        first_match_cells(&c, "über"),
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
fn a_lead_gathers_characters_from_several_wrapped_rows() {
    let (c, _) = vi_at_top(4, b"abcdefghijkl");
    let p = Piece::build(&c, 2..3, 6, 0, false);
    assert_eq!(&p.text[..p.own().start], "cdefgh");
    assert_eq!(p.pos_of(0), Pos { line: 0, col: 2 });
}

#[test]
fn queries_find_first_last_and_all_in_a_range() {
    let (c, _) = vi_at_top(20, b"aaa ab aa");
    let aa = needle("aa");
    let p = Piece::build(&c, 0..1, 0, 0, false);
    assert_eq!(p.match_in(&aa, 1, p.len(), SearchDirection::Down), Some(1));
    assert_eq!(p.match_in(&aa, 0, 7, SearchDirection::Up), Some(1));
    assert_eq!(p.match_in(&aa, 0, p.len(), SearchDirection::Up), Some(7));
    assert_eq!(p.all(&aa).collect::<Vec<_>>(), [0, 7]);
    let wide = vi_at_top(20, "x漢字".as_bytes()).0;
    assert_eq!(
        first_match_cells(&wide, "字"),
        (Pos { line: 0, col: 3 }, Pos { line: 0, col: 5 })
    );
}

fn last(text: &str, direction: SearchDirection) -> LastSearch {
    LastSearch {
        text: SearchText::new(text).unwrap(),
        direction,
        by: None,
    }
}

pub(super) fn run(text: &str, direction: SearchDirection) -> SearchRun {
    SearchRun {
        last: last(text, direction),
        reverse: false,
        repeat: false,
        count: 1,
    }
}

pub(super) const WRAP: SearchLimits = SearchLimits {
    wrap: true,
    budget: SEARCH_BUDGET,
};

#[test]
fn forward_and_backward_land_on_match_starts_as_tmux_does() {
    let (mut c, vi) = vi_at_top(40, b"alpha Beta\r\nfoo bar\r\nbeta gamma\r\nBETA end\r\nx");
    let again = |c: &mut CopyMode, d| {
        c.search(
            &SearchRun {
                repeat: true,
                ..run("beta", d)
            },
            &vi,
            WRAP,
        )
    };
    assert_eq!(
        c.search(&run("beta", SearchDirection::Down), &vi, WRAP),
        SearchEnd::Found
    );
    assert_eq!(c.cursor(), Pos { line: 0, col: 6 });
    again(&mut c, SearchDirection::Down);
    assert_eq!(c.cursor(), Pos { line: 2, col: 0 });
    again(&mut c, SearchDirection::Down);
    assert_eq!(c.cursor(), Pos { line: 3, col: 0 });
    again(&mut c, SearchDirection::Down);
    assert_eq!(c.cursor(), Pos { line: 0, col: 6 }, "wrapped to the top");
    c.search(&run("gam", SearchDirection::Up), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 2, col: 5 });
}

#[test]
fn an_uppercase_letter_makes_the_search_exact() {
    let (mut c, vi) = vi_at_top(40, b"alpha Beta\r\nbeta\r\nBETA");
    c.search(&run("Beta", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 6 });
    assert_eq!(
        c.search(&run("Beta", SearchDirection::Down), &vi, WRAP),
        SearchEnd::Found
    );
    assert_eq!(
        c.cursor(),
        Pos { line: 0, col: 6 },
        "the sole match is found again"
    );
}

#[test]
fn text_is_literal() {
    let (mut c, vi) = vi_at_top(40, b"abc a.c [x]");
    c.search(&run("a.c", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 4 });
    c.search(&run("[x]", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 8 });
}

#[test]
fn overlapping_starts_are_each_found() {
    let (mut c, vi) = vi_at_top(40, b"aaa");
    c.search(&run("aa", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 1 });
    c.search(&run("aa", SearchDirection::Up), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 0 });
}

#[test]
fn a_match_crosses_wrapped_rows_but_not_a_line_end() {
    let (mut c, vi) = vi_at_top(4, b"xxhello\r\nhel\r\nlo");
    c.search(&run("hello", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    assert_eq!(
        c.search(&run("hello", SearchDirection::Down), &vi, WRAP),
        SearchEnd::Found
    );
    assert_eq!(
        c.cursor(),
        Pos { line: 0, col: 2 },
        "hel/lo split by a line end is no match"
    );
}

#[test]
fn without_wrap_a_search_stops_at_the_end() {
    let (mut c, vi) = vi_at_top(40, b"x\r\nfoo\r\nx");
    let no_wrap = SearchLimits {
        wrap: false,
        budget: SEARCH_BUDGET,
    };
    c.move_to(Pos { line: 2, col: 0 }, &vi);
    assert_eq!(
        c.search(&run("foo", SearchDirection::Down), &vi, no_wrap),
        SearchEnd::Absent
    );
    assert_eq!(c.cursor(), Pos { line: 2, col: 0 });
    assert_eq!(
        c.search(&run("foo", SearchDirection::Up), &vi, no_wrap),
        SearchEnd::Found
    );
}

#[test]
fn nothing_found_changes_nothing() {
    let (mut c, vi) = vi_at_top(40, b"alpha\r\nbeta");
    c.act(CopyAction::BeginSelection, 1, &vi, MAX);
    let before = (c.cursor(), c.top(), c.selection);
    assert_eq!(
        c.search(&run("zzz", SearchDirection::Down), &vi, WRAP),
        SearchEnd::Absent
    );
    assert_eq!((c.cursor(), c.top(), c.selection), before);
    assert_eq!(c.last_search().map(|l| l.text.as_str()), Some("zzz"));
}

#[test]
fn a_count_repeats_and_reverse_goes_the_other_way() {
    let (mut c, vi) = vi_at_top(40, b"a1 a2 a3 a4");
    c.search(
        &SearchRun {
            count: 3,
            ..run("a", SearchDirection::Down)
        },
        &vi,
        WRAP,
    );
    assert_eq!(c.cursor(), Pos { line: 0, col: 9 });
    c.search(
        &SearchRun {
            reverse: true,
            repeat: true,
            ..run("a", SearchDirection::Down)
        },
        &vi,
        WRAP,
    );
    assert_eq!(c.cursor(), Pos { line: 0, col: 6 });
}

#[test]
fn a_count_stops_at_the_first_repeat_that_finds_nothing() {
    let (mut c, vi) = vi_at_top(40, b"x a1 a2");
    let no_wrap = SearchLimits {
        wrap: false,
        budget: SEARCH_BUDGET,
    };
    let five = SearchRun {
        count: 5,
        ..run("a", SearchDirection::Down)
    };
    assert_eq!(c.search(&five, &vi, no_wrap), SearchEnd::Found);
    assert_eq!(c.cursor(), Pos { line: 0, col: 5 });
}

#[test]
fn a_jump_off_screen_puts_the_line_a_quarter_above_the_bottom() {
    let output: Vec<u8> = (0..100)
        .map(|i| {
            if i == 60 {
                "target\r\n".to_owned()
            } else {
                format!("{i}\r\n")
            }
        })
        .collect::<String>()
        .into_bytes();
    let mut c = copy_of(20, 8, 200, &output);
    let vi = ctx(8, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    c.search(&run("target", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor().line, 60);
    assert_eq!(
        c.top(),
        60 + 2 - 8,
        "gap = 8 / 4 = 2: the line is on row 6 of rows 0..8, the second from the bottom"
    );
    c.move_to(
        Pos {
            line: c.top() + 1,
            col: 0,
        },
        &vi,
    );
    let top = c.top();
    c.search(&run("target", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.top(), top, "a match on screen does not move the view");
}

/// Limits under which each search command scans one piece only.
const TIGHT: SearchLimits = SearchLimits {
    wrap: true,
    budget: 1,
};

/// A 4-row vi copy, 20 columns wide, of `lines` lines of `x` then `needle`.
fn needle_after(lines: usize) -> (CopyMode, Ctx<'static>) {
    let mut output = "x\r\n".repeat(lines);
    output.push_str("needle");
    (
        copy_of(20, 4, 1000, output.as_bytes()),
        ctx(4, ModeKeys::Vi),
    )
}

#[test]
fn a_stopped_search_resumes_only_where_it_stopped() {
    let (mut c, vi) = needle_after(100);
    let tight = TIGHT;
    let new = run("needle", SearchDirection::Down);
    let again = SearchRun {
        repeat: true,
        ..run("needle", SearchDirection::Down)
    };
    c.motion(Motion::HistoryTop, &vi);
    assert_eq!(
        c.search(&new, &vi, tight),
        SearchEnd::Stopped,
        "rows 0..64 scanned"
    );
    assert_eq!(c.cursor(), Pos { line: 0, col: 0 });
    assert_eq!(
        c.search(&again, &vi, tight),
        SearchEnd::Found,
        "went on at row 64"
    );
    assert_eq!(c.cursor(), Pos { line: 100, col: 0 });
    c.motion(Motion::HistoryTop, &vi);
    assert_eq!(c.search(&new, &vi, tight), SearchEnd::Stopped);
    c.motion(Motion::CursorDown, &vi);
    assert_eq!(
        c.search(&again, &vi, tight),
        SearchEnd::Stopped,
        "a moved cursor starts afresh: rows 1..65"
    );
    assert_eq!(c.search(&again, &vi, tight), SearchEnd::Found);
    c.motion(Motion::HistoryTop, &vi);
    assert_eq!(c.search(&new, &vi, tight), SearchEnd::Stopped);
    assert_eq!(
        c.search(&new, &vi, tight),
        SearchEnd::Stopped,
        "a new search never resumes"
    );
}

#[test]
fn a_search_stopped_after_wrapping_finds_nothing_once_wrap_is_off() {
    let (mut c, vi) = needle_after(100);
    let again = SearchRun {
        repeat: true,
        ..run("x", SearchDirection::Down)
    };
    assert_eq!(
        c.search(&run("x", SearchDirection::Down), &vi, TIGHT),
        SearchEnd::Stopped,
        "the rows after the cursor hold no x: it wrapped, then the budget ran out"
    );
    let cursor = c.cursor();
    let mut still_wrapping = c.clone();
    let no_wrap = SearchLimits {
        wrap: false,
        budget: SEARCH_BUDGET,
    };
    assert_eq!(c.search(&again, &vi, no_wrap), SearchEnd::Absent);
    assert_eq!(c.cursor(), cursor);
    assert_eq!(still_wrapping.search(&again, &vi, WRAP), SearchEnd::Found);
    assert_eq!(still_wrapping.cursor(), Pos { line: 0, col: 0 });
}

#[test]
fn a_search_stopped_before_wrapping_goes_on_with_wrap_off() {
    let (mut c, vi) = needle_after(100);
    let no_wrap_tight = SearchLimits {
        wrap: false,
        budget: 1,
    };
    c.motion(Motion::HistoryTop, &vi);
    assert_eq!(
        c.search(&run("needle", SearchDirection::Down), &vi, no_wrap_tight),
        SearchEnd::Stopped
    );
    let again = SearchRun {
        repeat: true,
        ..run("needle", SearchDirection::Down)
    };
    assert_eq!(c.search(&again, &vi, no_wrap_tight), SearchEnd::Found);
    assert_eq!(c.cursor(), Pos { line: 100, col: 0 });
}

#[test]
fn a_count_spends_one_budget() {
    let (mut c, vi) = needle_after(200);
    let tight = TIGHT;
    c.motion(Motion::HistoryTop, &vi);
    let many = SearchRun {
        count: 65_535,
        ..run("x", SearchDirection::Down)
    };
    assert_eq!(c.search(&many, &vi, tight), SearchEnd::Found);
    assert_eq!(
        c.cursor(),
        Pos { line: 1, col: 0 },
        "the budget spent, later repeats do not run"
    );
}

/// Each cell's style: `C` the current match, `M` a match, `S` the
/// selection, `.` none of them.
fn styles(cells: &[Cell], look: &Look) -> String {
    cells
        .iter()
        .map(|c| match (c.fg, c.bg) {
            s if s == (look.copy_current_match.fg, look.copy_current_match.bg) => 'C',
            s if s == (look.copy_match.fg, look.copy_match.bg) => 'M',
            s if s == (look.mode.fg, look.mode.bg) => 'S',
            _ => '.',
        })
        .collect()
}

/// The styles of a `cols` x `rows` view of `c`, row by row.
pub(super) fn drawn(c: &CopyMode, cols: u16, rows: u16) -> Vec<String> {
    let look = Look::default();
    let snapshot = c.snapshot(
        Size::new(cols, rows),
        TermModes::default(),
        &look,
        ModeKeys::Vi,
    );
    snapshot
        .cells
        .chunks(usize::from(cols))
        .map(|row| styles(row, &look))
        .collect()
}

#[test]
fn no_marks_before_a_search() {
    let (c, _) = vi_at_top(12, b"ab ab ab");
    assert_eq!(drawn(&c, 12, 3), vec![".".repeat(12); 3]);
}

#[test]
fn matches_are_marked_and_the_one_under_the_cursor_is_current() {
    let (mut c, vi) = vi_at_top(12, b"ab ab ab");
    c.search(&run("ab", SearchDirection::Down), &vi, WRAP);
    assert_eq!(drawn(&c, 12, 3)[0], "MM.CC.MM....");
}

#[test]
fn the_selection_is_drawn_over_marks_and_wide_characters_whole() {
    let (mut c, vi) = vi_at_top(12, "x漢y 漢".as_bytes());
    c.search(&run("漢", SearchDirection::Down), &vi, WRAP);
    assert_eq!(&drawn(&c, 12, 3)[0][..8], ".CC..MM.");
    c.act(CopyAction::BeginSelection, 1, &vi, MAX);
    assert_eq!(&drawn(&c, 12, 3)[0][..3], ".SS");
}

#[test]
fn a_match_begun_above_the_view_is_drawn_where_it_shows() {
    let mut output = "z\r\n".repeat(10);
    output.push_str("xxxxhello\r\nq");
    let mut c = copy_of(6, 2, 50, output.as_bytes());
    let vi = ctx(2, ModeKeys::Vi);
    c.search(&run("hello", SearchDirection::Up), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 10, col: 4 });
    c.motion(Motion::HistoryBottom, &vi);
    assert_eq!(c.top(), 11, "`xxxxhe` is the row above the view");
    assert_eq!(drawn(&c, 6, 2), ["MMM...", "......"]);
}

#[test]
fn a_match_ending_below_the_view_is_drawn_where_it_shows() {
    let mut output = "xxxxhello\r\n".to_owned();
    output.push_str(&"z\r\n".repeat(10));
    let mut c = copy_of(6, 2, 50, output.as_bytes());
    let vi = ctx(2, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    c.search(&run("hello", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.top(), 0);
    let shown = drawn(&c, 6, 1);
    assert_eq!(shown, ["....CC"]);
}

#[test]
fn a_new_copy_mode_draws_no_marks() {
    let (mut c, vi) = vi_at_top(12, b"ab ab");
    c.search(&run("ab", SearchDirection::Down), &vi, WRAP);
    assert_ne!(drawn(&c, 12, 3)[0], ".".repeat(12));
    let fresh = vi_at_top(12, b"ab ab").0;
    assert_eq!(drawn(&fresh, 12, 3), vec![".".repeat(12); 3]);
}

/// The cursor after each of three searches for ` bar` going down, the
/// last two repeats, with `keys`, on a copy whose matches start in the
/// trailing blanks of wrapped rows.
fn bars_in_blanks(keys: ModeKeys) -> Vec<Pos> {
    let mut c = copy_of(6, 3, 100, b"foo   bar\r\nfoo   bar");
    let cx = ctx(3, keys);
    c.motion(Motion::HistoryTop, &cx);
    let mut cursors = Vec::new();
    for repeat in [false, true, true] {
        let ran = SearchRun {
            repeat,
            ..run(" bar", SearchDirection::Down)
        };
        assert_eq!(c.search(&ran, &cx, WRAP), SearchEnd::Found);
        cursors.push(c.cursor());
    }
    cursors
}

#[test]
fn repeats_move_past_a_match_begun_in_a_wrapped_rows_blanks() {
    let at = |line, col| Pos { line, col };
    assert_eq!(
        bars_in_blanks(ModeKeys::Vi),
        [at(0, 2), at(2, 2), at(0, 2)],
        "the cursor rests on the row's last character, the next search starts at the match"
    );
    assert_eq!(
        bars_in_blanks(ModeKeys::Emacs),
        [at(0, 3), at(2, 3), at(0, 3)]
    );
}

#[test]
fn a_count_and_a_reverse_go_on_from_a_match_begun_in_blanks() {
    let mut c = copy_of(6, 3, 100, b"foo   bar\r\nfoo   bar\r\nfoo   bar");
    let vi = ctx(3, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    let twice = SearchRun {
        count: 2,
        ..run(" bar", SearchDirection::Down)
    };
    c.search(&twice, &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 2, col: 2 });
    let back = SearchRun {
        reverse: true,
        repeat: true,
        ..run(" bar", SearchDirection::Down)
    };
    c.search(&back, &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
}

#[test]
fn a_match_begun_in_blanks_is_drawn_as_current() {
    let mut c = copy_of(6, 3, 100, b"foo   bar\r\nfoo   bar");
    let vi = ctx(3, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    c.search(&run(" bar", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    assert_eq!(&drawn(&c, 6, 2)[..], [".....C", "CCC..."]);
    c.motion(Motion::CursorLeft, &vi);
    assert_eq!(&drawn(&c, 6, 2)[..], [".....M", "MMM..."], "moved off it");
}

#[test]
fn marks_on_rows_after_one_that_crosses_rows_are_each_drawn() {
    let (mut c, vi) = vi_at_top(4, b"xxabcab\r\nab ab");
    c.search(&run("ab", SearchDirection::Down), &vi, WRAP);
    c.search(&run("ab", SearchDirection::Down), &vi, WRAP);
    assert_eq!(drawn(&c, 4, 3), ["..MM", ".CC.", "MM.M"]);
}

#[test]
fn a_cursor_moved_away_and_back_searches_from_itself() {
    let mut c = copy_of(6, 3, 100, b"foo   bar");
    let vi = ctx(3, ModeKeys::Vi);
    let no_wrap = SearchLimits {
        wrap: false,
        budget: SEARCH_BUDGET,
    };
    c.motion(Motion::HistoryTop, &vi);
    let bar = run(" bar", SearchDirection::Down);
    assert_eq!(c.search(&bar, &vi, no_wrap), SearchEnd::Found);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    c.motion(Motion::CursorDown, &vi);
    c.motion(Motion::CursorUp, &vi);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    assert_eq!(
        c.search(&bar, &vi, no_wrap),
        SearchEnd::Found,
        "the match after the cursor, not after the match it left"
    );
}

/// A copy of 100 lines of `x` then `needle`, its cursor at the top.
fn needle_at_top() -> (CopyMode, Ctx<'static>) {
    let (mut c, vi) = needle_after(100);
    c.motion(Motion::HistoryTop, &vi);
    (c, vi)
}

/// A downward search for `text` that goes on from the last one (`n`).
fn repeat(text: &str) -> SearchRun {
    SearchRun {
        repeat: true,
        ..run(text, SearchDirection::Down)
    }
}

#[test]
fn a_stopped_search_moved_away_and_back_starts_afresh() {
    let (mut c, vi) = needle_at_top();
    let again = repeat("needle");
    c.search(&run("needle", SearchDirection::Down), &vi, TIGHT);
    c.motion(Motion::CursorDown, &vi);
    c.motion(Motion::CursorUp, &vi);
    assert_eq!(
        c.search(&again, &vi, TIGHT),
        SearchEnd::Stopped,
        "rows 0..64 again, not on from row 64"
    );
}

#[test]
fn swapping_the_selection_ends_twice_starts_a_stopped_search_afresh() {
    let (mut c, vi) = needle_at_top();
    let again = repeat("needle");
    c.begin_selection();
    c.motion(Motion::CursorDown, &vi);
    assert_eq!(
        c.search(&run("needle", SearchDirection::Down), &vi, TIGHT),
        SearchEnd::Stopped
    );
    c.other_end(&vi);
    c.other_end(&vi);
    assert_eq!(c.cursor(), Pos { line: 1, col: 0 });
    assert_eq!(
        c.search(&again, &vi, TIGHT),
        SearchEnd::Stopped,
        "rows 1..65 again"
    );
}

#[test]
fn swapping_ends_that_coincide_keeps_a_stopped_search_going() {
    let (mut c, vi) = needle_at_top();
    let again = repeat("needle");
    assert_eq!(
        c.search(&run("needle", SearchDirection::Down), &vi, TIGHT),
        SearchEnd::Stopped
    );
    c.begin_selection();
    c.other_end(&vi);
    assert_eq!(c.search(&again, &vi, TIGHT), SearchEnd::Found);
}

#[test]
fn the_match_landed_on_is_current_where_it_overlaps_another() {
    let (mut c, vi) = vi_at_top(12, b"ababa");
    c.motion(Motion::EndOfLine, &vi);
    c.search(&run("aba", SearchDirection::Up), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    assert_eq!(drawn(&c, 12, 3)[0], "MMCCC.......");
}

#[test]
fn the_match_landed_on_is_drawn_over_a_match_after_it() {
    let (mut c, vi) = vi_at_top(12, b"abababa");
    c.motion(Motion::EndOfLine, &vi);
    c.search(&run("aba", SearchDirection::Up), &vi, WRAP);
    c.search(&run("aba", SearchDirection::Up), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    assert_eq!(drawn(&c, 12, 3)[0], "MMCCCMM.....");
}

/// How a search down for `needle` from the top of a 4-row vi copy, 20
/// columns wide, of `output` ends with `budget` and no wrap.
fn needle_with_budget(output: &str, budget: usize) -> SearchEnd {
    let mut c = copy_of(20, 4, 1000, output.as_bytes());
    let vi = ctx(4, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    let limits = SearchLimits {
        wrap: false,
        budget,
    };
    c.search(&run("needle", SearchDirection::Down), &vi, limits)
}

#[test]
fn coloured_blank_rows_spend_the_budget_by_their_cells() {
    let blank_row = format!("\x1b[44m{}\x1b[0m\r\n", " ".repeat(20));
    let mut output = blank_row.repeat(200);
    output.push_str("needle");
    assert_eq!(
        needle_with_budget(&output, 300),
        SearchEnd::Stopped,
        "64 rows of 20 coloured blanks cost 1,280, though their text is 64 bytes"
    );
}

#[test]
fn a_match_begun_by_a_combining_mark_is_current_where_it_landed() {
    let (mut c, vi) = vi_at_top(12, "x a\u{301}".as_bytes());
    c.search(&run("\u{301}", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 2 });
    assert_eq!(drawn(&c, 12, 3)[0], "..C.........");
}

/// 20 cells, each a letter with the most combining marks a cell keeps.
fn marked_row() -> String {
    format!("a{}", "\u{301}".repeat(16)).repeat(20)
}

#[test]
fn a_piece_costs_the_text_built_for_its_lead_and_tail() {
    let (c, _) = vi_at_top(20, format!("{}{}", "x".repeat(20), marked_row()).as_bytes());
    let both = Piece::build(&c, 0..2, 0, 0, true).len();
    assert!(
        Piece::build(&c, 0..1, 0, 5, true).cost() >= both,
        "the tail builds all of row 1 before keeping 5 characters of it"
    );
    let (c, _) = vi_at_top(20, format!("{}x", marked_row()).as_bytes());
    let both = Piece::build(&c, 0..2, 0, 0, true).len();
    assert!(
        Piece::build(&c, 1..2, 5, 0, true).cost() >= both,
        "the lead builds all of row 0 before keeping 5 characters of it"
    );
}

#[test]
fn text_built_past_a_piece_spends_the_budget() {
    let mut output = "x\r\n".repeat(63);
    output.push_str(&"y".repeat(20));
    output.push_str(&marked_row());
    output.push_str(&"\r\nx".repeat(30));
    output.push_str("\r\nneedle");
    assert_eq!(
        needle_with_budget(&output, 600),
        SearchEnd::Stopped,
        "rows 0..64 and the 660 bytes of row 64 built for the tail cost more than 600"
    );
}

/// A 50-row vi copy, 500 columns wide, of 60 lines of 500 `a`s, the
/// `landed`th of them starting with `needle`, after a search for `needle`
/// from the top.
pub(super) fn wide_dense_copy(landed: usize) -> CopyMode {
    let line = |i| {
        if i == landed {
            format!("needle{}", "a".repeat(494))
        } else {
            "a".repeat(500)
        }
    };
    let output: Vec<String> = (0..60).map(line).collect();
    let mut c = copy_of(500, 50, 100, output.join("\r\n").as_bytes());
    let vi = ctx(50, ModeKeys::Vi);
    c.motion(Motion::HistoryTop, &vi);
    c.search(&run("needle", SearchDirection::Down), &vi, WRAP);
    c
}

#[test]
fn highlighting_a_narrowed_view_costs_what_the_view_shows() {
    let c = wide_dense_copy(45);
    let view = Size::new(4, 50);
    let cost = c.view_piece(&needle("a"), view).cost();
    let one_row = 501;
    assert!(
        cost <= highlight_budget(view) + one_row,
        "{cost} for a 4-column view of 500-column rows"
    );
}

#[test]
fn the_landed_match_is_drawn_past_the_highlight_budget() {
    let c = wide_dense_copy(45);
    assert_eq!(c.cursor(), Pos { line: 45, col: 0 });
    assert_eq!(drawn(&c, 4, 50)[45], "CCCC");
}

#[test]
fn a_narrowed_view_draws_a_match_begun_in_a_hidden_column() {
    let output = format!("{}hello", "x".repeat(36));
    let (mut c, vi) = vi_at_top(40, output.as_bytes());
    c.search(&run("hello", SearchDirection::Down), &vi, WRAP);
    assert_eq!(c.cursor(), Pos { line: 0, col: 36 });
    assert_eq!(drawn(&c, 10, 2), ["..........", "C........."]);
}
