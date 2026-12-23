//! Confirmations: an agent's commands that the policy asks the person about,
//! held until the person answers. Each is asked as a floating box on the
//! attached client used most recently, one at a time and in arrival order,
//! and is timed from when that client shows its box. A prompt shows every
//! command whole: one too long for a box, or that no screen could show
//! whole, is denied without being asked, and one that does not fit the
//! asked client's screen is denied when it would be shown. Its lines wrap
//! by width alone ([`Wrap::Width`](crate::render::Wrap::Width)), so no
//! character is dropped and a space at a break starts the next row.

use std::fmt;

use super::{Awaiting, End, Ticket};
use crate::command::{Actor, Command, CommandError, CommandKind, CommandTarget};
use crate::floating::{
    Body, BoxSize, Content, Ending, Float, KeyRule, Layer, MAX_BODY_CHARS, Opener,
};
use crate::keys::{Key, KeyCode, Mods};
use crate::model::{AgentId, ClientId, PaneId};
use crate::policy::Denied;
use crate::state::State;
use crate::state::authorize::Confirmed;
use crate::state::reload::SERVER_EXITED;

/// Why a confirmation is denied when no client is attached to ask.
const NO_CLIENT: &str = "needs the user's confirmation, and no client is attached to ask";
/// Why a confirmation is denied when the person answers no.
const REFUSED: &str = "the user refused it";
/// Why a confirmation is denied when its time runs out.
const TIMED_OUT: &str = "the user did not answer within [agents] confirm-timeout";
/// Why a confirmation is denied when its box closes unanswered.
const UNANSWERED: &str = "the prompt closed before the user answered";
/// Why a confirmation is denied when its prompt would not hold the whole of
/// what it asks.
const TOO_LONG: &str = "too long to show the user in a prompt";
/// Why a confirmation is denied when its prompt does not fit the asked
/// client's screen.
const NO_ROOM: &str = "the prompt does not fit the user's screen";

/// The title of the prompt.
const TITLE: &str = "Confirm";
/// The first line of the prompt's body.
const HEADING: &str = "An agent asks to run:";
/// The keys the prompt names on its bottom edge.
const FOOTER: &str = "y allow once · n or Esc deny";

/// The key that allows the commands, once.
const ALLOW: Key = plain(KeyCode::Char('y'));
/// The key that denies them.
const DENY: Key = plain(KeyCode::Char('n'));
/// The other key that denies them.
const ESCAPE: Key = plain(KeyCode::Escape);

/// `code` typed with no modifier.
const fn plain(code: KeyCode) -> Key {
    Key {
        code,
        mods: Mods {
            ctrl: false,
            meta: false,
            shift: false,
        },
    }
}

/// How a confirmation's request is answered: `Ok` with the person's grant,
/// `Err` with the reply's text. Not called when the agent's connection has
/// gone.
pub(crate) type Then = Box<dyn FnOnce(&mut State, Result<Confirmed, String>) + Send>;

/// Commands an agent asked to run that wait for the person's answer.
struct Confirmation {
    /// The agent the commands run as.
    actor: Actor,
    /// The commands the person is shown, in the order they run.
    commands: Vec<Command>,
    /// The kinds the policy asked about.
    kinds: Vec<CommandKind>,
    /// The id of the agent's question it is about, if it is about one.
    question: Option<String>,
    /// The number of its prompt, which the prompt's box carries.
    prompt: u64,
    /// The client whose screen holds its prompt; `None` while it waits its
    /// turn.
    asked: Option<ClientId>,
    /// How its request is answered.
    then: Then,
}

impl fmt::Debug for Confirmation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Confirmation")
            .field("actor", &self.actor)
            .field("commands", &self.commands)
            .field("kinds", &self.kinds)
            .field("question", &self.question)
            .field("prompt", &self.prompt)
            .field("asked", &self.asked)
            .finish_non_exhaustive()
    }
}

impl Confirmation {
    /// Whether it is about `agent`'s question `id`.
    fn is_about(&self, agent: Option<AgentId>, id: &str) -> bool {
        self.actor.agent() == agent && self.question.as_deref() == Some(id)
    }

