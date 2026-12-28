//! SGR: the colours and attributes printed characters take.
//!
//! Colours are palette indices, never brightened by bold. The underline
//! colour (58, 59) is accepted and ignored, and every underline style, and
//! 21's double underline, is a plain underline. 21 leaves bold alone (X33).
//! Rapid blink (6) is the same as blink (5); alacritty ignores both (X47).
//! Colours come in the semicolon form (`38;5;n`, `38;2;r;g;b`) and the colon
//! form (`38:5:n`, `38:2:r:g:b`, `38:2::r:g:b`).

use flummux_protocol::{Attrs, Color};
use vte::Params;

use crate::cell::Pen;

/// Keeps the 16 palette entries the basic colours name.
const PALETTE_MASK: u8 = 0x0f;
/// Palette index of the first bright colour.
const BRIGHT: u16 = 8;

/// The selector after 38, 48 or 58 that is followed by an index.
const INDEXED: u16 = 5;
/// The selector after 38, 48 or 58 that is followed by red, green and blue.
const TRUE_COLOUR: u16 = 2;
/// The most fields a colon colour has without a colour-space field.
const COLON_WITHOUT_SPACE: usize = 4;

/// Applies every parameter of an SGR sequence to `pen`. No parameters at all
/// is a reset.
pub(crate) fn apply(params: &Params, pen: &mut Pen) {
    if params.is_empty() {
        *pen = Pen::default();
        return;
    }
    let mut iter = params.iter();
    while let Some(param) = iter.next() {
        match *param {
            [38] => set(&mut pen.fg, semicolon_colour(&mut iter)),
            [48] => set(&mut pen.bg, semicolon_colour(&mut iter)),
            [58] => {
                semicolon_colour(&mut iter);
            }
            [38, ref rest @ ..] => set(&mut pen.fg, colon_colour(rest)),
            [48, ref rest @ ..] => set(&mut pen.bg, colon_colour(rest)),
            _ => simple(pen, param),
        }
    }
}

/// Replaces `slot` with `colour`, if there is one.
fn set(slot: &mut Color, colour: Option<Color>) {
    if let Some(colour) = colour {
        *slot = colour;
    }
}

/// Applies a parameter that takes no colour arguments. Unknown ones do
/// nothing.
fn simple(pen: &mut Pen, param: &[u16]) {
    match *param {
        [0] => *pen = Pen::default(),
        [1] => pen.attrs.insert(Attrs::BOLD),
        [2] => pen.attrs.insert(Attrs::DIM),
        [3] => pen.attrs.insert(Attrs::ITALIC),
        [4, 0] | [24] => pen.attrs = pen.attrs.without(Attrs::UNDERLINE),
        [4, ..] | [21] => pen.attrs.insert(Attrs::UNDERLINE),
        [5 | 6] => pen.attrs.insert(Attrs::BLINK),
        [7] => pen.attrs.insert(Attrs::REVERSE),
        [8] => pen.attrs.insert(Attrs::HIDDEN),
        [9] => pen.attrs.insert(Attrs::STRIKE),
        [22] => pen.attrs = pen.attrs.without(Attrs::BOLD | Attrs::DIM),
        [23] => pen.attrs = pen.attrs.without(Attrs::ITALIC),
        [25] => pen.attrs = pen.attrs.without(Attrs::BLINK),
        [27] => pen.attrs = pen.attrs.without(Attrs::REVERSE),
        [28] => pen.attrs = pen.attrs.without(Attrs::HIDDEN),
        [29] => pen.attrs = pen.attrs.without(Attrs::STRIKE),
        [n @ 30..=37] => pen.fg = palette(n - 30),
        [39] => pen.fg = Color::Default,
        [n @ 40..=47] => pen.bg = palette(n - 40),
        [49] => pen.bg = Color::Default,
        [n @ 90..=97] => pen.fg = palette(n - 90 + BRIGHT),
        [n @ 100..=107] => pen.bg = palette(n - 100 + BRIGHT),
        _ => {}
    }
}

/// Palette entry `n`, which is below 16: the mask makes it so whatever `n`
/// is.
fn palette(n: u16) -> Color {
    let [low, _] = n.to_le_bytes();
    Color::Indexed(low & PALETTE_MASK)
}

