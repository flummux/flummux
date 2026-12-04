//! The hand-written cases, grouped by feature.
//!
//! Every case but the scrollback ones keeps `history: 0`, every case
//! keeps at least two columns (a one-column screen is a named divergence),
//! and leaves size changes to the resize cases.
//!
//! No case feeds an input where flummux-term deliberately differs from the
//! oracle, nor a synchronized update (`?2026`, set or queried), nor the
//! alternate screen modes `?47` and `?1047`, which the oracle does not
//! know; `flummux-term`'s own tests pin those. That rules out REP,
//! `CSI 1 J` on the second row, DCH past the end of the row (a count that
//! clamps at column 0 is included), printing over
//! a half-erased wide character, insert mode pushing the spacer of a wide
//! character at the end of the row under the cursor, and relative cursor
//! motion (CUU, CUD, CNL, CPL, CHA, HPA) in origin mode (X11), saving the
//! shift or origin mode (X12), DECALN with margins or a cursor to keep
//! (X13), and resetting origin mode without a cursor move after it (X14).
//!
//! The app cases are captured streams, recorded at 80 x 24 as
//! `apps/README.md` describes. Nothing filters them, but none of them
//! reaches any of those inputs.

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
) -> Case<'static> {
    Case {
        name,
        feature,
        size,
        history: 0,
        steps,
        alone: false,
    }
}

/// A text case.
const fn text(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Text, name, size, steps)
}

/// A cursor motion or tab case.
const fn cursor(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Cursor, name, size, steps)
}

/// An erase, insert or delete case.
const fn edit(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Edit, name, size, steps)
}

/// A scroll region, index, save and restore, origin, wrap mode, reset or
/// alignment case.
const fn region(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Region, name, size, steps)
}

/// A character set case.
const fn charset(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Charset, name, size, steps)
}

/// An SGR case.
const fn sgr(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Sgr, name, size, steps)
}

/// An SGR case that prints before and after `$params` set the pen, so the
/// cell after it shows what the parameters did.
macro_rules! sgr_case {
    ($params:expr) => {
        sgr(
            concat!("sgr ", $params),
            (10, 2),
            &[Step::Feed(
                concat!("a\x1b[", $params, "mb\x1b[0mc").as_bytes(),
            )],
        )
    };
}

/// An SGR case that sets `$set`, then runs `$then` and prints.
macro_rules! sgr_after {
    ($set:expr, $then:expr) => {
        sgr(
            concat!("sgr ", $set, " then ", $then),
            (10, 2),
            &[Step::Feed(
                concat!("\x1b[", $set, "m\x1b[", $then, "mx\x1b[0my").as_bytes(),
            )],
        )
    };
}

/// A region case that sets a margin with `$seq` while the cursor is away
/// from home, then scrolls up and prints. The scroll shows the margins in
/// force and the `z` shows where the cursor went.
macro_rules! decstbm_case {
    ($name:expr, $seq:expr) => {
        region(
            $name,
            (10, 5),
            &[Step::Feed(
                concat!(five_rows!(), "\x1b[3;5H", $seq, "\x1b[Sz").as_bytes(),
            )],
        )
    };
}

mod modes;
mod resize;
mod scrollback;

/// Every case, a group per feature.
pub(super) const CASES: &[&[Case<'static>]] = &[
    TEXT,
    CURSOR,
    EDIT,
    REGION,
    CHARSET,
    SGR,
    modes::MODES,
    modes::REPLIES,
    modes::ALT_SCREEN,
    scrollback::SCROLLBACK,
    resize::RESIZE,
    APPS,
];

/// A captured app stream, at the size it was recorded at.
const fn app(name: &'static str, steps: &'static [Step]) -> Case<'static> {
    case(Feature::Apps, name, (80, 24), steps).alone()
}

/// The captured app streams.
const APPS: &[Case<'static>] = &[
    app("shell", &[Step::Feed(include_bytes!("apps/shell.bin"))]),
    app("vim", &[Step::Feed(include_bytes!("apps/vim.bin"))]),
    app("less", &[Step::Feed(include_bytes!("apps/less.bin"))]),
    app("htop", &[Step::Feed(include_bytes!("apps/htop.bin"))]),
];