    /// Takes its prompt down, if it is up, and logs that it ended as `how`.
    fn take_down(&self, state: &mut State, how: &dyn fmt::Display) {
        if let Some(client) = self.asked {
            state.withdraw_float(client, |float| float.opener == Opener::Confirm(self.prompt));
        }
        log_ended(&self.actor, &self.kinds, self.asked, how);
    }
}

impl Awaiting for Confirmation {
    fn pane(&self) -> Option<PaneId> {
        match self.commands.first()?.target()? {
            CommandTarget::Pane(pane) => Some(pane),
            _ => None,
        }
    }

    fn end(self: Box<Self>, state: &mut State, _: Ticket, why: End) {
        self.take_down(state, &why);
        let text = match why {
            End::Gone => return,
            other => other.to_string(),
        };
        (self.then)(state, Err(text));
    }
}

/// What the prompt with `body` says.
fn prompt_content(body: &str) -> Content {
    Content::new(TITLE, body, Some(FOOTER)).wrapped_by_width()
}

/// The text of a denial of `kinds` for `reason`, naming the first kind.
fn denial(kinds: &[CommandKind], reason: &'static str) -> String {
    kinds.first().map_or_else(
        || reason.to_owned(),
        |&kind| CommandError::Denied(Denied { kind, reason }).to_string(),
    )
}

/// `kinds` by name, for the log.
fn names(kinds: &[CommandKind]) -> String {
    let names: Vec<String> = kinds.iter().map(ToString::to_string).collect();
    names.join(", ")
}

/// Logs that the confirmation of `kinds` for `actor`, asked of `client` if
/// it was, ended as `how`.
fn log_ended(
    actor: &Actor,
    kinds: &[CommandKind],
    client: Option<ClientId>,
    how: &dyn fmt::Display,
) {
    tracing::info!(
        agent = actor.agent().map(tracing::field::display),
        kinds = %names(kinds),
        client = client.map(tracing::field::display),
        how = %how,
        "confirmation ended"
    );
}

impl State {
    /// Holds `commands`, which `actor` asked for as request `ticket` and
    /// the policy asked the person about for `kinds`, until the person
    /// answers; `then` answers the request. `question` is the id of the
    /// agent's question that they ask, if they do. With no client attached to
    /// ask, or when its prompt would not hold all of `commands`, it is denied
    /// at once.
    pub(crate) fn confirm_later(
        &mut self,
        ticket: Ticket,
        actor: Actor,
        commands: Vec<Command>,
        kinds: Vec<CommandKind>,
        question: Option<String>,
        then: Then,
    ) {
        let unasked = if self.most_recent_client().is_none() {
            Some(NO_CLIENT)
        } else if self
            .prompt_body(&commands, &kinds, &self.asked_by(&actor))
            .is_none()
        {
            Some(TOO_LONG)
        } else {
            None
        };
        if let Some(reason) = unasked {
            self.deny_unasked(&actor, &kinds, then, reason);
            return;
        }
        let prompt = self.next_prompt;
        self.next_prompt += 1;
        let confirmation = Confirmation {
            actor,
            commands,
            kinds,
            question,
            prompt,
            asked: None,
            then,
        };
        self.pending.hold(ticket, Box::new(confirmation));
        self.ask_next_confirmation();
    }

    /// Whether the person is still to allow `agent`'s question `id`.
    pub(super) fn confirms_question(&mut self, agent: Option<AgentId>, id: &str) -> bool {
        let about = |c: &Confirmation| c.is_about(agent, id);
        self.pending.find_mut(about).is_some()
    }

    /// Ends, unanswered, the confirmation of `agent`'s question `id`, if the
    /// person is still to allow it, and gives back the request it leaves for
    /// the caller to answer.
    pub(super) fn withdraw_confirmation(
        &mut self,
        agent: Option<AgentId>,
        id: &str,
    ) -> Option<Ticket> {
        let about = |c: &Confirmation| c.is_about(agent, id);
        let (ticket, confirmation) = self.pending.take_first(about)?;
        confirmation.take_down(self, &Ending::Withdrawn);
        Some(ticket)
    }

