//! Asking the policy whether an actor may run a command: what the command
//! touches, whose panes those are, and which side effects it has. Also the
//! grant a person's yes becomes, and running what it covers.

use super::{Grant, State};
use crate::buffers::Buffer;
use crate::command::{
    Actor, Ask, BufferPin, CaptureRange, Command, CommandError, CommandKind, CommandTarget,
    Outcome, Requester,
};
use crate::model::{AgentId, ClientId, Pane, PaneId, SessionId, Window, WindowId};
use crate::policy::{self, Denied, PaneOwner, Verdict};

/// Why a confirmed command is refused when running it would ask about a kind
/// the person was not asked about.
const CHANGED: &str = "the action changed while it waited for the user's confirmation";

/// A person's yes to an agent's commands: run them once, as that agent,
/// letting through only the kinds the person was asked about. Only the state
/// builds one, and running it consumes it, so it cannot be reused or applied
/// to another command.
#[derive(Debug)]
pub(crate) struct Confirmed {
    /// The agent the commands run as.
    actor: Actor,
    /// The commands the person was shown, in the order they run.
    commands: Vec<Command>,
    /// The kinds the person was asked about.
    kinds: Vec<CommandKind>,
    /// The client that confirmed them.
    by: ClientId,
}

impl Confirmed {
    /// The person at `by` confirmed `kinds` for `actor` to run `commands`.
    pub(in crate::state) fn new(
        actor: Actor,
        commands: Vec<Command>,
        kinds: Vec<CommandKind>,
        by: ClientId,
    ) -> Confirmed {
        Confirmed {
            actor,
            commands,
            kinds,
            by,
        }
    }
}

impl State {
    /// Runs each of `confirmed`'s commands in order, as its agent, through
    /// the same path as [`Self::dispatch`]. Every check is made again: an ask
    /// is let through only for a kind the person was asked about, and a paste
    /// or an append that sets a clipboard only while its buffer holds the
    /// text the person was shown, and a command on paste buffers only while
    /// each name it uses finds the buffer it found when the person was asked,
    /// or none where it found none, and a detach from a session only while
    /// its client shows that session or none. A clipboard a command sets is that of the
    /// client that confirmed it.
    ///
    /// # Errors
    ///
    /// The first command's error, which stops the rest:
    /// [`CommandError::Denied`] if the policy now refuses it, if it asks
    /// about a kind the person was not asked about, or if it is a paste or
    /// an append that sets a clipboard whose buffer changed since the person
    /// was asked, or a command on paste buffers whose name finds another
    /// buffer than it found then, or a detach whose client moved to another
    /// session, and any error [`Self::dispatch`] gives.
    pub(crate) fn dispatch_confirmed(
        &mut self,
        confirmed: Confirmed,
    ) -> Result<Vec<Outcome>, CommandError> {
        let Confirmed {
            actor,
            commands,
            kinds,
            by,
        } = confirmed;
        let grant = Grant { kinds: &kinds, by };
        commands
            .into_iter()
            .map(|cmd| self.dispatch_granted(&actor, to_confirmer(cmd, by), Some(grant)))
            .collect()
    }

