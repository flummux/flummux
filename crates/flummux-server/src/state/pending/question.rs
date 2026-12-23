//! Questions an agent asks a person, held until each ends. One shows at a time
//! on a client, in a floating box on the attached client used most recently,
//! and the others wait in arrival order, also for the gap after one that was
//! not answered ([`QUESTION_GAP`](crate::floating::QUESTION_GAP)). However a
//! question ends, its request is answered once, with how; only a cancel, a
//! policy that no longer allows it and a stopping server make an error of it.
//! What the person answered is never logged.

use std::fmt;
use std::time::{Duration, Instant};

use flummux_protocol::{AgentReply, PromptEnd};

use super::{Awaiting, End, Ticket};
use crate::command::{Actor, Command, QuestionText};
use crate::floating::{Asker, Ending, Float, Opener, Question};
use crate::model::{AgentId, ClientId, PaneId};
use crate::state::State;
use crate::state::reload::SERVER_EXITED;

/// The most unfinished questions an agent may have, shown and waiting.
const MAX_QUESTIONS: usize = 4;
/// The most ids an agent withdrew before their question came that are
/// remembered for its connection.
const MAX_WITHDRAWN: usize = 32;

/// A reply owed once the person answers a question or it ends otherwise.
#[derive(Debug)]
struct PendingQuestion {
    /// The agent that asks.
    actor: Actor,
    /// What the agent calls it.
    id: String,
    /// What it asks.
    asks: QuestionText,
    /// How long it stays once it shows, if it has a time limit.
    lasts: Option<Duration>,
    /// Its number, which its box carries.
    number: u64,
    /// The client whose screen holds its box; `None` while it waits its turn.
    asked: Option<ClientId>,
}

impl PendingQuestion {
    /// Whether it is `agent`'s question `id`.
    fn is(&self, agent: Option<AgentId>, id: &str) -> bool {
        self.actor.agent() == agent && self.id == id
    }

    /// Takes its box down, if it has one, and logs that it ended as `how`.
    fn take_down(&self, state: &mut State, how: &dyn fmt::Display) {
        if let Some(client) = self.asked {
            state.withdraw_float(client, |float| {
                float.opener == Opener::Question(self.number)
            });
        }
        self.log_ended(how);
    }

    /// Logs that it ended as `how`, which must not hold the answer.
    fn log_ended(&self, how: &dyn fmt::Display) {
        tracing::info!(
            agent = self.actor.agent().map(tracing::field::display),
            id = %self.id,
            client = self.asked.map(tracing::field::display),
            how = %how,
            "question ended"
        );
    }
}

impl Awaiting for PendingQuestion {
    fn end(self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        self.take_down(state, &why);
        if why != End::Gone {
            state.reply_to_agent(ticket, Err(why.to_string()));
        }
    }
}

impl State {
    /// Whether `actor` has a question `id` that has not ended, one the person
    /// is still asked to allow included.
    pub(crate) fn has_question(&mut self, actor: &Actor, id: &str) -> bool {
        let agent = actor.agent();
        let held = self.pending.find_mut(|q: &PendingQuestion| q.is(agent, id));
        held.is_some() || self.confirms_question(agent, id)
    }

    /// How `actor`'s question `id`, which the person would be asked to allow,
    /// has ended already, so that they are not: it was withdrawn beforehand,
    /// which is then forgotten, or the agent has [`MAX_QUESTIONS`], those
    /// still to be allowed not counted.
    pub(crate) fn question_over_unasked(&mut self, actor: &Actor, id: &str) -> Option<PromptEnd> {
        if self.was_withdrawn(actor, id) {
            return Some(PromptEnd::Withdrawn);
        }
        self.has_most_questions(actor).then_some(PromptEnd::TooMany)
    }

