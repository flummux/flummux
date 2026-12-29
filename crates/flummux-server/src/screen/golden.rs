//! Golden tests: each case is fed to a `TermScreen`, and what a caller can
//! observe after its last step (the snapshot, the replies, the pane modes
//! and the scroll position) must equal the case's file in `golden/`.
//!
//! The files are the answers of `alacritty_terminal`, the emulator panes ran
//! on before `flummux-term`, written out before it was removed: each
//! hand-written and captured case at split seed 0, each composed stream at
//! its own seed. Where flummux-term deliberately differs from it, its own
//! tests pin the behaviour, and no case here reaches it, with these
//! exceptions:
//!
//! - X19 depends on the split, and the blessing splits avoid it.
//! - The cases in [`NO_FILE`] and the composed streams in
//!   [`NO_FILE_COMPOSED`] have no file, since a difference found or made after
//!   the oracle was gone changes their answer. They still run, with their
//!   invariants checked.
//! - Cases and composed streams that ask DECRQM about mode 3 (X25) keep their
//!   files: there the state digit of that one answer is flummux-term's, and
//!   the rest is the oracle's. Those that ask for the secondary device
//!   attributes (X34) keep theirs too, with flummux-term's answer in place of
//!   the oracle's and the rest the oracle's.
//! - Cases and composed streams that reach X28 or X30 keep their files too,
//!   since they end with the oracle's answer; `a wrap pending on the alternate
//!   screen` reaches X30, but its last steps overwrite the character X30
//!   moved, so it ends as the oracle did; `column mode on a single row` passes
//!   through X23 and X28 together, which home the cursor where the oracle's
//!   one-row DECSTBM did.
//! - `the cursor style changes whether the cursor blinks` reaches X40, since
//!   it resets a terminal whose cursor has a shape, and keeps its file because
//!   the dump leaves the cursor's style out.
//! - Composed streams that reach X47 and have a file end with the oracle's
//!   answer, since no cell on their screen blinks at the end.
//! - Composed streams that reach X48 and have a file end with the oracle's
//!   answer, since the dump leaves wrap marks out and their resizes change only
//!   the rows.
//!
//! No case or composed stream sends ED 0 from the top left of the primary
//! screen, which moves the screen into history (X41).
//! Nor does any move the cursor up or down past a scroll margin (X45).
//! The corpus follows a reset with ED 3 wherever the history shows, since
//! the oracle's reset dropped it (X37), so those files stay the oracle's.
//! `FLUMMUX_BLESS=1` rewrites the files from `TermScreen`, so a blessed
//! change must be one of those deliberate differences, with one exception:
//! the dump writes the protocol's modes, colours, attributes and widths, and
//! the server's `PaneModes`, with their `Debug` output, so a change to one of
//! those types' fields forces a re-bless that is no change of behaviour. The
//! cursor's position and visibility are written field by field, without its
//! style.

mod corpus;
mod hazard;
mod seed;

use std::fmt::Write as _;
use std::ops::Range;
use std::path::PathBuf;

use flummux_protocol::{Cell, CellWidth, MAX_ZEROWIDTH, Size};

use super::term::TermScreen;
use super::{Screen, Snapshot};
use seed::Rng;

/// The group of behaviour a case exercises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Feature {
    /// Printing, wrapping, wide characters, marks and the basic controls.
    Text,
    /// Cursor motion and tab stops.
    Cursor,
    /// Erasing, inserting and deleting cells and rows, and insert mode.
    Edit,
    /// Scroll regions, index and reverse index, origin and wrap modes, save
    /// and restore, reset and the alignment test.
    Region,
    /// Character sets and the DEC special graphics map.
    Charset,
    /// Colours and attributes, and what erasing and scrolling take from the
    /// pen.
    Sgr,
    /// DEC private and ANSI modes, the keypad and the cursor's look.
    Modes,
    /// Everything the terminal answers, and the queries it leaves alone.
    Replies,
    /// The alternate screen: what belongs to each screen and what they
    /// share.
    AltScreen,
    /// History, the scrolled-back view, and how output moves it.
    Scrollback,
    /// Size changes: reflow, history, the cursor and the view.
    Resize,
    /// Output captured from real programs: a shell, vim, less and htop.
    Apps,
    /// Fragments of the other cases, composed by a seed.
    Composed,
}