/// Printing, wrapping, wide characters and marks.
const TEXT: &[Case<'static>] = &[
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
const CURSOR: &[Case<'static>] = &[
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
        "cuf and hpr defaults and zero",
        (10, 3),
        &[Step::Feed(b"a\x1b[ab\x1b[0Cc\x1b[99ad")],
    ),
    cursor(
        "vpr past the edge",
        (10, 5),
        &[Step::Feed(b"a\x1b[99eb\x1b[Hc\x1b[4ed")],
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
const EDIT: &[Case<'static>] = &[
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
    ).alone(),
    edit(
        "ich over wide chars",
        (10, 3),
        &[Step::Feed(
            "中文字体ab\x1b[1;2H\x1b[@\x1b[2;1Hab中文字体\x1b[2;1H\x1b[@\x1b[3;1H中文\x1b[3;1H\x1b[2@"
                .as_bytes(),
        )],
    ).alone(),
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
    ).alone(),
    edit(
        "dch past the edge from column 0",
        (10, 2),
        &[Step::Feed(b"abcdefghij\x1b[1;1H\x1b[99P")],
    ).alone(),
    edit(
        "dch over wide chars",
        (10, 2),
        &[Step::Feed(
            "中文字体ab\x1b[1;2H\x1b[P\x1b[2;1H中文字体ab\x1b[2;1H\x1b[3P".as_bytes(),
        )],
    ).alone(),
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
    ).alone(),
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
    ).alone(),
    edit(
        "el over half a wide char",
        (10, 2),
        &[Step::Feed(
            "中文字体\x1b[1;4H\x1b[K\x1b[2;1H中文字体\x1b[2;3H\x1b[1K".as_bytes(),
        )],
    ).alone(),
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
    ).alone(),
    edit(
        "ed above on the first row",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[1;5H\x1b[1J").as_bytes())],
    ).alone(),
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
    ).alone(),
    edit(
        "ed over half a wide char",
        (10, 3),
        &[Step::Feed(
            "中文字体\x1b[1;4H\x1b[J\x1b[3;1H中文字体\x1b[3;3H\x1b[1J".as_bytes(),
        )],
    ).alone(),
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
    ).alone(),
    edit(
        "dl past the bottom",
        (10, 5),
        &[Step::Feed(concat!(five_rows!(), "\x1b[2;3H\x1b[99Mx").as_bytes())],
    ).alone(),
    edit(
        "insert mode",
        (10, 3),
        &[Step::Feed(
            b"abcdef\x1b[1;3H\x1b[4hXY\x1b[4lZ\x1b[2;1Habcdefghij\x1b[2;9H\x1b[4hQ\x1b[2;10HR",
        )],
    ).alone(),
    edit(
        "insert mode before a wide char",
        (10, 3),
        &[Step::Feed(
            "\x1b[4hab中文\x1b[1;3Hx\x1b[2;1H中文\x1b[2;2Hy\x1b[3;1Habc\x1b[3;2H中".as_bytes(),
        )],
    ).alone(),
    edit(
        "insert mode pushes a wide char off the row",
        (10, 2),
        &[Step::Feed(
            "ab中文字体\x1b[1;1H\x1b[4hxy\x1b[2;1Habcdefgh中".as_bytes(),
        )],
    ).alone(),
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
    ).alone(),
];

