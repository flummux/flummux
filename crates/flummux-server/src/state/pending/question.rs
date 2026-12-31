//! Questions an agent asks a person. A question outlives the call that asked
//! it: it is held in [`Questions`] until it ends, and a call that waits for it
//! is one late reply, a [`QuestionCall`]. One question shows at a time on a
//! client, in a floating box on the attached client used most recently, and
//! the others wait, in the order they came or were allowed, also for the gap
//! after one that was not answered
//! ([`QUESTION_GAP`](crate::floating::QUESTION_GAP)). None shows on a client
//! that has the agent's pane on show, judged when it is asked and again when
//! its turn comes: it ends, and the agent is told to ask in that pane. So does
//! a box that is up once its client has that pane on show, unless
//! `close-question-in-view` is off; it stays while the client goes anywhere
//! else.
//!
//! However a question ends, one call is answered with how: the one that waits
//! for it, or else the next, for which the result is kept. Only a cancel, a
//! refusal, a policy that no longer allows it and a stopping server make an
//! error of it. A question or a result that no call waits for lasts
//! [`ORPHAN_LIMIT`]. What the person answered is never logged.

mod store;

use std::fmt;
use std::time::{Duration, Instant};

use flummux_protocol::{AgentReply, PromptEnd};

use super::{Awaiting, End, Ticket};
use crate::command::{
    Actor, Ask, Command, QuestionError, QuestionText, check_question_id, question_wait,
};
use crate::floating::{Asker, Ending, Float, Opener, Question};
use crate::model::{AgentId, ClientId, PaneId};
use crate::state::State;
use crate::state::agent_history::AgentEvent;
use crate::state::authorize::Confirmed;
use crate::state::reload::SERVER_EXITED;

pub(crate) use store::{Asking, Questions};
use store::{OpenQuestion, QuestionResult, Stage};

/// The most unfinished questions an agent may have, shown and waiting.
const MAX_QUESTIONS: usize = 4;
/// The most ids an agent withdrew before their question came that are
/// remembered for its connection.
const MAX_WITHDRAWN: usize = 32;
/// How long a question, or its result, lasts while no call waits for it. An
/// agent that wants the answer calls again at once, so one that has not by
/// then has stopped, and its box would only hold the person's keys. It is long
/// enough for an agent that has to think between two calls.
pub(crate) const ORPHAN_LIMIT: Duration = Duration::from_secs(30);

/// What a call that is to wait for a question gets: the reply it is owed
/// later, or, as the error, the one it is owed now.
pub(crate) type Waited = Result<Box<dyn Awaiting>, Result<AgentReply, String>>;

/// The reply to a call whose question ended with `result`.
fn reply_of(result: QuestionResult) -> Result<AgentReply, String> {
    result.map(|end| AgentReply::Prompted { end })
}

/// A reply owed once a question ends or the call has waited long enough.
#[derive(Debug)]
struct QuestionCall {
    /// The number of the question it waits for.
    number: u64,
    /// When it is answered [`PromptEnd::Pending`], if it does not wait until
    /// the question ends.
    until: Option<Instant>,
    /// Whether it is the call that asked, whose cancel ends the question. The
    /// cancel of a later one ends only that call: hosts cancel calls for
    /// reasons of their own, and the person may be typing.
    asked: bool,
}

impl Awaiting for QuestionCall {
    fn deadline(&self) -> Option<Instant> {
        self.until
    }

    fn end(self: Box<Self>, state: &mut State, ticket: Ticket, why: End) {
        let result = match why {
            End::Gone => return,
            End::Due => {
                state.leave_question(self.number);
                Ok(PromptEnd::Pending)
            }
            End::Cancelled if !self.asked => {
                state.leave_question(self.number);
                Err(why.to_string())
            }
            End::Cancelled | End::Stopping | End::PaneClosed(_) => {
                if let Some(question) = state.questions.take(|q| q.number == self.number) {
                    question.take_down(state, &why);
                }
                Err(why.to_string())
            }
        };
        state.reply_to_agent(ticket, reply_of(result));
    }
}

