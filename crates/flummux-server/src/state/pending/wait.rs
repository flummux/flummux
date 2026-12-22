//! A wait for a pane's output to match, go quiet or end: an agent's
//! `WaitPane`, held in the registry of pending replies once
//! `Command::WaitPane` has been allowed. Each turn of the pane's output is
//! told to every wait on the pane, which strips it to plain text and keeps
//! the latest of it. A wait with a pattern hands the turn's text to its
//! matcher, which searches it off the state task (see `matcher`) and
//! reports a match, which ends the wait. Quiet and the timeout are
//! deadlines on the state's clock.
//!
//! A wait that ends on an exit reads the pane's foreground process group
//! every [`EXIT_CHECK`] on the clock, one `TIOCGPGRP` ioctl a check, and
//! never per turn of output. It watches the group in the foreground at the
//! call. When that is the pane's own process, its shell, it watches the
//! next group to take the foreground instead. Once the group watched has
//! left the foreground, each check also asks whether it still exists, with
//! one `kill` call that sends no signal, so a command suspended or sent to
//! the background is not taken for one that exited. A command that starts
//! and ends between two checks is not seen. A pane has no process to ask
//! once it is dead but not yet said to be, its last read still being fed,
//! or while a kill respawn waits for its old process: a check then cannot
//! find an exit, and the wait ends when the pane settles its process's. An
//! exit that a check found before then still ends the wait, as below.
//!
//! Output the pane has read may still wait to be fed. Neither an exit nor
//! quiet ends a wait before it: an exit ends the wait once the output read
//! when a check found it is fed, but does not wait for what is read later,
//! which another program may print without end, and a pane with output of
//! the wait's still to be fed is not quiet. The timeout waits for nothing.
//!
//! A wait begun on a pane that is dead and has said so is never held:
//! nothing will print there, so it is answered at once that the program
//! exited, with the text from its `after`, if it has one, and its pattern is
//! not searched for. One begun while a dead pane's last read is still being
//! fed is held as any wait is, and ends at the latest once that read is fed.
//!
//! A wait's text starts at an output cursor: the pane's cursor at the call,
//! or the `after` it was given. One from a cursor before the call starts by
//! stripping all the output the pane keeps, from the stripper's state at the
//! oldest kept byte (at most 64 KiB, about 0.3 ms at
//! the 4.5 ns a byte measured below), the bytes before its cursor only to
//! keep the stripper's place in an escape sequence, and `begin` hands the
//! text from its cursor on to its matcher when the wait is held.
//!
//! The state task's work per wait per turn is in proportion to the bytes
//! the turn fed: it never runs a pattern. With 32 waits on one pane, each
//! with a 1,024-byte pattern that text of `a`s never matches and 64 KiB
//! already kept, a turn of 16 `a`s costs the state task about 4 µs more
//! than with no wait, one of 4 KiB about 0.6 ms more and one of 64 KiB
//! about 9 ms more: about 4.5 ns a byte for each wait (Apple M2, release
//! build). One search of that pattern over 1 KiB of the same text takes
//! about 13 ms.
//!
//! What ends a wait is whatever the state task acts on first. Quiet, the
//! timeout and the pane closing are acted on when they happen; a match
//! when its report arrives. So a match reported after quiet or the timeout
//! has ended the wait is too late, and the reply says what ended it.

mod matcher;
mod seen;

use std::ops::Range;
use std::time::{Duration, Instant};

use flummux_protocol::{AgentReply, WaitEnd};

use super::{Awaiting, End, Ticket};
use crate::command::{Actor, Command, CommandError, ExitWatch, Outcome, WaitFor};
use crate::model::{PaneId, Since};
use crate::plain::Plain;
use crate::policy::Denied;
use crate::pty::ProcessProbe;
use crate::state::{Effect, State};
use matcher::{Feed, Found, MatcherId};
pub(crate) use matcher::{Matcher, WaitReport};
use seen::Kept;

/// Why a running wait is ended by a reload whose policy would ask the user
/// about it. It is not asked: the agent calls again to be asked.
const NOW_ASKS: &str =
    "the policy changed and now needs the user's confirmation, so call again to ask them";

/// How often a wait that ends on an exit reads the pane's foreground.
pub(super) const EXIT_CHECK: Duration = Duration::from_millis(100);