/// One thing done to the screen.
#[derive(Debug, Clone, Copy)]
pub(super) enum Step {
    /// Program output, split into reads by the seed.
    Feed(&'static [u8]),
    /// Moves the view this many lines back into history, or towards the
    /// live screen when negative.
    Scroll(i32),
    /// Returns the view to the live screen.
    ResetScroll,
    /// Changes the size to this many columns by rows.
    Resize(u16, u16),
}

/// A named sequence of steps run on a fresh screen.
#[derive(Debug)]
pub(super) struct Case<'a> {
    /// Shown on failure, and part of the golden file's name.
    pub(super) name: &'static str,
    /// The group it belongs to.
    pub(super) feature: Feature,
    /// Starting size, columns by rows.
    pub(super) size: (u16, u16),
    /// Lines of history kept.
    pub(super) history: usize,
    /// What is done, in order.
    pub(super) steps: &'a [Step],
}

impl Case<'_> {
    /// The golden file's name: the feature and the case's name, in lower
    /// case. Semicolons become `+` and colons `=`, so SGR parameter lists
    /// keep their own files, and every run of other characters becomes a
    /// dash.
    fn file_name(&self) -> String {
        let mut slug = format!("{:?}-", self.feature).to_lowercase();
        for c in self.name.chars() {
            match c {
                ';' => slug.push('+'),
                ':' => slug.push('='),
                c if c.is_ascii_alphanumeric() => slug.push(c.to_ascii_lowercase()),
                _ if slug.ends_with('-') => {}
                _ => slug.push('-'),
            }
        }
        format!("{}.txt", slug.trim_end_matches('-'))
    }
}

/// The text of `s`, a row per line between bars.
fn rows(s: &Snapshot) -> String {
    let mut out = String::new();
    for row in s.cells.chunks(usize::from(s.size.cols.max(1))) {
        out.push('|');
        out.extend(row.iter().map(|cell| cell.ch));
        out.push_str("|\n");
    }
    out
}

/// The cells of `row` that differ from a blank in more than their
/// character, as runs of equal colours, attributes and width, and then the
/// marks of each cell that has any.
fn styles(row: &[Cell]) -> String {
    let blank = Cell::blank();
    let style = |c: &Cell| (c.fg, c.bg, c.attrs, c.width);
    let mut out = String::new();
    let mut start = 0;
    while start < row.len() {
        let len = row[start..]
            .iter()
            .take_while(|c| style(c) == style(&row[start]))
            .count();
        let cell = &row[start];
        if style(cell) != style(&blank) {
            let _ = write!(
                out,
                " ({start}, {len}, {:?}, {:?}, {:?}, {:?})",
                cell.fg, cell.bg, cell.attrs, cell.width
            );
        }
        start += len;
    }
    for (col, cell) in row.iter().enumerate() {
        if !cell.zerowidth.is_empty() {
            let marks: String = cell.zerowidth.iter().collect();
            let _ = write!(out, " {col}:{}", marks.escape_unicode());
        }
    }
    out
}

/// Everything a caller can observe of `screen` but the cursor's style, with
/// `replies` the bytes its feeds answered with: a header, the text, then each
/// row's styles. The golden files, written from the oracle, do not hold the
/// cursor's style; direct tests cover it.
pub(super) fn dump(screen: &dyn Screen, replies: &[u8]) -> String {
    let s = screen.snapshot();
    let (offset, history) = screen.scroll_position();
    let mut out = format!(
        "size {}x{}\ncursor Cursor {{ row: {}, col: {}, visible: {} }}\nmodes {:?}\npane modes {:?}\nscroll {offset} of {history}\nreplies \"{}\"\n",
        s.size.cols,
        s.size.rows,
        s.cursor.row,
        s.cursor.col,
        s.cursor.visible,
        s.modes,
        screen.pane_modes(),
        replies.escape_ascii()
    );
    out.push_str(&rows(&s));
    for (r, row) in s.cells.chunks(usize::from(s.size.cols.max(1))).enumerate() {
        let _ = writeln!(out, "{r}:{}", styles(row));
    }
    out
}