/// How a question that ended as `end`, and not by its box, did so, in words.
fn over_text(end: &PromptEnd) -> &'static str {
    match end {
        PromptEnd::Withdrawn => "withdrawn",
        PromptEnd::PaneVisible => "its pane is visible",
        PromptEnd::CannotShow => "too long",
        PromptEnd::TooMany => "too many questions",
        PromptEnd::NoClient => "no client attached",
        _ => "ended",
    }
}

impl OpenQuestion {
    /// Takes down its box, or the prompt that asks the person to allow it, if
    /// one is up, and logs and notes that it ended as `how`.
    fn take_down(&self, state: &mut State, how: &dyn fmt::Display) {
        match self.stage {
            Stage::Confirming => state.withdraw_confirmation(self.number),
            Stage::Waiting => {}
            Stage::Shown(client) => state.withdraw_float(client, |float| {
                float.opener == Opener::Question(self.number)
            }),
        }
        state.end_question(self, how);
    }
}

impl State {
    /// Logs that `question` ended as `how`, which must not hold the answer,
    /// and notes it in the history. One the person is still to allow has the
    /// entry of its confirmation there, and gets no other.
    fn end_question(&mut self, question: &OpenQuestion, how: &dyn fmt::Display) {
        let agent = question.asking.actor.agent();
        tracing::info!(
            agent = agent.map(tracing::field::display),
            id = %question.asking.id,
            client = question.shown_on().map(tracing::field::display),
            how = %how,
            "question ended"
        );
        if question.stage != Stage::Confirming {
            let how = how.to_string();
            self.note_agent(agent, AgentEvent::QuestionEnded { how });
        }
    }

    /// Notes in the history that a question of `actor`'s was over as `end`
    /// before it could wait.
    fn note_over(&mut self, actor: &Actor, end: &PromptEnd) {
        let how = over_text(end).to_owned();
        self.note_agent(actor.agent(), AgentEvent::QuestionEnded { how });
    }

    /// Whether `actor` has a question `id` that has not ended, one the person
    /// is still asked to allow included, or whose result is kept.
    pub(crate) fn has_question(&self, actor: &Actor, id: &str) -> bool {
        let agent = actor.agent();
        self.questions.each().any(|q| q.is(agent, id)) || self.questions.kept(agent, id).is_some()
    }

    /// The agent of each question that has not ended, one the person is still
    /// asked to allow included.
    pub(in crate::state) fn questioning_agents(&self) -> impl Iterator<Item = Actor> {
        self.questions.each().map(|question| question.asking.actor)
    }

    /// What the first question of `agent` asks that has not ended.
    pub(in crate::state) fn asked_text(&self, agent: AgentId) -> Option<&str> {
        let mut questions = self.questions.each();
        questions
            .find(|question| question.asking.actor.agent() == Some(agent))
            .map(|question| question.asking.asks.text.as_str())
    }

    /// How `actor`'s question `id`, which asks `asks`, is over before it can
    /// wait, if it is: it was withdrawn beforehand, which is then forgotten,
    /// the client it would go to [shows `actor`'s pane](State::sees_asker), a
    /// part of it is over its limit, or the agent has [`MAX_QUESTIONS`]
    /// already, those the person is still to allow not counted.
    fn question_over_already(
        &mut self,
        actor: &Actor,
        id: &str,
        asks: &QuestionText,
    ) -> Option<PromptEnd> {
        if self.was_withdrawn(actor, id) {
            return Some(PromptEnd::Withdrawn);
        }
        if self
            .most_recent_client()
            .is_some_and(|client| self.sees_asker(client, actor))
        {
            return Some(PromptEnd::PaneVisible);
        }
        if Question::new(asks).is_err() {
            return Some(PromptEnd::CannotShow);
        }
        let allowed = |q: &&OpenQuestion| q.asking.actor == *actor && q.stage != Stage::Confirming;
        let too_many = self.questions.each().filter(allowed).count() >= MAX_QUESTIONS;
        too_many.then_some(PromptEnd::TooMany)
    }