/// A reply owed once `pane`'s output ends the wait `until` asks for.
#[derive(Debug)]
pub(crate) struct Wait {
    /// The agent that waits.
    actor: Actor,
    /// The pane it watches.
    pane: PaneId,
    /// What ends it.
    until: WaitFor,
    /// The foreground it watches for an exit, when it ends on one; `None`
    /// also when it began while a dead pane's last read was still being fed,
    /// as the pane's own exit then ends it.
    exit: Option<ExitWatch>,
    /// The group of the next command to take the foreground, once one has,
    /// when the wait began with the pane's own process in the foreground.
    next_command: Option<u32>,
    /// The end of the output the pane had read and not yet fed when a check
    /// found the command watched had exited, once one has.
    exited_at: Option<u64>,
    /// The output cursor its text starts at: the pane's cursor at the call,
    /// or its `after`. Bytes before it are stripped only to keep the
    /// stripper's place in an escape sequence.
    from: u64,
    /// Strips the pane's output to plain text.
    plain: Plain,
    /// The text from `from` on.
    kept: Kept,
    /// Where the text goes to be searched, when the wait has a pattern.
    feed: Feed,
    /// When the wait began.
    started: Instant,
    /// When the pane last printed or was last found to have output of the
    /// wait's still to be fed, or when the wait began.
    last_output: Instant,
    /// When the foreground is next checked for an exit.
    next_check: Option<Instant>,
}

impl Wait {
    /// When the timeout ends the wait.
    fn timeout_at(&self) -> Instant {
        self.started + self.until.timeout
    }

    /// When the pane will have been quiet for the quiet time, if the wait
    /// has one.
    fn quiet_at(&self) -> Option<Instant> {
        Some(self.last_output + self.until.quiet?)
    }

    /// What ends the wait at `now`, if anything is due: an exit, which
    /// reads `pane`'s foreground if a check is due, before quiet, before the
    /// timeout. `unfed` is the output the pane read and has not yet fed: an
    /// exit and quiet wait for it.
    fn due(
        &mut self,
        now: Instant,
        pane: Option<&dyn ProcessProbe>,
        unfed: &Range<u64>,
    ) -> Option<WaitEnd> {
        if self.from < unfed.end {
            self.last_output = now;
        }
        if self.exit_due(now, pane, unfed) {
            Some(WaitEnd::Exited)
        } else if self.quiet_at().is_some_and(|at| at <= now) {
            Some(WaitEnd::Quiet)
        } else {
            (self.timeout_at() <= now).then_some(WaitEnd::Timeout)
        }
    }

    /// Whether the check of the foreground due by `now`, if one is, finds
    /// the command watched has exited, and the output in `unfed` when a check
    /// first found so is fed. Reads the group from `pane` once, unless an
    /// earlier check found the exit, and schedules the next check. A pane
    /// with no process to ask tells nothing of the command: unless an earlier
    /// check found the exit, its process's exit, which
    /// [`State::end_waits_on_exit`] acts on, ends the wait instead.
    fn exit_due(
        &mut self,
        now: Instant,
        pane: Option<&dyn ProcessProbe>,
        unfed: &Range<u64>,
    ) -> bool {
        if self.next_check.is_none_or(|at| at > now) {
            return false;
        }
        self.next_check = Some(now + EXIT_CHECK);
        if self.exited_at.is_none()
            && pane.is_some_and(|pane| self.exited(pane.group(), |group| pane.group_exists(group)))
        {
            self.exited_at = Some(unfed.end);
        }
        self.exited_at
            .is_some_and(|end| unfed.is_empty() || end <= unfed.start)
    }

    /// Whether `group`, now in the foreground, means the command watched has
    /// exited: it has left the foreground and its process group no longer
    /// `exists`, so a command suspended or sent to the background is still
    /// waited for. A wait begun at the pane's own process first waits for
    /// another group to take the foreground, then for that one to exit.
    fn exited(&mut self, group: Option<u32>, exists: impl Fn(u32) -> bool) -> bool {
        let Some(exit) = self.exit else {
            return false;
        };
        let watched = if exit.shell {
            let Some(command) = self.next_command else {
                self.next_command = group.filter(|&group| group != exit.group);
                return false;
            };
            command
        } else {
            exit.group
        };
        group != Some(watched) && !exists(watched)
    }

