//! The alternate screen: a second grid with no history that a program draws
//! on and then leaves, so the screen it found comes back as it was.
//!
//! Each screen has its own cursor, pen, character sets and saved cursor;
//! the scroll region, tab stops, shift state and every mode are shared.
//! Swapping puts the screen on show in the emulator's own fields and the
//! other one in the [`Stash`].

use std::mem;

use crate::cell::Pen;
use crate::charset::Charset;
use crate::cursor::{self, Saved};
use crate::grid::{Grid, History};
use crate::reflow;
use crate::terminal::{CursorState, Emulator, Size};

/// The screen that is not on show.
#[derive(Debug, Clone)]
pub(crate) struct Stash {
    grid: Grid,
    cursor: CursorState,
    pen: Pen,
    charsets: [Charset; 4],
    saved: Saved,
}

impl Stash {
    /// A blank screen of `size`.
    pub(crate) fn new(size: Size) -> Stash {
        Stash {
            grid: Grid::new(size.cols, size.rows),
            cursor: CursorState::default(),
            pen: Pen::default(),
            charsets: [Charset::Ascii; 4],
            saved: Saved::default(),
        }
    }

    /// Changes the hidden screen to `size`, with `history` above it. It
    /// reflows when it is the primary screen.
    pub(crate) fn resize(&mut self, size: Size, history: &mut History, reflow: bool) {
        let mut screen = reflow::Screen {
            grid: &mut self.grid,
            cursor: &mut self.cursor,
            saved: &mut self.saved.cursor,
            history,
            reflow,
        };
        reflow::resize(&mut screen, size);
    }
}

/// How a program asked to change screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch {
    /// `?1049`: entering saves the cursor and clears the alternate screen,
    /// and leaving brings back the cursor from before, with the origin mode
    /// and shift it saved, as DECRC would (X22).
    SaveCursor,
    /// `?47`: the screens swap and the cursor stays where it is.
    Plain,
    /// `?1047`: as `?47`, and the alternate screen is cleared when left.
    ClearOnLeave,
}

/// Switches to the alternate screen, unless it is already on show.
pub(crate) fn enter(emu: &mut Emulator, switch: Switch) {
    if emu.modes.alt_screen {
        return;
    }
    if switch == Switch::SaveCursor {
        cursor::save(emu);
    }
    carry_cursor(emu);
    if switch == Switch::SaveCursor {
        let area = emu.stash.grid.clear(emu.pen.bg);
        emu.wrote(area);
    }
    swap(emu);
    emu.modes.alt_screen = true;
}

/// Switches back to the primary screen, unless it is already on show.
pub(crate) fn leave(emu: &mut Emulator, switch: Switch) {
    if !emu.modes.alt_screen {
        return;
    }
    if switch == Switch::ClearOnLeave {
        let area = emu.grid.clear(emu.pen.bg);
        emu.wrote(area);
    }
    if switch != Switch::SaveCursor {
        carry_cursor(emu);
    }
    swap(emu);
    emu.modes.alt_screen = false;
    if switch == Switch::SaveCursor {
        cursor::restore_modes(emu);
    }
}

/// Gives the screen that is not on show the cursor, pen and character sets
/// of the one that is.
fn carry_cursor(emu: &mut Emulator) {
    emu.stash.cursor = emu.cursor;
    emu.stash.pen = emu.pen;
    emu.stash.charsets = emu.charsets;
}

/// Puts the screen on show in the stash and the stashed one on show.
fn swap(emu: &mut Emulator) {
    let stash = &mut emu.stash;
    mem::swap(&mut emu.grid, &mut stash.grid);
    mem::swap(&mut emu.cursor, &mut stash.cursor);
    mem::swap(&mut emu.pen, &mut stash.pen);
    mem::swap(&mut emu.charsets, &mut stash.charsets);
    mem::swap(&mut emu.saved, &mut stash.saved);
}

#[cfg(test)]
mod tests;
