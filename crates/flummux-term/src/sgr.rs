//! SGR: the colours and attributes printed characters take.
//!
//! Colours are palette indices, never brightened by bold. Blink (5, 6) and
//! the underline colour (58, 59) are accepted and ignored, and every
//! underline style is a plain underline. Colours come in the semicolon form
//! (`38;5;n`, `38;2;r;g;b`) and the colon form (`38:5:n`, `38:2:r:g:b`,
//! `38:2::r:g:b`).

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
        [4, ..] => pen.attrs.insert(Attrs::UNDERLINE),
        [7] => pen.attrs.insert(Attrs::REVERSE),
        [8] => pen.attrs.insert(Attrs::HIDDEN),
        [9] => pen.attrs.insert(Attrs::STRIKE),
        [21] => pen.attrs = pen.attrs.without(Attrs::BOLD),
        [22] => pen.attrs = pen.attrs.without(Attrs::BOLD | Attrs::DIM),
        [23] => pen.attrs = pen.attrs.without(Attrs::ITALIC),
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
mod tests;