    /// Takes `bytes`, which one turn fed the pane at `now`, the first at
    /// cursor `at`, and returns the plain text of those from `from` on, or
    /// `None` when none of them are.
    fn saw(&mut self, at: u64, bytes: &[u8], now: Instant) -> Option<String> {
        let skip = usize::try_from(self.from.saturating_sub(at)).unwrap_or(usize::MAX);
        let (earlier, since) = bytes.split_at(skip.min(bytes.len()));
        let mut text = String::new();
        self.plain.push(earlier, &mut text);
        if since.is_empty() {
            return None;
        }
        text.clear();
        self.last_output = now;
        self.plain.push(since, &mut text);
        self.kept.add(&text);
        Some(text)
    }

    /// Hands `text` to the matcher, when the wait has a pattern and `text`
    /// is not empty. The first text starts the matcher, numbered from
    /// `started`, and returns it for the event loop to run.
    fn search(&mut self, text: String, started: &mut u64) -> Option<Matcher> {
        let pattern = self.until.pattern.as_ref().filter(|_| !text.is_empty())?;
        self.feed.send(text, |rx| {
            *started += 1;
            Matcher::new(MatcherId(*started), pattern.clone(), rx)
        })
    }

    /// Marks the wait cut when its text starts in `dropped`, output read
    /// and never to be fed: none of what it would have read from its start
    /// ever is.
    fn lose(&mut self, dropped: &Range<u64>) {
        if dropped.contains(&self.from) {
            self.kept.mark_cut();
        }
    }

    /// Answers `ticket` that `ended` ended the wait, with the text since the
    /// call, or from `after`.
    fn answer(self: Box<Self>, state: &mut State, ticket: Ticket, ended: WaitEnd) {
        let (text, cut) = self.kept.into_parts();
        state.reply_to_agent(ticket, Ok(AgentReply::Waited { ended, text, cut }));
    }
}

impl Awaiting for Wait {
    fn pane(&self) -> Option<PaneId> {
        Some(self.pane)
    }

    fn deadline(&self) -> Option<Instant> {
        [Some(self.timeout_at()), self.quiet_at(), self.next_check]
            .into_iter()
            .flatten()
            .min()
    }

    /// Hands the text the wait caught up on, from before the call, to its
    /// matcher, so that a match in it ends the wait even if the pane prints
    /// nothing more: the text of each program that printed it on its own.
    fn begin(&mut self, state: &mut State) {
        if self.kept.text().is_empty() {
            return;
        }
        for (n, piece) in self.kept.pieces().into_iter().enumerate() {
            if n > 0 {
                self.feed.restart();
            }
            let started = self.search(piece, &mut state.matchers_started);
            state.effects.extend(started.map(Effect::Match));
        }
    }

    /// A closed pane answers with the text so far, cut where its start lay
    /// in the output the pane read and never fed, unless the server is
    /// stopping: then, as for every wait left, the server exited.
    fn end(mut self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        match why {
            End::PaneClosed(_) if state.is_stopping() => {
                state.reply_to_agent(ticket, Err(End::Stopping.to_string()));
            }
            End::PaneClosed(pane) => {
                self.lose(&state.unfed_cursors(pane));
                self.answer(state, ticket, WaitEnd::PaneClosed);
            }
            End::Due => {
                let unfed = state.unfed_cursors(self.pane);
                match self.due(state.now(), state.probe(self.pane), &unfed) {
                    Some(ended) => self.answer(state, ticket, ended),
                    None => state.pending.hold(ticket, self),
                }
            }
            End::Cancelled | End::Stopping => state.reply_to_agent(ticket, Err(why.to_string())),
            End::Gone => {}
        }
    }
}

