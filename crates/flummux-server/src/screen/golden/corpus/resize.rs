//! Cases for size changes: reflow of wrapped lines and wide characters,
//! the cursor, history, the alternate screen and the scrolled-back view.
//!
//! Every size keeps at least two columns (X2). No case widens the screen
//! while the cursor sits on a wrapped line with content below it and
//! history above (X16): either the rows below the cursor are blank or
//! there is no history. Nor does any case remove a row that a wrapped
//! line continues onto, by cutting rows, IL, DL or scrolling a region,
//! while that line could later rejoin (X17).
//!
//! One case, "resizing while scrolled back", changes the width with the
//! view back, where alacritty kept the bottom line and flummux-term keeps
//! the top one (X26). It returns to the live screen before its last step,
//! so its file, written from alacritty, still holds.
//!
//! One case, "a deleted character moves the wrap along the row", narrows
//! with the cursor on the top row and widens again. The cursor's line
//! rejoins the newest line of history, which alacritty left there and
//! flummux-term brings back with the cursor (X27), so it has no file.
//!
//! One case, "a moved wrap whose next row is cleared", narrows after ED 2.
//! alacritty brought the wrap back, and flummux-term ended it with the clear
//! (X36), so it has no file.

use super::{Case, Feature, Step};

/// A resize case starting at `size` and keeping `history` lines.
const fn resize(
    name: &'static str,
    size: (u16, u16),
    history: usize,
    steps: &'static [Step],
) -> Case<'static> {
    Case {
        name,
        feature: Feature::Resize,
        size,
        history,
        steps,
    }
}

/// Thirty-five characters, three and a half rows of ten.
macro_rules! long_line {
    () => {
        "abcdefghijABCDEFGHIJklmnopqrstKLMNO"
    };
}

/// Fifteen numbered lines ended by CR LF.
macro_rules! fifteen_lines {
    () => {
        concat!(
            "l00\r\nl01\r\nl02\r\nl03\r\nl04\r\nl05\r\nl06\r\nl07\r\n",
            "l08\r\nl09\r\nl10\r\nl11\r\nl12\r\nl13\r\nl14\r\n"
        )
    };
}

