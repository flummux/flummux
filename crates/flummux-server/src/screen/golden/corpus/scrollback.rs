//! Cases for history and the scrolled-back view.
//!
//! A scroll region with a top margin while the view is scrolled back is
//! kept far from a full history (X5). RIS is followed by ED 3 in its step,
//! because the oracle's RIS dropped the history (X37). ED 3, alone or after
//! RIS, ends its step: the oracle re-anchors the view once per read, and
//! output after it in the same read would move it by lines counted before
//! it ran.

use super::{Case, Feature, Step};

/// Ten numbered lines, `line $d0` to `line $d9`, each ended by CR LF.
macro_rules! ten_lines {
    ($d:literal) => {
        concat!(
            "line ",
            $d,
            "0\r\nline ",
            $d,
            "1\r\nline ",
            $d,
            "2\r\nline ",
            $d,
            "3\r\nline ",
            $d,
            "4\r\nline ",
            $d,
            "5\r\nline ",
            $d,
            "6\r\nline ",
            $d,
            "7\r\nline ",
            $d,
            "8\r\nline ",
            $d,
            "9\r\n"
        )
    };
}

/// A hundred numbered lines, `line 00` to `line 99`.
const HUNDRED: &[u8] = concat!(
    ten_lines!("0"),
    ten_lines!("1"),
    ten_lines!("2"),
    ten_lines!("3"),
    ten_lines!("4"),
    ten_lines!("5"),
    ten_lines!("6"),
    ten_lines!("7"),
    ten_lines!("8"),
    ten_lines!("9")
)
.as_bytes();

/// Twenty numbered lines, `line 00` to `line 19`.
const TWENTY: &[u8] = concat!(ten_lines!("0"), ten_lines!("1")).as_bytes();

/// A scrollback case on a 10 x 5 screen keeping `history` lines.
const fn scrollback(name: &'static str, history: usize, steps: &'static [Step]) -> Case<'static> {
    Case {
        name,
        feature: Feature::Scrollback,
        size: (10, 5),
        history,
        steps,
    }
}

/// A hundred lines, then the view moved every way it can be, with output
/// arriving while it is back.
const HUNDRED_AND_SCROLLS: &[Step] = &[
    Step::Feed(HUNDRED),
    Step::Scroll(3),
    Step::Scroll(-1),
    Step::Scroll(0),
    Step::Scroll(99),
    Step::Scroll(-99),
    Step::Scroll(i32::MAX),
    Step::Scroll(-1),
    Step::Scroll(i32::MIN),
    Step::Scroll(5),
    Step::Feed(b"a\r\nb\r\nc"),
    Step::ResetScroll,
    Step::Scroll(2),
    Step::Feed(b"\r\nd\r\n"),
];

/// Output while the view is back, then the view moved again.
const OUTPUT_WHILE_BACK: &[Step] = &[
    Step::Feed(TWENTY),
    Step::Scroll(4),
    Step::Feed(b"more\r\nand more\r\nx"),
    Step::Scroll(-2),
    Step::Feed(b"\r\ny\r\n"),
    Step::Scroll(i32::MAX),
    Step::Feed(b"z\r\n"),
    Step::ResetScroll,
    Step::Feed(b"w\r\n"),
];