    /// Whether `client` [has on show](State::has_on_show) the pane `actor`
    /// was started in, where that is now. Not for an agent started outside
    /// any pane, nor once its pane has closed.
    fn sees_asker(&self, client: ClientId, actor: &Actor) -> bool {
        actor
            .origin_pane()
            .is_some_and(|pane| self.has_on_show(client, pane))
    }

    /// How the question `asking`, which is allowed, is over before it can
    /// wait, if it is: as [`State::question_over_already`] says, or because no
    /// client is attached.
    fn cannot_wait(&mut self, asking: &Asking) -> Option<PromptEnd> {
        self.question_over_already(&asking.actor, &asking.id, &asking.asks)
            .or_else(|| {
                self.most_recent_client()
                    .is_none()
                    .then_some(PromptEnd::NoClient)
            })
    }

    /// Asks `asking`, which the policy allowed, for a call that waits until
    /// `until`. [`State::ask_next_question`] shows it.
    pub(crate) fn ask_question(&mut self, asking: Asking, until: Option<Instant>) -> Waited {
        if let Some(end) = self.cannot_wait(&asking) {
            self.note_over(&asking.actor, &end);
            return Err(reply_of(Ok(end)));
        }
        let number = self.questions.open(asking, Stage::Waiting);
        self.call_waits(number, until, true)
    }

    /// Has the person asked whether `asking` may be asked, as the policy says
    /// in `ask`, for a call that waits until `until`. They are not if the
    /// question is [over already](State::question_over_already).
    pub(crate) fn confirm_question(
        &mut self,
        asking: Asking,
        ask: Ask,
        until: Option<Instant>,
    ) -> Waited {
        let actor = asking.actor;
        if let Some(end) = self.question_over_already(&actor, &asking.id, &asking.asks) {
            self.note_over(&actor, &end);
            return Err(reply_of(Ok(end)));
        }
        let Some(client) = self.client_of(&actor) else {
            return Err(Err(End::Gone.to_string()));
        };
        let number = self.questions.open(asking, Stage::Confirming);
        let ticket = self.pending.server_ticket(client);
        let Ask { command, kinds } = ask;
        let then = Box::new(move |state: &mut State, answer| state.question_judged(number, answer));
        self.confirm_later(ticket, actor, vec![command], kinds, Some(number), then);
        self.call_waits(number, until, true)
    }

    /// Lets question `number` wait its turn, after those already waiting, if
    /// the person allowed it, and ends it if they did not or it cannot wait.
    fn question_judged(&mut self, number: u64, answer: Result<Confirmed, String>) {
        let allowed = answer.and_then(|confirmed| {
            let ran = self.dispatch_confirmed(confirmed);
            ran.map_err(|err| err.to_string())
        });
        let Some(mut question) = self.questions.take(|q| q.number == number) else {
            return;
        };
        let over = match allowed {
            Ok(_) => self
                .cannot_wait(&question.asking)
                .inspect(|end| self.note_over(&question.asking.actor, end))
                .map(Ok),
            Err(why) => Some(Err(why)),
        };
        if let Some(result) = over {
            self.settle_question(question, result);
        } else {
            question.stage = Stage::Waiting;
            self.questions.hold(question);
        }
    }

    /// Has a call of `actor`'s wait `wait_ms` milliseconds for its question
    /// `id`.
    ///
    /// # Errors
    ///
    /// [`QuestionError`] when the request breaks a rule, the agent has no such
    /// question or another call waits for it.
    pub(crate) fn await_question(
        &mut self,
        actor: &Actor,
        id: String,
        wait_ms: u64,
    ) -> Result<Waited, QuestionError> {
        check_question_id(&id)?;
        let until = self.now() + question_wait(wait_ms)?;
        let agent = actor.agent();
        let number = match self.questions.each().find(|q| q.is(agent, &id)) {
            Some(open) if open.unawaited.is_none() => return Err(QuestionError::Awaited(id)),
            Some(open) => open.number,
            None => match self.questions.kept(agent, &id) {
                Some(number) => number,
                None => return Err(QuestionError::Unknown(id)),
            },
        };
        Ok(self.call_waits(number, Some(until), false))
    }