    /// The entry of `actor`'s question `id`, which the policy allowed: it
    /// asks `asks` and stays for `lasts`. [`State::ask_next_question`] shows
    /// it once it is held.
    ///
    /// # Errors
    ///
    /// How it ended when it is over before it can wait: it was withdrawn
    /// beforehand, a part of it is over its limit, the agent has
    /// [`MAX_QUESTIONS`] already, or no client is attached.
    pub(crate) fn question_entry(
        &mut self,
        actor: Actor,
        id: String,
        asks: QuestionText,
        lasts: Option<Duration>,
    ) -> Result<Box<dyn Awaiting>, PromptEnd> {
        if self.was_withdrawn(&actor, &id) {
            return Err(PromptEnd::Withdrawn);
        }
        if Question::new(&asks).is_err() {
            return Err(PromptEnd::CannotShow);
        }
        if self.has_most_questions(&actor) {
            return Err(PromptEnd::TooMany);
        }
        if self.most_recent_client().is_none() {
            return Err(PromptEnd::NoClient);
        }
        let number = self.next_question;
        self.next_question += 1;
        Ok(Box::new(PendingQuestion {
            actor,
            id,
            asks,
            lasts,
            number,
            asked: None,
        }))
    }

    /// Shows the oldest question waiting its turn on the attached client used
    /// most recently, unless that client shows one or still has the gap that
    /// [`Boxes::questions_from`](crate::floating::Boxes::questions_from) ends.
    /// With no client attached, every waiting question ends; one that ends as
    /// it is put up, because it cannot show, is followed by the next. It does
    /// nothing while the server is stopping.
    pub(crate) fn ask_next_question(&mut self) {
        while self.has_waiting_question() {
            let Some(client) = self.most_recent_client() else {
                self.end_waiting_question(PromptEnd::NoClient, "no client attached");
                continue;
            };
            let in_gap = self
                .questions_from(client)
                .is_some_and(|from| self.now() < from);
            if in_gap || self.shows_question(client) {
                return;
            }
            self.put_question_up(client);
        }
    }

    /// When [`State::ask_next_question`] has a question to show with nothing
    /// else happening: the end of the gap that holds it back.
    pub(in crate::state) fn next_question_due(&self) -> Option<Instant> {
        if !self.has_waiting_question() {
            return None;
        }
        let client = self.most_recent_client()?;
        self.questions_from(client)
            .filter(|_| !self.shows_question(client))
    }

    /// Whether a question waits its turn that may still show: none does once
    /// the server is stopping.
    fn has_waiting_question(&self) -> bool {
        !self.stopping && self.pending.has(|q: &PendingQuestion| q.asked.is_none())
    }

    /// Whether `client`'s screen holds a question.
    fn shows_question(&self, client: ClientId) -> bool {
        self.pending
            .has(|q: &PendingQuestion| q.asked == Some(client))
    }

    /// When `client` may be shown a question again, if one on its screen ever
    /// ended without an answer.
    fn questions_from(&self, client: ClientId) -> Option<Instant> {
        self.clients.get(&client)?.boxes.questions_from()
    }

    /// Settles question `number`, whose box on a client ended as `ending`.
    /// Nothing for one that has already ended.
    pub(in crate::state) fn question_ended(&mut self, number: u64, ending: Ending) {
        let Some((ticket, question)) = self
            .pending
            .take_first(|q: &PendingQuestion| q.number == number)
        else {
            return;
        };
        question.log_ended(&ending);
        let end = match ending {
            Ending::Chosen(answer) => PromptEnd::Answered {
                chosen: answer.chosen,
                text: answer.text,
            },
            _ if self.stopping => {
                self.reply_to_agent(ticket, Err(SERVER_EXITED.to_owned()));
                return;
            }
            Ending::Dismissed => PromptEnd::Dismissed,
            Ending::TimedOut => PromptEnd::Timeout,
            Ending::CannotShow => PromptEnd::CannotShow,
            Ending::Withdrawn => PromptEnd::Withdrawn,
            Ending::Gone | Ending::Displaced | Ending::Answered(_) | Ending::Entered => {
                PromptEnd::ClientGone
            }
        };
        self.reply_to_agent(ticket, Ok(AgentReply::Prompted { end }));
    }

    /// Ends question `id` of `actor`, the agent on `client`, as
    /// [`PromptEnd::Withdrawn`], whether it shows, waits or is still to be
    /// allowed by the person. With no such question the id is remembered, so
    /// that one that arrives later never shows: the last [`MAX_WITHDRAWN`]
    /// are. The id must be one a question can have.
    pub(crate) fn withdraw_question(&mut self, client: ClientId, actor: &Actor, id: String) {
        let agent = actor.agent();
        let held = self
            .pending
            .take_first(|q: &PendingQuestion| q.is(agent, &id));
        let withdrawn = match held {
            Some((ticket, question)) => {
                question.take_down(self, &Ending::Withdrawn);
                Some(ticket)
            }
            None => self.withdraw_confirmation(agent, &id),
        };
        if let Some(ticket) = withdrawn {
            let end = PromptEnd::Withdrawn;
            self.reply_to_agent(ticket, Ok(AgentReply::Prompted { end }));
        } else if let Some(seat) = self
            .clients
            .get_mut(&client)
            .and_then(|entry| entry.agent.as_mut())
        {
            seat.withdrawn.retain(|known| *known != id);
            if seat.withdrawn.len() >= MAX_WITHDRAWN {
                seat.withdrawn.pop_front();
            }
            seat.withdrawn.push_back(id);
        }
    }