    /// Refuses `cmd` unless `actor` may run it now: [`Self::authorize`], with
    /// every ask let through only if `grant` names its kind, and a paste or
    /// an append that sets a clipboard a person was asked about only while
    /// its buffer holds what they were shown, and a command on paste buffers
    /// a person was asked about only while each name it uses finds the
    /// buffer it found then, and a detach from a session only while its
    /// client shows that session or none.
    ///
    /// # Errors
    ///
    /// [`Self::authorize`]'s denial; then [`CommandError::Denied`] for a
    /// paste or an append that sets a clipboard whose buffer changed since
    /// the person was asked; with a grant, [`CommandError::Denied`] for a
    /// command on paste buffers whose name finds another buffer than it
    /// found when the person was asked, or a detach whose client moved to
    /// another session, even if it no longer asks anything;
    /// then, with no grant,
    /// [`CommandError::NeedsConfirmation`] with [`Self::as_asked`] of `cmd`
    /// if any check asked, and with one, [`CommandError::Denied`] for the
    /// first kind that asked and the grant does not name.
    pub(super) fn permit(
        &self,
        actor: &Actor,
        cmd: &Command,
        grant: Option<Grant<'_>>,
    ) -> Result<(), CommandError> {
        let asked = self.authorize(actor, cmd)?;
        self.check_shown(cmd)?;
        if grant.is_some() {
            self.check_pinned(cmd)?;
        }
        if asked.is_empty() {
            return Ok(());
        }
        let Some(grant) = grant else {
            return Err(CommandError::NeedsConfirmation(Box::new(Ask {
                command: self.as_asked(cmd),
                kinds: asked,
            })));
        };
        match asked.into_iter().find(|kind| !grant.kinds.contains(kind)) {
            Some(kind) => Err(changed(kind)),
            None => Ok(()),
        }
    }

    /// `cmd` as a person is asked about it. A command on the newest
    /// automatic buffer names the buffer that is now, so that it acts on the
    /// buffer the person was asked about. A command on an existing buffer
    /// pins the buffer its name finds now, or that it finds none, so that it
    /// is refused if the name finds another by the time the person answers.
    /// A paste, and an append that sets a clipboard, carry that buffer's
    /// text in `shown`, so that the prompt shows what is typed or what the
    /// clipboard gets, and the command is refused if the buffer's text
    /// changes before the person answers. Any other command is as it is.
    fn as_asked(&self, cmd: &Command) -> Command {
        let mut asked = cmd.clone();
        match &mut asked {
            Command::PasteBuffer {
                name, shown, pin, ..
            }
            | Command::SetBuffer {
                name,
                append: true,
                clipboard: Some(_),
                shown,
                pin,
                ..
            } => {
                let buffer = self.name_buffer(name);
                *shown = Some(buffer.map_or_else(String::new, |b| b.text.clone()));
                *pin = Some(BufferPin(buffer.map(|b| b.serial)));
            }
            Command::SetBuffer {
                name, append, pin, ..
            } if name.is_some() || *append => *pin = Some(self.pin_buffer(name)),
            Command::DeleteBuffer { name, pin } => *pin = Some(self.pin_buffer(name)),
            Command::RenameBuffer {
                name,
                new_name,
                pin,
            } => {
                let replaced = BufferPin(self.buffers.serial(Some(new_name)));
                *pin = Some([self.pin_buffer(name), replaced]);
            }
            _ => {}
        }
        asked
    }

    /// Names the buffer `name` finds now, when it names none and there is
    /// an automatic buffer, and returns that buffer.
    fn name_buffer(&self, name: &mut Option<String>) -> Option<&Buffer> {
        let buffer = self.buffers.get(name.as_deref()).ok().flatten()?;
        *name = Some(buffer.name.clone());
        Some(buffer)
    }

    /// [`Self::name_buffer`], returning the pin of the buffer it finds.
    fn pin_buffer(&self, name: &mut Option<String>) -> BufferPin {
        BufferPin(self.name_buffer(name).map(|buffer| buffer.serial))
    }