    /// What a call gets that is to wait until `until` for question `number`,
    /// which it `asked` or not: the kept result, if it has ended.
    fn call_waits(&mut self, number: u64, until: Option<Instant>, asked: bool) -> Waited {
        if let Some(result) = self.questions.take_kept(number) {
            return Err(reply_of(result));
        }
        if let Some(question) = self.questions.find_mut(|q| q.number == number) {
            question.unawaited = None;
        }
        Ok(Box::new(QuestionCall {
            number,
            until,
            asked,
        }))
    }

    /// Starts the time question `number` lasts with no call waiting for it.
    fn leave_question(&mut self, number: u64) {
        let until = self.now() + ORPHAN_LIMIT;
        if let Some(question) = self.questions.find_mut(|q| q.number == number) {
            question.unawaited = Some(until);
        }
    }

    /// Takes down every question, and drops every kept result, for which no
    /// call has waited for [`ORPHAN_LIMIT`].
    pub(super) fn expire_unawaited(&mut self) {
        let now = self.now();
        self.questions.drop_expired(now);
        let is_due = |q: &OpenQuestion| q.unawaited.is_some_and(|until| until <= now);
        while let Some(question) = self.questions.take(is_due) {
            question.take_down(self, &"no call waited for it");
        }
    }

    /// Takes down every question of `agent`, whose connection has gone, and
    /// drops its results.
    pub(in crate::state) fn drop_questions(&mut self, agent: AgentId) {
        let is_its = |q: &OpenQuestion| q.asking.actor.agent() == Some(agent);
        while let Some(question) = self.questions.take(is_its) {
            question.take_down(self, &End::Gone);
        }
        self.questions.drop_kept_of(agent);
    }

    /// Answers the call that waits for `question`, which has ended and been
    /// taken from [`Questions`], with `result`, or keeps that for the next.
    fn settle_question(&mut self, question: OpenQuestion, result: QuestionResult) {
        let number = question.number;
        let call = |call: &QuestionCall| call.number == number;
        match self.pending.take_first(call) {
            Some((ticket, _)) => self.reply_to_agent(ticket, reply_of(result)),
            None => self.questions.keep(question, result),
        }
    }

    /// Ends every question whose box is on a client that now [shows its
    /// agent's pane](State::sees_asker), where the agent is to ask instead. It
    /// does nothing while the server is stopping or with
    /// `close-question-in-view` off.
    fn end_questions_in_view(&mut self) {
        if self.stopping || !self.config.prompt.close_question_in_view {
            return;
        }
        let in_view = |q: &&OpenQuestion| {
            q.shown_on()
                .is_some_and(|client| self.sees_asker(client, &q.asking.actor))
        };
        let seen = self.questions.each().filter(in_view);
        let numbers: Vec<u64> = seen.map(|q| q.number).collect();
        for number in numbers {
            if let Some(question) = self.questions.take(|q| q.number == number) {
                let end = PromptEnd::PaneVisible;
                question.take_down(self, &over_text(&end));
                self.settle_question(question, Ok(end));
            }
        }
    }