/// The colour after a bare 38, 48 or 58, read from the parameters that
/// follow, taking the first value of each. What it reads is gone from `rest`
/// even when the colour turns out to be malformed, so SGR parsing carries on
/// from where the colour stopped.
fn semicolon_colour<'a>(rest: &mut impl Iterator<Item = &'a [u16]>) -> Option<Color> {
    colour(&mut rest.map(|p| p.first().copied().unwrap_or(0)))
}

/// The colour in `38:...`, where `rest` is everything after the 38. With more
/// than four fields the one after the selector is a colour-space id, which is
/// skipped.
fn colon_colour(rest: &[u16]) -> Option<Color> {
    let skip = if rest.len() > COLON_WITHOUT_SPACE {
        2
    } else {
        1
    };
    let (selector, args) = (*rest.first()?, rest.get(skip..)?);
    colour(&mut std::iter::once(selector).chain(args.iter().copied()))
}

/// A selector, then the values it needs. A value past 255 is no colour.
fn colour(values: &mut dyn Iterator<Item = u16>) -> Option<Color> {
    match values.next()? {
        TRUE_COLOUR => {
            let r = u8::try_from(values.next()?).ok()?;
            let g = u8::try_from(values.next()?).ok()?;
            let b = u8::try_from(values.next()?).ok()?;
            Some(Color::Rgb(r, g, b))
        }
        INDEXED => Some(Color::Indexed(u8::try_from(values.next()?).ok()?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{Attrs, Color};

    use crate::cell::Pen;
    use crate::testing::{cell, term};

    /// The pen after `bytes` have been fed to a fresh terminal, as the cell
    /// printed next shows it.
    fn pen(bytes: &str) -> Pen {
        let t = term(10, 2, format!("{bytes}x").as_bytes());
        let c = cell(&t, 0, 0);
        Pen {
            fg: c.fg,
            bg: c.bg,
            attrs: c.attrs,
        }
    }

    /// The pen after a sequence of SGR parameters.
    fn sgr(params: &str) -> Pen {
        pen(&format!("\x1b[{params}m"))
    }

    fn fg(params: &str) -> Color {
        sgr(params).fg
    }

    fn attrs(params: &str) -> Attrs {
        sgr(params).attrs
    }

    #[test]
    fn bold_does_not_change_the_colour_index() {
        let t = term(10, 1, b"\x1b[1;31mx");
        let c = cell(&t, 0, 0);
        assert_eq!(c.fg, Color::Indexed(1));
        assert_eq!(c.attrs, Attrs::BOLD);
    }

    #[test]
    fn attributes_set_and_reset() {
        let pairs = [
            ("1", "22", Attrs::BOLD),
            ("2", "22", Attrs::DIM),
            ("3", "23", Attrs::ITALIC),
            ("4", "24", Attrs::UNDERLINE),
            ("5", "25", Attrs::BLINK),
            ("6", "25", Attrs::BLINK),
            ("7", "27", Attrs::REVERSE),
            ("8", "28", Attrs::HIDDEN),
            ("9", "29", Attrs::STRIKE),
        ];
        for (on, off, attr) in pairs {
            assert_eq!(attrs(on), attr, "{on}");
            assert_eq!(attrs(&format!("{on};{off}")), Attrs::EMPTY, "{off}");
        }
    }

    /// X33: alacritty reads 21 as cancelling bold, where ECMA-48, xterm and
    /// tmux read it as double underline. There is one underline flag, so
    /// 21 sets a plain underline, as 4:2 does, and leaves bold and faint
    /// alone.
    #[test]
    fn x33_21_underlines_and_keeps_bold_and_faint() {
        assert_eq!(attrs("1;21"), Attrs::BOLD | Attrs::UNDERLINE);
        assert_eq!(attrs("2;21"), Attrs::DIM | Attrs::UNDERLINE);
        assert_eq!(attrs("1;2;21"), Attrs::BOLD | Attrs::DIM | Attrs::UNDERLINE);
        assert_eq!(pen("\x1b[1m\x1b[21m").attrs, Attrs::BOLD | Attrs::UNDERLINE);
        assert_eq!(attrs("21"), attrs("4:2"));
    }

    /// X33: 21 is an underline where alacritty cancels bold (see
    /// `x33_21_underlines_and_keeps_bold_and_faint`), so 24 clears it.
    #[test]
    fn x33_24_clears_the_underline_21_set() {
        assert_eq!(attrs("21;24"), Attrs::EMPTY);
        assert_eq!(attrs("1;21;24"), Attrs::BOLD);
        assert_eq!(attrs("21;4:0"), Attrs::EMPTY);
    }

    /// X33: 21 is an underline where alacritty cancels bold (see
    /// `x33_21_underlines_and_keeps_bold_and_faint`), so 22 clears bold and
    /// faint but not the underline.
    #[test]
    fn x33_22_clears_bold_and_faint_but_not_the_underline() {
        assert_eq!(attrs("1;2;21;22"), Attrs::UNDERLINE);
        assert_eq!(pen("\x1b[1;21m\x1b[22m").attrs, Attrs::UNDERLINE);
        assert_eq!(attrs("1;2;22"), Attrs::EMPTY);
    }

    /// X33: 21 is an underline where alacritty cancels bold (see
    /// `x33_21_underlines_and_keeps_bold_and_faint`); in a list it takes
    /// only its own parameter.
    #[test]
    fn x33_21_in_a_list_takes_only_its_own_parameter() {
        let p = sgr("1;21;31");
        assert_eq!(
            (p.fg, p.attrs),
            (Color::Indexed(1), Attrs::BOLD | Attrs::UNDERLINE)
        );
    }

    #[test]
    fn zero_and_no_parameters_reset_everything() {
        let busy = "1;3;4;5;7;31;42";
        assert_eq!(sgr(&format!("{busy};0")), Pen::default());
        assert_eq!(sgr(&format!("{busy};")), Pen::default());
        assert_eq!(pen(&format!("\x1b[{busy}m\x1b[m")), Pen::default());
        assert_eq!(pen(&format!("\x1b[{busy}m\x1b[;m")), Pen::default());
    }

    /// X47: alacritty ignores blink; tmux passes it on, and has one blink
    /// for the slow (5) and the rapid (6).
    #[test]
    fn x47_blink_is_its_own_attribute() {
        assert_eq!(attrs("6"), attrs("5"));
        assert_eq!(attrs("1;5;6;25"), Attrs::BOLD);
        assert_eq!(attrs("1;5;22"), Attrs::BLINK);
        assert_eq!(attrs("5;25:1"), Attrs::BLINK);
    }

    #[test]
    fn every_underline_style_is_an_underline() {
        for style in ["4", "4:1", "4:2", "4:3", "4:4", "4:5", "4:9"] {
            assert_eq!(attrs(style), Attrs::UNDERLINE, "{style}");
        }
        assert_eq!(attrs("4;4:0"), Attrs::EMPTY);
        assert_eq!(attrs("4:3;24"), Attrs::EMPTY);
    }

    #[test]
    fn the_sixteen_colours_are_palette_indices() {
        for n in 0..8u8 {
            assert_eq!(fg(&format!("{}", 30 + u16::from(n))), Color::Indexed(n));
            assert_eq!(sgr(&format!("{}", 40 + u16::from(n))).bg, Color::Indexed(n));
            assert_eq!(fg(&format!("{}", 90 + u16::from(n))), Color::Indexed(n + 8));
            assert_eq!(
                sgr(&format!("{}", 100 + u16::from(n))).bg,
                Color::Indexed(n + 8)
            );
        }
        assert_eq!(fg("31;39"), Color::Default);
        assert_eq!(sgr("41;49").bg, Color::Default);
    }

    #[test]
    fn extended_colours_in_the_semicolon_form() {
        assert_eq!(fg("38;5;200"), Color::Indexed(200));
        assert_eq!(fg("38;2;1;2;3"), Color::Rgb(1, 2, 3));
        assert_eq!(sgr("48;5;9").bg, Color::Indexed(9));
        assert_eq!(sgr("48;2;4;5;6").bg, Color::Rgb(4, 5, 6));
    }

    #[test]
    fn extended_colours_in_the_colon_form() {
        assert_eq!(fg("38:5:200"), Color::Indexed(200));
        assert_eq!(fg("38:2:1:2:3"), Color::Rgb(1, 2, 3));
        assert_eq!(fg("38:2::1:2:3"), Color::Rgb(1, 2, 3));
        assert_eq!(fg("38:2:7:1:2:3"), Color::Rgb(1, 2, 3));
        assert_eq!(sgr("48:2::4:5:6").bg, Color::Rgb(4, 5, 6));
        assert_eq!(sgr("48:5:9").bg, Color::Indexed(9));
    }

    #[test]
    fn a_colon_colour_takes_no_later_parameter() {
        let p = sgr("38:5:7;1");
        assert_eq!((p.fg, p.attrs), (Color::Indexed(7), Attrs::BOLD));
    }

    #[test]
    fn a_malformed_semicolon_colour_takes_what_it_read() {
        assert_eq!(sgr("38;1;31").fg, Color::Indexed(1));
        assert_eq!(sgr("38;1;1").attrs, Attrs::BOLD);
        assert_eq!(sgr("38;5;300;31").fg, Color::Indexed(1));
        let p = sgr("38;2;1;300;1;1");
        assert_eq!((p.fg, p.attrs), (Color::Default, Attrs::BOLD));
        assert_eq!(sgr("38;5").fg, Color::Default);
        assert_eq!(sgr("1;38;2;1;2").attrs, Attrs::BOLD);
    }

    #[test]
    fn a_malformed_colon_colour_is_ignored() {
        for params in ["38:5:300", "38:2:1:2", "38:1:2:3", "38:", "38:5"] {
            assert_eq!(fg(params), Color::Default, "{params}");
        }
    }

    #[test]
    fn the_underline_colour_is_ignored_but_takes_its_parameters() {
        assert_eq!(sgr("58;5;1"), Pen::default());
        assert_eq!(sgr("58;2;1;2;3"), Pen::default());
        assert_eq!(sgr("58:2::1:2:3"), Pen::default());
        assert_eq!(attrs("58;5;1;3"), Attrs::ITALIC);
        assert_eq!(sgr("59"), Pen::default());
    }

    #[test]
    fn unknown_parameters_do_nothing() {
        for params in [
            "10", "11", "53", "66", "98", "108", "300", "1:2", "0:1", "21:1", "5:0", "5:1", "6:1",
        ] {
            assert_eq!(sgr(params), Pen::default(), "{params}");
        }
        assert_eq!(attrs("300;1"), Attrs::BOLD);
    }

    #[test]
    fn more_parameters_than_the_parser_keeps_ignore_the_sequence() {
        let thirty_two = format!("{}31", "1;".repeat(31));
        assert_eq!(fg(&thirty_two), Color::Indexed(1));
        let thirty_three = format!("{}31", "1;".repeat(32));
        assert_eq!(sgr(&thirty_three), Pen::default());
    }

    #[test]
    fn marked_sequences_are_not_sgr() {
        for seq in ["\x1b[>1m", "\x1b[?1m", "\x1b[ 1m", "\x1b[1$m"] {
            assert_eq!(pen(seq), Pen::default(), "{seq:?}");
        }
    }

    #[test]
    fn printed_cells_take_the_whole_pen() {
        let t = term(10, 1, b"\x1b[1;3;38;5;4;48;2;1;2;3mx");
        let c = cell(&t, 0, 0);
        assert_eq!(c.fg, Color::Indexed(4));
        assert_eq!(c.bg, Color::Rgb(1, 2, 3));
        assert_eq!(c.attrs, Attrs::BOLD | Attrs::ITALIC);
    }

    #[test]
    fn erasing_takes_the_background_only() {
        let t = term(10, 1, b"\x1b[1;5;31;44mabc\x1b[1G\x1b[2X");
        let blank = cell(&t, 0, 0);
        assert_eq!(blank.ch, ' ');
        assert_eq!(blank.bg, Color::Indexed(4));
        assert_eq!(blank.fg, Color::Default);
        assert_eq!(blank.attrs, Attrs::EMPTY);
    }
}
