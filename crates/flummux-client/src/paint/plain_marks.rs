//! The marks that host terminals agree take no columns.

use std::ops::RangeInclusive;

/// Shows nothing itself: only a character after it may take columns.
const ZERO_WIDTH_JOINER: char = '\u{200d}';

/// The marks of the scripts in wide use that width tables agree take no
/// columns: Unicode's nonspacing marks, the vowels and finals of Hangul
/// syllables, and the tags of a flag. Left out is what some table gives
/// columns, such as the soft hyphen, the emoji selector and the vowel signs
/// drawn beside their letter. The letters between the marks of a script are
/// in its range: a cell holds one as a mark only after a zero-width joiner.
const NO_COLUMNS: [RangeInclusive<char>; 34] = [
    '\u{300}'..='\u{5c7}', // Latin, Greek, Cyrillic, Hebrew
    '\u{610}'..='\u{61a}', // Arabic
    '\u{64b}'..='\u{6ed}',
    '\u{711}'..='\u{85b}', // Syriac, Thaana, N'Ko
    '\u{897}'..='\u{8e1}', // Arabic
    '\u{8e3}'..='\u{9bc}', // Devanagari
    '\u{9c1}'..='\u{9cd}', // Bengali
    '\u{9e2}'..='\u{b3c}', // Gurmukhi, Gujarati
    '\u{b3f}'..='\u{b4d}', // Odia
    '\u{b55}'..='\u{b56}',
    '\u{b62}'..='\u{b82}',
    '\u{bc0}'..='\u{bcd}', // Tamil
    '\u{c00}'..='\u{cbf}', // Telugu
    '\u{cc6}'..='\u{cc6}', // Kannada
    '\u{ccc}'..='\u{ccd}',
    '\u{ce2}'..='\u{d3c}',
    '\u{d41}'..='\u{d4d}', // Malayalam
    '\u{d62}'..='\u{dca}',
    '\u{dd2}'..='\u{dd6}',   // Sinhala
    '\u{e31}'..='\u{109d}',  // Thai, Lao, Tibetan, Myanmar
    '\u{1160}'..='\u{11ff}', // Hangul
    '\u{135d}'..='\u{135f}', // Ethiopic
    '\u{17b4}'..='\u{17dd}', // Khmer
    '\u{1ab0}'..='\u{1add}', // Combining diacritics
    '\u{1ae0}'..='\u{1aeb}',
    '\u{1dc0}'..='\u{1dff}',
    '\u{20d0}'..='\u{20f0}',
    '\u{302a}'..='\u{302d}', // Chinese, Japanese
    '\u{3099}'..='\u{309a}',
    '\u{a66f}'..='\u{a69f}',   // Cyrillic
    '\u{fe00}'..='\u{fe0e}',   // Variation selectors but the emoji selector
    '\u{fe20}'..='\u{fe2f}',   // Combining half marks
    '\u{e0020}'..='\u{e007f}', // Tags
    '\u{e0100}'..='\u{e01ef}', // Variants of Chinese characters
];

/// Whether host terminals agree that `marks`, in the order they follow their
/// character, take no columns. A mark that is not in [`NO_COLUMNS`] counts as
/// one that may take some.
pub(super) fn take_no_columns(marks: &[char]) -> bool {
    let marks = match marks {
        [before @ .., ZERO_WIDTH_JOINER] => before,
        _ => marks,
    };
    marks
        .iter()
        .all(|mark| NO_COLUMNS.iter().any(|range| range.contains(mark)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_marks_known_to_take_no_columns_are_plain() {
        let plain = [
            "\u{301}",
            "\u{5b0}",
            "\u{64e}\u{651}",
            "\u{941}",
            "\u{9cd}",
            "\u{bcd}",
            "\u{e34}\u{e48}",
            "\u{1161}\u{11ab}",
            "\u{17d2}",
            "\u{3099}",
            "\u{fe0e}",
            "\u{e0100}",
            "\u{e0067}\u{e0062}\u{e007f}",
            "\u{200d}",
            "\u{301}\u{200d}",
        ];
        let others = [
            "\u{ad}",
            "\u{9be}",
            "\u{bbe}",
            "\u{cd5}",
            "\u{d4e}",
            "\u{302e}",
            "\u{a8fa}",
            "\u{fe0f}",
            "\u{ffa0}",
            "\u{16ff0}",
            "\u{1f1e6}",
            "\u{1f3fb}",
            "\u{301}\u{ad}",
            "\u{200d}\u{647}",
            "\u{200d}\u{301}",
        ];
        for (cases, expected) in [(plain, true), (others, false)] {
            for marks in cases {
                let marks: Vec<char> = marks.chars().collect();
                assert_eq!(take_no_columns(&marks), expected, "{marks:?}");
            }
        }
    }
}
