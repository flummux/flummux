//! Telling the person outside flummux that an agent waits or has finished.

use flummux_config::{NotificationTerminal, NotificationWhen};
use flummux_protocol::{NotificationSequence, ServerMessage};

use super::{Effect, State};
use crate::command::Actor;
use crate::floating::safe;
use crate::job::JobStart;
use crate::model::{AgentId, ClientId, PaneId};
use crate::same_variant::same_variant;

/// The most characters of a notification's text.
const MAX_TEXT: usize = 256;

/// What the person is notified of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum News {
    /// An agent waits for them: it asks something, or said that it cannot go
    /// on.
    Waits,
    /// An agent has nothing to do any more.
    Finished,
}

impl News {
    /// The notification's title, which holds nothing of an agent's.
    fn title(self) -> &'static str {
        match self {
            News::Waits => "An agent waits for you",
            News::Finished => "An agent has finished",
        }
    }
}

impl State {
    /// Whether clients' terminals are to report their focus: for the panes
    /// that ask, while `focus-events` is on, or to hold notifications back,
    /// while there is a way to send one and focus decides whether it is sent.
    /// The latter waits for the first agent to connect, since asking has
    /// every byte typed decoded, which someone without agents need not pay
    /// for.
    pub(super) fn host_reports_focus(&self) -> bool {
        let options = &self.config.notifications;
        let any_way = options.bell
            || options.terminal != NotificationTerminal::Off
            || !options.command.is_empty();
        self.config.keys.focus_events()
            || (self.next_agent > 0 && any_way && options.when == NotificationWhen::Unfocused)
    }

    /// The agent to name in news of `pane`: of the agents started there the
    /// one connected longest, of those in `asking` if any is.
    pub(super) fn spokesman(&self, pane: PaneId, asking: &[Actor]) -> Option<AgentId> {
        let asks = asking
            .iter()
            .filter(|actor| actor.origin_pane() == Some(pane))
            .filter_map(Actor::agent)
            .min();
        asks.or_else(|| {
            self.seats()
                .filter(|seat| seat.origin_pane == Some(pane))
                .map(|seat| seat.id)
                .min()
        })
    }

    /// Notes for every agent whether it is in `asking`, and gives those that
    /// were not at the last call and that have no pane to show it, in order.
    /// An agent whose pane closes while it asks is not among them.
    pub(super) fn newly_asking_outside(&mut self, asking: &[Actor]) -> Vec<AgentId> {
        let mut began = Vec::new();
        for seat in self.clients.values_mut().filter_map(|c| c.agent.as_mut()) {
            let asks = asking.iter().any(|actor| actor.agent() == Some(seat.id));
            if !std::mem::replace(&mut seat.asks, asks) && asks {
                began.push((seat.id, seat.origin_pane));
            }
        }
        began.retain(|&(_, origin)| origin.is_none_or(|pane| self.pane(pane).is_none()));
        began.sort_unstable();
        began.into_iter().map(|(agent, _)| agent).collect()
    }

    /// Tells the person `news` of `agent` in each way the options turn on:
    /// through the terminal of every attached client, and once by the command.
    /// With `when = "unfocused"` nobody is told while one of those terminals
    /// is known to have focus, nor later.
    pub(super) fn notify(&mut self, agent: AgentId, news: News) {
        let options = self.config.notifications.clone();
        let attached = || self.clients.iter().filter(|(_, c)| c.attached.is_some());
        if options.when == NotificationWhen::Unfocused
            && attached().any(|(_, client)| client.host_focused == Some(true))
        {
            return;
        }
        let clients: Vec<ClientId> = attached().map(|(&id, _)| id).collect();
        let title = news.title().to_owned();
        let text = self.news_text(agent, news);
        for client in clients {
            if let Some(sequence) = sequence_of(options.terminal) {
                let notification = ServerMessage::Notification {
                    sequence,
                    title: title.clone(),
                    text: text.clone(),
                };
                self.send_to(client, notification);
            }
            if options.bell {
                self.ring_client(client);
            }
        }
        let mut args = options.command.into_iter();
        if let Some(command) = args.next() {
            self.effects.push(Effect::Notify(JobStart {
                command,
                args: Some(args.chain([title, text]).collect()),
                dir: None,
                home: self.reload.home.clone(),
                env: self.pane_env.clone(),
            }));
        }
    }

    /// What a notification of `news` of `agent` says: the id flummux gave the
    /// agent, its label and the window of its pane, then what it asks, in one
    /// line without hidden characters.
    fn news_text(&mut self, agent: AgentId, news: News) -> String {
        let mut text = self.agent_text(agent);
        if let Some(window) = self.origin_text(agent) {
            text.push_str(" in ");
            text.push_str(&window);
        }
        if news == News::Waits {
            if let Some(kinds) = self.confirming_kinds(agent) {
                text.push_str(" asks to run ");
                text.push_str(&kinds);
            } else if let Some(question) = self.asked_text(agent) {
                text.push_str(" asks: ");
                text.push_str(question);
            }
        }
        safe(&text.replace(char::is_control, " "), MAX_TEXT, false)
    }

    /// The window `agent` was started in, `session:window`, while its pane
    /// exists.
    fn origin_text(&self, agent: AgentId) -> Option<String> {
        let origin = self.seats().find(|seat| seat.id == agent)?.origin_pane?;
        let at = self.locate(origin)?;
        let session = self.sessions.get(&at.session)?;
        let window = session.windows.get(&at.window)?;
        Some(format!("{}:{}", session.name, window.index))
    }
}

/// The sequence `terminal` names, if it names one.
fn sequence_of(terminal: NotificationTerminal) -> Option<NotificationSequence> {
    same_variant!(
        terminal,
        NotificationTerminal => NotificationSequence,
        [Osc9, Osc99, Osc777],
        none: Off
    )
}