    /// Refuses a command on paste buffers that a person was asked about
    /// when a name it uses no longer finds the buffer it found then: a
    /// buffer took the name, or a buffer appeared where there was none. It
    /// would act on a buffer they were not asked about. Refuses a detach
    /// from a session a person was asked about when its client now shows
    /// another session, which leaving could end.
    fn check_pinned(&self, cmd: &Command) -> Result<(), CommandError> {
        let holds = |name: Option<&str>, pin: &BufferPin| self.buffers.serial(name) == pin.0;
        let same = match cmd {
            Command::SetBuffer {
                name,
                pin: Some(pin),
                ..
            }
            | Command::PasteBuffer {
                name,
                pin: Some(pin),
                ..
            }
            | Command::DeleteBuffer {
                name,
                pin: Some(pin),
            } => holds(name.as_deref(), pin),
            Command::RenameBuffer {
                name,
                new_name,
                pin: Some([renamed, replaced]),
            } => holds(name.as_deref(), renamed) && holds(Some(new_name), replaced),
            Command::DetachClient {
                client,
                from: Some(from),
            } => self
                .clients
                .get(client)
                .and_then(|entry| entry.attached)
                .is_none_or(|shown| shown == *from),
            _ => true,
        };
        if same {
            Ok(())
        } else {
            Err(changed(cmd.kind()))
        }
    }

    /// Refuses a paste, or an append that sets a clipboard, a person was
    /// asked about when its buffer no longer holds the text they were shown.
    fn check_shown(&self, cmd: &Command) -> Result<(), CommandError> {
        match cmd {
            Command::PasteBuffer {
                name,
                shown: Some(shown),
                ..
            }
            | Command::SetBuffer {
                name,
                shown: Some(shown),
                ..
            } if self.held_text(name.as_deref()) != shown => Err(changed(cmd.kind())),
            _ => Ok(()),
        }
    }

    /// Whether `actor` may read `pane` outright, judged by
    /// [`Self::authorize`] as a capture of it, so that `authorize` stays the
    /// only place that asks the policy. A check that would ask the user
    /// counts as no, and nothing is asked. True for a person.
    pub(super) fn may_read(&self, actor: &Actor, pane: PaneId) -> bool {
        let capture = Command::CapturePane {
            pane,
            range: CaptureRange::default(),
            escapes: false,
        };
        matches!(self.authorize(actor, &capture), Ok(asks) if asks.is_empty())
    }

    /// Asks the policy about `cmd` for `actor`: its own kind on the panes or
    /// paste buffers it alters (every pane inside a session or window it
    /// kills or renames, or a session whose option it sets), then the focus
    /// moves it makes, then the unzoom that splitting, resizing, killing,
    /// breaking out or joining a pane, or rearranging panes, causes in each
    /// window it unzooms, then `pane.kill` on a pane whose running program a
    /// respawn stops, then `session.kill` on a session it may end by leaving
    /// it unattached, then what it does with paste buffers and the clipboard
    /// besides, then the panes it adds, then the highlights it starts.
    /// Returns the kinds whose check asks the user, in that order and
    /// without repeats; empty when every check allows. The only place the
    /// server asks `policy`.
    ///
    /// # Errors
    ///
    /// [`CommandError::Denied`] with the first refusal, which wins over any
    /// ask, whichever check made it.
    pub(super) fn authorize(
        &self,
        actor: &Actor,
        cmd: &Command,
    ) -> Result<Vec<CommandKind>, CommandError> {
        let policy = &self.config.policy;
        let own = (
            cmd.kind(),
            policy::check(policy, actor, cmd.kind(), self.target_owner(actor, cmd)),
        );
        let focus = cmd
            .focus_kinds()
            .iter()
            .map(|&kind| (kind, policy::check(policy, actor, kind, None)));
        let unzoom = self.unzoom_owners(cmd).into_iter().map(|zoomed| {
            let verdict = policy::check_unzoom(policy, actor, zoomed);
            (CommandKind::ZoomPane, verdict)
        });
        let judge = |(kind, owner)| (kind, policy::check(policy, actor, kind, owner));
        let side = self.buffer_side_checks(cmd).into_iter().map(judge);
        let read = self.read_side_check(cmd).map(judge);
        let stopped = self
            .stopped_owner(cmd)
            .map(|owner| judge((CommandKind::KillPane, Some(owner))));
        let ended = self
            .ended_owner(cmd)
            .map(|owner| judge((CommandKind::KillSession, Some(owner))));
        let mut asked = Vec::new();
        let all = std::iter::once(own)
            .chain(focus)
            .chain(unzoom)
            .chain(stopped)
            .chain(ended)
            .chain(side)
            .chain(read);
        for (kind, verdict) in all {
            if verdict.map_err(CommandError::Denied)? == Verdict::Ask && !asked.contains(&kind) {
                asked.push(kind);
            }
        }
        self.check_counts(actor, cmd)?;
        Ok(asked)
    }

