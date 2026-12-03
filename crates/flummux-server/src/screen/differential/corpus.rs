//! The hand-written cases, grouped by feature.
//!
//! Every case keeps `history: 0` until the screen under test has scrollback,
//! keeps at least two columns (a one-column screen is a named divergence),
//! and leaves size changes to the resize cases.

use super::{Case, Feature, Step};

/// Ten marks on one character.
macro_rules! ten_acutes {
    () => {
        "\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}"
    };
}

/// The alphabet in lower case, then upper case.
macro_rules! alphabet {
    () => {
        "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
    };
}

/// A text case of one feed.
const fn text(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case {
    Case {
        name,
        feature: Feature::Text,
        size,
        history: 0,
        steps,
    }
}

/// Every case.
pub(super) const CASES: &[Case] = &[
    text("plain ascii", (20, 4), &[Step::Feed(b"hello, world")]),
    text(
        "wrap at 5 columns",
        (5, 4),
        &[Step::Feed(alphabet!().as_bytes())],
    ),
    text(
        "wrap at 80 columns",
        (80, 4),
        &[Step::Feed(
            concat!(alphabet!(), alphabet!(), alphabet!(), alphabet!(), "!").as_bytes(),
        )],
    ),
    text(
        "crlf",
        (10, 3),
        &[Step::Feed(b"one\r\ntwo\r\nthree\r\nfour\r\nfive")],
    ),
    text(
        "lf only",
        (10, 4),
        &[Step::Feed(b"one\ntwo\nthree\nfour\nfive")],
    ),
    text(
        "lf at the last column",
        (5, 3),
        &[Step::Feed(b"abcde\nfg\r\nhijkl\r\nmn")],
    ),
    text(
        "backspace over text",
        (10, 3),
        &[Step::Feed(b"abc\x08\x08z\x08\x08\x08\x08y")],
    ),
    text(
        "backspace at the last column",
        (5, 3),
        &[Step::Feed(b"abcde\x08z\x08\x08y")],
    ),
    text(
        "backspace over a wide char",
        (10, 3),
        &[Step::Feed(
            "a中\x08x\r\nb中\x08\x08y\r\n中中\x08\x08\x08z".as_bytes(),
        )],
    ),
    text(
        "a wide char at the last column",
        (5, 3),
        &[Step::Feed("abcd中ef\r\nabc中g\r\nvwxyz\rvwxy中".as_bytes())],
    ),
    text(
        "overprinting half a wide char",
        (10, 4),
        &[Step::Feed(
            "中中\x08y\r\n中中\rx\r\n中文\x08\u{301}z\r\nab中\x08\x08\x08中".as_bytes(),
        )],
    ),
    text(
        "wide chars wrap past the bottom",
        (5, 2),
        &[Step::Feed("中文中文中文中文中文".as_bytes())],
    ),
    text(
        "a mark on a narrow char",
        (10, 3),
        &[Step::Feed("e\u{301}a\u{308}\u{301}x".as_bytes())],
    ),
    text(
        "a mark on a wide char",
        (10, 3),
        &[Step::Feed("中\u{301}x中\u{302}\u{303}".as_bytes())],
    ),
    text(
        "a mark at the last column",
        (5, 3),
        &[Step::Feed("abcde\u{301}f\r\nabc中\u{302}".as_bytes())],
    ),
    text(
        "a mark at column 0",
        (10, 3),
        &[Step::Feed("\u{301}a\r\n\u{302}bc\r\u{303}d".as_bytes())],
    ),
    text(
        "forty marks in a row",
        (10, 3),
        &[Step::Feed(
            concat!(
                "e",
                ten_acutes!(),
                ten_acutes!(),
                ten_acutes!(),
                ten_acutes!(),
                "x"
            )
            .as_bytes(),
        )],
    ),
    text(
        "a cjk line",
        (10, 4),
        &[Step::Feed(
            "日本語のテキストを表示する\r\n한국어 텍스트".as_bytes(),
        )],
    ),
    text(
        "an emoji line",
        (10, 4),
        &[Step::Feed("😀😁😂 ok 🎉\r\n❤\u{fe0f} 👍🏽 a😀".as_bytes())],
    ),
    text(
        "a tab",
        (20, 3),
        &[Step::Feed(b"a\tb\tc\r\n\t\t\tx\r\nabcdefgh\tz")],
    ),
    text(
        "invalid utf-8",
        (10, 4),
        &[Step::Feed(
            b"a\xffb\xc3(c\xe2\x82d\x80e\xf0\x9f\x98f\xed\xa0\x80g",
        )],
    ),
];