/// Where the golden files are.
fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/screen/golden")
}

/// Whether `FLUMMUX_BLESS=1` asks for the golden files to be rewritten.
fn blessing() -> bool {
    std::env::var_os("FLUMMUX_BLESS").is_some_and(|v| v == "1")
}

/// A budget that feeds every read whole.
const WHOLE: usize = usize::MAX;

/// Runs `case` on a `TermScreen` with reads split by `seed`, each fed in
/// turns of `budget` cells, checking the snapshot's invariants after every
/// `stride`th turn and after every step. Returns the dump after the last
/// step.
fn run(case: &Case<'_>, seed: u64, stride: usize, budget: usize) -> String {
    let mut screen = TermScreen::new(Size::new(case.size.0, case.size.1), case.history);
    let mut replies = Vec::new();
    let mut rng = Rng::new(seed);
    let stride = stride.max(1);
    for (index, step) in case.steps.iter().enumerate() {
        let at = |detail: &str| {
            format!(
                "{:?} case `{}`, seed {seed}, step {index}{detail}",
                case.feature, case.name
            )
        };
        match step {
            Step::Feed(bytes) => {
                let mut turns = 0;
                for (n, chunk) in seed::split(bytes, &mut rng).iter().enumerate() {
                    let mut fed = 0;
                    while fed < chunk.len() {
                        let turn = screen.feed_within(&chunk[fed..], budget);
                        fed += turn.consumed;
                        replies.extend(turn.replies);
                        turns += 1;
                        if turns % stride == 0 {
                            let detail = format!(", read {n}, byte {fed}");
                            assert_invariants(&screen.snapshot(), &at(&detail));
                        }
                    }
                }
            }
            Step::Scroll(lines) => screen.scroll(*lines),
            Step::ResetScroll => screen.reset_scroll(),
            Step::Resize(cols, rows) => screen.resize(Size::new(*cols, *rows)),
        }
        assert_invariants(&screen.snapshot(), &at(""));
    }
    dump(&screen, &replies)
}

/// Runs `case` once per seed in `splits`, fed in turns of `budget` cells,
/// and asserts each dump equals the golden file `file`. When blessing, and
/// reads are fed whole, the first seed's dump is written to the file first;
/// when blessing with any other budget, the dumps are not compared.
fn check(case: &Case<'_>, file: &str, splits: Range<u64>, stride: usize, budget: usize) {
    let path = golden_dir().join(file);
    let mut expected = None;
    for seed in splits {
        let actual = run(case, seed, stride, budget);
        // Tests run in parallel, and the whole-read tests rewrite the file
        // while blessing: reading it here could see it old or half written.
        if blessing() && budget != WHOLE {
            continue;
        }
        let expected = expected.get_or_insert_with(|| {
            if blessing() {
                std::fs::write(&path, &actual)
                    .unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
            }
            std::fs::read_to_string(&path).unwrap_or_else(|e| {
                panic!("reading {}: {e}; FLUMMUX_BLESS=1 writes it", path.display())
            })
        });
        assert_golden(expected, &actual, &format!("`{file}`, seed {seed}"));
    }
}

/// Asserts `actual` equals `expected`, naming the first line that differs.
fn assert_golden(expected: &str, actual: &str, at: &str) {
    if expected == actual {
        return;
    }
    let line = expected
        .lines()
        .zip(actual.lines())
        .position(|(e, a)| e != a)
        .unwrap_or_else(|| expected.lines().count().min(actual.lines().count()));
    panic!(
        "{at}: differs from its golden file at line {}\n--- golden\n{expected}--- actual\n{actual}",
        line + 1
    );
}

