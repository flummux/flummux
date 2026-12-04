//! Cases for modes, replies and the alternate screen.

use super::{Case, Feature, Step, case};

/// A mode case.
const fn mode(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Modes, name, size, steps)
}

/// A reply case.
const fn reply(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::Replies, name, size, steps)
}

/// An alternate screen case.
const fn alt(name: &'static str, size: (u16, u16), steps: &'static [Step]) -> Case<'static> {
    case(Feature::AltScreen, name, size, steps)
}

/// A case that asks about private mode `$n`, sets it twice, resets it twice
/// and sets it again, asking after each, with text printed around them.
macro_rules! private_mode_case {
    ($n:literal) => {
        mode(
            concat!("private mode ", $n),
            (10, 4),
            &[Step::Feed(
                concat!(
                    "ab\x1b[?", $n, "$p\x1b[?", $n, "h\x1b[?", $n, "$p\x1b[?", $n, "h\x1b[?", $n,
                    "$p\x1b[?", $n, "l\x1b[?", $n, "$p\x1b[?", $n, "l\x1b[?", $n, "h\x1b[?", $n,
                    "$p\x1b[?", $n, "lcd"
                )
                .as_bytes(),
            )],
        )
    };
}

/// A case that sets private mode `$n`, prints, and asks about it.
macro_rules! set_and_ask {
    ($n:literal) => {
        mode(
            concat!("mode ", $n, " stays set"),
            (10, 4),
            &[Step::Feed(
                concat!("\x1b[?", $n, "hab\x1b[?", $n, "$p").as_bytes(),
            )],
        )
    };
}

/// Asks about every mode the oracle knows, one reply each.
macro_rules! all_queries {
    () => {
        concat!(
            "\x1b[?1$p\x1b[?3$p\x1b[?6$p\x1b[?7$p\x1b[?12$p\x1b[?25$p\x1b[?1000$p\x1b[?1002$p",
            "\x1b[?1003$p\x1b[?1004$p\x1b[?1005$p\x1b[?1006$p\x1b[?1007$p\x1b[?1042$p\x1b[?1049$p",
            "\x1b[?2004$p\x1b[4$p\x1b[20$p"
        )
    };
}

/// Moves every mode away from its default.
macro_rules! set_all {
    () => {
        concat!(
            "\x1b[?1;6;12;1000;1004;1005;1006;2004h\x1b[4;20h\x1b=\x1b[?25l\x1b[?7l\x1b[?1007l",
            "\x1b[?1042l"
        )
    };
}