    /// Refuses `cmd` when it would take `actor` past a bound the lists never
    /// lift: the most panes an agent owns, the most highlights it starts a
    /// minute.
    fn check_counts(&self, actor: &Actor, cmd: &Command) -> Result<(), CommandError> {
        let Actor::Agent { id, .. } = actor else {
            return Ok(());
        };
        let kind = cmd.kind();
        if policy::creates_pane(kind) {
            policy::check_pane_limit(&self.config.policy, actor, kind, self.panes_owned_by(*id))
                .map_err(CommandError::Denied)?;
        }
        let recent = self.highlights.recent(*id, self.clock.now());
        policy::check_highlight_rate(actor, kind, recent).map_err(CommandError::Denied)
    }

    /// Who created the zoomed pane of each window `cmd` would unzoom: the
    /// commands that unzoom their window, in the windows that are zoomed. A
    /// join unzooms the window of the pane it moves and the one of the pane
    /// it goes beside, which count once if they are the same window.
    fn unzoom_owners(&self, cmd: &Command) -> Vec<PaneOwner> {
        let (pane, beside) = match cmd {
            Command::SplitPane { pane, .. }
            | Command::ResizePane { pane, .. }
            | Command::KillPane { pane }
            | Command::BreakPane { pane, .. } => (*pane, None),
            Command::JoinPane { pane, beside, .. } => (*pane, Some(*beside)),
            _ => return self.rearranged_zoom_owner(cmd).into_iter().collect(),
        };
        let mut windows = Vec::new();
        for loc in std::iter::once(pane)
            .chain(beside)
            .filter_map(|pane| self.locate(pane))
        {
            if !windows.contains(&loc) {
                windows.push(loc);
            }
        }
        windows
            .into_iter()
            .filter_map(|loc| self.window(loc))
            .filter_map(|window| self.zoomed_owner(window))
            .collect()
    }

    /// [`Self::unzoom_owners`] for the commands that rearrange a window: the
    /// layout and rotation of a window, and the swap of a pane with another.
    fn rearranged_zoom_owner(&self, cmd: &Command) -> Option<PaneOwner> {
        let window = match cmd {
            Command::SelectLayout { window, .. } | Command::RotateWindow { window, .. } => {
                self.find_window(*window)?
            }
            Command::SwapPane { pane, .. } => self.window(self.locate(*pane)?)?,
            _ => return None,
        };
        self.zoomed_owner(window)
    }

    /// Who created the active pane of `window`, if it is zoomed on it.
    fn zoomed_owner(&self, window: &Window) -> Option<PaneOwner> {
        window.zoomed.then(|| self.owner_of(window.active))
    }

    /// Who created the pane whose running program `cmd` stops: a respawn
    /// with `kill` of a pane whose process runs or is starting. Stopping
    /// it is what `kill-pane` does to the program, so it is judged as
    /// `pane.kill` too.
    fn stopped_owner(&self, cmd: &Command) -> Option<PaneOwner> {
        let Command::RespawnPane {
            pane, kill: true, ..
        } = cmd
        else {
            return None;
        };
        self.pane(*pane)?.runs().then(|| self.owner_of(*pane))
    }