/// Cases with no golden file, under the difference that changes their answer.
const NO_FILE: &[&str] = &[
    // X20: the cursor goes with cells that narrowing carries to the next row
    // or moves past a wide character's padding; the oracle left it behind.
    "a wide character that wrapped leaves padding",
    "padding is dropped when the wide character is overwritten",
    "the cursor in the middle of a wrapped line",
    "a wide character moves down and back up",
    // X23: margins that, cut to the screen, span fewer than two rows are
    // ignored; the oracle set an empty or one-row region and homed the cursor.
    "decstbm entirely past the screen",
    "origin mode on an empty region",
    // X27: widening joins the cursor's line onto the newest line of history
    // and brings it back on screen with the cursor; the oracle clamped the
    // cursor onto the screen first and left the line in history.
    "a deleted character moves the wrap along the row",
    // X32: in origin mode the cursor report counts the row from the region's
    // top margin; the oracle counted from the top of the screen.
    "the cursor report in origin mode",
    "a query inside a scroll region and origin mode",
    // X33: SGR 21 sets the underline and keeps bold; the oracle cleared bold.
    "sgr 1;2;3;4;7;8;9 then 21",
    // X36: clearing a whole row ends the line that wrapped onto it, so a moved
    // wrap does not come back and ED 2 counts a row of spaces as blank; the
    // oracle kept the wrap.
    "a moved wrap whose next row is cleared",
    "ed 2 after the row a blank row wrapped onto is erased",
    // X38: ED 2 moves only the rows down to the last that shows something into
    // history; the oracle counted a space in a text colour or with a wrap
    // mark, and moved one row of a blank screen into an empty history.
    "ed 2 on a blank screen",
    "ed 2 counts styled blanks",
    // X42: with a wrap pending, erasing to the end of the screen leaves the
    // character in the last column, a tab does nothing and a tab back cancels
    // the wrap; the oracle erased it, wrapped and kept the wrap. A tab in the
    // last column leaves a blank cell as it is; the oracle put a tab
    // character in it. BS and CUB step back from past the last column; the
    // oracle stepped from it.
    "ed below with a pending wrap",
    "cbt",
    "tbc",
    "tabs past the last stop",
    "backspace at the last column",
    "cub",
    "motion cancels a pending wrap",
    // X43: an emoji made of several characters is one wide cell; the oracle
    // gave each character with columns a cell of its own.
    "an emoji line",
    // X44: lines deleted from the top row are gone; the oracle moved them into
    // history.
    "deleting lines from the top row while scrolled back",
    // X46: the rows narrowing adds take the blank rows under the cursor; the
    // oracle moved the top rows into history, or lost them with none kept.
    "a long wrapped line, narrow to wide and back",
    "a long wrapped line with no history",
    "a pending wrap at the end of a line",
    "trailing blanks the cursor sits past",
    "the saved cursor",
    "the primary screen reflows behind the alternate one",
    // X47: SGR 5 and 6 set blink; the oracle ignored them.
    "sgr 5",
    "sgr 6",
    // X49: lines that leave a region below the top row go into history; the
    // oracle dropped them.
    "a region with a top margin while scrolled back",
    // X50: widening puts a saved cursor waiting to wrap on the column after its
    // character; the oracle kept the wrap.
    "a saved cursor with a wrap pending",
];

/// Runs `case`, which has no golden file, once per seed in `splits`, fed in
/// turns of `budget` cells, and asserts each dump equals the dump of the
/// same reads fed whole: the budget must not change the answer.
fn check_against_whole(case: &Case<'_>, splits: Range<u64>, budget: usize) {
    for seed in splits {
        let whole = run(case, seed, 1, WHOLE);
        let actual = run(case, seed, 1, budget);
        let what = format!("`{}` fed whole, seed {seed}", case.name);
        assert_golden(&whole, &actual, &what);
    }
}

/// Every hand-written and captured case of `feature`, of which there must
/// be at least one.
fn cases_of(feature: Feature) -> Vec<&'static Case<'static>> {
    let cases: Vec<_> = corpus::CASES
        .iter()
        .copied()
        .flatten()
        .filter(|c| c.feature == feature)
        .collect();
    assert!(!cases.is_empty(), "no cases for {feature:?}");
    cases
}