impl State {
    /// Starts a wait on `pane` for what `until` asks: it must exist and,
    /// if the wait ends on an exit, its foreground process group must be
    /// readable. A wait on a pane that is dead and has said so is over at
    /// once, with the output from its `after`. One on a pane still feeding
    /// its dead program's last read watches no foreground: the pane has no
    /// process to ask, and ends the wait itself once that read is fed.
    pub(in crate::state) fn wait_pane(
        &mut self,
        pane: PaneId,
        until: WaitFor,
    ) -> Result<Outcome, CommandError> {
        let Some(at) = self.output_cursor(pane) else {
            return Err(CommandError::PaneNotFound(pane));
        };
        if let Some(after) = until.after.filter(|&after| after > at) {
            return Err(CommandError::CursorAhead { pane, after, at });
        }
        if self.said_dead(pane) {
            let (text, cut) = self.caught_up(pane, until.after).1.into_parts();
            let ended = WaitEnd::Exited;
            return Ok(Outcome::WaitEnded { ended, text, cut });
        }
        let exit = (until.until_exit && !self.dies_once_fed(pane))
            .then(|| self.exit_watch(pane))
            .transpose()?;
        Ok(Outcome::WaitStarted { pane, until, exit })
    }

    /// The foreground of `pane` a wait that ends on an exit watches: the
    /// group in it now, and whether that is the pane's own process, which
    /// leads its own group.
    fn exit_watch(&self, pane: PaneId) -> Result<ExitWatch, CommandError> {
        let probe = self.probe(pane);
        let group = probe
            .and_then(ProcessProbe::group)
            .ok_or(CommandError::ForegroundUnknown(pane))?;
        let shell = Some(group) == probe.and_then(ProcessProbe::pid);
        Ok(ExitWatch { group, shell })
    }

    /// The stripper and the text a wait on `pane` begins with: with `after`,
    /// the plain text of the output the pane keeps from that cursor on (see
    /// [`catch_up`]); without, nothing.
    fn caught_up(&self, pane: PaneId, after: Option<u64>) -> (Plain, Kept) {
        let mut plain = Plain::default();
        let mut kept = Kept::default();
        if let (Some(after), Some(found)) = (after, self.pane(pane)) {
            catch_up(found.output.since(after), &mut plain, &mut kept);
        }
        (plain, kept)
    }

    /// The entry of `actor`'s wait on `pane` for what `until` asks, begun
    /// now, watching the foreground `exit` names, if any. A wait with
    /// `after` already holds the text it has [caught up](Self::caught_up) on.
    pub(crate) fn wait_entry(
        &self,
        actor: &Actor,
        pane: PaneId,
        until: WaitFor,
        exit: Option<ExitWatch>,
    ) -> Box<dyn Awaiting> {
        let now = self.clock.now();
        let from = until
            .after
            .or_else(|| self.output_cursor(pane))
            .unwrap_or(0);
        let (plain, kept) = self.caught_up(pane, until.after);
        Box::new(Wait {
            actor: *actor,
            pane,
            until,
            exit,
            next_command: None,
            exited_at: None,
            from,
            plain,
            kept,
            feed: Feed::default(),
            started: now,
            last_output: now,
            next_check: exit.map(|_| now + EXIT_CHECK),
        })
    }

    /// Tells every wait on `pane` that one turn fed it `bytes`, the first at
    /// output cursor `at`. Each keeps the plain text of those from where it
    /// starts (its call, or its `after`) and, if it has a pattern, hands the
    /// text to its matcher without waiting, starting the matcher with the
    /// first text.
    pub(in crate::state) fn waits_saw(&mut self, pane: PaneId, at: u64, bytes: &[u8]) {
        if self.pending.is_empty() || bytes.is_empty() {
            return;
        }
        let now = self.clock.now();
        for wait in self.pending.each_mut::<Wait>() {
            if wait.pane != pane {
                continue;
            }
            let Some(text) = wait.saw(at, bytes, now) else {
                continue;
            };
            let started = wait.search(text, &mut self.matchers_started);
            self.effects.extend(started.map(Effect::Match));
        }
    }

    /// Strips what the program a respawn starts in `pane` prints afresh for
    /// every wait on it, as its new screen reads it, so that no escape
    /// sequence the old program left open swallows the new one's output,
    /// and searches it without the old program's text, so that no match
    /// joins the two. Each wait keeps the text it has.
    pub(in crate::state) fn waits_restarted(&mut self, pane: PaneId) {
        for wait in self.pending.each_mut::<Wait>() {
            if wait.pane == pane {
                wait.plain = Plain::default();
                wait.kept.restart();
                wait.feed.restart();
            }
        }
    }