pub(super) const MODES: &[Case<'static>] = &[
    private_mode_case!("1"),
    private_mode_case!("6"),
    private_mode_case!("7"),
    private_mode_case!("12"),
    private_mode_case!("25"),
    private_mode_case!("1000"),
    private_mode_case!("1002"),
    private_mode_case!("1003"),
    private_mode_case!("1004"),
    private_mode_case!("1005"),
    private_mode_case!("1006"),
    private_mode_case!("1007"),
    private_mode_case!("1042"),
    private_mode_case!("2004"),
    private_mode_case!("3"),
    private_mode_case!("1049"),
    set_and_ask!("1"),
    set_and_ask!("1004"),
    set_and_ask!("2004"),
    mode(
        "every mode starts at its default",
        (10, 4),
        &[Step::Feed(all_queries!().as_bytes())],
    ),
    mode(
        "every mode after setting them all",
        (10, 4),
        &[Step::Feed(
            concat!(set_all!(), "ab", all_queries!(), "\x1b[?25h").as_bytes(),
        )],
    ).alone(),
    mode(
        "reset undoes setting every mode",
        (10, 4),
        &[Step::Feed(
            concat!(
                "\x1b[?1;6;12;1000;1004;1005;1006;2004h\x1b[4;20h\x1b=",
                "\x1b[?1;6;12;1000;1004;1005;1006;2004l\x1b[4;20l\x1b>ab",
                "\x1b[?7;25;1007;1042h",
                all_queries!()
            )
            .as_bytes(),
        )],
    ).alone(),
    mode(
        "full reset restores every default",
        (10, 4),
        &[Step::Feed(
            concat!(set_all!(), "ab\x1b[44m\x1bcz", all_queries!(), "\x1b[Hq").as_bytes(),
        )],
    ).alone(),
    mode(
        "mouse modes replace one another",
        (10, 4),
        &[Step::Feed(
            concat!(
                "\x1b[?1000h\x1b[?1000$p\x1b[?1002h\x1b[?1000$p\x1b[?1002$p\x1b[?1003h",
                "\x1b[?1002$p\x1b[?1003$p\x1b[?1000h\x1b[?1003$p\x1b[?1000$p"
            )
            .as_bytes(),
        )],
    ),
    mode(
        "resetting a mouse mode that is not the current one changes nothing",
        (10, 4),
        &[Step::Feed(
            concat!(
                "\x1b[?1003h\x1b[?1000l\x1b[?1002l\x1b[?1003$p\x1b[?1003l\x1b[?1003$p",
                "\x1b[?1002h\x1b[?1000l\x1b[?1003l\x1b[?1002$p\x1b[?1002l\x1b[?1002$p"
            )
            .as_bytes(),
        )],
    ),
    mode(
        "several mouse modes in one sequence keep the last",
        (10, 4),
        &[Step::Feed(
            b"\x1b[?1000;1002h\x1b[?1000$p\x1b[?1002$p\x1b[?1003;1000h\x1b[?1000$p\x1b[?1003$p",
        )],
    ),
    mode(
        "the utf8 and sgr mouse encodings replace one another",
        (10, 4),
        &[Step::Feed(
            concat!(
                "\x1b[?1006h\x1b[?1005h\x1b[?1006$p\x1b[?1005$p\x1b[?1006h\x1b[?1005$p",
                "\x1b[?1006$p\x1b[?1005h\x1b[?1005l\x1b[?1006$p\x1b[?1006h\x1b[?1006l",
                "\x1b[?1005$p\x1b[?1006$p"
            )
            .as_bytes(),
        )],
    ),
    mode(
        "a list of modes sets each",
        (10, 4),
        &[Step::Feed(
            b"\x1b[?1;25;2004;1006h\x1b[?1$p\x1b[?2004$p\x1b[?25;1l\x1b[?25$p\x1b[?1$p\x1b[?2004$p",
        )],
    ),
    mode(
        "unknown modes are skipped and answered as unsupported",
        (10, 4),
        &[Step::Feed(
            concat!(
                "\x1b[?9999h\x1b[?9999$p\x1b[?1;9999;25l\x1b[?1$p\x1b[?25$p\x1b[?0$p\x1b[?2$p",
                "\x1b[?h\x1b[?l\x1b[?65535$p\x1b[99$p\x1b[0$p\x1b[99h\x1b[99$p\x1b[99l"
            )
            .as_bytes(),
        )],
    ),
    mode(
        "only the first part of a mode with colons counts",
        (10, 4),
        &[Step::Feed(
            b"\x1b[?1:2h\x1b[?1$p\x1b[?25:9l\x1b[?25$p\x1b[4:1h\x1b[4$p",
        )],
    ).alone(),
    mode(
        "a mode query with no number asks about mode 0",
        (10, 4),
        &[Step::Feed(b"\x1b[$p\x1b[?$p\x1b[0$p\x1b[?0$p\x1b[;$p")],
    ),
    mode(
        "queries with the wrong marks are ignored",
        (10, 4),
        &[Step::Feed(
            b"\x1b[>4$p\x1b[=4$p\x1b[?4;5$p\x1b[4;5$p\x1b[ 4$p\x1b[?4$q\x1b[?4$y\x1b[?>4$p",
        )],
    ),
    mode(
        "the keypad switches with escape equals and escape greater than",
        (10, 4),
        &[Step::Feed(b"\x1b=a\x1b=\x1b>b\x1b>\x1b=c")],
    ),
    mode(
        "the cursor hides and shows",
        (10, 4),
        &[
            Step::Feed(b"ab\x1b[?25l"),
            Step::Feed(b"cd\x1b[?25h"),
            Step::Feed(b"\x1b[?25l\x1b[?25l\x1b[2;2H"),
        ],
    ),
    mode(
        "line feed mode changes nothing the screen shows",
        (10, 4),
        &[Step::Feed(
            b"\x1b[20ha\nb\x1bEc\x0bd\x0ce\x1b[20$p\x1b[20lf\ng\x1b[20$p",
        )],
    ),
    mode(
        "insert mode is a mode that can be asked about",
        (10, 4),
        &[Step::Feed(
            b"abcd\x1b[1G\x1b[4$p\x1b[4hXY\x1b[4$p\x1b[4l\x1b[4$p",
        )],
    ),
    mode(
        "the cursor style changes whether the cursor blinks",
        (10, 4),
        &[Step::Feed(
            concat!(
                "\x1b[?12$p\x1b[1 q\x1b[?12$p\x1b[2 q\x1b[?12$p\x1b[3 q\x1b[?12$p\x1b[5 q",
                "\x1b[?12$p\x1b[0 q\x1b[?12$p\x1b[?12h\x1b[?12$p\x1b[4 q\x1b[?12$p\x1b[7 q",
                "\x1b[?12$p\x1b[?12h\x1b[6 q\x1b[?12$p\x1b[?12h\x1bc\x1b[?12$p"
            )
            .as_bytes(),
        )],
    ).alone(),
    mode(
        "column mode clears the screen, the region and homes the cursor",
        (10, 5),
        &[Step::Feed(
            b"\x1b[1;1Haaaaaaaaaa\x1b[2;1Hbbbbbbbbbb\x1b[3;1Hcccccccccc\x1b[2;4r\x1b[3;3H\x1b[?3hz\x1b[S",
        )],
    ).alone(),
    mode(
        "column mode in origin mode homes to the whole screen and clears with the pen",
        (10, 5),
        &[Step::Feed(
            b"\x1b[2;4r\x1b[?6h\x1b[3;3Hq\x1b[44m\x1b[?3l\x1b[?6$pz",
        )],
    ).alone(),
    mode(
        "column mode with a wrap pending",
        (5, 3),
        &[Step::Feed(b"abcde\x1b[?3hx\x1b[3;5Hyz\x1b[?3lw")],
    ),
    mode(
        "column mode on a single row",
        (10, 1),
        &[Step::Feed(b"abc\x1b[1;2r\x1b[?3hx")],
    ),
    mode(
        "wrap and origin mode as the mode query sees them",
        (6, 4),
        &[Step::Feed(
            b"\x1b[?7l\x1b[?6h\x1b[?7$p\x1b[?6$p\x1b[2;3r\x1b[?6$pabcdefgh\x1b[r\x1b[?6l\x1b[?7h\x1b[?7$p\x1b[?6$p",
        )],
    ).alone(),
];

