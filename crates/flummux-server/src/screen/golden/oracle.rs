//! The golden files are `AlacrittyScreen`'s answers: it matches every one
//! at the split they were written from.

use std::ops::Range;

use flummux_protocol::Size;

use super::super::Screen;
use super::super::alacritty::AlacrittyScreen;
use super::{Feature, check, check_apps, check_composed, corpus};

/// The split seed the golden files were written from. Other seeds can end
/// a read inside a character that the next read completes, and there the
/// oracle drops what follows it (X19).
const BLESS_SPLIT: Range<u64> = 0..1;

/// An `AlacrittyScreen`.
fn alacritty_screen(size: Size, history: usize) -> Box<dyn Screen> {
    Box::new(AlacrittyScreen::new(size, history))
}

#[test]
fn the_oracle_matches_every_golden_file() {
    let hand_written = corpus::CASES
        .iter()
        .copied()
        .flatten()
        .filter(|c| c.feature != Feature::Apps);
    for case in hand_written {
        check(alacritty_screen, case, &case.file_name(), BLESS_SPLIT, 1);
    }
    check_apps(alacritty_screen, &BLESS_SPLIT);
    check_composed(alacritty_screen);
}