/// Checks every case of each of `features` under split seeds `splits`,
/// fed in turns of `budget` cells.
fn check_features(features: &[Feature], splits: Range<u64>, budget: usize) {
    for &feature in features {
        for case in cases_of(feature) {
            if NO_FILE.contains(&case.name) {
                check_against_whole(case, splits.clone(), budget);
            } else {
                check(case, &case.file_name(), splits.clone(), 1, budget);
            }
        }
    }
}

/// How many reads of a captured stream pass between checks.
const APP_STRIDE: usize = 64;

/// Checks every captured app stream under split seeds `splits`, fed in
/// turns of `budget` cells.
fn check_apps(splits: Range<u64>, budget: usize) {
    for case in cases_of(Feature::Apps) {
        check(case, &case.file_name(), splits.clone(), APP_STRIDE, budget);
    }
}

/// How many composed streams there are, each with its own seed.
const COMPOSED_SEEDS: u64 = 64;

/// The steps a composed stream takes.
const COMPOSED_LEN: usize = 200;

/// The golden file of the composed stream of `seed`.
fn composed_file(seed: u64) -> String {
    format!("composed-{seed:02}.txt")
}

/// Seeds of the composed streams with no golden file, by the difference that
/// changes their answer:
///
/// - X21 (25): a CBT with no tab stop left of the cursor, after TBC cleared
///   them, goes to the first column; the oracle stayed put.
/// - X23 (48 and 54): at one row they send `CSI 1;N r`, which the oracle
///   applied as a one-row region with the cursor homed.
/// - X24 (0): the stream saves the cursor, a row shrink lifts rows into
///   history, and a later restore lands on the row the saved line moved to;
///   the oracle kept the saved row and only clamped it.
/// - X51 (22 and 33): with nothing saved, a restore after rows came back from
///   history goes to the top left; the oracle had moved that place down with
///   the lines.
/// - X42 (the rest): they tab, or tab back, with a wrap pending or in the
///   last column; the oracle wrapped, kept the wrap or put a tab character in
///   the cell.
const NO_FILE_COMPOSED: &[u64] = &[25, 48, 54, 0, 22, 33, 3, 9, 10, 29, 34, 35, 49];

/// Checks every composed stream, each split by its own seed and fed in
/// turns of `budget` cells.
fn check_composed(budget: usize) {
    for seed in 0..COMPOSED_SEEDS {
        let steps = seed::compose(seed, COMPOSED_LEN);
        let case = Case {
            name: "composed",
            feature: Feature::Composed,
            size: seed::COMPOSED_SIZE,
            history: 30,
            steps: &steps,
        };
        if NO_FILE_COMPOSED.contains(&seed) {
            check_against_whole(&case, seed..seed + 1, budget);
        } else {
            check(&case, &composed_file(seed), seed..seed + 1, 1, budget);
        }
    }
}

