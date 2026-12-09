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
//! and ends between two checks is not seen.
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
mod plain;
mod seen;

use std::time::{Duration, Instant};

use flummux_protocol::{AgentReply, WaitEnd};

use super::{Awaiting, End, Ticket};
use crate::command::{Actor, Command, CommandError, ExitWatch, Outcome, WaitFor};
use crate::model::PaneId;
use crate::policy::Denied;
use crate::pty::ProcessProbe;
use crate::state::{Effect, State};
use matcher::{Feed, Found, MatcherId};
pub(crate) use matcher::{Matcher, WaitReport};
use plain::Plain;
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
    /// The foreground it watches for an exit, when it ends on one.
    exit: Option<ExitWatch>,
    /// The group of the next command to take the foreground, once one has,
    /// when the wait began with the pane's own process in the foreground.
    next_command: Option<u32>,
    /// How many bytes of the pane's output, read before the call, are yet to
    /// be fed when the wait begins. They were printed before the call, so the
    /// wait strips them only to keep its place in an escape sequence.
    before_call: usize,
    /// Strips the pane's output to plain text.
    plain: Plain,
    /// The text since the call.
    kept: Kept,
    /// Where the text goes to be searched, when the wait has a pattern.
    feed: Feed,
    /// When the wait began.
    started: Instant,
    /// When the pane last printed, or when the wait began.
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
    /// timeout.
    fn due(&mut self, now: Instant, pane: Option<&dyn ProcessProbe>) -> Option<WaitEnd> {
        if self.exit_due(now, pane) {
            Some(WaitEnd::Exited)
        } else if self.quiet_at().is_some_and(|at| at <= now) {
            Some(WaitEnd::Quiet)
        } else {
            (self.timeout_at() <= now).then_some(WaitEnd::Timeout)
        }
    }

    /// Whether the check of the foreground due by `now`, if one is, finds
    /// the command watched has left it. Reads the group from `pane` once,
    /// and schedules the next check if not.
    fn exit_due(&mut self, now: Instant, pane: Option<&dyn ProcessProbe>) -> bool {
        if self.next_check.is_none_or(|at| at > now) {
            return false;
        }
        let group = pane.and_then(ProcessProbe::group);
        let exists = |group| pane.is_some_and(|pane| pane.group_exists(group));
        if self.exited(group, exists) {
            return true;
        }
        self.next_check = Some(now + EXIT_CHECK);
        false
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

    /// Takes `bytes`, which one turn fed the pane at `now`, and returns the
    /// plain text of those printed since the call, or `None` when it printed
    /// none of them.
    fn saw(&mut self, bytes: &[u8], now: Instant) -> Option<String> {
        let (earlier, since) = bytes.split_at(self.before_call.min(bytes.len()));
        self.before_call -= earlier.len();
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

    /// Answers `ticket` that `ended` ended the wait, with the text since the
    /// call.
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

    /// A closed pane answers with the text so far, unless the server is
    /// stopping: then, as for every wait left, the server exited.
    fn end(mut self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        match why {
            End::PaneClosed(_) if state.is_stopping() => {
                state.reply_to_agent(ticket, Err(End::Stopping.to_string()));
            }
            End::PaneClosed(_) => self.answer(state, ticket, WaitEnd::PaneClosed),
            End::Due => match self.due(state.now(), state.probe(self.pane)) {
                Some(ended) => self.answer(state, ticket, ended),
                None => state.pending.hold(ticket, self),
            },
            End::Cancelled | End::Stopping => state.reply_to_agent(ticket, Err(why.to_string())),
            End::Gone => {}
        }
    }
}

impl State {
    /// Starts a wait on `pane` for what `until` asks: it must exist and,
    /// if the wait ends on an exit, its foreground process group must be
    /// readable.
    pub(in crate::state) fn wait_pane(
        &mut self,
        pane: PaneId,
        until: WaitFor,
    ) -> Result<Outcome, CommandError> {
        if self.locate(pane).is_none() {
            return Err(CommandError::PaneNotFound(pane));
        }
        let exit = until
            .until_exit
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

    /// The entry of `actor`'s wait on `pane` for what `until` asks, begun
    /// now, watching `exit` if it ends on an exit.
    pub(crate) fn wait_entry(
        &self,
        actor: &Actor,
        pane: PaneId,
        until: WaitFor,
        exit: Option<ExitWatch>,
    ) -> Box<dyn Awaiting> {
        let now = self.clock.now();
        Box::new(Wait {
            actor: *actor,
            pane,
            until,
            exit,
            next_command: None,
            before_call: self.unfed(pane),
            plain: Plain::default(),
            kept: Kept::default(),
            feed: Feed::default(),
            started: now,
            last_output: now,
            next_check: exit.map(|_| now + EXIT_CHECK),
        })
    }

    /// Tells every wait on `pane` that one turn fed it `bytes`. Each keeps
    /// the plain text of those printed since its call and, if it has a
    /// pattern, hands the text to its matcher without waiting, starting the
    /// matcher with the first text.
    pub(in crate::state) fn waits_saw(&mut self, pane: PaneId, bytes: &[u8]) {
        if self.pending.is_empty() || bytes.is_empty() {
            return;
        }
        let now = self.clock.now();
        for wait in self.pending.each_mut::<Wait>() {
            if wait.pane != pane {
                continue;
            }
            let Some(text) = wait.saw(bytes, now) else {
                continue;
            };
            let Some(pattern) = wait.until.pattern.as_ref().filter(|_| !text.is_empty()) else {
                continue;
            };
            let started = wait.feed.send(text, |rx| {
                self.matchers_started += 1;
                Matcher::new(MatcherId(self.matchers_started), pattern.clone(), rx)
            });
            self.effects.extend(started.map(Effect::Match));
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
                    wait.feed.afresh(wait.kept.text());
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
