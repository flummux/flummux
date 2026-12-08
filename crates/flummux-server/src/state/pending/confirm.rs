//! Confirmations: an agent's commands that the policy asks the person about,
//! held until the person answers. Each is asked as a floating box on the
//! attached client used most recently, one at a time and in arrival order,
//! and is timed from when its box is put on that client.

use std::fmt;
use std::time::Instant;

use super::{Awaiting, End, Ticket};
use crate::command::{Actor, Command, CommandError, CommandKind, CommandTarget};
use crate::floating::{Content, Ending, Float, MAX_BODY_CHARS, Opener};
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

/// The title of the prompt.
const TITLE: &str = "Confirm";
/// The first line of the prompt's body.
const HEADING: &str = "An agent asks to run:";
/// Characters of the prompt's body kept free for its "…and N more" line.
const MORE_ROOM: usize = 24;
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
    /// The number of its prompt, which the prompt's box carries.
    prompt: u64,
    /// Where and until when its prompt is up; `None` while it waits its turn.
    asked: Option<Asked>,
    /// How its request is answered.
    then: Then,
}

/// A confirmation's prompt, put on a client.
struct Asked {
    /// The client whose screen holds the prompt.
    client: ClientId,
    /// When the person's time to answer runs out.
    due: Instant,
}

impl fmt::Debug for Confirmation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Confirmation")
            .field("actor", &self.actor)
            .field("commands", &self.commands)
            .field("kinds", &self.kinds)
            .field("prompt", &self.prompt)
            .field("asked", &self.asked.as_ref().map(|asked| asked.client))
            .finish_non_exhaustive()
    }
}

impl Awaiting for Confirmation {
    fn pane(&self) -> Option<PaneId> {
        match self.commands.first()?.target()? {
            CommandTarget::Pane(pane) => Some(pane),
            _ => None,
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.asked.as_ref().map(|asked| asked.due)
    }

    fn end(self: Box<Self>, state: &mut State, _: Ticket, why: End) {
        let Confirmation {
            actor,
            kinds,
            prompt,
            asked,
            then,
            ..
        } = *self;
        let client = asked.map(|asked| asked.client);
        if let Some(client) = client {
            state.withdraw_float(client, |float| float.opener == Opener::Confirm(prompt));
        }
        log_ended(&actor, &kinds, client, &why);
        let text = match why {
            End::Gone => return,
            End::Due => denial(&kinds, TIMED_OUT),
            other => other.to_string(),
        };
        then(state, Err(text));
    }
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

/// The agent `actor` is, if it is one.
fn agent_of(actor: &Actor) -> Option<AgentId> {
    match actor {
        Actor::Agent { id, .. } => Some(*id),
        Actor::Human { .. } => None,
    }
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
        agent = agent_of(actor).map(tracing::field::display),
        kinds = %names(kinds),
        client = client.map(tracing::field::display),
        how = %how,
        "confirmation ended"
    );
}

impl State {
    /// Holds `commands`, which `actor` asked for as request `ticket` and
    /// the policy asked the person about for `kinds`, until the person
    /// answers; `then` answers the request. With no client attached to ask,
    /// it is denied at once.
    pub(crate) fn confirm_later(
        &mut self,
        ticket: Ticket,
        actor: Actor,
        commands: Vec<Command>,
        kinds: Vec<CommandKind>,
        then: Then,
    ) {
        if self.most_recent_client().is_none() {
            log_ended(&actor, &kinds, None, &NO_CLIENT);
            then(self, Err(denial(&kinds, NO_CLIENT)));
            return;
        }
        let prompt = self.next_prompt;
        self.next_prompt += 1;
        let confirmation = Confirmation {
            actor,
            commands,
            kinds,
            prompt,
            asked: None,
            then,
        };
        self.pending.hold(ticket, Box::new(confirmation));
        self.ask_next_confirmation();
    }