    /// Puts up the prompt of the oldest confirmation waiting its turn, when
    /// none is up, on the attached client used most recently. With no client
    /// attached, or when its prompt has grown too long since it was asked,
    /// it is denied and the next is tried; so is the next when a prompt ends
    /// as it is put up, because it cannot show or is displaced.
    /// It does nothing while the server is stopping.
    pub(crate) fn ask_next_confirmation(&mut self) {
        while !self.stopping
            && self
                .pending
                .find_mut(|c: &Confirmation| c.asked.is_some())
                .is_none()
        {
            let asked = match self.most_recent_client() {
                Some(client) => self.put_up(client),
                None => self.deny_waiting(NO_CLIENT),
            };
            if !asked {
                return;
            }
        }
    }

    /// Settles the confirmation whose prompt `prompt`, asked of `client`,
    /// ended as `ending`: `y` grants it, `n` or Escape refuses it, and any
    /// other ending denies it, saying why, or answers `server exited` while
    /// the server stops. Nothing for a prompt whose confirmation has already
    /// ended.
    pub(crate) fn prompt_ended(&mut self, prompt: u64, client: ClientId, ending: &Ending) {
        let Some((_, confirmation)) = self
            .pending
            .take_first(|c: &Confirmation| c.prompt == prompt)
        else {
            return;
        };
        let Confirmation {
            actor,
            commands,
            kinds,
            then,
            ..
        } = *confirmation;
        log_ended(&actor, &kinds, Some(client), ending);
        let result = match ending {
            Ending::Answered(key) if *key == ALLOW => {
                Ok(Confirmed::new(actor, commands, kinds, client))
            }
            Ending::Answered(_) => Err(denial(&kinds, REFUSED)),
            _ if self.stopping => Err(SERVER_EXITED.to_owned()),
            Ending::TimedOut => Err(denial(&kinds, TIMED_OUT)),
            Ending::CannotShow => Err(denial(&kinds, NO_ROOM)),
            _ => Err(denial(&kinds, UNANSWERED)),
        };
        then(self, result);
    }

    /// Puts the oldest waiting confirmation's prompt on `client`, timed from
    /// when `client` shows it, which may be after a prompt already up there;
    /// or denies it when its prompt would not hold all it asks. False when
    /// none waits.
    fn put_up(&mut self, client: ClientId) -> bool {
        let Some(waiting) = self.pending.find_mut(|c: &Confirmation| c.asked.is_none()) else {
            return false;
        };
        let (actor, prompt) = (waiting.actor, waiting.prompt);
        let (commands, kinds) = (waiting.commands.clone(), waiting.kinds.clone());
        let Some(body) = self.prompt_body(&commands, &kinds, &self.asked_by(&actor)) else {
            return self.deny_waiting(TOO_LONG);
        };
        if let Some(waiting) = self.pending.find_mut(|c: &Confirmation| c.prompt == prompt) {
            waiting.asked = Some(client);
        }
        let agent = actor.agent();
        tracing::info!(
            agent = agent.map(tracing::field::display),
            label = agent.and_then(|agent| self.agent_label(agent)),
            kinds = %names(&kinds),
            %client,
            "confirmation prompt put up"
        );
        let float = Float {
            body: Body::Text(prompt_content(&body)),
            keys: KeyRule::Named(vec![ALLOW, DENY, ESCAPE]),
            mouse: false,
            size: BoxSize::Fit,
            layer: Layer::Prompt,
            lasts: Some(self.config.policy.confirm_timeout()),
            opener: Opener::Confirm(prompt),
        };
        self.open_float(client, float);
        true
    }

    /// Denies the oldest waiting confirmation, unasked, for `reason`. False
    /// when none waits.
    fn deny_waiting(&mut self, reason: &'static str) -> bool {
        let Some((_, waiting)) = self
            .pending
            .take_first(|c: &Confirmation| c.asked.is_none())
        else {
            return false;
        };
        let Confirmation {
            actor, kinds, then, ..
        } = *waiting;
        self.deny_unasked(&actor, &kinds, then, reason);
        true
    }