/// Every case, in the order they run.
pub(super) const SCROLLBACK: &[Case<'static>] = &[
    scrollback("a hundred lines at history 10", 10, HUNDRED_AND_SCROLLS),
    scrollback("a hundred lines at history 50", 50, HUNDRED_AND_SCROLLS),
    scrollback("a hundred lines at history 0", 0, HUNDRED_AND_SCROLLS),
    scrollback(
        "scrolling with no history",
        50,
        &[
            Step::Scroll(1),
            Step::Feed(b"ab"),
            Step::Scroll(-1),
            Step::ResetScroll,
        ],
    ),
    scrollback("output while scrolled back", 50, OUTPUT_WHILE_BACK),
    scrollback(
        "output while scrolled back fills history",
        18,
        OUTPUT_WHILE_BACK,
    ),
    scrollback(
        "history smaller than the screen",
        2,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(i32::MAX),
            Step::Feed(b"x\r\n"),
            Step::Scroll(-1),
            Step::Feed(b"y\r\n"),
        ],
    ),
    scrollback(
        "a region with a top margin while scrolled back",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(3),
            Step::Feed(b"\x1b[2;4r\x1b[4;1H\n\nab\x1b[2S\x1b[2;1H\x1b[M\x1b[r"),
            Step::Scroll(-1),
            Step::Feed(b"\x1b[3;5r\x1b[5;1H\nq\x1bD\x1bEr\x1b[r"),
            Step::Scroll(1),
        ],
    ),
    scrollback(
        "a region at the top makes history",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(2),
            Step::Feed(b"\x1b[1;3r\x1b[3;1H\n\nab\x1b[S\x1b[2S\x1b[r"),
            Step::ResetScroll,
            Step::Scroll(4),
        ],
    ),
    scrollback(
        "deleting lines from the top row while scrolled back",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(2),
            Step::Feed(b"\x1b[H\x1b[2M\x1b[3;1H\x1b[M"),
            Step::Scroll(1),
            Step::Feed(b"\x1b[1;3r\x1b[H\x1b[M\x1b[9M\x1b[r"),
            Step::Scroll(-1),
        ],
    ),
    scrollback(
        "scrolling down makes no history",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(2),
            Step::Feed(b"\x1b[H\x1bM\x1b[2T\x1b[2L\x1b[3;1H\x1b[L"),
            Step::Scroll(-1),
        ],
    ),
    scrollback(
        "ed 3 clears history and returns the view",
        50,
        &[
            Step::Feed(b"\x1b[3J"),
            Step::Feed(TWENTY),
            Step::Scroll(4),
            Step::Feed(b"\x1b[3J"),
            Step::Feed(b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\n"),
            Step::Scroll(2),
            Step::Feed(b"\x1b[3J"),
            Step::Scroll(1),
        ],
    ),
    scrollback(
        "ed 2 on a blank screen",
        50,
        &[
            Step::Feed(b"\x1b[2J"),
            Step::Feed(b"\x1b[2J"),
            Step::Scroll(1),
        ],
    ),
    scrollback(
        "ed 2 keeps blank rows below the text out of history",
        50,
        &[Step::Feed(b"x\r\n\r\ny\r\n\r\n\x1b[2J"), Step::Scroll(9)],
    ),
    scrollback(
        "ed 2 on a full screen",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Feed(b"\x1b[5;1Hz\x1b[2J"),
            Step::Scroll(9),
        ],
    ),
    scrollback(
        "ed 2 counts styled blanks",
        50,
        &[
            Step::Feed(b"\x1b[5;1H\x1b[4m \x1b[0m\x1b[2J"),
            Step::Feed(b"\x1b[5;1H\x1b[1;2;3;8m \x1b[0m\x1b[2J"),
            Step::Feed(b"\x1b[4;1H\x1b[7m \x1b[0m\x1b[2J"),
            Step::Feed(b"\x1b[3;1H\x1b[9m \x1b[0m\x1b[2J"),
            Step::Feed(b"\x1b[2;1H\x1b[41m \x1b[0m\x1b[2J"),
            Step::Feed(b"\x1b[2;1H\x1b[32m \x1b[0m\x1b[2J"),
            Step::Feed("\x1b[3;1H \u{301}\x1b[2J".as_bytes()),
            Step::Feed(b"\x1b[4;1H\t\x1b[2J"),
            Step::Scroll(30),
        ],
    ),
    scrollback(
        "ed 2 after the row a blank row wrapped onto is erased",
        50,
        &[
            Step::Feed(b"\x1b[3;1H          a\x1b[4;1H\x1b[2K\x1b[2J"),
            Step::Scroll(9),
        ],
    ),
    scrollback(
        "ed 2 clears with the pen background",
        50,
        &[Step::Feed(b"ab\x1b[44m\x1b[2J\x1b[0m"), Step::Scroll(9)],
    ),
    scrollback(
        "ed 2 ignores the scroll region",
        50,
        &[
            Step::Feed(b"a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[2J"),
            Step::Scroll(9),
        ],
    ),
    scrollback(
        "ed 2 while scrolled back",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(3),
            Step::Feed(b"\x1b[2;1Hx\x1b[2J"),
            Step::Scroll(-1),
        ],
    ),
    scrollback(
        "the alternate screen makes no history",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(3),
            Step::Feed(b"\x1b[?1049h"),
            Step::Feed(TWENTY),
            Step::Scroll(2),
            Step::ResetScroll,
            Step::Feed(b"\x1b[5;1Hx\x1b[2J\x1b[3J\x1b[H\x1b[M\x1b[S"),
            Step::Feed(b"\x1b[?1049l"),
            Step::Scroll(-1),
            Step::Feed(b"x\r\n"),
        ],
    ),
    scrollback(
        "marks and wide characters scroll into history",
        10,
        &[
            Step::Feed(
                concat!(
                    "e\u{301}\u{302}x\r\n中文ab\r\n",
                    "a",
                    ten_acutes!(),
                    "\r\n123456789中\r\n\r\n\r\n\r\n\r\n"
                )
                .as_bytes(),
            ),
            Step::Scroll(3),
            Step::Scroll(-1),
            Step::Scroll(10),
        ],
    ),
    scrollback(
        "wrapped rows scroll into history",
        10,
        &[
            Step::Feed(b"0123456789abcdefghijklmnopqrstuvwxyz\r\n\r\n\r\n\r\n"),
            Step::Scroll(6),
        ],
    ),
    scrollback(
        "the pen background scrolls into history",
        50,
        &[
            Step::Feed(b"\x1b[42m\r\n\r\n\r\n\r\n\r\n\r\n\x1b[0m"),
            Step::Scroll(9),
        ],
    ),
    scrollback(
        "reset while scrolled back",
        50,
        &[
            Step::Feed(TWENTY),
            Step::Scroll(5),
            Step::Feed(b"\x1bc\x1b[3J"),
            Step::Feed(b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\n"),
            Step::Scroll(1),
        ],
    ),
];