pub(super) const REPLIES: &[Case<'static>] = &[
    reply(
        "device status 5 and 6",
        (10, 4),
        &[Step::Feed(b"\x1b[5n\x1b[6n\x1b[3;4H\x1b[6n")],
    ),
    reply(
        "device status with other arguments and marks",
        (10, 4),
        &[Step::Feed(
            b"\x1b[n\x1b[0n\x1b[1n\x1b[7n\x1b[15n\x1b[?6n\x1b[?5n\x1b[>6n\x1b[ 6n\x1b[5;6n\x1b[6;5n\x1b[05n\x1b[006n",
        )],
    ),
    reply(
        "the cursor report ignores origin mode",
        (10, 6),
        &[Step::Feed(b"\x1b[3;5r\x1b[?6h\x1b[2;2H\x1b[6n\x1b[r\x1b[?6l\x1b[3;3H\x1b[6n")],
    ).alone(),
    reply(
        "the cursor report on the last column with a wrap pending",
        (5, 3),
        &[Step::Feed(b"abcde\x1b[6n\x1b[2;5H\x1b[6n\x1bcx\x1b[6n")],
    ).alone(),
    reply(
        "the cursor report after wide characters and tabs",
        (10, 3),
        &[Step::Feed("中文\x1b[6n\t\x1b[6n\r\n\x1b[6n".as_bytes())],
    ),
    reply(
        "primary device attributes",
        (10, 4),
        &[Step::Feed(b"\x1b[c\x1b[0c\x1b[00c\x1bZ")],
    ),
    reply(
        "device attributes with other arguments and marks",
        (10, 4),
        &[Step::Feed(
            b"\x1b[1c\x1b[5c\x1b[?c\x1b[=c\x1b[?0c\x1b[ c\x1b[1;0c\x1b[0;1c\x1b[0;c\x1b[;c",
        )],
    ),
    reply(
        "secondary device attributes",
        (10, 4),
        &[Step::Feed(
            b"\x1b[>c\x1b[>0c\x1b[>00c\x1b[>1c\x1b[>>c\x1b[>?c\x1b[?>c",
        )],
    ),
    reply(
        "the text area size in characters",
        (13, 7),
        &[Step::Feed(b"\x1b[18t\x1b[18;1t\x1b[18;2;3t")],
    ),
    reply(
        "window operations that are not answered",
        (10, 4),
        &[Step::Feed(
            b"\x1b[t\x1b[14t\x1b[22t\x1b[23t\x1b[22;0t\x1b[23;0t\x1b[19t\x1b[8;24;80t\x1b[15t\x1b[16t\x1b[0t\x1b[1t\x1b[2t\x1b[11t\x1b[13t\x1b[20t\x1b[21t\x1b[?18t\x1b[>18t",
        )],
    ),
    reply(
        "a query split across feeds",
        (10, 4),
        &[
            Step::Feed(b"ab\x1b[6"),
            Step::Feed(b"n\x1b[?25$"),
            Step::Feed(b"p\x1b"),
            Step::Feed(b"[c"),
        ],
    ),
    reply(
        "two queries in one feed",
        (10, 4),
        &[Step::Feed(
            b"\x1b[5n\x1b[6n\x1b[c\x1b[?1$p\x1b[18t\x1b[>c\x1bZ",
        )],
    ),
    reply(
        "a query answered between prints",
        (10, 4),
        &[Step::Feed(b"a\x1b[6nb\x1b[6nc")],
    ),
    reply(
        "every mode query",
        (10, 4),
        &[Step::Feed(all_queries!().as_bytes())],
    ),
    reply(
        "colour and title queries in osc get no reply",
        (12, 3),
        &[Step::Feed(
            concat!(
                "\x1b]0;?\x07a\x1b]2;?\x1b\\b\x1b]4;1;?\x07c\x1b]10;?\x07d\x1b]11;?\x1b\\e",
                "\x1b]12;?\x07f\x1b]52;c;?\x07g\x1b]104\x07\x1b]110\x07\x1b]111\x07h"
            )
            .as_bytes(),
        )],
    ),
    reply(
        "osc that sets things gets no reply",
        (12, 3),
        &[Step::Feed(
            concat!(
                "\x1b]0;title\x07a\x1b]2;title\x1b\\b\x1b]4;1;rgb:ff/00/00\x07c",
                "\x1b]10;#ffffff\x07d\x1b]11;rgb:00/00/00\x07e\x1b]52;c;aGVsbG8=\x07f",
                "\x1b]8;;http://example.com\x07link\x1b]8;;\x07g\x1b]7;file:///tmp\x07h"
            )
            .as_bytes(),
        )],
    ),
    reply(
        "an osc that is cancelled and one that is cut by an escape",
        (12, 3),
        &[Step::Feed(
            b"\x1b]0;ti\x18a\x1b]0;ti\x1ab\x1b]0;ti\x1b[6nc\x1b]0;\x1b\\d",
        )],
    ),
    reply(
        "dcs strings get no reply",
        (12, 3),
        &[Step::Feed(
            concat!(
                "\x1bP$qm\x1b\\a\x1bP$q q\x1b\\b\x1bP+q544e\x1b\\c\x1bP1$r0m\x1b\\d",
                "\x1bPqabc\x1b\\e\x1bP0;1|17/ab\x1b\\f\x1bP=1s\x1b\\g\x1bP\x1b\\h"
            )
            .as_bytes(),
        )],
    ),
    reply(
        "a dcs string split across feeds",
        (12, 3),
        &[
            Step::Feed(b"a\x1bP$q"),
            Step::Feed(b"m\x1b"),
            Step::Feed(b"\\b\x1b[6nc"),
        ],
    ),
    reply(
        "kitty keyboard and other key protocol queries get no reply",
        (12, 3),
        &[Step::Feed(
            b"\x1b[?u\x1b[>1u\x1b[?u\x1b[<u\x1b[=1;1u\x1b[?u\x1b[>4;1m\x1b[?4m\x1b[>4;2m\x1b[>0q\x1b[>c",
        )],
    ),
    reply(
        "cursor style and title stack operations get no reply",
        (12, 3),
        &[Step::Feed(
            b"\x1b[ q\x1b[1 q\x1b[6 q\x1b[7 q\x1b[22;0t\x1b[22;1t\x1b[22;2t\x1b[23;0t\x1b[23;2t\x1b[0 q",
        )],
    ),
    reply(
        "a reply never moves the cursor or adds marks",
        (10, 4),
        &[Step::Feed(
            "e\u{301}\x1b[6n\u{301}\x1b[5n\u{301}\x1b[c\u{301}\x1b[18t\u{301}\x1b[?25$p\u{301}"
                .as_bytes(),
        )],
    ),
    reply(
        "a query inside a scroll region and origin mode",
        (10, 6),
        &[Step::Feed(
            b"\x1b[2;4r\x1b[?6h\x1b[6n\x1b[99;99H\x1b[6n\x1b[?6$p\x1b[18t",
        )],
    ).alone(),
];