    /// Denies the confirmation of `kinds` for `actor` for `reason`, without
    /// asking: `then` answers its request.
    fn deny_unasked(
        &mut self,
        actor: &Actor,
        kinds: &[CommandKind],
        then: Then,
        reason: &'static str,
    ) {
        log_ended(actor, kinds, None, &reason);
        then(self, Err(denial(kinds, reason)));
    }

    /// The prompt's body: one line per distinct description of `commands`,
    /// in order, under the heading, and last who asked, so that nothing of
    /// flummux's follows the agent's own label. `None` when it is longer
    /// than a box keeps, or no screen could show every character of it (more
    /// combining marks on one character than a cell holds): `y` grants
    /// every command, so a prompt shows them all whole or is not put up.
    fn prompt_body(
        &self,
        commands: &[Command],
        kinds: &[CommandKind],
        asked_by: &str,
    ) -> Option<String> {
        let mut lines = vec![HEADING.to_owned()];
        for line in self.describe_all(commands, kinds) {
            if !lines[1..].contains(&line) {
                lines.push(line);
            }
        }
        lines.push(format!("Asked by {asked_by}"));
        let body = lines.join("\n");
        (body.chars().count() <= MAX_BODY_CHARS && prompt_content(&body).shows_whole())
            .then_some(body)
    }

    /// Who `actor` is to a person: an agent's id and its label.
    fn asked_by(&self, actor: &Actor) -> String {
        match actor {
            Actor::Agent { id, .. } => self.agent_text(*id),
            Actor::Human { client } => client.to_string(),
        }
    }

