//! Asking the policy whether an actor may run a command: which of the
//! command's checks apply now, and who made what they are judged on. Also the
//! grant a person's yes becomes, and running what it covers. And asking it
//! whether a client may use the command line at all.

use super::agent_history::{AgentEvent, EntryResult};
use super::{Grant, State};
use crate::bindings::command_help;
use crate::buffers::Buffer;
use crate::command::{
    Actor, Ask, BufferPin, CaptureRange, Check, Command, CommandError, CommandKind, CommandTarget,
    Outcome, Requester, Subject,
};
use crate::model::{AgentId, ClientId, Pane, PaneId, SessionId, Window, WindowId, visible_label};
use crate::peer::Sender;
use crate::policy::{self, CommandLineRefused, Denied, PaneOwner, Verdict};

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

    /// Runs `confirmed`, whose commands each act on one client that showed
    /// `session` when the person was asked, as [`Self::dispatch_confirmed`]
    /// does, leaving out those whose client has gone, or shows another
    /// session or none. The result is empty when that leaves no command,
    /// which the history of what agents did keeps as a failure of the first.
    ///
    /// # Errors
    ///
    /// As [`Self::dispatch_confirmed`], for the commands that are left.
    pub(crate) fn dispatch_confirmed_to(
        &mut self,
        session: SessionId,
        mut confirmed: Confirmed,
    ) -> Result<Vec<Outcome>, CommandError> {
        let there = self.clients_attached_to(session);
        let first = confirmed.commands.first();
        let unreached = first.map(|cmd| AgentEvent::of(cmd, EntryResult::Failed));
        confirmed.commands.retain(|cmd| {
            matches!(cmd.target(), Some(CommandTarget::Client(client)) if there.contains(&client))
        });
        if confirmed.commands.is_empty()
            && let Some(event) = unreached
        {
            self.note_agent(confirmed.actor.agent(), event);
        }
        self.dispatch_confirmed(confirmed)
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
    /// only place that asks the policy about a command. A check that would
    /// ask the user counts as no, and nothing is asked. True for a person.
    pub(super) fn may_read(&self, actor: &Actor, pane: PaneId) -> bool {
        let capture = Command::CapturePane {
            pane,
            range: CaptureRange::default(),
            escapes: false,
        };
        matches!(self.authorize(actor, &capture), Ok(asks) if asks.is_empty())
    }

    /// Asks the policy about `cmd` for `actor`: every check of
    /// [`Command::checks`] that applies now, in that order. Returns the kinds
    /// whose check asks the user, in that order and without repeats; empty
    /// when every check allows. The only place the server asks `policy` about a
    /// command.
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
        let mut asked = Vec::new();
        for check in cmd.checks() {
            let asks = self
                .judge(actor, cmd.kind(), check)
                .map_err(CommandError::Denied)?;
            if let Some(kind) = asks
                && !asked.contains(&kind)
            {
                asked.push(kind);
            }
        }
        Ok(asked)
    }

    /// Asks the policy whether `client` may use the command line now, for a
    /// request called `request`, and logs a refusal and notes it in the history
    /// of what agents did. The name is made safe to log; a request's arguments
    /// are never logged, as they can hold what a person typed or copied. The
    /// history keeps the name only if it is a command's.
    ///
    /// # Errors
    ///
    /// The policy's refusal, when `client` is or may be an agent's process.
    pub(crate) fn authorize_command_line(
        &mut self,
        client: ClientId,
        request: &str,
    ) -> Result<(), CommandLineRefused> {
        let sender = self.sender(client);
        policy::check_command_line(&self.config.policy, sender).inspect_err(|&reason| {
            let (agent, pane) = match sender {
                Sender::OwnedPane { pane, agent } => (Some(agent), Some(pane)),
                Sender::Agent(agent) => (Some(agent), None),
                Sender::Person | Sender::Unknown => (None, None),
            };
            let label = agent.and_then(|agent| self.agent_label(agent));
            tracing::info!(
                agent = agent.map(tracing::field::display),
                label = %label.unwrap_or_default(),
                pane = pane.map(tracing::field::display),
                request = %visible_label(request),
                "agent command line refused"
            );
            let command = command_name(request);
            self.note_agent(agent, AgentEvent::CommandLineRefused { command, reason });
        })
    }

    /// Asks the policy one `check` of a command of kind `of`, which the
    /// refusal of a bound names. Returns the kind to ask the user about, or
    /// `None` when the policy allows it or the check does not apply now.
    ///
    /// # Errors
    ///
    /// The policy's refusal.
    fn judge(
        &self,
        actor: &Actor,
        of: CommandKind,
        check: Check<'_>,
    ) -> Result<Option<CommandKind>, Denied> {
        let policy = &self.config.policy;
        let on = |kind, owner| {
            let verdict = policy::check(policy, actor, kind, owner)?;
            Ok((verdict == Verdict::Ask).then_some(kind))
        };
        let on_any = |kind, owner: Option<PaneOwner>| match owner {
            Some(owner) => on(kind, Some(owner)),
            None => Ok(None),
        };
        let unzoom = |window: Option<&Window>| {
            let Some(zoomed) = window.and_then(|window| self.zoomed_owner(window)) else {
                return Ok(None);
            };
            let verdict = policy::check_unzoom(policy, actor, zoomed)?;
            Ok((verdict == Verdict::Ask).then_some(CommandKind::ZoomPane))
        };
        match check {
            Check::Kind(kind, subject) => {
                on(kind, subject.map(|subject| self.maker(actor, subject)))
            }
            Check::Unzoom(window) => unzoom(self.find_window(window)),
            Check::UnzoomAround(pane) => unzoom(self.locate(pane).and_then(|loc| self.window(loc))),
            Check::Stop(pane) => on_any(CommandKind::KillPane, self.stopped_owner(pane)),
            Check::Leave(client) => on_any(CommandKind::KillSession, self.left_owner(client)),
            Check::MoveTo(client, session) => {
                on_any(CommandKind::KillSession, self.moved_owner(client, session))
            }
            Check::Paste(kind, name) => on_any(kind, self.pasted_owner(name)),
            Check::PaneLimit => {
                let owned = actor.agent().map_or(0, |agent| self.panes_owned_by(agent));
                policy::check_pane_limit(policy, actor, of, owned).map(|()| None)
            }
            Check::HighlightRate => {
                let now = self.clock.now();
                let recent = actor
                    .agent()
                    .map_or(0, |agent| self.highlights.recent(agent, now));
                policy::check_highlight_rate(actor, of, recent).map(|()| None)
            }
        }
    }

    /// Who made everything in `subject`, which `actor` acts on.
    fn maker(&self, actor: &Actor, subject: Subject<'_>) -> PaneOwner {
        match subject {
            Subject::Pane(pane) => self.owner_of(pane),
            Subject::Panes(a, b) => self.pair_owner(a, b),
            Subject::Window(window) => self.window_owner(window),
            Subject::Session(session) => self.session_owner(session),
            Subject::Zoom(window, pane) => self.zoom_owner(window, pane),
            Subject::Buffer(name) => PaneOwner(self.writer_of(name)),
            Subject::Written { name, append } => PaneOwner(self.written_owner(actor, name, append)),
            Subject::Renamed { name, new_name } => PaneOwner(self.renamed_owner(name, new_name)),
            Subject::Buffers => {
                let wrote_all = |agent: &AgentId| {
                    self.buffers
                        .iter()
                        .all(|buffer| buffer.writer == Some(*agent))
                };
                PaneOwner(actor.agent().filter(wrote_all))
            }
        }
    }

    /// Who created the active pane of `window`, if it is zoomed on it.
    fn zoomed_owner(&self, window: &Window) -> Option<PaneOwner> {
        window.zoomed.then(|| self.owner_of(window.active))
    }

    /// Who created `pane`, if its program runs or is starting.
    fn stopped_owner(&self, pane: PaneId) -> Option<PaneOwner> {
        self.pane(pane)?.runs().then(|| self.owner_of(pane))
    }

    /// Who wrote the paste buffer that `actor` writes with a `set-buffer`. A
    /// write to a named buffer that does not exist is `actor`'s own, since it
    /// only adds, but a new automatic buffer is a person's, since it becomes
    /// what a person's `prefix ]` pastes next.
    fn written_owner(&self, actor: &Actor, name: Option<&str>, append: bool) -> Option<AgentId> {
        match name {
            Some(name) => self
                .buffers
                .find(name)
                .map_or(actor.agent(), |buffer| buffer.writer),
            None => self.writer_of(None).filter(|_| append),
        }
    }

    /// Who wrote both the paste buffer `name` and the one called `new_name`,
    /// which a rename would replace, if there is one.
    fn renamed_owner(&self, name: Option<&str>, new_name: &str) -> Option<AgentId> {
        let renamed = self.writer_of(name);
        let replaced = self.buffers.find(new_name).map_or(renamed, |b| b.writer);
        renamed.filter(|_| replaced == renamed)
    }

    /// Who wrote the buffer a paste of `name` types. A paste with no buffer
    /// named and none to paste types nothing, so there is nobody to judge it
    /// by; a named buffer that does not exist is a person's, so an agent
    /// probing names is refused by policy rather than told what exists.
    fn pasted_owner(&self, name: Option<&str>) -> Option<PaneOwner> {
        match self.buffers.get(name) {
            Ok(None) => None,
            Ok(Some(buffer)) => Some(PaneOwner(buffer.writer)),
            Err(_) => Some(PaneOwner(None)),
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
    /// changes the zoomed pane, and zooming in hides every pane but `pane`,
    /// or the active one when that is `None`. A window with one pane, which
    /// zooming leaves as it is, is judged by that pane.
    fn zoom_owner(&self, window: WindowId, pane: Option<PaneId>) -> PaneOwner {
        let Some(found) = self.find_window(window) else {
            return PaneOwner(None);
        };
        if found.zoomed || found.panes.len() < 2 {
            return self.owner_of(found.active);
        }
        let kept = pane.unwrap_or(found.active);
        sole_owner(found.panes.values().filter(|pane| pane.id != kept))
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
        self.panes()
            .filter(|pane| pane.owner == Some(agent))
            .count()
    }

    /// Who owns `pane`; unowned when it does not exist, so an agent probing
    /// unknown ids is refused by policy rather than told what exists.
    fn owner_of(&self, pane: PaneId) -> PaneOwner {
        PaneOwner(self.pane(pane).and_then(|pane| pane.owner))
    }
}

/// The full name of the command `word` names, if it names one. The two that
/// ask for a session in a message of their own have no help to look up.
fn command_name(word: &str) -> Option<&'static str> {
    let session = ["new-session", "attach-session"];
    command_help(word)
        .map(|help| help.name)
        .or_else(|| session.into_iter().find(|name| *name == word))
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
            pane: None,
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

    #[test]
    fn a_grant_to_detach_spares_a_client_that_moved() {
        let (mut h, _rx) = requesting("\"client.detach\"");
        let detach = Command::DetachClient {
            client: ClientId(1),
            from: Some(SessionId(9)),
        };
        let confirmed = grant(vec![detach], vec![CommandKind::DetachClient]);
        let moved = h.state.dispatch_confirmed(confirmed).unwrap_err();
        assert_eq!(
            moved.to_string(),
            format!("client.detach denied: {CHANGED}")
        );
        assert_eq!(h.state.clients[&ClientId(1)].attached, Some(SessionId(0)));
    }
}
