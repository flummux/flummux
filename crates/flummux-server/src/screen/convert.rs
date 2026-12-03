//! Conversions from `alacritty_terminal` cell types to protocol types.

use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell as AlacCell, Flags};
use alacritty_terminal::vte::ansi::Color as AlacColor;
use flummux_protocol::{Attrs, Cell, CellWidth, Color, MAX_ZEROWIDTH, TermModes};

use super::{MouseReport, PaneModes};

/// First dim named colour (`DimBlack`) in alacritty's numbering.
const DIM_BASE: usize = 259;
/// Last dim named colour (`DimWhite`).
const DIM_LAST: usize = 266;

pub(super) fn color(c: AlacColor) -> Color {
    match c {
        AlacColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        AlacColor::Indexed(i) => Color::Indexed(i),
        AlacColor::Named(n) => match n as usize {
            // Dim variants keep their base index; the DIM attribute carries
            // the dimming. Foreground, background and cursor colours are the
            // terminal defaults.
            i @ 0..=15 => Color::Indexed(index_u8(i)),
            i @ DIM_BASE..=DIM_LAST => Color::Indexed(index_u8(i - DIM_BASE)),
            _ => Color::Default,
        },
    }
}

/// Narrows a palette index already known to be below 256.
fn index_u8(i: usize) -> u8 {
    u8::try_from(i).unwrap_or(0)
}

fn attrs(flags: Flags) -> Attrs {
    let table = [
        (Flags::BOLD, Attrs::BOLD),
        (Flags::DIM, Attrs::DIM),
        (Flags::ITALIC, Attrs::ITALIC),
        (Flags::ALL_UNDERLINES, Attrs::UNDERLINE),
        (Flags::INVERSE, Attrs::REVERSE),
        (Flags::HIDDEN, Attrs::HIDDEN),
        (Flags::STRIKEOUT, Attrs::STRIKE),
    ];
    let mut out = Attrs::EMPTY;
    for (flag, attr) in table {
        if flags.intersects(flag) {
            out.insert(attr);
        }
    }
    out
}

/// How a cell occupies the grid.
///
/// A leading spacer, which pads the end of a row when a wide character wrapped
/// to the next one, has no `Wide` before it, so it is a normal cell.
fn width(flags: Flags) -> CellWidth {
    if flags.contains(Flags::WIDE_CHAR) {
        CellWidth::Wide
    } else if flags.contains(Flags::WIDE_CHAR_SPACER) {
        CellWidth::WideSpacer
    } else {
        CellWidth::Normal
    }
}

/// Converts one cell, keeping at most [`MAX_ZEROWIDTH`] combining marks. The
/// emulator keeps every mark it is fed (an upstream limit), and copying them
/// all would let one cell make every frame too big to send.
pub(super) fn cell(c: &AlacCell) -> Cell {
    let marks = c.zerowidth().unwrap_or_default();
    Cell {
        ch: c.c,
        zerowidth: marks[..marks.len().min(MAX_ZEROWIDTH)].to_vec(),
        width: width(c.flags),
        fg: color(c.fg),
        bg: color(c.bg),
        attrs: attrs(c.flags),
    }
}

/// Trims `cell` to [`MAX_ZEROWIDTH`] combining marks. The emulator has no cap
/// of its own (fixed upstream after 0.26.0) and `Cell` offers no way to
/// truncate, so the cell is rebuilt. A cell this abusive loses its underline
/// colour and hyperlink; the character, colours and flags are kept.
pub(super) fn cap_zerowidth(cell: &mut AlacCell) {
    let Some(marks) = cell.zerowidth().filter(|m| m.len() > MAX_ZEROWIDTH) else {
        return;
    };
    let kept = marks[..MAX_ZEROWIDTH].to_vec();
    let mut capped = AlacCell::default();
    (capped.c, capped.fg, capped.bg, capped.flags) = (cell.c, cell.fg, cell.bg, cell.flags);
    for mark in kept {
        capped.push_zerowidth(mark);
    }
    *cell = capped;
}

pub(super) fn modes(m: TermMode) -> TermModes {
    TermModes {
        app_cursor: m.contains(TermMode::APP_CURSOR),
        app_keypad: m.contains(TermMode::APP_KEYPAD),
        bracketed_paste: m.contains(TermMode::BRACKETED_PASTE),
    }
}

pub(super) fn pane_modes(m: TermMode) -> PaneModes {
    let mouse = if m.contains(TermMode::MOUSE_MOTION) {
        MouseReport::Motion
    } else if m.contains(TermMode::MOUSE_DRAG) {
        MouseReport::Drag
    } else if m.contains(TermMode::MOUSE_REPORT_CLICK) {
        MouseReport::Click
    } else {
        MouseReport::Off
    };
    PaneModes {
        term: modes(m),
        mouse,
        sgr_mouse: m.contains(TermMode::SGR_MOUSE),
        focus_events: m.contains(TermMode::FOCUS_IN_OUT),
        alt_screen: m.contains(TermMode::ALT_SCREEN),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::vte::ansi::NamedColor;

    #[test]
    fn combining_marks_are_capped() {
        let mut alac = AlacCell::default();
        for _ in 0..(MAX_ZEROWIDTH * 100) {
            alac.push_zerowidth('\u{301}');
        }
        assert_eq!(cell(&alac).zerowidth.len(), MAX_ZEROWIDTH);
        alac.c = 'e';
        assert_eq!(cell(&alac).ch, 'e');
    }

    #[test]
    fn named_colours_map_to_palette_or_default() {
        assert_eq!(
            color(AlacColor::Named(NamedColor::DimRed)),
            Color::Indexed(1)
        );
        assert_eq!(
            color(AlacColor::Named(NamedColor::DimBlack)),
            Color::Indexed(0)
        );
        assert_eq!(
            color(AlacColor::Named(NamedColor::DimWhite)),
            Color::Indexed(7)
        );
        assert_eq!(
            color(AlacColor::Named(NamedColor::BrightRed)),
            Color::Indexed(9)
        );
        assert_eq!(
            color(AlacColor::Named(NamedColor::Foreground)),
            Color::Default
        );
        assert_eq!(
            color(AlacColor::Named(NamedColor::Background)),
            Color::Default
        );
    }
}