    /// The attached client used most recently: the one a prompt asks.
    pub(crate) fn most_recent_client(&self) -> Option<ClientId> {
        self.latest_client(|_| true)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use flummux_protocol::Size;

    use super::{TOO_LONG, Then};
    use crate::command::{Command, CommandKind, MessageOverrides};
    use crate::floating::{Content, Ending, MAX_BODY_CHARS, Opener};
    use crate::model::{ClientId, PaneId};
    use crate::state::buffers::tests::{paste, set, writing};
    use crate::state::harness::{Harness, INPUT_BACKLOG, P0, agent, asked};
    use crate::state::pending::Ticket;
    use crate::testing::config_from;

    /// A message whose prompt body, asked by `7 agent`, is `chars` long.
    fn message_of_body(h: &Harness, chars: usize) -> Command {
        let shown = |text: String| Command::DisplayMessage {
            client: ClientId(1),
            text: text.into(),
            overrides: MessageOverrides::default(),
        };
        let kinds = [CommandKind::DisplayMessage];
        let empty = h
            .state
            .prompt_body(&[shown(String::new())], &kinds, "7 agent");
        let room = chars - empty.expect("an empty message fits").chars().count();
        shown("x".repeat(room))
    }

    #[test]
    fn a_prompt_holds_every_command_whole_or_is_not_made() {
        let h = Harness::safe();
        let kinds = [CommandKind::DisplayMessage];
        let full = message_of_body(&h, MAX_BODY_CHARS);
        let body = h.state.prompt_body(&[full], &kinds, "7 agent");
        let body = body.expect("a body as long as a box keeps is made");
        assert_eq!(body.chars().count(), MAX_BODY_CHARS);
        assert_eq!(Content::new("", &body, None).body, body, "nothing is cut");
        assert_eq!(body.lines().last(), Some("Asked by 7 agent"));
        let over = message_of_body(&h, MAX_BODY_CHARS + 1);
        assert_eq!(h.state.prompt_body(&[over], &kinds, "7 agent"), None);

        let kills: Vec<Command> = (0..200)
            .map(|n| Command::KillPane { pane: PaneId(n) })
            .collect();
        let kill = [CommandKind::KillPane];
        assert_eq!(h.state.prompt_body(&kills, &kill, "7 agent"), None);
    }

    /// How each confirmation held by [`confirm`] was answered: `Ok` for a
    /// grant, else the denial's text.
    type Answers = Arc<Mutex<Vec<Result<(), String>>>>;

    /// Holds agent 7's `cmd` as request `id` for the person's answer.
    fn confirm(h: &mut Harness, answers: &Answers, id: u64, cmd: Command, kind: CommandKind) {
        let answers = Arc::clone(answers);
        let then: Then = Box::new(move |_, result| {
            answers.lock().unwrap().push(result.map(|_| ()));
        });
        let ticket = Ticket::agent(ClientId(9), id);
        h.state
            .confirm_later(ticket, agent(7), vec![cmd], vec![kind], None, then);
    }

    /// Typing `text` into `%0`.
    fn typing(text: &str) -> Command {
        Command::SendInput {
            pane: P0,
            bytes: text.as_bytes().to_vec(),
            typed: true,
        }
    }

    #[test]
    fn a_paste_too_long_to_show_is_denied_unasked() {
        let typed = paste(0, Some("n"), false);
        let config = "[agents]\ninput = \"confirm\"\n";
        assert_denied_unasked_with_a_long_buffer(config, typed, CommandKind::SendInput);
    }

    #[test]
    fn an_append_whose_clipboard_is_too_long_to_show_is_denied_unasked() {
        let copied = writing(Some("n"), "y", true, Some(1));
        let config = "[agents]\nrequest = [\"client.clipboard\"]\n";
        assert_denied_unasked_with_a_long_buffer(config, copied, CommandKind::ClientClipboard);
    }

    /// Under `config`, agent 7 writes a buffer `n` too long for a prompt to
    /// show, then runs `cmd`, which asks about `kind`; checks that the
    /// person is not asked and the agent is told why.
    fn assert_denied_unasked_with_a_long_buffer(config: &str, cmd: Command, kind: CommandKind) {
        let size = Size::new(80, 24);
        let (mut h, _rx) = Harness::viewing_configured(config_from(config), INPUT_BACKLOG, size);
        let text = "x".repeat(MAX_BODY_CHARS);
        h.run(agent(7), set(Some("n"), &text)).unwrap();
        let ask = asked(h.run(agent(7), cmd));
        let answers = Answers::default();
        confirm(&mut h, &answers, 1, ask.command, kind);
        let denied = Err(format!("{kind} denied: {TOO_LONG}"));
        assert_eq!(*answers.lock().unwrap(), [denied]);
    }

    #[test]
    fn a_prompt_grown_too_long_while_it_waited_is_denied_unasked() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        *h.foreground.lock().unwrap() = Some("zsh".to_owned());
        let answers = Answers::default();
        let kill = Command::KillPane { pane: P0 };
        confirm(&mut h, &answers, 1, kill, CommandKind::KillPane);
        let typed = typing("");
        let label = h.state.asked_by(&agent(7));
        let kinds = [CommandKind::SendInput];
        let empty = h.state.prompt_body(&[typed], &kinds, &label).unwrap();
        let filling = "x".repeat(MAX_BODY_CHARS - empty.chars().count());
        confirm(
            &mut h,
            &answers,
            2,
            typing(&filling),
            CommandKind::SendInput,
        );
        assert_eq!(h.state.floats_on(ClientId(1)).len(), 1, "the kill is asked");
        assert!(
            answers.lock().unwrap().is_empty(),
            "the typing fits, so waits"
        );

        *h.foreground.lock().unwrap() = Some("zsh-but-longer".to_owned());
        h.state
            .end_shown_float(ClientId(1), Ending::Answered(super::DENY));
        h.state.ask_next_confirmation();
        let denied = |reason: &str| Err(format!("pane.input denied: {reason}"));
        let answered = answers.lock().unwrap().clone();
        assert_eq!(answered.get(1), Some(&denied(TOO_LONG)));
        let prompts = h.state.floats_on(ClientId(1));
        assert!(
            !prompts
                .iter()
                .any(|float| matches!(float.opener, Opener::Confirm(_))),
            "never asked"
        );
        assert!(h.state.pending.is_empty());
    }
}