    /// Ends the questions that show [in view](State::end_questions_in_view) of
    /// their agent's pane, then shows the oldest question waiting its turn on
    /// the attached client used most recently, unless that client shows one or
    /// still has the gap that
    /// [`Boxes::questions_from`](crate::floating::Boxes::questions_from) ends.
    /// With no client attached, every waiting question ends; one that ends as
    /// its turn comes, because its agent's pane is visible or it cannot show,
    /// is followed by the next. It does nothing while the server is stopping.
    pub(crate) fn ask_next_question(&mut self) {
        self.end_questions_in_view();
        while self.has_waiting_question() {
            let Some(client) = self.most_recent_client() else {
                self.end_waiting_question(PromptEnd::NoClient);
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
        !self.stopping && self.questions.each().any(|q| q.stage == Stage::Waiting)
    }

    /// Whether `client`'s screen holds a question.
    fn shows_question(&self, client: ClientId) -> bool {
        self.questions
            .each()
            .any(|q| q.stage == Stage::Shown(client))
    }

    /// When `client` may be shown a question again, if one on its screen ever
    /// ended without an answer.
    fn questions_from(&self, client: ClientId) -> Option<Instant> {
        self.clients.get(&client)?.boxes.questions_from()
    }

    /// Settles question `number`, whose box on a client ended as `ending`.
    /// Nothing for one that has already ended.
    pub(in crate::state) fn question_ended(&mut self, number: u64, ending: Ending) {
        let Some(question) = self.questions.take(|q| q.number == number) else {
            return;
        };
        self.end_question(&question, &ending);
        let result = match ending {
            Ending::Chosen(answer) => Ok(PromptEnd::Answered {
                chosen: answer.chosen,
                text: answer.text,
            }),
            _ if self.stopping => Err(SERVER_EXITED.to_owned()),
            Ending::Dismissed => Ok(PromptEnd::Dismissed),
            Ending::TimedOut => Ok(PromptEnd::Timeout),
            Ending::CannotShow => Ok(PromptEnd::CannotShow),
            Ending::Withdrawn => Ok(PromptEnd::Withdrawn),
            Ending::Gone | Ending::Displaced | Ending::Answered(_) | Ending::Entered => {
                Ok(PromptEnd::ClientGone)
            }
        };
        self.settle_question(question, result);
    }

    /// Ends question `id` of `actor`, the agent on `client`, as
    /// [`PromptEnd::Withdrawn`], whether it shows, waits or is still to be
    /// allowed by the person, and tells the call that waits for it, if one
    /// does. A result kept of it is dropped. With neither, the id is
    /// remembered, so that a question that arrives later never shows: the last
    /// [`MAX_WITHDRAWN`] are. The id must be one a question can have.
    pub(crate) fn withdraw_question(&mut self, client: ClientId, actor: &Actor, id: String) {
        let agent = actor.agent();
        if let Some(question) = self.questions.take(|q| q.is(agent, &id)) {
            question.take_down(self, &Ending::Withdrawn);
            if question.unawaited.is_none() {
                self.settle_question(question, Ok(PromptEnd::Withdrawn));
            }
        } else if let Some(number) = self.questions.kept(agent, &id) {
            self.questions.take_kept(number);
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

    /// Judges every question that was allowed again under the policy now in
    /// force, as [`State::denials`] does, and ends each it no longer plainly
    /// allows with the denial.
    pub(in crate::state) fn rejudge_questions(&mut self) {
        let allowed = |q: &&OpenQuestion| q.stage != Stage::Confirming;
        let (numbers, asked): (Vec<_>, Vec<_>) = self
            .questions
            .each()
            .filter(allowed)
            .map(|q| {
                let runs = Command::PromptUser(q.asking.asks.clone());
                (q.number, (q.asking.actor, runs))
            })
            .unzip();
        for (number, denial) in numbers.into_iter().zip(self.denials(asked)) {
            let Some(denial) = denial else { continue };
            if let Some(question) = self.questions.take(|q| q.number == number) {
                question.take_down(self, &denial);
                self.settle_question(question, Err(denial));
            }
        }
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

    /// Ends the oldest question waiting its turn as `end`.
    fn end_waiting_question(&mut self, end: PromptEnd) {
        if let Some(question) = self.questions.take(|q| q.stage == Stage::Waiting) {
            self.end_question(&question, &over_text(&end));
            self.settle_question(question, Ok(end));
        }
    }

    /// Shows the oldest question waiting its turn on `client`, or ends it if
    /// `client` [shows its agent's pane](State::sees_asker) or it cannot show.
    fn put_question_up(&mut self, client: ClientId) {
        let is_waiting = |q: &&OpenQuestion| q.stage == Stage::Waiting;
        let Some(waiting) = self.questions.each().find(is_waiting) else {
            return;
        };
        let (number, lasts, actor) = (waiting.number, waiting.asking.lasts, waiting.asking.actor);
        let question = Question::new(&waiting.asking.asks);
        if self.sees_asker(client, &actor) {
            self.end_waiting_question(PromptEnd::PaneVisible);
            return;
        }
        let Ok(question) = question else {
            self.end_waiting_question(PromptEnd::CannotShow);
            return;
        };
        if let Some(waiting) = self.questions.find_mut(|q| q.number == number) {
            waiting.stage = Stage::Shown(client);
        }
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