/// Resize cases.
pub(super) const RESIZE: &[Case<'static>] = &[
    resize(
        "a long wrapped line, narrow to wide and back",
        (10, 5),
        20,
        &[
            Step::Feed(long_line!().as_bytes()),
            Step::Resize(20, 5),
            Step::Resize(7, 5),
            Step::Resize(13, 5),
            Step::Resize(4, 5),
            Step::Resize(3, 5),
            Step::Resize(9, 5),
            Step::Resize(10, 5),
            Step::Feed(b"!\r\nnext"),
        ],
    ),
    resize(
        "a long wrapped line with no history",
        (10, 5),
        0,
        &[
            Step::Feed(concat!("top\r\n", long_line!()).as_bytes()),
            Step::Resize(4, 5),
            Step::Resize(20, 5),
            Step::Resize(10, 5),
        ],
    ),
    resize(
        "lines that do not wrap are cut and padded",
        (10, 5),
        10,
        &[
            Step::Feed(b"0123456789\r\nabcdefghij\r\nshort"),
            Step::Resize(5, 5),
            Step::Resize(12, 5),
            Step::Resize(10, 5),
        ],
    ),
    resize(
        "wide characters straddling the new edge",
        (10, 5),
        10,
        &[
            Step::Feed("abc中文字e中\u{4e00}xy中".as_bytes()),
            Step::Resize(9, 5),
            Step::Resize(8, 5),
            Step::Resize(7, 5),
            Step::Resize(5, 5),
            Step::Resize(3, 5),
            Step::Resize(2, 5),
            Step::Resize(11, 5),
            Step::Resize(10, 5),
            Step::Feed("中".as_bytes()),
        ],
    ),
    resize(
        "a wide character that wrapped leaves padding",
        (10, 4),
        10,
        &[
            Step::Feed("abcdefghi中j\r\n\x1b[41mabcdefghi中\x1b[0m".as_bytes()),
            Step::Resize(11, 4),
            Step::Resize(10, 4),
            Step::Resize(12, 4),
            Step::Resize(9, 4),
            Step::Resize(10, 4),
        ],
    ),
    resize(
        "padding is dropped when the wide character is overwritten",
        (10, 4),
        10,
        &[
            Step::Feed("abcdefghi中j\x1b[2;1Hx".as_bytes()),
            Step::Resize(12, 4),
            Step::Resize(10, 4),
        ],
    ),
    resize(
        "the cursor in the middle of a wrapped line",
        (10, 5),
        0,
        &[
            Step::Feed(concat!(long_line!(), "\x1b[2;5H").as_bytes()),
            Step::Resize(15, 5),
            Step::Feed(b"*"),
            Step::Resize(6, 5),
            Step::Feed(b"+"),
            Step::Resize(4, 5),
            Step::Resize(25, 5),
            Step::Feed(b"#"),
        ],
    ),
    resize(
        "the cursor at the bottom of a wrapped line with history above",
        (10, 4),
        20,
        &[
            Step::Feed(concat!(fifteen_lines!(), long_line!(), "\x1b[4;3H").as_bytes()),
            Step::Resize(15, 4),
            Step::Feed(b"*"),
            Step::Resize(30, 4),
            Step::Resize(6, 4),
            Step::Feed(b"+"),
        ],
    ),
    resize(
        "a pending wrap at the end of a line",
        (10, 4),
        10,
        &[
            Step::Feed(b"0123456789"),
            Step::Resize(12, 4),
            Step::Feed(b"x"),
            Step::Feed(b"\r\nabcdefghijkl"),
            Step::Resize(5, 4),
            Step::Feed(b"y"),
            Step::Resize(10, 4),
            Step::Feed(b"\r\n0123456789"),
            Step::Resize(4, 4),
            Step::Feed(b"z"),
        ],
    ),
    resize(
        "a pending wrap on the last row",
        (10, 3),
        10,
        &[
            Step::Feed(b"a\r\nb\r\n0123456789"),
            Step::Resize(20, 3),
            Step::Resize(5, 3),
            Step::Resize(10, 3),
            Step::Feed(b"x"),
        ],
    ),
    resize(
        "trailing blanks the cursor sits past",
        (10, 4),
        0,
        &[
            Step::Feed(b"abc     "),
            Step::Resize(5, 4),
            Step::Feed(b"x"),
            Step::Resize(3, 4),
            Step::Resize(10, 4),
        ],
    ),
    resize(
        "fewer rows with the cursor at the bottom",
        (10, 5),
        10,
        &[
            Step::Feed(b"r1\r\nr2\r\nr3\r\nr4\r\nr5"),
            Step::Resize(10, 3),
            Step::Resize(10, 1),
            Step::Resize(10, 5),
            Step::Feed(b"!"),
        ],
    ),
    resize(
        "fewer rows with the cursor at the top",
        (10, 5),
        10,
        &[
            Step::Feed(b"r1\r\nr2\r\nr3\r\nr4\r\nr5\x1b[H"),
            Step::Resize(10, 3),
            Step::Resize(10, 5),
            Step::Feed(b"!"),
        ],
    ),
    resize(
        "fewer rows with no history",
        (10, 5),
        0,
        &[
            Step::Feed(b"r1\r\nr2\r\nr3\r\nr4\r\nr5"),
            Step::Resize(10, 2),
            Step::Resize(10, 6),
        ],
    ),
    resize(
        "more rows pull lines back from history",
        (10, 4),
        20,
        &[
            Step::Feed(fifteen_lines!().as_bytes()),
            Step::Resize(10, 8),
            Step::Resize(10, 20),
            Step::Resize(10, 3),
            Step::Feed(b"end"),
        ],
    ),
    resize(
        "more rows and more columns at once",
        (10, 4),
        20,
        &[
            Step::Feed(concat!(fifteen_lines!(), long_line!()).as_bytes()),
            Step::Resize(20, 8),
            Step::Resize(6, 3),
            Step::Resize(10, 4),
        ],
    ),
    resize(
        "a full history loses its oldest lines when lines split",
        (10, 3),
        4,
        &[
            Step::Feed(
                concat!(
                    "aaaaaaaaaabbbbbbbbbb\r\n",
                    "ccccccccccdddddddddd\r\n",
                    "eeeeeeeeeeffffffffff\r\n",
                    "x"
                )
                .as_bytes(),
            ),
            Step::Resize(4, 3),
            Step::Resize(10, 3),
        ],
    ),
    resize(
        "the saved cursor",
        (10, 5),
        10,
        &[
            Step::Feed(b"abc\x1b[4;9H\x1b7\x1b[H0123456789x"),
            Step::Resize(5, 3),
            Step::Feed(b"\x1b8*"),
            Step::Resize(10, 6),
            Step::Feed(b"\x1b8+"),
        ],
    ),
    resize(
        "a saved cursor with a wrap pending",
        (10, 4),
        0,
        &[
            Step::Feed(b"0123456789\x1b7\r\n"),
            Step::Resize(12, 4),
            Step::Feed(b"\x1b8x"),
        ],
    ),
    resize(
        "tab stops",
        (16, 3),
        0,
        &[
            Step::Feed(b"\x1b[3g\x1b[1;4H\x1bH\x1b[1;12H\x1bH\r"),
            Step::Resize(10, 3),
            Step::Feed(b"\ta\tb\tc"),
            Step::Resize(30, 3),
            Step::Feed(b"\r\n\ta\tb\tc\td\te"),
        ],
    ),
    resize(
        "the scroll region becomes the whole screen",
        (10, 5),
        0,
        &[
            Step::Feed(b"r1\r\nr2\r\nr3\r\nr4\r\nr5\x1b[2;3r"),
            Step::Resize(10, 4),
            Step::Feed(b"\x1b[4;1H\nx"),
        ],
    ),
    resize(
        "the alternate screen is cut and padded",
        (10, 4),
        10,
        &[
            Step::Feed(concat!("\x1b[?1049h", "abcdefghij", "klmno中\x1b[3;1Hdeep").as_bytes()),
            Step::Resize(6, 4),
            Step::Resize(12, 4),
            Step::Resize(12, 2),
            Step::Resize(10, 4),
            Step::Feed(b"!"),
        ],
    ),
    resize(
        "the primary screen reflows behind the alternate one",
        (10, 4),
        10,
        &[
            Step::Feed(concat!("p1\r\n", long_line!(), "\x1b[?1049halt").as_bytes()),
            Step::Resize(5, 3),
            Step::Resize(20, 6),
            Step::Feed(b"\x1b[?1049l"),
            Step::Resize(10, 4),
            Step::Feed(b"!"),
        ],
    ),
    resize(
        "a wrap pending on the alternate screen",
        (10, 4),
        0,
        &[
            Step::Feed(b"\x1b[?1049h0123456789"),
            Step::Resize(12, 4),
            Step::Feed(b"x"),
            Step::Feed(b"\x1b[1;1H0123456789ab"),
            Step::Resize(6, 4),
            Step::Feed(b"y"),
        ],
    ),
    resize(
        "resizing while scrolled back",
        (10, 5),
        20,
        &[
            Step::Feed(concat!(fifteen_lines!(), fifteen_lines!(), long_line!()).as_bytes()),
            Step::Scroll(6),
            Step::Resize(10, 3),
            Step::Resize(10, 8),
            Step::Resize(4, 8),
            Step::Resize(20, 8),
            Step::Scroll(99),
            Step::Resize(10, 5),
            Step::Scroll(-3),
            Step::Resize(3, 2),
            Step::ResetScroll,
            Step::Resize(10, 5),
        ],
    ),
    resize(
        "two by one and back",
        (10, 5),
        10,
        &[
            Step::Feed(concat!("ab中\r\n", long_line!()).as_bytes()),
            Step::Resize(2, 1),
            Step::Feed(b"x"),
            Step::Resize(10, 5),
            Step::Feed(b"y"),
        ],
    ),
    resize(
        "a wide character moves down and back up",
        (10, 3),
        10,
        &[
            Step::Feed("\r\n\r\nabc中".as_bytes()),
            Step::Resize(4, 3),
            Step::Resize(10, 3),
            Step::Feed(b"x"),
        ],
    ),
    resize(
        "a deleted character moves the wrap along the row",
        (10, 4),
        10,
        &[
            Step::Feed(b"abcdefghijKLM\x1b[1;3H\x1b[P"),
            Step::Resize(5, 4),
            Step::Resize(10, 4),
            Step::Resize(20, 4),
        ],
    ),
    resize(
        "a moved wrap whose next row is cleared",
        (10, 4),
        10,
        &[
            Step::Feed(b"abcdefghij     \x1b[1;3H\x1b[P\x1b[2J"),
            Step::Resize(8, 4),
        ],
    ),
    resize(
        "an inserted blank pushes the wrap off the row",
        (10, 4),
        10,
        &[
            Step::Feed(b"abcdefghijKLM\x1b[1;3H\x1b[@\x1b[4;1H"),
            Step::Resize(20, 4),
            Step::Resize(5, 4),
        ],
    ),
    resize(
        "erasing the wrapped cell ends the row",
        (10, 4),
        10,
        &[
            Step::Feed(b"abcdefghijKLM\x1b[1;10H\x1b[X\x1b[4;1H"),
            Step::Resize(20, 4),
        ],
    ),
    resize(
        "erasing before the wrapped cell keeps the wrap",
        (10, 4),
        10,
        &[
            Step::Feed(b"abcdefghijKLM\x1b[1;3H\x1b[2X\x1b[4;1H"),
            Step::Resize(20, 4),
        ],
    ),
    resize(
        "writing the wrapped cell ends the row",
        (10, 4),
        10,
        &[
            Step::Feed(b"abcdefghijKLM\x1b[1;10HZ\x1b[4;1H"),
            Step::Resize(20, 4),
        ],
    ),
    resize(
        "a row that wraps twice after a deletion",
        (10, 4),
        10,
        &[
            Step::Feed(b"abcdefghijKLM\x1b[1;3H\x1b[P\x1b[1;10HYZ\x1b[4;1H"),
            Step::Resize(5, 4),
            Step::Resize(20, 4),
        ],
    ),
    resize(
        "a deleted character moves the padding along the row",
        (10, 4),
        10,
        &[
            Step::Feed("abcdefghi中j\x1b[1;3H\x1b[P\x1b[4;1H".as_bytes()),
            Step::Resize(12, 4),
            Step::Resize(9, 4),
        ],
    ),
    resize(
        "the same size changes nothing",
        (10, 4),
        0,
        &[
            Step::Feed(b"0123456789"),
            Step::Resize(10, 4),
            Step::Feed(b"x"),
        ],
    ),
];
