//! The hand-written cases, grouped by feature.
//!
//! Every case keeps `history: 0` until the screen under test has scrollback,
//! keeps at least two columns (a one-column screen is a named divergence),
//! and leaves size changes to the resize cases.
//!
//! No case feeds an input where flummux-term deliberately differs from the
//! oracle; `flummux-term`'s own tests pin those. That rules out REP,
//! `CSI 1 J` on the second row, DCH past the end of the row, printing over
//! a half-erased wide character, and insert mode pushing the spacer of a
//! wide character at the end of the row under the cursor.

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

/// Five full rows of ten columns, `a` to `e`, each written after a cursor
/// move so no wrap is pending and nothing scrolls.
macro_rules! five_rows {
    () => {
        concat!(
            "\x1b[1;1Haaaaaaaaaa\x1b[2;1Hbbbbbbbbbb\x1b[3;1Hcccccccccc",
            "\x1b[4;1Hdddddddddd\x1b[5;1Heeeeeeeeee"
        )
    };
}

/// Four full rows of ten columns, each `abcdefghij`.
macro_rules! four_alphabets {
    () => {
        concat!(
            "\x1b[1;1Habcdefghij\x1b[2;1Habcdefghij",
            "\x1b[3;1Habcdefghij\x1b[4;1Habcdefghij"
        )
    };
}

/// A case with history off.
const fn case(
    feature: Feature,
    name: &'static str,
    size: (u16, u16),
    steps: &'static [Step],
) -> Case {
    Case {
        name,
        feature,
        size,
        history: 0,
        steps,
    }
}