/// Scroll regions, index and reverse index, scrolling up and down, origin
/// and wrap modes, save and restore, reset and the alignment test.
const REGION: &[Case<'static>] = &[
    decstbm_case!("decstbm with a top and a bottom", "\x1b[2;4r").alone(),
    decstbm_case!("decstbm with a top only", "\x1b[2r").alone(),
    decstbm_case!("decstbm with a bottom only", "\x1b[;4r"),
    decstbm_case!("decstbm with no parameters", "\x1b[2;4r\x1b[3;5H\x1b[r"),
    decstbm_case!("decstbm with zeros", "\x1b[0;0r"),
    decstbm_case!("decstbm with a zero bottom", "\x1b[2;0r").alone(),
    decstbm_case!("decstbm with one row is ignored", "\x1b[3;3r"),
    decstbm_case!("decstbm inverted is ignored", "\x1b[4;2r"),
    decstbm_case!("decstbm with a bottom past the screen", "\x1b[2;99r").alone(),
    decstbm_case!("decstbm with a top past the screen", "\x1b[99r").alone(),
    decstbm_case!("decstbm entirely past the screen", "\x1b[30;99r").alone(),
    decstbm_case!("decstbm with an extra parameter", "\x1b[2;4;9r").alone(),
    decstbm_case!("decstbm with subparameters", "\x1b[2:5;4:1r").alone(),
    decstbm_case!("decstbm with a private marker", "\x1b[?2;4r"),
    decstbm_case!("decstbm with an intermediate", "\x1b[2;4 r"),
    region(
        "line feed at the bottom of a region at the top",
        (10, 5),
        &[Step::Feed(
            concat!(five_rows!(), "\x1b[1;3r\x1b[3;1H\r\nx\r\ny").as_bytes(),
        )],
    ),
    region(
        "line feed and reverse index in a middle region",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[2;4r\x1b[4;1H\nx\x1b[2;1H\x1bMy\x1bM\x1bMz\x1b[1;1H\x1bMw"
            )
            .as_bytes(),
        )],
    ).alone(),
    region(
        "line feed and reverse index in a bottom region",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[3;5r\x1b[5;1H\nx\x1b[3;1H\x1bMy\x1b[5;1H\r\nz"
            )
            .as_bytes(),
        )],
    ).alone(),
    region(
        "index and reverse index outside the region",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[2;3r\x1b[5;1H\x1bDa\x1b[1;1H\x1bDb\x1bDc\x1bDd\x1bMe\x1bMf\x1bMg"
            )
            .as_bytes(),
        )],
    ).alone(),
    region(
        "next line",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[2;4r\x1b[2;3H\x1bEa\x1bEb\x1bEc\x1bEd\x1b[5;4H\x1bEe"
            )
            .as_bytes(),
        )],
    ).alone(),
    region(
        "index keeps a pending wrap",
        (5, 3),
        &[Step::Feed(b"abcde\x1bDx\x1b[1;1Hfghij\x1bMy")],
    ),
    region(
        "su and sd on a region",
        (10, 5),
        &[
            Step::Feed(concat!(five_rows!(), "\x1b[2;4r").as_bytes()),
            Step::Feed(b"\x1b[S"),
            Step::Feed(b"\x1b[2T"),
            Step::Feed(b"\x1b[0S"),
            Step::Feed(b"\x1b[0T"),
            Step::Feed(b"\x1b[99T"),
            Step::Feed(b"\x1b[99S"),
            Step::Feed(b"\x1b[3;3H\x1b[S\x1b[3;3H\x1b[T"),
        ],
    ).alone(),
    region(
        "su and sd on the whole screen",
        (10, 5),
        &[
            Step::Feed(five_rows!().as_bytes()),
            Step::Feed(b"\x1b[T"),
            Step::Feed(b"\x1b[2S"),
            Step::Feed(b"\x1b[3T"),
            Step::Feed(b"\x1b[99T"),
            Step::Feed(b"\x1b[99S"),
        ],
    ),
    region(
        "su and sd over wide chars",
        (10, 4),
        &[Step::Feed(
            "中文字体ab\r\n中文字体ab\r\n中文字体ab\x1b[2;3r\x1b[S\x1b[2T\x1b[1;1H\x1b[T"
                .as_bytes(),
        )],
    ).alone(),
    region(
        "il and dl in a region",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[2;4r\x1b[2;1H\x1b[L\x1b[3;1H\x1b[2M\x1b[4;1H\x1b[99L\x1b[1;1H\x1b[L\x1b[5;1H\x1b[M"
            )
            .as_bytes(),
        )],
    ).alone(),
    region(
        "text wraps inside a region",
        (5, 5),
        &[Step::Feed(
            b"\x1b[1;1Htop\x1b[5;1Hbot\x1b[2;3r\x1b[2;1H1234567890123456789012\x1b[5;1Hzzzzzzzzzzzz",
        )],
    ).alone(),
    region(
        "a wide char wraps inside a region",
        (5, 5),
        &[Step::Feed(
            "\x1b[2;3r\x1b[2;1H中文中文中文中文中\x1b[5;4H中中".as_bytes(),
        )],
    ).alone(),
    region(
        "origin mode with cup and vpa",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[2;4r\x1b[?6hx\x1b[1;1Ha\x1b[3;5Hb\x1b[99;99Hc\x1b[5dd\x1b[0;3He\x1b[Hf\x1b[2dg\x1b[r\x1b[?6l\x1b[1;1Hh\x1b[5;1Hi"
            )
            .as_bytes(),
        )],
    ).alone(),
    region(
        "origin mode with a region change",
        (10, 5),
        &[Step::Feed(
            concat!(
                five_rows!(),
                "\x1b[?6h\x1b[3;5Ha\x1b[2;4rb\x1b[3;4H\x1b[r\x1b[2;2Hc\x1b[r\x1b[?6l\x1b[?6l\x1b[2;2Hd"
            )
            .as_bytes(),
        )],
    ).alone(),
    region(
        "origin mode on an empty region",
        (10, 5),
        &[Step::Feed(
            b"\x1b[?6h\x1b[30;99r\x1b[3;3Ha\x1b[r\x1b[?6l\x1b[3;3Hb",
        )],
    ).alone(),
    region(
        "wrap mode off",
        (5, 3),
        &[Step::Feed(b"\x1b[?7labcdefgh\r\nij\x1b[?7hklmnop")],
    ),
    region(
        "wrap mode off with a wide char at the last column",
        (5, 3),
        &[Step::Feed(
            "\x1b[?7labcd中x\r\n\x1b[5G中\x1b[?7h\r\n中中中".as_bytes(),
        )],
    ),
    region(
        "wrap mode off with a tab, a mark and insert mode",
        (5, 4),
        &[Step::Feed(
            "\x1b[?7labcde\tf\x1b[?7h\tg\x1b[?7l\r\nabcdef\u{301}\r\n\x1b[4hab\x1b[1Gxy".as_bytes(),
        )],
    ).alone(),
    region(
        "wrap mode is a list",
        (5, 3),
        &[Step::Feed(
            b"\x1b[?7;6labcdefg\x1b[?7;6h\x1b[2;3Hhijklmn\x1b[?7l\x1b[?9999hxyz",
        )],
    ).alone(),
    region(
        "save, move and restore with esc",
        (10, 4),
        &[Step::Feed(b"ab\x1b7\x1b[3;5Hcd\x1b8e\x1b[4;1H\x1b8f")],
    ),
    region(
        "save, move and restore with csi",
        (10, 4),
        &[Step::Feed(b"ab\x1b[s\x1b[3;5Hcd\x1b[ue\x1b[4;1H\x1b[uf")],
    ),
    region(
        "save and restore with a pending wrap",
        (5, 3),
        &[Step::Feed(b"abcde\x1b7\x1b[1;1Hx\x1b8y\x1b[3;3H\x1b8z")],
    ),
    region(
        "restore with nothing saved",
        (10, 3),
        &[Step::Feed(b"\x1b[3;3Habc\x1b8x\x1b[3;3H\x1b[uy")],
    ),
    region(
        "save twice and restore twice",
        (10, 3),
        &[Step::Feed(
            b"\x1b[1;3H\x1b7\x1b[2;5H\x1b7\x1b[3;7H\x1b8a\x1b8b",
        )],
    ),
    region(
        "reset after everything",
        (10, 5),
        &[
            Step::Feed(
                concat!(
                    five_rows!(),
                    "\x1b[2;4r\x1b[?6h\x1b[?7l\x1b[4h\x1b[3g\x1b[3;3H\x1b7\x1b(0\x0eq\x1b[1;1H\x1bHx"
                )
                .as_bytes(),
            ),
            Step::Feed(b"\x1bc"),
            Step::Feed(b"abcdefghijklmnop\tq\x1b[1;1H\x1b[2;4r\x1b[S\x1b8zw"),
        ],
    ).alone(),
    region(
        "reset on a wrapped row",
        (5, 3),
        &[Step::Feed(b"abcde\x1bcfghijklm")],
    ).alone(),
    region(
        "decaln",
        (10, 4),
        &[Step::Feed("中文字体ab\x1b[H\x1b#8\x1b[2;3Hx".as_bytes())],
    ).alone(),
    region(
        "decaln with a pending wrap and wrap mode off",
        (6, 4),
        &[Step::Feed(
            b"\x1b[3;3Hab\x1b[H\x1b#8\x1b[2;2Hx\x1b[1;1Habcdefg\x1b[?7l\x1b[H\x1b#8\x1b[3;1Hh",
        )],
    ).alone(),
];

/// Character sets: designating G0 to G3, shifting between G0 and G1, and
/// the DEC special graphics map.
const CHARSET: &[Case<'static>] = &[
    charset(
        "box drawing",
        (10, 4),
        &[Step::Feed(
            b"\x1b(0lqqk\r\nx  x\r\nmqqj\x1b(Babc\r\nqx\x1b(0qx",
        )],
    ),
    charset(
        "every graphics char",
        (80, 4),
        &[Step::Feed(
            concat!(
                "\x1b(0 !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`",
                "abcdefghijklmnopqrstuvwxyz{|}~\x7f\x1b(B"
            )
            .as_bytes(),
        )],
    ),
    charset(
        "so and si with g1",
        (20, 4),
        &[Step::Feed(
            b"\x1b)0a\x0eqqq\x0fabc\x0e q\x0f\r\n\x1b(0\x0eq\x0fq\x1b)Bq\x0eq\x0f",
        )],
    ),
    charset(
        "g2 and g3 can be set but not shifted to",
        (20, 3),
        &[Step::Feed(b"\x1b*0\x1b+0qq\x0eqq\x0fqq\x1b)0\x0eqq")],
    )
    .alone(),
    charset(
        "other designations are ignored",
        (20, 3),
        &[Step::Feed(
            b"\x1b(0q\x1b(Aq\x1b(1q\x1b(2q\x1b(Kq\x1b(Bq\x1b%0q\x1b((0q",
        )],
    ),
    charset(
        "save and restore keep the sets",
        (20, 4),
        &[Step::Feed(
            b"\x1b(0q\x1b7\x1b(Bq\x1b8q\x1b)0\x1b[s\x1b(Bq\x1b[uq\x1b[s\x1b)B\x1b[uq",
        )],
    ),
    charset(
        "graphics around wide chars, marks and the edge",
        (5, 4),
        &[Step::Feed(
            "\x1b(0qq中q\u{301}qqqqqqq\x1b[?7lqqqqqqq".as_bytes(),
        )],
    ),
    charset(
        "reset restores the sets and the shift",
        (10, 3),
        &[Step::Feed(b"\x1b(0\x1b)0\x0eq\x1bcqq\x0eq")],
    )
    .alone(),
];

/// SGR: attributes, palette and true colours in both separator forms, the
/// forms that are ignored, and what erasing and scrolling take from the pen.
const SGR: &[Case<'static>] = &[
    sgr_case!("0"),
    sgr_case!("1"),
    sgr_case!("2"),
    sgr_case!("3"),
    sgr_case!("4"),
    sgr_case!("4:0"),
    sgr_case!("4:1"),
    sgr_case!("4:2"),
    sgr_case!("4:3"),
    sgr_case!("4:4"),
    sgr_case!("4:5"),
    sgr_case!("4:9"),
    sgr_case!("5"),
    sgr_case!("6"),
    sgr_case!("7"),
    sgr_case!("8"),
    sgr_case!("9"),
    sgr_case!("1;2;3;4;7;8;9"),
    sgr_after!("1;2;3;4;7;8;9", "21"),
    sgr_after!("1;2;3;4;7;8;9", "22"),
    sgr_after!("1;2;3;4;7;8;9", "23"),
    sgr_after!("1;2;3;4;7;8;9", "24"),
    sgr_after!("1;2;3;4;7;8;9", "25"),
    sgr_after!("1;2;3;4;7;8;9", "26"),
    sgr_after!("1;2;3;4;7;8;9", "27"),
    sgr_after!("1;2;3;4;7;8;9", "28"),
    sgr_after!("1;2;3;4;7;8;9", "29"),
    sgr_after!("1;2;3;4;7;8;9", "4:0"),
    sgr_after!("4:3", "4"),
    sgr_after!("4", "4:3"),
    sgr_after!("1;2;3;4;7;8;9;31;42", "0"),
    sgr_after!("1;2;3;4;7;8;9;31;42", ""),
    sgr(
        "foreground 30 to 37 and 39",
        (40, 2),
        &[Step::Feed(
            b"\x1b[30ma\x1b[31mb\x1b[32mc\x1b[33md\x1b[34me\x1b[35mf\x1b[36mg\x1b[37mh\x1b[39mi",
        )],
    ),
    sgr(
        "background 40 to 47 and 49",
        (40, 2),
        &[Step::Feed(
            b"\x1b[40ma\x1b[41mb\x1b[42mc\x1b[43md\x1b[44me\x1b[45mf\x1b[46mg\x1b[47mh\x1b[49mi",
        )],
    ),
    sgr(
        "bright foreground 90 to 97",
        (40, 2),
        &[Step::Feed(
            b"\x1b[90ma\x1b[91mb\x1b[92mc\x1b[93md\x1b[94me\x1b[95mf\x1b[96mg\x1b[97mh",
        )],
    ),
    sgr(
        "bright background 100 to 107",
        (40, 2),
        &[Step::Feed(
            b"\x1b[100ma\x1b[101mb\x1b[102mc\x1b[103md\x1b[104me\x1b[105mf\x1b[106mg\x1b[107mh",
        )],
    ),
    sgr(
        "bold with a colour",
        (10, 2),
        &[Step::Feed(b"\x1b[1;31ma\x1b[1;91mb\x1b[22;31mc")],
    ),
    sgr(
        "unknown parameters",
        (40, 2),
        &[Step::Feed(
            b"\x1b[10ma\x1b[11mb\x1b[53mc\x1b[56md\x1b[66me\x1b[98mf\x1b[108mg\x1b[255mh\x1b[300mi\x1b[1:2mj\x1b[0:1mk",
        )],
    ),
    sgr_case!("38;5;0"),
    sgr_case!("38;5;196"),
    sgr_case!("38;5;255"),
    sgr_case!("38;5;256"),
    sgr_case!("38;5;65535"),
    sgr_case!("38;5"),
    sgr_case!("38;5;;1"),
    sgr_case!("38;2;1;2;3"),
    sgr_case!("38;2;255;255;255"),
    sgr_case!("38;2;256;1;1;1"),
    sgr_case!("38;2;1;300;1;1"),
    sgr_case!("38;2;1;2;300;1"),
    sgr_case!("38;2;1;2"),
    sgr_case!("38;2"),
    sgr_case!("38"),
    sgr_case!("38;1;31"),
    sgr_case!("38;0;31"),
    sgr_case!("38;3;1;2;3"),
    sgr_case!("38;5;1;31;1"),
    sgr_case!("38;2;1;2;3;4"),
    sgr_case!("1;38;5;4;3"),
    sgr_case!("38:5:9"),
    sgr_case!("38:5:300"),
    sgr_case!("38:5"),
    sgr_case!("38:5:1:2"),
    sgr_case!("38:5:1:2:3"),
    sgr_case!("38:5:1:2:3:4"),
    sgr_case!("38:2:1:2:3"),
    sgr_case!("38:2::1:2:3"),
    sgr_case!("38:2:9:1:2:3"),
    sgr_case!("38:2:1:2"),
    sgr_case!("38:2:1:2:3:4"),
    sgr_case!("38:2:1:2:3:4:5"),
    sgr_case!("38:2::1:2:3;1"),
    sgr_case!("38:2:300:2:3"),
    sgr_case!("38:1:2:3"),
    sgr_case!("38:"),
    sgr_case!("38::"),
    sgr_case!("38:5:1;38:2::4:5:6"),
    sgr_case!("38;5:1;2"),
    sgr_case!("38;5;1:2"),
    sgr_case!("48;5;0"),
    sgr_case!("48;5;200"),
    sgr_case!("48;5;256"),
    sgr_case!("48;2;1;2;3"),
    sgr_case!("48;2;1;2"),
    sgr_case!("48;1;41"),
    sgr_case!("48:5:9"),
    sgr_case!("48:2:1:2:3"),
    sgr_case!("48:2::1:2:3"),
    sgr_case!("48:2:1:2"),
    sgr_case!("48"),
    sgr_case!("38;5;1;48;5;2"),
    sgr_case!("38:2::1:2:3;48:2::4:5:6"),
    sgr_case!("58;5;1"),
    sgr_case!("58;5;1;1"),
    sgr_case!("58;2;1;2;3;1"),
    sgr_case!("58;1;1"),
    sgr_case!("58:5:1"),
    sgr_case!("58:2::1:2:3"),
    sgr_case!("58:2::1:2:3;1"),
    sgr_case!("58"),
    sgr_case!("59"),
    sgr_case!("4;58;5;1;1"),
    sgr_case!(""),
    sgr_case!(";"),
    sgr_case!("0;;1"),
    sgr_case!(";1"),
    sgr_case!("1;"),
    sgr_case!("1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;31"),
    sgr_case!("1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;31;44"),
    sgr_case!("1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;1;2;3;4;7;9;31"),
    sgr(
        "marked forms are not SGR",
        (10, 2),
        &[Step::Feed(b"\x1b[>1ma\x1b[ 1mb\x1b[1$mc\x1b[1;31!md")],
    ),
    sgr(
        "the pen is kept across lines and wraps",
        (5, 3),
        &[Step::Feed(b"\x1b[1;44mabcdefghij\r\nk\x1b[0m\r\nl")],
    ),
    sgr(
        "wide characters and marks take the pen",
        (6, 2),
        &[Step::Feed(
            "\x1b[31;42m中a\u{301}\x1b[0;3m文é".as_bytes(),
        )],
    ),
    sgr(
        "erasing a line takes only the background",
        (10, 3),
        &[Step::Feed(
            b"\x1b[1;31;44mabcdefghij\x1b[1;5H\x1b[K\x1b[2;1Hxyz\x1b[2;2H\x1b[1K\x1b[3;1H\x1b[0;7;32;43m\x1b[2K",
        )],
    ),
    sgr(
        "erasing the screen takes the background",
        (10, 3),
        &[Step::Feed(
            b"\x1b[1;31;44mabcdefghij\x1b[2;3Hklm\x1b[2;4H\x1b[0J\x1b[3;3H\x1b[1;45m\x1b[2J",
        )],
    ),
    sgr(
        "erase and delete characters take the background",
        (10, 2),
        &[Step::Feed(
            b"\x1b[1;32mabcdefghij\x1b[1;2H\x1b[44m\x1b[3X\x1b[1;6H\x1b[42m\x1b[2P\x1b[2;1H\x1b[41m\x1b[3P",
        )],
    ).alone(),
    sgr(
        "insert characters takes the background",
        (10, 2),
        &[Step::Feed(b"\x1b[1;32mabcdefghij\x1b[1;2H\x1b[44m\x1b[3@")],
    ).alone(),
    sgr(
        "insert and delete lines take the background",
        (6, 4),
        &[Step::Feed(
            b"\x1b[3;33m\x1b[1;1Habc\x1b[2;1Hdef\x1b[3;1Hghi\x1b[2;1H\x1b[46m\x1b[2L\x1b[41m\x1b[1M",
        )],
    ).alone(),
    sgr(
        "scrolling takes the background",
        (6, 3),
        &[Step::Feed(
            b"\x1b[1;32mabc\x1b[2;1Hdef\x1b[3;1Hghi\x1b[44m\x1b[S\x1b[42m\x1b[2T\x1b[45m\x1b[3;1H\n\n\x1bM\x1bM\x1bM",
        )],
    ),
    sgr(
        "scrolling in a region takes the background",
        (6, 5),
        &[Step::Feed(
            b"\x1b[2;4r\x1b[1;1Habc\x1b[2;1Hdef\x1b[3;1Hghi\x1b[4;1Hjkl\x1b[44m\x1b[S\x1b[43m\x1b[T\x1b[4;1H\x1b[42m\n",
        )],
    ).alone(),
    sgr(
        "the pen survives a save and restore",
        (10, 2),
        &[Step::Feed(
            b"\x1b[1;31;44m\x1b7\x1b[0m\x1b[2;1Ha\x1b8b\x1b[2;3H\x1b[0;4m\x1b[u\x1b[1;7Hc",
        )],
    ),
    sgr(
        "a restore with nothing saved clears the pen",
        (10, 2),
        &[Step::Feed(b"\x1b[1;31;44ma\x1b8b")],
    ),
    sgr(
        "reset clears the pen",
        (10, 2),
        &[Step::Feed(b"\x1b[1;31;44ma\x1bcb")],
    ).alone(),
    sgr(
        "the alignment test prints with the pen",
        (4, 2),
        &[Step::Feed(b"\x1b[H\x1b[1;44m\x1b#8\x1b[1;1Hz")],
    ).alone(),
    sgr(
        "motion keeps the pen",
        (20, 2),
        &[Step::Feed(b"\x1b[7;32ma\tb\r\x1b[2Cc\x1b[1Bd\x1b[0;9me")],
    ),
];
