//! Feeding pane output to screens in turns of bounded work.
//!
//! A read is fed [`FEED_BUDGET`](crate::screen::FEED_BUDGET) cells at a
//! time. What is left waits as the pane's backlog, and panes with backlogs
//! take turns in the order their reads came, so the state task gets on with
//! its other work between two turns. The pane's reader reads again only
//! once all of its read is fed, so a backlog holds at most one read.

use std::ops::Range;

use super::State;
use crate::command::{Actor, CommandError};
use crate::model::{Dead, PaneId};
use crate::pty::NextRead;
use crate::pty::input::Refused;

/// What is left of a pane's output, and the readers waiting for it to be
/// fed.
pub(super) struct Backlog {
    /// The pane it came from.
    pane: PaneId,
    /// The output read and not yet all fed.
    bytes: Vec<u8>,
    /// The output cursor of the first of `bytes`.
    start: u64,
    /// How many bytes at the start of `bytes` are fed.
    fed: usize,
    /// One for each read appended to `bytes`, all dropped together when the
    /// backlog empties or its pane is gone. More than one only when a
    /// reader read again before its last read was fed.
    next: Vec<NextRead>,
    /// How the pane is kept dead once all of `bytes` is fed, when its
    /// process exited before they were (see [`State::keep_dead`]).
    dead: Option<Dead>,
}

/// How many bytes one turn fed a pane, and the output cursor of the first.
struct Fed {
    /// The output cursor of the first byte fed.
    at: u64,
    /// How many bytes were fed.
    consumed: usize,
}

impl State {
    /// Takes a read of `pane`'s output, `next` held until all of it is fed.
    /// Output for a pane that has a backlog is appended to it. Otherwise one
    /// turn is fed at once, and what is left becomes the pane's backlog,
    /// whose turn comes after those already waiting.
    pub(crate) fn pane_read(&mut self, pane: PaneId, bytes: Vec<u8>, next: NextRead) {
        if let Some(backlog) = self.backlogs.iter_mut().find(|b| b.pane == pane) {
            backlog.bytes.extend_from_slice(&bytes);
            backlog.next.push(next);
            return;
        }
        let start = self.pane(pane).map_or(0, |found| found.output.end());
        let backlog = Backlog {
            pane,
            bytes,
            start,
            fed: 0,
            next: vec![next],
            dead: None,
        };
        self.feed_backlog(backlog);
    }

    /// Feeds one turn of the backlog whose turn it is, which then waits for
    /// its next turn behind the others if it has output left. A backlog
    /// whose pane is gone is dropped.
    pub(crate) fn take_turn(&mut self) {
        if let Some(backlog) = self.backlogs.pop_front() {
            self.feed_backlog(backlog);
        }
    }

    /// The output cursors of `pane`'s output read and not yet fed, empty
    /// when there is none. A backlog outlives its pane until its turn, so
    /// this still holds for a pane just closed.
    pub(super) fn unfed_cursors(&self, pane: PaneId) -> Range<u64> {
        let cursor =
            |b: &Backlog, n: usize| b.start.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        self.backlogs
            .iter()
            .find(|b| b.pane == pane)
            .map_or(0..0, |b| cursor(b, b.fed)..cursor(b, b.bytes.len()))
    }

    /// Has `pane`, whose process exited, kept dead as `dead` once the
    /// output it read and has not yet fed is all fed. Returns `false`,
    /// changing nothing, when there is no such output.
    pub(super) fn die_once_fed(&mut self, pane: PaneId, dead: Dead) -> bool {
        let Some(backlog) = self.backlogs.iter_mut().find(|b| b.pane == pane) else {
            return false;
        };
        backlog.dead = Some(dead);
        true
    }

    /// Whether `pane` is kept dead only once the output it read is all fed
    /// (see [`State::die_once_fed`]).
    pub(super) fn dies_once_fed(&self, pane: PaneId) -> bool {
        self.backlogs
            .iter()
            .any(|b| b.pane == pane && b.dead.is_some())
    }

