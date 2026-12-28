//! Synchronized updates (mode 2026). From BSU to ESU the view shows the
//! screen as it was when the update began, while output carries on
//! underneath it; modes and replies are never held back.
//!
//! The frozen screen shares its rows with the live one, and the live screen
//! copies a row before writing to it while it is shared, so a freeze costs a
//! pointer per row and a copy per row written.

use flummux_protocol::Cursor;

use crate::grid::{Grid, History};
use crate::terminal::Emulator;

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
mod tests {
    use crate::Size;
    use crate::testing::{at, replies, rows, term, text};

    const BSU: &[u8] = b"\x1b[?2026h";
    const ESU: &[u8] = b"\x1b[?2026l";

    /// `parts` joined into one stream.
    fn join(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn bsu_freezes_the_view() {
        let t = term(10, 3, &join(&[b"a", BSU, b"b\x1b[?1h"]));
        assert!(t.sync_open());
        assert_eq!(text(&t, 0), "a");
        assert_eq!(at(&t), (0, 1));
        assert!(t.modes().app_cursor, "modes stay live");
    }

    #[test]
    fn esu_shows_everything_written_during_the_update() {
        let t = term(10, 3, &join(&[b"a", BSU, b"b", ESU]));
        assert!(!t.sync_open());
        assert_eq!(text(&t, 0), "ab");
        assert_eq!(at(&t), (0, 2));
    }

    #[test]
    fn a_style_set_during_an_update_shows_when_it_ends() {
        let mut t = term(10, 3, &join(&[b"\x1b[6 q", BSU, b"\x1b[4 q"]));
        assert_eq!(t.cursor().style.decscusr(), 6);
        t.feed(ESU);
        assert_eq!(t.cursor().style.decscusr(), 4);
    }

    #[test]
    fn replies_are_immediate_during_an_update() {
        assert_eq!(replies(10, 3, &join(&[BSU, b"\x1b[6n"])), "\x1b[1;1R");
    }

    #[test]
    fn nested_bsu_keeps_the_first_freeze() {
        let mut t = term(10, 3, &join(&[b"a", BSU, b"b", BSU, b"c"]));
        assert_eq!(text(&t, 0), "a");
        t.feed(ESU);
        assert!(!t.sync_open());
        assert_eq!(text(&t, 0), "abc");
    }

    #[test]
    fn esu_without_bsu_changes_nothing() {
        let t = term(10, 3, &join(&[b"a", ESU, b"b"]));
        assert!(!t.sync_open());
        assert_eq!(text(&t, 0), "ab");
    }

    #[test]
    fn ris_ends_a_freeze() {
        let t = term(10, 3, &join(&[b"a", BSU, b"b\x1bcc"]));
        assert!(!t.sync_open());
        assert_eq!(text(&t, 0), "c");
    }

    #[test]
    fn resize_ends_a_freeze() {
        let mut t = term(10, 3, &join(&[b"a", BSU, b"b"]));
        t.resize(Size::new(12, 3));
        assert!(!t.sync_open());
        assert_eq!(text(&t, 0), "ab");
    }

    #[test]
    fn a_same_size_resize_keeps_a_freeze() {
        let mut t = term(10, 3, &join(&[b"a", BSU, b"b"]));
        t.resize(Size::new(10, 3));
        assert!(t.sync_open());
        assert_eq!(text(&t, 0), "a");
    }

    #[test]
    fn entering_the_alternate_screen_while_frozen_back_keeps_the_view_back() {
        let mut t = term(10, 3, b"1\r\n2\r\n3\r\n4\r\n5");
        t.scroll(1);
        t.feed(&join(&[BSU, b"\x1b[?1049h"]));
        assert_eq!(rows(&t), ["2", "3", "4"]);
        assert_eq!(t.scroll_position(), (0, 0));
        t.scroll(-1);
        t.reset_scroll();
        assert_eq!(rows(&t), ["2", "3", "4"], "the view cannot move");
        assert!(!t.cursor().visible);
        t.feed(ESU);
        assert_eq!(rows(&t), ["", "", ""]);
        assert!(t.cursor().visible);
    }

    #[test]
    fn release_sync_ends_a_freeze() {
        let mut t = term(10, 3, &join(&[b"a", BSU, b"b"]));
        t.release_sync();
        assert!(!t.sync_open());
        assert_eq!(text(&t, 0), "ab");
        assert_eq!(
            t.feed(b"\x1b[?2026$p"),
            b"\x1b[?2026;1$y",
            "the mode stays set"
        );
    }

    #[test]
    fn after_release_the_view_stays_live_until_the_next_bsu() {
        let mut t = term(10, 3, &join(&[BSU, b"a"]));
        t.release_sync();
        t.feed(b"b");
        assert!(!t.sync_open());
        assert_eq!(text(&t, 0), "ab");
        t.feed(BSU);
        assert!(t.sync_open());
    }

    #[test]
    fn scrolled_back_during_a_freeze_shows_history_then_frozen_rows() {
        let mut t = term(10, 3, b"1\r\n2\r\n3\r\n4\r\n5");
        t.scroll(1);
        assert_eq!(rows(&t), ["2", "3", "4"]);
        t.feed(&join(&[BSU, b"\r\n6\r\n7"]));
        assert_eq!(
            t.scroll_position(),
            (3, 4),
            "the view anchors as lines go by"
        );
        assert_eq!(rows(&t), ["2", "3", "4"]);
        assert!(!t.cursor().visible);
        t.scroll(-1);
        assert_eq!(rows(&t), ["3", "4", "5"], "lines pushed in the update wait");
        assert!(t.cursor().visible);
        t.scroll(1);
        t.feed(ESU);
        assert_eq!(rows(&t), ["2", "3", "4"]);
        t.scroll(-3);
        assert_eq!(rows(&t), ["5", "6", "7"]);
    }

    #[test]
    fn a_freeze_copies_only_rows_written() {
        let t = term(
            10,
            5,
            &join(&[b"r0\r\nr1\r\nr2\r\nr3\r\nr4", BSU, b"\x1b[4;5Hx"]),
        );
        let emu = t.emulator();
        let frozen = &emu.frozen.as_ref().expect("an update is open").grid;
        for row in 0..5 {
            assert_eq!(frozen.shares_row(&emu.grid, row), row != 3, "row {row}");
        }
        assert_eq!(text(&t, 3), "r3");
    }

    #[test]
    fn a_scroll_during_a_freeze_leaves_the_frozen_rows() {
        let mut t = term(10, 3, &join(&[b"a\r\nb\r\nc", BSU, b"\r\nd\x1b[H\x1b[Lz"]));
        assert_eq!(rows(&t), ["a", "b", "c"]);
        t.feed(b"\x1b[2J");
        assert_eq!(rows(&t), ["a", "b", "c"]);
        t.feed(ESU);
        assert_eq!(rows(&t), ["", "", ""]);
    }

    #[test]
    fn entering_the_alternate_screen_during_a_freeze_shows_the_primary() {
        let mut t = term(10, 3, &join(&[b"a", BSU, b"\x1b[?1049hb"]));
        assert!(t.modes().alt_screen);
        assert_eq!(text(&t, 0), "a");
        assert_eq!(at(&t), (0, 1));
        t.feed(ESU);
        assert_eq!(text(&t, 0), " b");
    }

    #[test]
    fn leaving_the_alternate_screen_during_a_freeze_shows_it_until_esu() {
        let mut t = term(10, 3, b"p\x1b[?1049h\x1b[Hx");
        t.feed(&join(&[BSU, b"\x1b[?1049l"]));
        assert_eq!(text(&t, 0), "x");
        t.feed(ESU);
        assert_eq!(text(&t, 0), "p");
    }

    #[test]
    fn a_freeze_of_the_alternate_screen_shows_no_history() {
        let mut t = term(10, 3, b"1\r\n2\r\n3\r\n4");
        t.scroll(1);
        t.feed(&join(&[b"\x1b[?1049h\x1b[Hx", BSU, b"\x1b[?1049l"]));
        assert_eq!(rows(&t), ["x", "", ""]);
        t.feed(ESU);
        assert_eq!(rows(&t), ["1", "2", "3"]);
    }

    #[test]
    fn decrqm_reports_2026() {
        assert_eq!(replies(10, 3, b"\x1b[?2026$p"), "\x1b[?2026;2$y");
        assert_eq!(
            replies(10, 3, &join(&[BSU, b"\x1b[?2026$p"])),
            "\x1b[?2026;1$y"
        );
        assert_eq!(
            replies(10, 3, &join(&[BSU, ESU, b"\x1b[?2026$p"])),
            "\x1b[?2026;2$y"
        );
    }

    #[test]
    fn the_epoch_counts_freezes_begun() {
        let mut t = term(10, 3, b"");
        assert_eq!(t.sync_epoch(), 0);
        t.feed(&join(&[BSU, b"a", BSU]));
        assert_eq!(t.sync_epoch(), 1, "a BSU while frozen begins no freeze");
        t.feed(&join(&[ESU, BSU]));
        assert_eq!(t.sync_epoch(), 2, "an update ending and one beginning");
        t.release_sync();
        t.feed(BSU);
        assert_eq!(t.sync_epoch(), 3, "a BSU after a release freezes again");
        t.feed(b"\x1bc");
        assert_eq!(t.sync_epoch(), 3, "a reset keeps the count");
        t.feed(BSU);
        t.resize(Size::new(12, 3));
        t.feed(BSU);
        assert_eq!(t.sync_epoch(), 5, "a BSU after a resize freezes again");
        t.feed(ESU);
        assert_eq!(t.sync_epoch(), 5);
    }

    #[test]
    fn scrolling_back_during_a_freeze_starts_from_the_rows_on_show() {
        let mut t = term(10, 3, b"1\r\n2\r\n3\r\n4\r\n5");
        t.feed(&join(&[BSU, b"\r\n6\r\n7"]));
        t.scroll(1);
        assert_eq!(rows(&t), ["2", "3", "4"]);
        t.feed(ESU);
        assert_eq!(rows(&t), ["2", "3", "4"]);
    }

    #[test]
    fn scrolling_down_to_the_frozen_screen_returns_to_live_when_it_ends() {
        let mut t = term(10, 3, b"1\r\n2\r\n3\r\n4\r\n5");
        t.feed(&join(&[BSU, b"\r\n6\r\n7"]));
        t.scroll(2);
        t.scroll(-2);
        assert_eq!(rows(&t), ["3", "4", "5"]);
        t.feed(ESU);
        assert_eq!(rows(&t), ["5", "6", "7"]);
        assert_eq!(t.scroll_position().0, 0);
    }
}
