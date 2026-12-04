//! Differential tests: identical byte streams go to `AlacrittyScreen`, the
//! oracle, and to `TermScreen`, and the two must agree on everything a
//! caller can observe: the snapshot, the replies, the pane modes and the
//! scroll position.

mod corpus;
mod seed;

use std::fmt::Write as _;

use flummux_protocol::{CellWidth, MAX_ZEROWIDTH, Size};

use super::term::TermScreen;
use super::{AlacrittyScreen, Screen, Snapshot};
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

/// One thing done to both screens.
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

/// A named sequence of steps run on a fresh pair of screens.
#[derive(Debug)]
pub(super) struct Case<'a> {
    /// Shown on failure.
    pub(super) name: &'static str,
    /// The group it belongs to.
    pub(super) feature: Feature,
    /// Starting size, columns by rows.
    pub(super) size: (u16, u16),
    /// Lines of history kept.
    pub(super) history: usize,
    /// What is done, in order.
    pub(super) steps: &'a [Step],
    /// Whether its feeds are kept out of composed streams, as
    /// [`seed::compose`] describes.
    pub(super) alone: bool,
}

impl Case<'_> {
    /// This case, with its feeds kept out of composed streams.
    pub(super) const fn alone(self) -> Self {
        Case {
            alone: true,
            ..self
        }
    }
}

/// The oracle and the screen under test, driven in lockstep.
struct Pair {
    oracle: AlacrittyScreen,
    subject: TermScreen,
    oracle_replies: Vec<u8>,
    subject_replies: Vec<u8>,
}

impl Pair {
    fn new(case: &Case<'_>) -> Pair {
        let size = Size::new(case.size.0, case.size.1);
        Pair {
            oracle: AlacrittyScreen::new(size, case.history),
            subject: TermScreen::new(size, case.history),
            oracle_replies: Vec::new(),
            subject_replies: Vec::new(),
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.oracle_replies.extend(self.oracle.feed(bytes));
        self.subject_replies.extend(self.subject.feed(bytes));
    }

    /// Asserts the four observables agree, and that the subject's snapshot
    /// keeps its invariants. `at` says where in the case this is.
    fn check(&mut self, at: &str) {
        let expected = self.oracle.snapshot();
        let actual = self.subject.snapshot();
        assert_invariants(&actual);
        assert!(
            expected == actual,
            "{at}: snapshots differ\n{}",
            diff(&expected, &actual)
        );
        assert_eq!(
            std::mem::take(&mut self.oracle_replies),
            std::mem::take(&mut self.subject_replies),
            "{at}: replies differ"
        );
        assert_eq!(
            self.oracle.pane_modes(),
            self.subject.pane_modes(),
            "{at}: pane modes differ"
        );
        assert_eq!(
            self.oracle.scroll_position(),
            self.subject.scroll_position(),
            "{at}: scroll positions differ"
        );
    }
}

/// Runs `case` on both screens with reads split by `seed`, checking after
/// every `stride`th read, at the end of each feed and after every other
/// step.
pub(super) fn run_case(case: &Case<'_>, seed: u64, stride: usize) {
    let mut pair = Pair::new(case);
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
                let chunks = seed::split(bytes, &mut rng);
                for (n, chunk) in chunks.iter().enumerate() {
                    pair.feed(chunk);
                    if (n + 1) % stride == 0 {
                        pair.check(&at(&format!(", read {n} {chunk:?}")));
                    }
                }
                pair.check(&at(", end of feed"));
            }
            Step::Scroll(lines) => {
                pair.oracle.scroll(*lines);
                pair.subject.scroll(*lines);
                pair.check(&at(&format!(", scroll {lines}")));
            }
            Step::ResetScroll => {
                pair.oracle.reset_scroll();
                pair.subject.reset_scroll();
                pair.check(&at(", reset scroll"));
            }
            Step::Resize(cols, rows) => {
                let size = Size::new(*cols, *rows);
                pair.oracle.resize(size);
                pair.subject.resize(size);
                pair.check(&at(&format!(", resize to {cols}x{rows}")));
            }
        }
    }
}

/// Every case of `feature`, of which there must be at least one.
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

/// Runs every case of `feature` under seeds `0..8`.
pub(super) fn run_feature(feature: Feature) {
    for case in cases_of(feature) {
        for seed in 0..8 {
            run_case(case, seed, 1);
        }
    }
}