    /// Drops the output of `pane` read and not yet fed, letting its reader
    /// read again, and marks where the output of the program a respawn
    /// starts in it begins. The dropped bytes stay counted in the pane's
    /// output cursor, and the pane's kept output, which would no longer run
    /// on to what comes next, is cleared if there were any (see
    /// [`RecentOutput::restart`](crate::model::RecentOutput::restart)).
    pub(super) fn drop_backlog(&mut self, pane: PaneId) {
        let dropped = self.unfed_cursors(pane);
        self.backlogs.retain(|backlog| backlog.pane != pane);
        if let Some(target) = self.pane_mut(pane) {
            target.output.restart(dropped.end - dropped.start);
        }
    }

    /// `pane`'s output cursor: the bytes of output read from its PTY since
    /// it was created, fed or not. `None` for an unknown pane.
    pub(crate) fn output_cursor(&self, pane: PaneId) -> Option<u64> {
        let unfed = self.unfed_cursors(pane);
        self.pane(pane)
            .map(|found| found.output.end().saturating_add(unfed.end - unfed.start))
    }

    /// `pane`'s output cursor, handed to `actor` where it may read the pane
    /// outright (see [`State::may_read`]); `None` for an agent that may not.
    /// A cursor handed to an agent starts keeping the pane's latest output,
    /// so that a wait from it can read what the pane printed before the
    /// wait began; an agent handed none starts no keeping.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] for an unknown pane.
    pub(super) fn hand_cursor(
        &mut self,
        actor: &Actor,
        pane: PaneId,
    ) -> Result<Option<u64>, CommandError> {
        let agent = matches!(actor, Actor::Agent { .. });
        if self.pane(pane).is_some() && agent && !self.may_read(actor, pane) {
            return Ok(None);
        }
        let target = self
            .pane_mut(pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        if agent {
            target.output.keep();
        }
        self.output_cursor(pane)
            .map(Some)
            .ok_or(CommandError::PaneNotFound(pane))
    }

    /// Whether any pane has output waiting for a turn.
    pub(crate) fn has_backlog(&self) -> bool {
        !self.backlogs.is_empty()
    }

    /// Feeds one turn of `backlog`, tells the waits on its pane what the turn
    /// fed, and queues it for another turn if it has output left. Once all
    /// of it is fed, a pane whose process exited first is kept dead.
    fn feed_backlog(&mut self, mut backlog: Backlog) {
        let Some(turn) = self.feed_turn(backlog.pane, &backlog.bytes[backlog.fed..]) else {
            // Output can race the pane's removal; there is nothing to draw.
            tracing::debug!(pane = %backlog.pane, "output from an unknown pane dropped");
            return;
        };
        let fed = backlog.fed + turn.consumed;
        self.waits_saw(backlog.pane, turn.at, &backlog.bytes[backlog.fed..fed]);
        backlog.fed = fed;
        if backlog.fed < backlog.bytes.len() {
            self.backlogs.push_back(backlog);
        } else if let Some(dead) = backlog.dead {
            self.keep_dead(backlog.pane, dead);
        }
    }

    /// Feeds `bytes` to `pane`'s screen within the feed budget, writes the
    /// terminal's replies (such as cursor position reports, and the colours of
    /// its session's clients) back to the pane, takes what the pane's program
    /// put on the clipboard and notifies of, and counts them in the pane's
    /// output cursor. Returns how many bytes were fed and the output cursor of
    /// the first, or `None` if the pane is gone.
    ///
    /// Output of a pane on show marks its session printed. Output of any
    /// pane, on show or not, counts as a change to its screen, for the trees
    /// that preview it. A held update is drawn as it stood when it began,
    /// and has [`SYNC_TIMEOUT`](super::events::SYNC_TIMEOUT) from then; one
    /// beginning in the turn that ended another starts afresh. An update
    /// that spans turns is held across them as across reads.
    ///
    /// A changed title in a window not on show, held update or not, marks
    /// the bar of its session when the bar shows that title.
    fn feed_turn(&mut self, pane: PaneId, bytes: &[u8]) -> Option<Fed> {
        let loc = self.locate(pane)?;
        let colors = self.session_colors(loc.session);
        let budget = self.limits.feed_budget;
        let session = self.sessions.get_mut(&loc.session)?;
        let active = session.active == loc.window;
        let shown = session.shows(pane);
        let window = session.windows.get_mut(&loc.window)?;
        window.name_stale |= pane == window.active;
        let listed = !active && pane == window.active && self.config.status.window_titles;
        let target = window.panes.get_mut(&pane)?;
        let title = listed.then(|| target.screen.title().to_owned());
        target.screen.set_host_colors(colors);
        let fed = target.screen.feed_within(bytes, budget);
        if title.is_some_and(|title| title != target.screen.title()) {
            self.status.retitled.insert(loc.session);
        }
        let at = target.output.push(&bytes[..fed.consumed]);
        let held = target.screen.sync_open();
        target.sync_since = match target.sync_since {
            _ if !held => None,
            Some(since) if !fed.sync_began => Some(since),
            _ => Some(self.clock.now()),
        };
        if fed.sync_began || !held {
            target.screen_changed();
            session.printed |= shown;
        }
        if !fed.replies.is_empty() {
            let len = fed.replies.len();
            match target.handle.input.reply(fed.replies) {
                Ok(()) => {}
                Err(Refused::Full) => {
                    if let Some(bytes) = target.dropped_replies.record(len, self.clock.now()) {
                        tracing::warn!(
                            %pane,
                            bytes,
                            "pane is not reading its input; terminal replies dropped"
                        );
                    }
                }
                Err(Refused::Gone) => {
                    tracing::debug!(%pane, "pane is gone; terminal reply dropped");
                }
            }
        }
        if let Some(text) = fed.clipboard {
            self.pane_clipboard(pane, text);
        }
        self.pane_notifications(pane, loc, fed.notifications);
        if let Some(name) = fed.window_name {
            self.program_named(loc.window, &name);
        }
        if fed.rang {
            self.rang(loc);
        }
        Some(Fed {
            at,
            consumed: fed.consumed,
        })
    }

    /// Feeds all of `bytes` as one read of `pane`'s output, taking turns
    /// until no backlog is left, so a test sees the whole read fed.
    #[cfg(test)]
    pub(crate) fn pane_output(&mut self, pane: PaneId, bytes: &[u8]) {
        self.pane_read(pane, bytes.to_vec(), NextRead::new().0);
        while self.has_backlog() {
            self.take_turn();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::Size;
    use tokio::sync::oneshot::{self, error::TryRecvError};

    use super::super::harness::{Command, Harness, INPUT_BACKLOG, P0, P1, Policy, human};
    use crate::command::{Actor, Axis, CommandError, Outcome};
    use crate::model::PaneId;
    use crate::pty::{NextRead, REPLY_BACKLOG};
    use crate::state::Limits;

    /// A read that takes three steps that write: `a`, then REP 2 and REP 3,
    /// ending on `aaaaaa`.
    const R: &[u8] = b"a\x1b[2b\x1b[3b";
    const BSU: &[u8] = b"\x1b[?2026h";
    const ESU: &[u8] = b"\x1b[?2026l";
    /// The cursor position report for the top left cell.
    const CPR: &[u8] = b"\x1b[1;1R";
    /// A query for the cursor position.
    const DSR: &[u8] = b"\x1b[6n";

    /// Has `actor` type `bytes` into `%0`.
    fn type_into_p0(h: &mut Harness, actor: Actor, bytes: &[u8]) -> Result<Outcome, CommandError> {
        let send = Command::SendInput {
            pane: P0,
            bytes: bytes.to_vec(),
            typed: true,
        };
        h.run(actor, send)
    }

    /// `h` with a feed budget of `cells`.
    fn budgeted(h: Harness, cells: usize) -> Harness {
        h.with_limits(Limits {
            feed_budget: cells,
            ..Limits::default()
        })
    }

    /// Client 1 viewing session `a`, its pane fed one cell per turn.
    fn one_cell() -> Harness {
        budgeted(Harness::viewing(INPUT_BACKLOG).0, 1)
    }

    /// Like [`one_cell`], with `%0` split left/right into `%0` and `%1`.
    fn one_cell_split() -> Harness {
        budgeted(Harness::viewing_split(&[(0, Axis::LeftRight, false)]).0, 1)
    }

    /// Has `pane` read `bytes`, returning what its reader waits on.
    fn read(h: &mut Harness, pane: PaneId, bytes: &[u8]) -> oneshot::Receiver<()> {
        let (next, fed) = NextRead::new();
        h.state.pane_read(pane, bytes.to_vec(), next);
        fed
    }

    /// Takes turns until no pane has a backlog.
    fn finish(h: &mut Harness) {
        while h.state.has_backlog() {
            h.state.take_turn();
        }
    }

    #[test]
    fn a_read_is_fed_over_turns_and_the_reader_waits_until_it_is_all_fed() {
        let mut h = one_cell();
        let mut fed = read(&mut h, P0, R);
        assert!(h.state.has_backlog());
        assert_eq!(fed.try_recv(), Err(TryRecvError::Empty));
        h.state.take_turn();
        assert_eq!(fed.try_recv(), Err(TryRecvError::Empty));
        h.state.take_turn();
        assert!(!h.state.has_backlog());
        assert_eq!(fed.try_recv(), Err(TryRecvError::Closed));
        assert_eq!(h.row0(0), "aaaaaa");
    }

    #[test]
    fn budgeted_turns_end_on_the_same_screen_and_replies_as_one_feed() {
        let bytes = b"x\x1b[6nx\x1b[6n\x1b[2Jy\x1b[6n";
        let mut small = one_cell();
        read(&mut small, P0, bytes);
        finish(&mut small);
        let (mut whole, _rx) = Harness::viewing(INPUT_BACKLOG);
        read(&mut whole, P0, bytes);
        assert!(
            !whole.state.has_backlog(),
            "the default budget feeds it whole"
        );
        assert_eq!(
            small.pane(0).screen.snapshot(),
            whole.pane(0).screen.snapshot()
        );
        let replies = small.typed(0).concat();
        assert_eq!(replies, whole.typed(0).concat());
        assert_eq!(replies, b"\x1b[1;2R\x1b[1;3R\x1b[1;4R");
    }

    #[test]
    fn panes_with_backlogs_take_turns_in_arrival_order() {
        let mut h = one_cell_split();
        read(&mut h, P0, R);
        read(&mut h, P1, R);
        let mut grew = Vec::new();
        while h.state.has_backlog() {
            let before = (h.row0(0), h.row0(1));
            h.state.take_turn();
            if h.row0(0) != before.0 {
                grew.push(P0);
            }
            if h.row0(1) != before.1 {
                grew.push(P1);
            }
        }
        assert_eq!(grew, [P0, P1, P0, P1]);
        assert_eq!((h.row0(0), h.row0(1)), ("aaaaaa".into(), "aaaaaa".into()));
    }

    #[test]
    fn output_for_a_pane_with_a_backlog_is_appended() {
        let mut h = one_cell();
        let mut first = read(&mut h, P0, R);
        let mut second = read(&mut h, P0, b"b\x1b[2b");
        while h.state.has_backlog() {
            assert_eq!(first.try_recv(), Err(TryRecvError::Empty));
            assert_eq!(second.try_recv(), Err(TryRecvError::Empty));
            h.state.take_turn();
        }
        assert_eq!(first.try_recv(), Err(TryRecvError::Closed));
        assert_eq!(second.try_recv(), Err(TryRecvError::Closed));
        assert_eq!(h.row0(0), "aaaaaabbb");
    }

    #[test]
    fn a_killed_pane_drops_its_backlog_at_its_turn() {
        let mut h = one_cell_split();
        let mut killed = read(&mut h, P0, R);
        let mut kept = read(&mut h, P1, R);
        h.run(human(1), Command::KillPane { pane: P0 }).unwrap();
        assert_eq!(killed.try_recv(), Err(TryRecvError::Empty));
        h.state.take_turn();
        assert_eq!(killed.try_recv(), Err(TryRecvError::Closed));
        assert_eq!(kept.try_recv(), Err(TryRecvError::Empty));
        finish(&mut h);
        assert_eq!(kept.try_recv(), Err(TryRecvError::Closed));
        assert_eq!(h.row0(1), "aaaaaa");
    }

    #[test]
    fn a_resize_between_turns_is_safe() {
        let mut h = one_cell();
        read(&mut h, P0, R);
        h.resize(1, Size::new(4, 4)).unwrap();
        h.settle();
        finish(&mut h);
        let snapshot = h.pane(0).screen.snapshot();
        assert!(
            snapshot.cursor.row < snapshot.size.rows && snapshot.cursor.col < snapshot.size.cols,
            "cursor {:?} off a {:?} grid",
            snapshot.cursor,
            snapshot.size
        );
        assert!(!h.state.has_backlog());
    }

    #[test]
    fn an_update_spanning_turns_holds_until_it_ends() {
        let mut h = one_cell();
        read(&mut h, P0, &[BSU, R, ESU].concat());
        let since = h.pane(0).sync_since;
        assert!(since.is_some());
        assert!(h.take_dirty(0), "the screen as the update began is drawn");
        h.clock.advance(Duration::from_millis(10));
        h.state.take_turn();
        assert_eq!(h.pane(0).sync_since, since, "the update is still the same");
        assert!(!h.take_dirty(0), "output inside the update is held");
        finish(&mut h);
        assert_eq!(h.pane(0).sync_since, None);
        assert!(h.take_dirty(0), "the update's end is drawn");
    }

    #[test]
    fn a_reply_behind_a_full_input_backlog_arrives_after_it() {
        let mut h = Harness::new(Policy::safe(), 2);
        h.create(None);
        type_into_p0(&mut h, human(0), b"a").unwrap();
        type_into_p0(&mut h, human(0), b"b").unwrap();
        assert!(matches!(
            type_into_p0(&mut h, human(0), b"c"),
            Err(CommandError::PaneBusy(P0))
        ));
        h.state.pane_output(P0, DSR);
        assert_eq!(h.typed(0), [b"a".as_slice(), b"b", CPR]);
        type_into_p0(&mut h, human(0), b"c").unwrap();
        assert_eq!(h.typed(0), [b"c"]);
    }

    #[test]
    fn a_flood_of_queries_stays_within_the_reply_bound_and_other_panes_carry_on() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, false)]);
        let flood = DSR.repeat(2_000);
        let replies_per_read = CPR.len() * 2_000;
        for _ in 0..10 {
            h.state.pane_output(P0, &flood);
        }
        type_into_p0(&mut h, human(1), b"x").unwrap();
        h.state.pane_output(P1, DSR);
        assert_eq!(h.typed(1), [CPR]);
        let mut writes = h.typed(0);
        assert_eq!(writes.pop().as_deref(), Some(b"x".as_slice()));
        let replies = writes.concat();
        assert!(replies.len() <= REPLY_BACKLOG && replies.len() > REPLY_BACKLOG - replies_per_read);
        assert!(
            replies.chunks(CPR.len()).all(|r| r == CPR),
            "only whole replies are queued"
        );
    }

    #[test]
    fn the_output_cursor_counts_what_was_read_fed_or_not() {
        let mut h = one_cell();
        assert_eq!(h.state.output_cursor(P0), Some(0));
        let read_len = R.len() as u64;
        read(&mut h, P0, R);
        assert!(h.state.has_backlog());
        assert_eq!(h.state.output_cursor(P0), Some(read_len));
        finish(&mut h);
        assert_eq!(h.state.output_cursor(P0), Some(read_len));
        h.state.pane_output(P0, b"xy");
        assert_eq!(h.state.output_cursor(P0), Some(read_len + 2));
        assert_eq!(h.state.output_cursor(PaneId(9)), None);
    }

    #[test]
    fn a_respawn_that_drops_unfed_output_counts_it_and_clears_the_kept_output() {
        let mut h = one_cell();
        h.state.pane_mut(P0).unwrap().output.keep();
        h.state.pane_output(P0, b"kept");
        read(&mut h, P0, R);
        assert!(h.state.has_backlog());
        let cursor = h.state.output_cursor(P0).unwrap();
        h.state.drop_backlog(P0);
        assert_eq!(h.state.output_cursor(P0), Some(cursor));
        assert_eq!(h.pane(0).output.end(), cursor);
        let since = h.pane(0).output.since(4);
        assert!(since.cut);
        assert_eq!(since.from.concat(), b"");
    }

    #[test]
    fn a_pane_that_exits_with_replies_queued_lets_them_go() {
        let mut h = Harness::with_session();
        h.state.pane_output(P0, DSR);
        h.state.pane_output(P0, DSR);
        h.assert_exit_frees_queued_writes();
    }
}