    /// Marks cut every wait on `pane` whose text starts in the output read
    /// and not yet fed, which the respawn about to start in `pane` drops
    /// unfed: none of what it would have read from its start is ever fed,
    /// as for a wait from the same cursor begun after the respawn.
    pub(in crate::state) fn waits_lose_unfed(&mut self, pane: PaneId) {
        let dropped = self.unfed_cursors(pane);
        for wait in self.pending.each_mut::<Wait>() {
            if wait.pane == pane {
                wait.lose(&dropped);
            }
        }
    }

    /// Ends every wait on `pane`, whose process exited while the pane
    /// stays, with [`WaitEnd::Exited`] and the text so far: nothing will
    /// print in it again.
    pub(in crate::state) fn end_waits_on_exit(&mut self, pane: PaneId) {
        for (ticket, wait) in self.pending.take_each::<Wait>(|wait| wait.pane == pane) {
            wait.answer(self, ticket, WaitEnd::Exited);
        }
    }

    /// Judges every running wait again under the policy now in force, as
    /// the actor that started it, and keeps only one the policy plainly
    /// allows. One it refuses is answered with the denial a new wait would
    /// get; one it would ask the user about is answered with a denial that
    /// says so ([`NOW_ASKS`]), without asking. Either way the text it had
    /// kept is discarded.
    pub(in crate::state) fn rejudge_waits(&mut self) {
        let asked: Vec<_> = self
            .pending
            .each_mut::<Wait>()
            .map(|wait| (wait.actor, wait.pane, wait.until.clone()))
            .collect();
        let mut denials: Vec<Option<String>> = asked
            .into_iter()
            .map(|(actor, pane, until)| {
                let wait = Command::WaitPane { pane, until };
                let denial = match self.authorize(&actor, &wait) {
                    Ok(asks) => asks.first().map(|&kind| {
                        CommandError::Denied(Denied {
                            kind,
                            reason: NOW_ASKS,
                        })
                    }),
                    Err(denial) => Some(denial),
                };
                denial.map(|denial| denial.to_string())
            })
            .rev()
            .collect();
        let mut refused = Vec::new();
        let ended = self.pending.take_each::<Wait>(|_| {
            let denial = denials.pop().flatten();
            refused.extend(denial.clone());
            denial.is_some()
        });
        for ((ticket, _), denial) in ended.into_iter().zip(refused) {
            self.reply_to_agent(ticket, Err(denial));
        }
    }

    /// Acts on what a wait's matcher reported: a match ends the wait, if it
    /// is still waiting, and a matcher that caught up is handed the kept
    /// text afresh.
    pub(crate) fn wait_searched(&mut self, report: WaitReport) {
        let mine = |wait: &Wait| wait.feed.is(report.matcher);
        match report.found {
            Found::Match => {
                if let Some((ticket, wait)) = self.pending.take_first(mine) {
                    wait.answer(self, ticket, WaitEnd::Pattern);
                } else {
                    tracing::trace!("a match for a wait that has ended");
                }
            }
            Found::CaughtUp => {
                if let Some(wait) = self.pending.each_mut::<Wait>().find(|wait| mine(wait)) {
                    wait.feed.afresh(&wait.kept);
                }
            }
        }
    }

    /// Takes the queued matchers, in the order they started, leaving every
    /// other effect queued in order.
    #[cfg(test)]
    pub(crate) fn take_matchers(&mut self) -> Vec<Matcher> {
        let mut taken = Vec::new();
        for effect in std::mem::take(&mut self.effects) {
            match effect {
                Effect::Match(matcher) => taken.push(matcher),
                other => self.effects.push(other),
            }
        }
        taken
    }
}

/// Strips the kept bytes `since` gives into `plain`, from the stripper's
/// state at the first byte it strips: those before the cursor only to keep
/// its place in an escape sequence, those from it on into `kept`, which is
/// marked cut when the cursor is older than them. The output of a program a
/// respawn started after the cursor is stripped afresh, as its new screen
/// read it, and searched apart from the text before it.
fn catch_up(since: Since<'_>, plain: &mut Plain, kept: &mut Kept) {
    let cut = since.cut;
    let (text, program);
    (*plain, text, program) = since.read();
    let (old, new) = text.split_at(program.unwrap_or(text.len()));
    kept.add(old);
    if program.is_some() {
        kept.restart();
    }
    kept.add(new);
    if cut {
        kept.mark_cut();
    }
}
