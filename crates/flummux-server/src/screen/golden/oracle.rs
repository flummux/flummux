//! The golden files are `AlacrittyScreen`'s answers: it matches every one
//! at the split they were written from.

use std::ops::Range;

use flummux_protocol::Size;

use super::super::AlacrittyScreen;
use super::super::Screen;
use super::{Backend, Feature, check, check_apps, check_composed, corpus};

/// The split seed the golden files were written from. Other seeds can end
/// a read inside a character that the next read completes, and there the
/// oracle drops what follows it (X19).
const BLESS_SPLIT: Range<u64> = 0..1;

/// An `AlacrittyScreen`.
fn alacritty_screen(size: Size, history: usize) -> Box<dyn Screen> {
    Box::new(AlacrittyScreen::new(size, history))
}

/// The oracle, whose answers are checked against the golden files and
/// never written to them.
const ORACLE: Backend = Backend {
    new: alacritty_screen,
    blesses: false,
};

const _: () = assert!(!ORACLE.blesses, "the oracle must never bless");

#[test]
fn the_oracle_matches_every_golden_file() {
    let hand_written = corpus::CASES
        .iter()
        .copied()
        .flatten()
        .filter(|c| c.feature != Feature::Apps);
    for case in hand_written {
        check(ORACLE, case, &case.file_name(), BLESS_SPLIT, 1);
    }
    check_apps(ORACLE, &BLESS_SPLIT);
    check_composed(ORACLE);
}
