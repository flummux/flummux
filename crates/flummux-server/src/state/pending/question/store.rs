//! The questions agents asked, apart from the calls that wait for them: those
//! that have not ended, and the results no call has taken yet.

use std::time::{Duration, Instant};

use flummux_protocol::PromptEnd;

use crate::command::{Actor, QuestionText};
use crate::model::{AgentId, ClientId};

/// The most results kept for an agent, so that one that never asks for them
/// cannot fill the server's memory.
const MAX_KEPT: usize = 4;

/// How a question ended, or the error that ended it.
pub(super) type QuestionResult = Result<PromptEnd, String>;

/// What an agent asks and how.
#[derive(Debug)]
pub(crate) struct Asking {
    /// The agent that asks.
    pub(crate) actor: Actor,
    /// What the agent calls it.
    pub(crate) id: String,
    /// What it asks.
    pub(crate) asks: QuestionText,
    /// How long it stays once it shows, if it has a time limit.
    pub(crate) lasts: Option<Duration>,
}

/// How far a question that has not ended has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    /// The person is still to allow it.
    Confirming,
    /// It waits its turn.
    Waiting,
    /// Its box is on this client.
    Shown(ClientId),
}

/// A question that has not ended.
#[derive(Debug)]
pub(super) struct OpenQuestion {
    /// What is asked.
    pub(super) asking: Asking,
    /// Its number, which its box and its call carry.
    pub(super) number: u64,
    /// How far it has come.
    pub(super) stage: Stage,
    /// When it is taken down for want of a call; `None` while one waits for
    /// it, or the request that is about to is being handled.
    pub(super) unawaited: Option<Instant>,
}

impl OpenQuestion {
    /// Whether it is `agent`'s question `id`.
    pub(super) fn is(&self, agent: Option<AgentId>, id: &str) -> bool {
        self.asking.actor.agent() == agent && self.asking.id == id
    }

    /// The client that shows it, if one does.
    pub(super) fn shown_on(&self) -> Option<ClientId> {
        match self.stage {
            Stage::Shown(client) => Some(client),
            Stage::Confirming | Stage::Waiting => None,
        }
    }
}

/// The result of a question that ended while no call waited for it. It may
/// hold what the person answered: it is never logged.
struct KeptResult {
    /// The agent that asked.
    agent: Option<AgentId>,
    /// What the agent calls the question.
    id: String,
    /// The question's number.
    number: u64,
    /// The result.
    result: QuestionResult,
    /// The question's [`OpenQuestion::unawaited`]: when this is dropped.
    unawaited: Option<Instant>,
}

/// The questions of every agent.
#[derive(Default)]
pub(crate) struct Questions {
    /// Those that have not ended. Those that wait their turn are in the order
    /// in which they show.
    open: Vec<OpenQuestion>,
    /// The results no call has taken, in the order the questions ended.
    kept: Vec<KeptResult>,
    /// The number the next question is given.
    next: u64,
}

impl Questions {
    /// Holds the question `asking` at `stage` for a call that is about to
    /// wait for it, and gives its number.
    pub(super) fn open(&mut self, asking: Asking, stage: Stage) -> u64 {
        let number = self.next;
        self.next += 1;
        self.open.push(OpenQuestion {
            asking,
            number,
            stage,
            unawaited: None,
        });
        number
    }

    /// Holds `question`, taken before, as the last of those open.
    pub(super) fn hold(&mut self, question: OpenQuestion) {
        self.open.push(question);
    }

    /// The open questions, in order.
    pub(super) fn each(&self) -> impl Iterator<Item = &OpenQuestion> {
        self.open.iter()
    }

    /// The first open question `wanted` picks, left in place.
    pub(super) fn find_mut(
        &mut self,
        wanted: impl Fn(&OpenQuestion) -> bool,
    ) -> Option<&mut OpenQuestion> {
        self.open.iter_mut().find(|question| wanted(question))
    }

    /// Takes the first open question `wanted` picks.
    pub(super) fn take(&mut self, wanted: impl Fn(&OpenQuestion) -> bool) -> Option<OpenQuestion> {
        let at = self.open.iter().position(wanted)?;
        Some(self.open.remove(at))
    }

    /// Keeps `result`, how `question` ended, for the next call that waits for
    /// it, for what is left of the question's time without one. An agent that
    /// has [`MAX_KEPT`] already loses the oldest. A result that the request
    /// being handled is about to take is not one of them.
    pub(super) fn keep(&mut self, question: OpenQuestion, result: QuestionResult) {
        let OpenQuestion {
            asking,
            number,
            unawaited,
            ..
        } = question;
        let agent = asking.actor.agent();
        let is_mine = |kept: &KeptResult| kept.agent == agent && kept.unawaited.is_some();
        if unawaited.is_some()
            && self.kept.iter().filter(|kept| is_mine(kept)).count() >= MAX_KEPT
            && let Some(oldest) = self.kept.iter().position(is_mine)
        {
            self.kept.remove(oldest);
        }
        self.kept.push(KeptResult {
            agent,
            id: asking.id,
            number,
            result,
            unawaited,
        });
    }

    /// The number of `agent`'s question `id` whose result is kept, if one is.
    pub(super) fn kept(&self, agent: Option<AgentId>, id: &str) -> Option<u64> {
        let mut kept = self.kept.iter();
        let found = kept.find(|kept| kept.agent == agent && kept.id == id)?;
        Some(found.number)
    }

    /// Takes the result kept of question `number`, if one is.
    pub(super) fn take_kept(&mut self, number: u64) -> Option<QuestionResult> {
        let at = self.kept.iter().position(|kept| kept.number == number)?;
        Some(self.kept.remove(at).result)
    }

    /// Drops every kept result whose time is up at `now`.
    pub(super) fn drop_expired(&mut self, now: Instant) {
        self.kept
            .retain(|kept| kept.unawaited.is_none_or(|until| until > now));
    }

    /// Drops every kept result of `agent`.
    pub(super) fn drop_kept_of(&mut self, agent: AgentId) {
        self.kept.retain(|kept| kept.agent != Some(agent));
    }

    /// How many of `agent`'s open questions no call waits for.
    pub(crate) fn unawaited(&self, agent: Option<AgentId>) -> usize {
        let open = self.open.iter();
        open.filter(|q| q.asking.actor.agent() == agent && q.unawaited.is_some())
            .count()
    }

    /// When the first question or result is dropped for want of a call.
    pub(in crate::state) fn next_deadline(&self) -> Option<Instant> {
        let open = self.open.iter().filter_map(|question| question.unawaited);
        let kept = self.kept.iter().filter_map(|kept| kept.unawaited);
        open.chain(kept).min()
    }

    /// How many questions have not ended.
    #[cfg(test)]
    pub(crate) fn open_count(&self) -> usize {
        self.open.len()
    }

    /// Whether nothing is asked and no result kept.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.open.is_empty() && self.kept.is_empty()
    }
}