    /// Judges every question again under the policy now in force, as
    /// [`State::take_denied`] does, and ends each it no longer plainly allows
    /// with the denial.
    pub(in crate::state) fn rejudge_questions(&mut self) {
        let denied =
            self.take_denied(|q: &PendingQuestion| (q.actor, Command::PromptUser(q.asks.clone())));
        for (ticket, question, denial) in denied {
            question.take_down(self, &denial);
            self.reply_to_agent(ticket, Err(denial));
        }
    }

    /// Whether `actor` has [`MAX_QUESTIONS`] unfinished questions, shown and
    /// waiting.
    fn has_most_questions(&mut self, actor: &Actor) -> bool {
        let held = self.pending.each_mut::<PendingQuestion>();
        held.filter(|held| held.actor == *actor).count() >= MAX_QUESTIONS
    }

    /// Whether `actor` withdrew question `id` before it came, which is then
    /// forgotten.
    fn was_withdrawn(&mut self, actor: &Actor, id: &str) -> bool {
        let agent = actor.agent();
        let mut seats = self
            .clients
            .values_mut()
            .filter_map(|entry| entry.agent.as_mut());
        let Some(seat) = seats.find(|seat| Some(seat.id) == agent) else {
            return false;
        };
        let known = seat.withdrawn.len();
        seat.withdrawn.retain(|withdrawn| withdrawn != id);
        seat.withdrawn.len() < known
    }

    /// Ends the oldest question waiting its turn as `end`, logged as `how`.
    fn end_waiting_question(&mut self, end: PromptEnd, how: &str) {
        let waiting = self
            .pending
            .take_first(|q: &PendingQuestion| q.asked.is_none());
        if let Some((ticket, question)) = waiting {
            question.log_ended(&how);
            self.reply_to_agent(ticket, Ok(AgentReply::Prompted { end }));
        }
    }

    /// Shows the oldest question waiting its turn on `client`.
    fn put_question_up(&mut self, client: ClientId) {
        let waiting = self
            .pending
            .find_mut(|q: &PendingQuestion| q.asked.is_none());
        let Some(waiting) = waiting else {
            return;
        };
        let Ok(question) = Question::new(&waiting.asks) else {
            self.end_waiting_question(PromptEnd::CannotShow, "too long");
            return;
        };
        waiting.asked = Some(client);
        let (number, lasts, actor) = (waiting.number, waiting.lasts, waiting.actor);
        let asker = self.asker(&actor);
        tracing::info!(
            agent = actor.agent().map(tracing::field::display),
            %client,
            "question put up"
        );
        self.open_float(client, Float::question(asker, question, number, lasts));
    }

    /// Who `actor` is to the person it asks: its id, the name it chose and
    /// the place its pane has now.
    fn asker(&self, actor: &Actor) -> Asker {
        match *actor {
            Actor::Agent { id, origin_pane } => {
                let place = origin_pane.and_then(|pane| self.place_text(pane));
                let name = self.agent_label(id).unwrap_or_default();
                Asker::new(&id.to_string(), name, place.as_deref())
            }
            Actor::Human { client } => Asker::new(&client.to_string(), "", None),
        }
    }

    /// Where `pane` is, `session:window.pane`, while it exists.
    fn place_text(&self, pane: PaneId) -> Option<String> {
        let loc = self.locate(pane)?;
        let session = self.sessions.get(&loc.session)?;
        let window = session.windows.get(&loc.window)?;
        let panes = window.numbered_panes(self.config.windows.pane_base_index);
        let (number, _) = panes.into_iter().find(|&(_, id)| id == pane)?;
        Some(format!("{}:{}.{number}", session.name, window.index))
    }
}