    /// Puts up the prompt of the oldest confirmation waiting its turn, when
    /// none is up, on the attached client used most recently. With no client
    /// attached it is denied, and the next is tried; so is the next when a
    /// prompt ends as it is put up, because it cannot show or is displaced.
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
                None => self.deny_waiting(),
            };
            if !asked {
                return;
            }
        }
    }

    /// Settles the confirmation whose prompt `prompt`, asked of `client`,
    /// ended as `ending`: `y` grants it, `n` or Escape refuses it, and any
    /// other ending denies it, or answers `server exited` while the server
    /// stops. Nothing for a prompt whose confirmation has already ended.
    pub(crate) fn prompt_ended(&mut self, prompt: u64, client: ClientId, ending: Ending) {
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
        log_ended(&actor, &kinds, Some(client), &ending);
        let result = match ending {
            Ending::Answered(key) if key == ALLOW => {
                Ok(Confirmed::new(actor, commands, kinds, client))
            }
            Ending::Answered(_) => Err(denial(&kinds, REFUSED)),
            _ if self.stopping => Err(SERVER_EXITED.to_owned()),
            _ => Err(denial(&kinds, UNANSWERED)),
        };
        then(self, result);
    }

    /// Puts the oldest waiting confirmation's prompt on `client`, timed from
    /// now. False when none waits.
    fn put_up(&mut self, client: ClientId) -> bool {
        let due = self.clock.now() + self.config.policy.confirm_timeout();
        let Some(waiting) = self.pending.find_mut(|c: &Confirmation| c.asked.is_none()) else {
            return false;
        };
        waiting.asked = Some(Asked { client, due });
        let (actor, prompt) = (waiting.actor, waiting.prompt);
        let (commands, kinds) = (waiting.commands.clone(), waiting.kinds.clone());
        let agent = agent_of(&actor);
        tracing::info!(
            agent = agent.map(tracing::field::display),
            label = agent.and_then(|agent| self.agent_label(agent)),
            kinds = %names(&kinds),
            %client,
            "confirmation prompt put up"
        );
        let label = self.asked_by(&actor);
        let float = Float {
            content: Content::new(
                TITLE,
                &self.prompt_body(&commands, &kinds, &label),
                Some(FOOTER),
            ),
            keys: vec![ALLOW, DENY, ESCAPE],
            lasts: None,
            opener: Opener::Confirm(prompt),
        };
        self.open_float(client, float);
        true
    }

    /// Denies the oldest waiting confirmation because no client is attached
    /// to ask. False when none waits.
    fn deny_waiting(&mut self) -> bool {
        let Some((_, waiting)) = self
            .pending
            .take_first(|c: &Confirmation| c.asked.is_none())
        else {
            return false;
        };
        log_ended(&waiting.actor, &waiting.kinds, None, &NO_CLIENT);
        let text = denial(&waiting.kinds, NO_CLIENT);
        (waiting.then)(self, Err(text));
        true
    }

    /// The prompt's body: one line per distinct description of `commands`,
    /// in order, under the heading, and last who asked, so that nothing of
    /// flummux's follows the agent's own label. Lines that would not leave
    /// room for who asked, within what a box keeps, are replaced by a count.
    fn prompt_body(&self, commands: &[Command], kinds: &[CommandKind], asked_by: &str) -> String {
        let asked = format!("Asked by {asked_by}");
        let mut room = MAX_BODY_CHARS
            .saturating_sub(HEADING.chars().count() + asked.chars().count() + MORE_ROOM + 3);
        let mut lines = vec![HEADING.to_owned()];
        let mut left_out = 0;
        for cmd in commands {
            let line = self.describe(cmd, kinds);
            if lines[1..].contains(&line) {
                continue;
            }
            match room.checked_sub(line.chars().count() + 1) {
                Some(left) if left_out == 0 => {
                    room = left;
                    lines.push(line);
                }
                _ => left_out += 1,
            }
        }
        if left_out > 0 {
            lines.push(format!("…and {left_out} more"));
        }
        lines.push(asked);
        lines.join("\n")
    }

    /// Who `actor` is to a person: an agent's id and its label.
    fn asked_by(&self, actor: &Actor) -> String {
        match actor {
            Actor::Agent { id, .. } => match self.agent_label(*id) {
                Some(label) if !label.is_empty() => format!("{id} {label}"),
                _ => id.to_string(),
            },
            Actor::Human { client } => client.to_string(),
        }
    }

    /// The attached client used most recently: the one a prompt asks.
    fn most_recent_client(&self) -> Option<ClientId> {
        self.clients
            .iter()
            .filter(|(_, entry)| entry.attached.is_some())
            .max_by_key(|(id, entry)| (entry.touched, **id))
            .map(|(id, _)| *id)
    }
}

#[cfg(test)]
mod tests {
    use crate::command::{Command, CommandKind};
    use crate::floating::{Content, MAX_BODY_CHARS};
    use crate::model::PaneId;
    use crate::state::harness::Harness;

    #[test]
    fn a_long_prompt_keeps_who_asked_and_counts_the_lines_it_left_out() {
        let h = Harness::safe();
        let commands: Vec<Command> = (0..200)
            .map(|n| Command::KillPane { pane: PaneId(n) })
            .collect();
        let body = h
            .state
            .prompt_body(&commands, &[CommandKind::KillPane], "7 agent");
        assert!(body.chars().count() <= MAX_BODY_CHARS, "{}", body.len());
        assert_eq!(Content::new("", &body, None).body, body, "nothing is cut");
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines.last(), Some(&"Asked by 7 agent"));
        assert!(lines[lines.len() - 2].starts_with("…and "), "{lines:?}");
    }
}