    /// Who created every pane `cmd` alters, or wrote every paste buffer it
    /// reads or changes, for the kinds whose policy depends on it. There are
    /// four paths: a command whose [`Command::target`] is a pane is judged
    /// by that pane's owner, `ZoomPane`, whose target is a window, by
    /// [`Self::zoom_owner`] of the panes the zoom changes, the session and
    /// window kills and renames and the setting of a session's option by
    /// [`Self::session_owner`] or [`Self::window_owner`] of every pane
    /// inside, and the commands on paste buffers alone by
    /// [`Self::buffer_owner`]. A layout or rotation is judged by
    /// [`Self::window_owner`], a swap by [`Self::pair_owner`] of the two
    /// panes it moves. A split has no owner here, because the pane it
    /// splits is not altered.
    fn target_owner(&self, actor: &Actor, cmd: &Command) -> Option<PaneOwner> {
        match (cmd, cmd.target()) {
            (Command::SplitPane { .. }, _) => None,
            (Command::ZoomPane { window }, _) => Some(self.zoom_owner(*window)),
            (
                Command::KillSession { session }
                | Command::RenameSession { session, .. }
                | Command::SetOption { session, .. },
                _,
            ) => Some(self.session_owner(*session)),
            (
                Command::KillWindow { window }
                | Command::RenameWindow { window, .. }
                | Command::SelectLayout { window, .. }
                | Command::RotateWindow { window, .. },
                _,
            ) => Some(self.window_owner(*window)),
            (Command::SwapPane { pane, with, .. }, _) => Some(self.pair_owner(*pane, *with)),
            (_, Some(CommandTarget::Pane(pane))) => Some(self.owner_of(pane)),
            _ => self.buffer_owner(actor, cmd),
        }
    }

    /// Who wrote every paste buffer `cmd` reads or changes, for the commands
    /// on paste buffers alone; `None` for any other command. A write to a
    /// named buffer that does not exist is `actor`'s own, since it only adds,
    /// but a new automatic buffer is a person's, since it becomes what a
    /// person's `prefix ]` pastes next. A rename is `actor`'s own only when
    /// the buffer it would replace is too, and a listing only when every
    /// buffer is (or there is none). Any other buffer that does not exist
    /// is a person's, so an agent probing names is refused by policy rather
    /// than told what exists.
    fn buffer_owner(&self, actor: &Actor, cmd: &Command) -> Option<PaneOwner> {
        let owner = match cmd {
            Command::SetBuffer {
                name: Some(name), ..
            } => self
                .buffers
                .find(name)
                .map_or(actor.agent(), |buffer| buffer.writer),
            Command::SetBuffer {
                name: None, append, ..
            } => self.writer_of(None).filter(|_| *append),
            Command::RenameBuffer { name, new_name, .. } => {
                let renamed = self.writer_of(name.as_deref());
                let replaced = self.buffers.find(new_name).map_or(renamed, |b| b.writer);
                renamed.filter(|_| replaced == renamed)
            }
            Command::DeleteBuffer { name, .. } => self.writer_of(name.as_deref()),
            Command::ListBuffers => actor
                .agent()
                .filter(|agent| self.buffers.iter().all(|b| b.writer == Some(*agent))),
            _ => return None,
        };
        Some(PaneOwner(owner))
    }