/// A text case.
const fn text(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case {
    case(Feature::Text, name, size, steps)
}

/// A cursor motion or tab case.
const fn cursor(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case {
    case(Feature::Cursor, name, size, steps)
}

/// An erase, insert or delete case.
const fn edit(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case {
    case(Feature::Edit, name, size, steps)
}

/// Every case, a group per feature.
pub(super) const CASES: &[&[Case]] = &[TEXT, CURSOR, EDIT];

/// Printing, wrapping, wide characters and marks.
const TEXT: &[Case] = &[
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

/// Cursor motion and tab stops. Every count is tried as the default, an
/// explicit value, zero and a value past the edge.
const CURSOR: &[Case] = &[
    cursor(
        "cuu",
        (10, 5),
        &[Step::Feed(b"\x1b[5;5Ha\x1b[Ab\x1b[2Ac\x1b[0Ad\x1b[99Ae")],
    ),
    cursor(
        "cud and vpr",
        (10, 5),
        &[Step::Feed(
            b"a\x1b[Bb\x1b[2Bc\x1b[0ed\x1b[99Be\x1b[H\x1b[ef\x1b[2eg",
        )],
    ),
    cursor(
        "cuf and hpr",
        (10, 3),
        &[Step::Feed(b"a\x1b[Cb\x1b[3Cc\x1b[0ad\x1b[99Ce\r\n\x1b[2af")],
    ),
    cursor(
        "cub",
        (10, 3),
        &[Step::Feed(b"\x1b[1;10Ha\x1b[Db\x1b[3Dc\x1b[0Dd\x1b[99De")],
    ),
    cursor(
        "cnl and cpl",
        (10, 6),
        &[Step::Feed(
            b"ab\x1b[Ec\x1b[2Ed\x1b[0Ee\x1b[99Ef\x1b[Fg\x1b[2Fh\x1b[0Fi\x1b[99Fj",
        )],
    ),
    cursor(
        "cha and hpa",
        (10, 3),
        &[Step::Feed(
            b"\x1b[5Ga\x1b[Gb\x1b[0Gc\x1b[99Gd\r\n\x1b[3`e\x1b[`f\x1b[0`g\x1b[99`h",
        )],
    ),
    cursor(
        "cup and hvp",
        (10, 5),
        &[Step::Feed(
            b"\x1b[3;4Ha\x1b[Hb\x1b[0;0Hc\x1b[99;99Hd\x1b[;5He\x1b[2Hf\x1b[4;2fg\x1b[fh",
        )],
    ),
    cursor(
        "vpa",
        (10, 5),
        &[Step::Feed(b"\x1b[5Ga\x1b[3db\x1b[dc\x1b[0dd\x1b[99de")],
    ),
    cursor(
        "motion cancels a pending wrap",
        (5, 3),
        &[Step::Feed(
            b"abcde\x1b[Cx\x1b[2;1Hfghij\x1b[Dy\x1b[3;1Hklmno\x1b[3Gz",
        )],
    ),
    cursor(
        "subparameters, extra parameters and intermediates",
        (10, 5),
        &[Step::Feed(
            b"\x1b[2:5;3:1Hq\x1b[1;2;3Hr\x1b[?5Hs\x1b[ 4Ht\x1b[1;2;3;4Bu",
        )],
    ),
    cursor(
        "cht",
        (20, 4),
        &[Step::Feed(
            b"a\x1b[Ib\x1b[2Ic\x1b[0Id\r\n\x1b[99Ie\r\nabcdefghijklmnopqrst\x1b[Iu",
        )],
    ),
    cursor(
        "cht leaves the blanks it passes",
        (20, 2),
        &[Step::Feed(b"\x1b[3I\x1b[1;1H\tx")],
    ),
    cursor(
        "cbt",
        (20, 3),
        &[Step::Feed(
            b"\x1b[20Ga\x1b[Zb\x1b[2Zc\x1b[0Zd\x1b[99Ze\r\nabcdefghijklmnopqrst\x1b[Zf",
        )],
    ),
    cursor(
        "custom tab stops",
        (20, 3),
        &[Step::Feed(
            b"\x1b[3G\x1bH\x1b[7G\x1bH\r\ta\tb\tc\x1b[Zd\x1b[Ze\r\n\x1b[3I\x1b[2Zf",
        )],
    ),
    cursor(
        "tbc",
        (20, 3),
        &[Step::Feed(
            b"\x1b[9G\x1b[0g\r\ta\x1b[17G\x1b[g\r\n\tb\x1b[3g\x1b[5g\x1b[1g\r\n\tc\x1b[Zd",
        )],
    ),
    cursor(
        "tabs past the last stop",
        (12, 2),
        &[Step::Feed(b"\t\t\tx\r\n\x1b[5I\x1b[5Iy\x1b[Z\x1b[Zz")],
    ),
];

/// Erasing, inserting and deleting cells and rows, and insert mode. Every
/// count is tried as the default, an explicit value, zero and a value past
/// the edge.
const EDIT: &[Case] = &[
    edit(
        "ich",
        (10, 4),
        &[Step::Feed(
            concat!(
                four_alphabets!(),
                "\x1b[1;1H\x1b[@x\x1b[2;3H\x1b[3@\x1b[3;3H\x1b[0@\x1b[4;5H\x1b[99@y"
            )
            .as_bytes(),
        )],
    ),
    edit(
        "ich over wide chars",
        (10, 3),
        &[Step::Feed(
            "中文字体ab\x1b[1;2H\x1b[@\x1b[2;1Hab中文字体\x1b[2;1H\x1b[@\x1b[3;1H中文\x1b[3;1H\x1b[2@"
                .as_bytes(),
        )],
    ),
    edit(
        "dch",
        (10, 4),
        &[Step::Feed(
            concat!(
                four_alphabets!(),
                "\x1b[1;1H\x1b[Px\x1b[2;3H\x1b[3P\x1b[3;3H\x1b[0P\x1b[4;5H\x1b[6Py"
            )
            .as_bytes(),
        )],
    ),
    edit(
        "dch over wide chars",
        (10, 2),
        &[Step::Feed(
            "中文字体ab\x1b[1;2H\x1b[P\x1b[2;1H中文字体ab\x1b[2;1H\x1b[3P".as_bytes(),
        )],
    ),
    edit(
        "ech",
        (10, 4),
        &[Step::Feed(
            concat!(
                four_alphabets!(),
                "\x1b[1;1H\x1b[Xx\x1b[2;3H\x1b[3X\x1b[3;3H\x1b[0X\x1b[4;5H\x1b[99Xy"
            )
            .as_bytes(),
        )],
    ),
    edit(
        "ech over half a wide char",
        (10, 2),
        &[Step::Feed(
            "中文字体\x1b[1;2H\x1b[X\x1b[2;1H中文字体\x1b[2;3H\x1b[3X".as_bytes(),
        )],
    ),
    edit(
        "el",
        (10, 4),
        &[Step::Feed(
            concat!(
                four_alphabets!(),
                "\x1b[1;5H\x1b[K\x1b[2;5H\x1b[1K\x1b[3;5H\x1b[2K\x1b[4;5H\x1b[5K\x1b[0Kx"
            )
            .as_bytes(),
        )],
    ),
    edit(
        "el with a pending wrap",
        (5, 2),
        &[Step::Feed(b"abcde\x1b[K\x1b[2;1Hfghij\x1b[1K")],
    ),
    edit(
        "el over half a wide char",
        (10, 2),
        &[Step::Feed(
            "中文字体\x1b[1;4H\x1b[K\x1b[2;1H中文字体\x1b[2;3H\x1b[1K".as_bytes(),
        )],
    ),
    edit(
        "ed below",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[3;5H\x1b[Jx").as_bytes())],
    ),
    edit(
        "ed below with a pending wrap",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[0J").as_bytes())],
    ),
    edit(
        "ed above",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[4;5H\x1b[1Jx").as_bytes())],
    ),
    edit(
        "ed above on the first row",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[1;5H\x1b[1J").as_bytes())],
    ),
    edit(
        "ed all",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[3;5H\x1b[2Jx").as_bytes())],
    ),
    edit(
        "ed of history, unknown and private modes",
        (10, 5),
        &[Step::Feed(
            concat!(five_rows!(), "\x1b[3;5H\x1b[3J\x1b[9J\x1b[?2J\x1b[?K").as_bytes(),
        )],
    ),
    edit(
        "ed over half a wide char",
        (10, 3),
        &[Step::Feed(
            "中文字体\x1b[1;4H\x1b[J\x1b[3;1H中文字体\x1b[3;3H\x1b[1J".as_bytes(),
        )],
    ),
    edit(
        "il",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[2;3H\x1b[Lx\x1b[4;3H\x1b[2L\x1b[1;3H\x1b[0L\x1b[5;3H\x1b[99Ly"
            )
            .as_bytes(),
        )],
    ),
    edit(
        "il past the bottom",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[2;3H\x1b[99Lx").as_bytes())],
    ),
    edit(
        "dl",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[2;3H\x1b[Mx\x1b[4;3H\x1b[2M\x1b[1;3H\x1b[0M\x1b[5;3H\x1b[99My"
            )
            .as_bytes(),
        )],
    ),
    edit(
        "dl past the bottom",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[2;3H\x1b[99Mx").as_bytes())],
    ),
    edit(
        "insert mode",
        (10, 3),
        &[Step::Feed(
            b"abcdef\x1b[1;3H\x1b[4hXY\x1b[4lZ\x1b[2;1Habcdefghij\x1b[2;9H\x1b[4hQ\x1b[2;10HR",
        )],
    ),
    edit(
        "insert mode before a wide char",
        (10, 3),
        &[Step::Feed(
            "\x1b[4hab中文\x1b[1;3Hx\x1b[2;1H中文\x1b[2;2Hy\x1b[3;1Habc\x1b[3;2H中".as_bytes(),
        )],
    ),
    edit(
        "insert mode pushes a wide char off the row",
        (10, 2),
        &[Step::Feed(
            "ab中文字体\x1b[1;1H\x1b[4hxy\x1b[2;1Habcdefgh中".as_bytes(),
        )],
    ),
    edit(
        "line feed mode changes nothing",
        (10, 4),
        &[Step::Feed(b"\x1b[20ha\nb\x1b[20lc\nd\x1b[?20he\nf")],
    ),
    edit(
        "modes are a list",
        (10, 2),
        &[Step::Feed(
            b"\x1b[20;4hab\x1b[1Gc\x1b[4;20ld\x1b[1G\x1b[4h\x1b[?4le",
        )],
    ),
];