/// Asserts what every snapshot must hold: within each row, every `Wide`
/// is followed by its `WideSpacer` and every spacer follows a `Wide`; no
/// cell has more than [`MAX_ZEROWIDTH`] marks; the cursor is on the grid.
/// `at` says where in a case this is.
pub(super) fn assert_invariants(s: &Snapshot, at: &str) {
    let cols = usize::from(s.size.cols);
    assert_eq!(s.cells.len(), s.size.area(), "{at}: cell count");
    for (r, row) in s.cells.chunks(cols).enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let next = row.get(c + 1).map(|n| n.width);
            let prev = c.checked_sub(1).map(|p| row[p].width);
            match cell.width {
                CellWidth::Wide => assert_eq!(
                    next,
                    Some(CellWidth::WideSpacer),
                    "{at}: Wide at ({r}, {c}) has no spacer\n{}",
                    rows(s)
                ),
                CellWidth::WideSpacer => assert_eq!(
                    prev,
                    Some(CellWidth::Wide),
                    "{at}: spacer at ({r}, {c}) has no Wide\n{}",
                    rows(s)
                ),
                CellWidth::Normal => {}
            }
            assert!(
                cell.zerowidth.len() <= MAX_ZEROWIDTH,
                "{at}: ({r}, {c}) has {} marks",
                cell.zerowidth.len()
            );
        }
    }
    assert!(
        s.cursor.row < s.size.rows && s.cursor.col < s.size.cols,
        "{at}: cursor {:?} off a {:?} grid",
        s.cursor,
        s.size
    );
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use flummux_protocol::{Cursor, CursorStyle, TermModes};

    use super::*;

    /// A 2 by 2 snapshot with a `Wide` at the end of the first row and its
    /// spacer at the start of the second.
    fn split_wide() -> Snapshot {
        let wide = Cell {
            ch: '中',
            width: CellWidth::Wide,
            ..Cell::blank()
        };
        let spacer = Cell {
            width: CellWidth::WideSpacer,
            ..Cell::blank()
        };
        Snapshot {
            size: Size::new(2, 2),
            cells: vec![Cell::blank(), wide, spacer, Cell::blank()],
            cursor: Cursor {
                row: 0,
                col: 0,
                visible: true,
                style: CursorStyle::default(),
            },
            modes: TermModes::default(),
        }
    }

    /// Text, cursor motion, editing, regions, character sets and SGR.
    const BASICS: &[Feature] = &[
        Feature::Text,
        Feature::Cursor,
        Feature::Edit,
        Feature::Region,
        Feature::Charset,
        Feature::Sgr,
    ];

    /// Modes, replies and the alternate screen.
    const MODES: &[Feature] = &[Feature::Modes, Feature::Replies, Feature::AltScreen];

    #[test]
    fn text_cursor_edit_regions_charsets_and_sgr_match_their_goldens() {
        check_features(BASICS, 0..8, WHOLE);
    }

    #[test]
    fn modes_and_replies_match_their_goldens() {
        check_features(MODES, 0..8, WHOLE);
    }

    #[test]
    fn scrollback_matches_its_goldens() {
        check_features(&[Feature::Scrollback], 0..8, WHOLE);
    }

    #[test]
    fn resize_matches_its_goldens() {
        check_features(&[Feature::Resize], 0..8, WHOLE);
    }

    #[test]
    fn apps_match_their_goldens() {
        check_apps(0..2, WHOLE);
    }

    #[test]
    fn composed_streams_match_their_goldens() {
        check_composed(WHOLE);
    }

    #[test]
    fn every_case_matches_its_golden_fed_one_cell_per_turn() {
        for features in [BASICS, MODES, &[Feature::Scrollback], &[Feature::Resize]] {
            check_features(features, 0..1, 1);
        }
        check_apps(0..1, 1);
        check_composed(1);
    }

    #[test]
    fn every_golden_file_belongs_to_exactly_one_case() {
        let names: Vec<String> = corpus::CASES
            .iter()
            .copied()
            .flatten()
            .filter(|case| !NO_FILE.contains(&case.name))
            .map(Case::file_name)
            .chain(
                (0..COMPOSED_SEEDS)
                    .filter(|&seed| !NO_FILE_COMPOSED.contains(&seed))
                    .map(composed_file),
            )
            .collect();
        let unique: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(unique.len(), names.len(), "two cases share a golden file");
        let on_disk: Vec<String> = std::fs::read_dir(golden_dir())
            .expect("the golden directory is readable")
            .map(|entry| entry.expect("a readable entry").path())
            .filter(|path| path.extension().is_some_and(|e| e == "txt"))
            .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
            .collect();
        let on_disk: BTreeSet<&str> = on_disk.iter().map(String::as_str).collect();
        assert_eq!(
            on_disk, unique,
            "golden files without a case, or cases without one"
        );
    }

    #[test]
    #[should_panic(expected = "has no spacer")]
    fn invariants_reject_a_wide_char_split_across_rows() {
        assert_invariants(&split_wide(), "test");
    }

    #[test]
    #[should_panic(expected = "off a")]
    fn invariants_reject_a_cursor_off_the_grid() {
        let mut s = TermScreen::new(Size::new(2, 2), 0).snapshot();
        s.cursor.col = 2;
        assert_invariants(&s, "test");
    }
}