    /// The checks `cmd` needs besides its own kind: `client.clipboard` for a
    /// [`Command::SetBuffer`] that sets a clipboard, and for a
    /// [`Command::PasteBuffer`] `buffer.read` on the buffer it types, and
    /// `buffer.write` on it too when it deletes it. A paste with no buffer
    /// named and none to paste types nothing, so needs neither; a named
    /// buffer that does not exist is a person's. A copy-mode copy needs
    /// what a `set-buffer` of its text into a new automatic buffer, or
    /// appended to the newest, needs.
    fn buffer_side_checks(&self, cmd: &Command) -> Vec<(CommandKind, Option<PaneOwner>)> {
        match cmd {
            Command::SetBuffer {
                clipboard: Some(_), ..
            } => vec![(CommandKind::ClientClipboard, None)],
            Command::PasteBuffer { name, delete, .. } => {
                let owner = match self.buffers.get(name.as_deref()) {
                    Ok(None) => return Vec::new(),
                    Ok(Some(buffer)) => Some(PaneOwner(buffer.writer)),
                    Err(_) => Some(PaneOwner(None)),
                };
                let mut checks = vec![(CommandKind::BufferRead, owner)];
                if *delete {
                    checks.push((CommandKind::BufferWrite, owner));
                }
                checks
            }
            Command::CopyModeAction {
                action, clipboard, ..
            } => {
                let Some(what) = action.copies() else {
                    return Vec::new();
                };
                let owner = self.writer_of(None).filter(|_| what.append());
                let mut checks = vec![(CommandKind::BufferWrite, Some(PaneOwner(owner)))];
                checks.extend(self.buffer_side_checks(&Command::copy(
                    *clipboard,
                    String::new(),
                    what.append(),
                )));
                checks
            }
            _ => Vec::new(),
        }
    }

    /// The reading of a pane `cmd` does besides its own kind: a copy-mode
    /// search tells whether the pane's history holds its text, so it is
    /// also checked as `pane.read` on the pane.
    fn read_side_check(&self, cmd: &Command) -> Option<(CommandKind, Option<PaneOwner>)> {
        match cmd {
            Command::CopyModeSearch { pane, .. } => {
                Some((CommandKind::CapturePane, Some(self.owner_of(*pane))))
            }
            _ => None,
        }
    }

    /// Who wrote the paste buffer `name`, or with no name the newest
    /// automatic one; `None` when a person or a pane's program did, or it
    /// does not exist.
    fn writer_of(&self, name: Option<&str>) -> Option<AgentId> {
        self.buffers
            .get(name)
            .ok()
            .flatten()
            .and_then(|buffer| buffer.writer)
    }

    /// Who created every pane that zooming `window` changes. Zooming out
    /// changes the zoomed pane, and zooming in hides every pane but the
    /// active one. A window with one pane, which zooming leaves as it is,
    /// is judged by that pane.
    fn zoom_owner(&self, window: WindowId) -> PaneOwner {
        let Some(found) = self.find_window(window) else {
            return PaneOwner(None);
        };
        if found.zoomed || found.panes.len() < 2 {
            return self.owner_of(found.active);
        }
        sole_owner(found.panes.values().filter(|pane| pane.id != found.active))
    }

    /// Who created both `a` and `b`; unowned when either does not exist.
    fn pair_owner(&self, a: PaneId, b: PaneId) -> PaneOwner {
        match (self.pane(a), self.pane(b)) {
            (Some(a), Some(b)) => sole_owner([a, b].into_iter()),
            _ => PaneOwner(None),
        }
    }

    /// Who created every pane of `window`; unowned when it does not exist.
    fn window_owner(&self, window: WindowId) -> PaneOwner {
        self.find_window(window)
            .map_or(PaneOwner(None), |found| sole_owner(found.panes.values()))
    }

    /// Who created every pane of every window of `session`; unowned when it
    /// does not exist.
    pub(super) fn session_owner(&self, session: SessionId) -> PaneOwner {
        self.sessions
            .get(&session)
            .map_or(PaneOwner(None), |found| {
                sole_owner(
                    found
                        .windows
                        .values()
                        .flat_map(|window| window.panes.values()),
                )
            })
    }

    /// Window `id`, in whichever session holds it.
    fn find_window(&self, id: WindowId) -> Option<&Window> {
        self.window_in_session(id).map(|(_, window)| window)
    }

    /// How many live panes, in every session, `agent` created.
    fn panes_owned_by(&self, agent: AgentId) -> usize {
        self.sessions
            .values()
            .flat_map(|session| session.windows.values())
            .flat_map(|window| window.panes.values())
            .filter(|pane| pane.owner == Some(agent))
            .count()
    }

