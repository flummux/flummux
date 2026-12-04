//! Synchronized updates (mode 2026). From BSU to ESU the view shows the
//! screen as it was when the update began, while output carries on
//! underneath it; modes and replies are never held back.
//!
//! The frozen screen shares its rows with the live one, and the live screen
//! copies a row before writing to it while it is shared, so a freeze costs a
//! pointer per row and a copy per row written.

use crate::grid::{Grid, History};
use crate::terminal::{Cursor, Emulator};

/// The view as it stood when an update began.
#[derive(Debug, Clone)]
pub(crate) struct Frozen {
    pub(crate) grid: Grid,
    /// The cursor drawn on `grid`; `visible` is whether the program showed
    /// it.
    cursor: Cursor,
    /// The view was of the alternate screen, which shows no history.
    alt: bool,
    /// [`History::pushed`] when the update began.
    pushed: u64,
}

impl Frozen {
    fn of(emu: &Emulator) -> Frozen {
        Frozen {
            grid: emu.grid.clone(),
            cursor: emu.cursor_shown(),
            alt: emu.modes.alt_screen,
            pushed: emu.history.pushed(),
        }
    }

    /// The frozen screen, and how many lines of `history` the view shows
    /// above it: the view's offset less the lines pushed since the update
    /// began, which the frozen screen still shows itself. So a view that is
    /// back keeps showing the lines it did, as it moves back with them.
    pub(crate) fn view(&self, history: &History) -> (&Grid, usize) {
        match self.pushed_since(history) {
            Some(since) => (&self.grid, history.offset().saturating_sub(since)),
            None => (&self.grid, 0),
        }
    }

    /// The lines pushed into `history` since the update began, which the
    /// frozen screen still shows itself; none on a frozen view of the
    /// alternate screen, which shows no history.
    pub(crate) fn pushed_since(&self, history: &History) -> Option<usize> {
        if self.alt {
            return None;
        }
        let since = history.pushed().wrapping_sub(self.pushed);
        Some(usize::try_from(since).unwrap_or(usize::MAX))
    }

    /// The cursor on the frozen screen.
    pub(crate) fn cursor(&self) -> Cursor {
        self.cursor
    }
}

/// BSU freezes the view, unless it is frozen already; ESU ends the freeze.
/// Either way the mode is set or reset at once.
pub(crate) fn set(emu: &mut Emulator, on: bool) {
    emu.dec.synchronized = on;
    if !on {
        emu.frozen = None;
    } else if emu.frozen.is_none() {
        emu.frozen = Some(Frozen::of(emu));
        emu.freezes = emu.freezes.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests;