/// Asserts what every snapshot must hold: within each row, every `Wide`
/// is followed by its `WideSpacer` and every spacer follows a `Wide`; no
/// cell has more than [`MAX_ZEROWIDTH`] marks; the cursor is on the grid.
pub(super) fn assert_invariants(s: &Snapshot) {
    let cols = usize::from(s.size.cols);
    assert_eq!(s.cells.len(), s.size.area(), "cell count");
    for (r, row) in s.cells.chunks(cols).enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let next = row.get(c + 1).map(|n| n.width);
            let prev = c.checked_sub(1).map(|p| row[p].width);
            match cell.width {
                CellWidth::Wide => assert_eq!(
                    next,
                    Some(CellWidth::WideSpacer),
                    "Wide at ({r}, {c}) has no spacer\n{}",
                    dump(s)
                ),
                CellWidth::WideSpacer => assert_eq!(
                    prev,
                    Some(CellWidth::Wide),
                    "spacer at ({r}, {c}) has no Wide\n{}",
                    dump(s)
                ),
                CellWidth::Normal => {}
            }
            assert!(
                cell.zerowidth.len() <= MAX_ZEROWIDTH,
                "({r}, {c}) has {} marks",
                cell.zerowidth.len()
            );
        }
    }
    assert!(
        s.cursor.row < s.size.rows && s.cursor.col < s.size.cols,
        "cursor {:?} off a {:?} grid",
        s.cursor,
        s.size
    );
}

/// The text of `s`, a row per line between bars, then the cursor.
fn dump(s: &Snapshot) -> String {
    let mut out = String::new();
    for row in s.cells.chunks(usize::from(s.size.cols)) {
        out.push('|');
        for cell in row {
            if cell.width != CellWidth::WideSpacer {
                out.push(cell.ch);
                out.extend(&cell.zerowidth);
            }
        }
        out.push_str("|\n");
    }
    let _ = write!(out, "cursor {:?}, modes {:?}", s.cursor, s.modes);
    out
}

/// Both snapshots, and the first cell where they differ.
fn diff(expected: &Snapshot, actual: &Snapshot) -> String {
    let mut out = format!("oracle:\n{}\nsubject:\n{}\n", dump(expected), dump(actual));
    let cols = usize::from(expected.size.cols.max(1));
    let first = expected
        .cells
        .iter()
        .zip(&actual.cells)
        .position(|(e, a)| e != a);
    if let Some(i) = first {
        let _ = write!(
            out,
            "first differing cell ({}, {}):\n  oracle  {:?}\n  subject {:?}",
            i / cols,
            i % cols,
            expected.cells[i],
            actual.cells[i]
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Cell, Cursor, TermModes};

    use super::*;

    /// How many reads of a captured stream pass between checks.
    const APP_STRIDE: usize = 64;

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
            },
            modes: TermModes::default(),
        }
    }

    /// Runs every case of each of `features` against the oracle.
    fn match_the_oracle(features: &[Feature]) {
        for &feature in features {
            run_feature(feature);
        }
    }

    #[test]
    fn text_cursor_edit_regions_charsets_and_sgr_match_the_oracle() {
        match_the_oracle(&[
            Feature::Text,
            Feature::Cursor,
            Feature::Edit,
            Feature::Region,
            Feature::Charset,
            Feature::Sgr,
        ]);
    }

    #[test]
    fn modes_and_replies_match_the_oracle() {
        match_the_oracle(&[Feature::Modes, Feature::Replies, Feature::AltScreen]);
    }

    #[test]
    fn scrollback_matches_the_oracle() {
        run_feature(Feature::Scrollback);
    }

    #[test]
    fn resize_matches_the_oracle() {
        run_feature(Feature::Resize);
    }

    #[test]
    fn apps_match_the_oracle() {
        for case in cases_of(Feature::Apps) {
            for seed in 0..2 {
                run_case(case, seed, APP_STRIDE);
            }
        }
    }

    #[test]
    fn composed_streams_match_the_oracle() {
        for seed in 0..64 {
            let steps = seed::compose(seed, 200);
            let case = Case {
                name: "composed",
                feature: Feature::Composed,
                size: seed::COMPOSED_SIZE,
                history: 30,
                steps: &steps,
                alone: true,
            };
            run_case(&case, seed, 1);
        }
    }

    #[test]
    #[should_panic(expected = "has no spacer")]
    fn invariants_reject_a_wide_char_split_across_rows() {
        assert_invariants(&split_wide());
    }

    #[test]
    #[should_panic(expected = "off a")]
    fn invariants_reject_a_cursor_off_the_grid() {
        let mut s = TermScreen::new(Size::new(2, 2), 0).snapshot();
        s.cursor.col = 2;
        assert_invariants(&s);
    }
}