    /// Who owns `pane`; unowned when it does not exist, so an agent probing
    /// unknown ids is refused by policy rather than told what exists.
    fn owner_of(&self, pane: PaneId) -> PaneOwner {
        PaneOwner(self.pane(pane).and_then(|pane| pane.owner))
    }
}

/// `cmd` with the clipboard it sets, if any, made that of `by`, the client
/// whose person confirmed it: the prompt says "sets the clipboard", meaning
/// theirs, and a prompt can be shown on a client other than the one used
/// most recently when the agent asked. A `source-file` with no requester
/// has `by` as its requester, who is shown what the new configuration warns
/// about.
fn to_confirmer(mut cmd: Command, by: ClientId) -> Command {
    match &mut cmd {
        Command::SetBuffer {
            clipboard: Some(client),
            ..
        } => *client = by,
        Command::SourceFile { requester, .. } if requester.is_none() => {
            *requester = Some(Requester::Attached(by));
        }
        _ => {}
    }
    cmd
}

/// The denial of `kind` for a command that is no longer what the person
/// confirmed.
fn changed(kind: CommandKind) -> CommandError {
    CommandError::Denied(Denied {
        kind,
        reason: CHANGED,
    })
}

/// The agent that created every one of `panes`; unowned when there are none,
/// a person created one, or two agents did.
fn sole_owner<'a>(mut panes: impl Iterator<Item = &'a Pane>) -> PaneOwner {
    let first = panes.next().and_then(|pane| pane.owner);
    PaneOwner(first.filter(|agent| panes.all(|pane| pane.owner == Some(*agent))))
}