pub(super) const ALT_SCREEN: &[Case<'static>] = &[
    alt(
        "text on both screens",
        (10, 4),
        &[
            Step::Feed(b"primary\r\nline two"),
            Step::Feed(b"\x1b[?1049halt\r\nscreen\x1b[?1049$p"),
            Step::Feed(b"\x1b[?1049l\x1b[?1049$pmore"),
        ],
    ),
    alt(
        "the alternate screen starts blank and is cleared on each entry",
        (10, 4),
        &[Step::Feed(
            b"abc\x1b[?1049hxyz\x1b[2;2Hq\x1b[?1049l\x1b[?1049hm\x1b[?1049l\x1b[?1049h\x1b[?1049l",
        )],
    ),
    alt(
        "leaving restores the cursor from entry",
        (10, 4),
        &[Step::Feed(
            b"a\x1b[3;4H\x1b[?1049h\x1b[1;1Hxyz\x1b[4;9H\x1b[?1049lq",
        )],
    ),
    alt(
        "entering at a different cursor position keeps it on the alternate screen",
        (10, 4),
        &[Step::Feed(b"\x1b[2;5Hab\x1b[?1049hc\x1b[?1049ld")],
    ),
    alt(
        "entering twice and leaving twice",
        (10, 4),
        &[Step::Feed(
            b"p\x1b[?1049ha\x1b[2;2H\x1b[?1049hb\x1b[?1049lc\x1b[?1049ld\x1b[?1049$p",
        )],
    ),
    alt(
        "a pending wrap goes with the cursor",
        (5, 3),
        &[Step::Feed(
            b"abcde\x1b[?1049hxy\x1b[?1049l\x1b[?1049hz\x1b[?1049lw",
        )],
    ),
    alt(
        "the pen and its background go to the alternate screen and come back",
        (6, 3),
        &[Step::Feed(
            b"\x1b[31;1mA\x1b[?1049hB\x1b[44m\x1b[2J\x1b[1;1HC\x1b[0m\x1b[?1049lD\x1b[44m\x1b[?1049hE\x1b[?1049lF",
        )],
    ),
    alt(
        "an entry clears the alternate screen with the pen background",
        (6, 3),
        &[Step::Feed(
            b"\x1b[42m\x1b[?1049hx\x1b[0m\x1b[?1049lg\x1b[41m\x1b[?1049h\x1b[?1049l",
        )],
    ),
    alt(
        "character sets belong to each screen",
        (6, 3),
        &[Step::Feed(
            b"\x1b(0q\x1b[?1049hq\x1b(0q\x1b)0\x0eq\x0f\x1b[?1049lq\x0eq\x0f\x1b(Bq",
        )],
    ),
    alt(
        "save and restore belong to each screen",
        (10, 4),
        &[Step::Feed(
            b"\x1b[2;3H\x1b7\x1b[4;1H\x1b[?1049h\x1b8x\x1b[3;3H\x1b7\x1b[?1049l\x1b8y\x1b[?1049h\x1b8z\x1b[?1049l",
        )],
    ),
    alt(
        "the scroll region and origin mode go across the swap",
        (10, 6),
        &[Step::Feed(
            b"\x1b[2;4r\x1b[?6h\x1b[?1049h\x1b[1;1Hx\x1b[9;1Hy\x1b[?1049l\x1b[1;1Hz\x1b[S",
        )],
    ).alone(),
    alt(
        "scrolling on the alternate screen makes no history",
        (6, 3),
        &[Step::Feed(
            b"keep\r\n1\r\n2\r\n3\x1b[?1049h\r\n\r\n\r\na\r\nb\r\nc\r\nd\x1b[?1049l",
        )],
    ),
    alt(
        "editing on the alternate screen leaves the primary one alone",
        (10, 4),
        &[Step::Feed(
            b"aaaa\r\nbbbb\r\ncccc\r\ndddd\x1b[?1049h\x1b[2;2H\x1b[2J\x1b[L\x1b[2Mxy\x1b[?1049l",
        )],
    ),
    alt(
        "wide characters on the alternate screen",
        (6, 3),
        &[Step::Feed(
            "中a\x1b[?1049h文字x\x1b[1;2H\x1b[P\x1b[?1049l中".as_bytes(),
        )],
    ).alone(),
    alt(
        "erasing the whole alternate screen",
        (6, 3),
        &[Step::Feed(b"abc\x1b[?1049hdef\x1b[2Jg\x1b[3J\x1b[?1049lh")],
    ).alone(),
    alt(
        "leaving the alternate screen when not on it does nothing",
        (10, 4),
        &[Step::Feed(
            b"a\x1b[?1049lb\x1b[2;2H\x1b[?1049lc\x1b[?1049$p",
        )],
    ),
    alt(
        "the keypad and cursor key modes go across the swap",
        (10, 4),
        &[Step::Feed(
            b"\x1b=\x1b[?1h\x1b[?1049h\x1b>\x1b[?1l\x1b[?1000h\x1b[?1049l\x1b[?1$p\x1b[?1000$p",
        )],
    ),
    alt(
        "a full reset on the alternate screen",
        (8, 4),
        &[Step::Feed(
            b"abc\x1b[3;3H\x1b7\x1b[?1049hdef\x1b[1;1H\x1b[44m\x1b7\x1bcx\x1b[?1049$p\x1b8y\x1b[?1049h\x1b[?1049lz",
        )],
    ).alone(),
    alt(
        "a full reset on the alternate screen then leaving",
        (8, 4),
        &[Step::Feed(
            b"abc\x1b[?1049h\x1b[2;2Hdef\x1bc\x1b[?1049lx",
        )],
    ).alone(),
    alt(
        "the cursor hides on one screen and shows on the other",
        (8, 4),
        &[Step::Feed(
            b"\x1b[?25l\x1b[?1049h\x1b[?25$p\x1b[?25h\x1b[?1049l\x1b[?25$p",
        )],
    ),
    alt(
        "insert mode and tab stops go across the swap",
        (12, 3),
        &[Step::Feed(
            b"\x1b[4h\x1b[3g\x1b[1;4H\x1bH\x1b[?1049h\x1b[1Gab\tc\x1b[?1049lXY\tZ",
        )],
    ).alone(),
    alt(
        "cursor reports on the alternate screen",
        (10, 4),
        &[Step::Feed(
            b"\x1b[3;5H\x1b[6n\x1b[?1049h\x1b[6n\x1b[2;2H\x1b[6n\x1b[18t\x1b[?1049l\x1b[6n",
        )],
    ),
];