#[cfg(test)]
mod checks_tests;

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::super::harness::{Harness, INPUT_BACKLOG, P0, WindowId, agent, asked, human};
    use super::*;
    use crate::command::{Axis, CommandKind, Outcome};
    use crate::model::ClientId;
    use crate::outbox::OutboxReceiver;
    use crate::testing::config_from;

    /// Client 1 viewing session `a`, whose `%0` a person created, with
    /// `[agents] request` holding `requested`.
    fn requesting(requested: &str) -> (Harness, OutboxReceiver) {
        let config = config_from(&format!("[agents]\nrequest = [{requested}]\n"));
        Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24))
    }

    /// Like [`requesting`], with `%1` split off `%0` and `%0` zoomed.
    fn zoomed(requested: &str) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = requesting(requested);
        h.split(0, Axis::LeftRight, false);
        let zoom = Command::ZoomPane {
            window: WindowId(0),
        };
        assert_eq!(
            h.run(human(1), zoom).ok(),
            Some(Outcome::ZoomToggled { zoomed: true })
        );
        (h, rx)
    }

    /// Like [`requesting`] with `pane.kill` alone, and `%1` split off `%0`
    /// so that closing `%0` leaves the session.
    fn two_panes_requesting_kill() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = requesting("\"pane.kill\"");
        h.split(0, Axis::LeftRight, false);
        (h, rx)
    }

    fn kill_p0() -> Command {
        Command::KillPane { pane: P0 }
    }

    /// A grant from client 1 for agent 1 to run `commands`, asked about
    /// `kinds`.
    fn grant(commands: Vec<Command>, kinds: Vec<CommandKind>) -> Confirmed {
        Confirmed::new(agent(1), commands, kinds, ClientId(1))
    }

    /// Asserts `result` asks about `kill_p0` for `pane.kill` alone.
    fn assert_asks_to_kill_p0(result: Result<Outcome, CommandError>) {
        let ask = asked(result);
        assert_eq!(ask.command, kill_p0());
        assert_eq!(ask.kinds, [CommandKind::KillPane]);
    }

    /// Asserts `result` refuses `pane.zoom` with `reason`, and `%0` is still
    /// there.
    fn assert_zoom_refused<T: std::fmt::Debug>(
        h: &Harness,
        result: &Result<T, CommandError>,
        reason: &str,
    ) {
        let Err(CommandError::Denied(denied)) = result else {
            panic!("expected a denial, got {result:?}");
        };
        assert_eq!(
            (denied.kind, denied.reason),
            (CommandKind::ZoomPane, reason)
        );
        assert!(h.state.locate(P0).is_some());
    }

    #[test]
    fn a_requested_kind_asks_and_changes_nothing() {
        let (mut h, _rx) = requesting("\"pane.kill\"");
        assert_asks_to_kill_p0(h.run(agent(1), kill_p0()));
        assert!(h.state.locate(P0).is_some());
    }

    #[test]
    fn a_denial_beats_an_ask() {
        let (mut h, _rx) = zoomed("\"pane.kill\"");
        let result = h.run(agent(1), kill_p0());
        let unzoom = "this would unzoom a pane the agent did not create, which needs pane.zoom in [agents] allow";
        assert_zoom_refused(&h, &result, unzoom);
    }

    #[test]
    fn a_confirmed_command_runs_once_as_the_agent() {
        let (mut h, _rx) = two_panes_requesting_kill();
        let confirmed = grant(vec![kill_p0()], vec![CommandKind::KillPane]);
        let outcomes = h.state.dispatch_confirmed(confirmed).unwrap();
        assert_eq!(outcomes, [Outcome::PaneKilled]);
        assert!(h.state.locate(P0).is_none());
        assert_asks_to_kill_p0(h.run(agent(1), kill_p0()));
    }

    #[test]
    fn a_confirmed_command_is_judged_again_when_it_runs() {
        let (mut h, _rx) = two_panes_requesting_kill();
        let kept = h.state.config.policy.clone();
        h.state.config.policy = config_from("[agents]\ndeny = [\"pane.kill\"]\n").policy;
        let confirmed = grant(vec![kill_p0()], vec![CommandKind::KillPane]);
        let denied = h.state.dispatch_confirmed(confirmed).unwrap_err();
        assert_eq!(
            denied.to_string(),
            "pane.kill denied: agents may not run this command: denied in [agents] deny"
        );
        assert!(h.state.locate(P0).is_some());

        h.state.config.policy = kept;
        h.run(human(1), kill_p0()).unwrap();
        let confirmed = grant(vec![kill_p0()], vec![CommandKind::KillPane]);
        let gone = h.state.dispatch_confirmed(confirmed).unwrap_err();
        assert!(matches!(gone, CommandError::PaneNotFound(P0)), "{gone:?}");
    }

    #[test]
    fn a_grant_covers_only_the_kinds_it_names() {
        let (mut h, _rx) = zoomed("\"pane.kill\", \"pane.zoom\"");
        let ask = asked(h.run(agent(1), kill_p0()));
        assert_eq!(ask.kinds, [CommandKind::KillPane, CommandKind::ZoomPane]);

        let confirmed = grant(vec![kill_p0()], vec![CommandKind::KillPane]);
        let result = h.state.dispatch_confirmed(confirmed);
        assert_zoom_refused(&h, &result, CHANGED);
    }

    #[test]
    fn a_grant_stops_at_its_first_error() {
        let (mut h, _rx) = two_panes_requesting_kill();
        let missing = Command::KillPane { pane: PaneId(9) };
        let confirmed = grant(vec![missing, kill_p0()], vec![CommandKind::KillPane]);
        let result = h.state.dispatch_confirmed(confirmed);
        assert!(
            matches!(result, Err(CommandError::PaneNotFound(_))),
            "{result:?}"
        );
        assert!(h.state.locate(P0).is_some());
    }

    #[test]
    fn humans_are_never_asked() {
        let (mut h, _rx) = two_panes_requesting_kill();
        assert_eq!(h.run(human(1), kill_p0()).ok(), Some(Outcome::PaneKilled));
        assert!(h.state.locate(P0).is_none());
    }
}
