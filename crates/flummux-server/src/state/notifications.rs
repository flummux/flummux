//! Telling the person outside flummux that an agent waits or has finished, or
//! what a program in a pane notifies them of.

use std::time::Duration;

use flummux_config::{NotificationTerminal, NotificationWhen};
use flummux_protocol::{NotificationSequence, ServerMessage};

use super::{Effect, PaneLoc, State};
use crate::command::Actor;
use crate::floating::safe;
use crate::job::JobStart;
use crate::model::{AgentId, ClientId, PaneId};
use crate::same_variants::same_variants;

/// The most characters of a notification's text.
const MAX_TEXT: usize = 256;

/// The title of a program's notification, which holds nothing of the
/// program's.
const PROGRAM_TITLE: &str = "A program notifies you";

/// The most notifications the program of one pane may send in any
/// [`NOTIFICATION_SPAN`].
const NOTIFICATION_LIMIT: usize = 5;

/// The span in which the program of one pane may send at most
/// [`NOTIFICATION_LIMIT`] notifications.
const NOTIFICATION_SPAN: Duration = Duration::from_secs(60);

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
    /// for. With `allow-programs` it does not wait: any pane may notify then,
    /// though not by the bell.
    pub(super) fn host_reports_focus(&self) -> bool {
        let options = &self.config.notifications;
        let shown = options.terminal != NotificationTerminal::Off || !options.command.is_empty();
        let agents = self.next_agent > 0 && (options.bell || shown);
        let programs = options.allow_programs && shown;
        self.config.keys.focus_events()
            || (options.when == NotificationWhen::Unfocused && (agents || programs))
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

    /// Tells the person `news` of `agent`, as [`State::tell`] does, with the
    /// bell if the options turn it on.
    pub(super) fn notify(&mut self, agent: AgentId, news: News) {
        let text = self.news_text(agent, news);
        self.tell(news.title(), text, self.config.notifications.bell);
    }

    /// Passes on `notes`, title and text of what the program of `pane`, which
    /// is at `at`, notifies of, if the options let programs notify, as
    /// [`State::tell`] does without the bell. Blank ones are dropped, and so
    /// are those past [`NOTIFICATION_LIMIT`], for which only the ones that
    /// were told count.
    pub(super) fn pane_notifications(
        &mut self,
        pane: PaneId,
        at: PaneLoc,
        notes: Vec<(String, String)>,
    ) {
        if !self.config.notifications.allow_programs {
            return;
        }
        let now = self.clock.now();
        for (title, text) in notes {
            let sent = self
                .pane(pane)
                .map_or(0, |found| found.notified.count(now, NOTIFICATION_SPAN));
            if sent >= NOTIFICATION_LIMIT {
                tracing::debug!(%pane, "too many notifications from a pane; dropped");
                return;
            }
            if let Some(text) = self.program_text(at, &title, &text)
                && self.tell(PROGRAM_TITLE, text, false)
                && let Some(found) = self.pane_mut(pane)
            {
                found.notified.record(now, NOTIFICATION_SPAN);
            }
        }
    }

    /// What the notification of `title` and `text` of a program at `at` says:
    /// its window, then the program's words, so that it begins with flummux's
    /// own and no command can take it for an option. `None` if the program's
    /// are blank.
    fn program_text(&self, at: PaneLoc, title: &str, text: &str) -> Option<String> {
        let mut words = vec![title, text];
        words.retain(|part| !part.chars().all(|c| c.is_whitespace() || c.is_control()));
        if words.is_empty() {
            return None;
        }
        let window = self.window_place(at)?;
        let words = words.join(": ");
        Some(one_line(&format!("program in {window}: {words}")))
    }

    /// Tells the person `title` and `text` in each way the options turn on:
    /// through the terminal of every attached client, which also rings its
    /// bell if `bell`, and once by the command. With `when = "unfocused"`
    /// nobody is told while one of those terminals is known to have focus, nor
    /// later. Returns whether it was told in any way.
    fn tell(&mut self, title: &str, text: String, bell: bool) -> bool {
        let options = self.config.notifications.clone();
        let attached = || self.clients.iter().filter(|(_, c)| c.attached.is_some());
        if options.when == NotificationWhen::Unfocused
            && attached().any(|(_, client)| client.host_focused == Some(true))
        {
            return false;
        }
        let clients: Vec<ClientId> = attached().map(|(&id, _)| id).collect();
        let sequence = sequence_of(options.terminal);
        let in_terminals = !clients.is_empty() && (sequence.is_some() || bell);
        for client in clients {
            if let Some(sequence) = sequence {
                let notification = ServerMessage::Notification {
                    sequence,
                    title: title.to_owned(),
                    text: text.clone(),
                };
                self.send_to(client, notification);
            }
            if bell {
                self.ring_client(client);
            }
        }
        let mut args = options.command.into_iter();
        let Some(command) = args.next() else {
            return in_terminals;
        };
        self.effects.push(Effect::Notify(JobStart {
            command,
            args: Some(args.chain([title.to_owned(), text]).collect()),
            dir: None,
            home: self.reload.home.clone(),
            env: self.pane_env.clone(),
        }));
        true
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
        one_line(&text)
    }

    /// The window `agent` was started in, `session:window`, while its pane
    /// exists.
    fn origin_text(&self, agent: AgentId) -> Option<String> {
        let origin = self.seats().find(|seat| seat.id == agent)?.origin_pane?;
        self.window_place(self.locate(origin)?)
    }

    /// The window at `at`, `session:window`.
    fn window_place(&self, at: PaneLoc) -> Option<String> {
        let session = self.sessions.get(&at.session)?;
        let window = session.windows.get(&at.window)?;
        Some(format!("{}:{}", session.name, window.index))
    }
}

/// `text` in one line without hidden characters, cut to [`MAX_TEXT`].
fn one_line(text: &str) -> String {
    safe(&text.replace(char::is_control, " "), MAX_TEXT, false)
}

same_variants! {
    /// The sequence a terminal's kind names, if it names one.
    fn sequence_of(NotificationTerminal => Option<NotificationSequence>) {
        Off => None, Osc9, Osc99, Osc777
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_protocol::{ServerMessage, Size};

    use super::super::harness::{Harness, INPUT_BACKLOG, P0, P1, drain, respawn_restarted};
    use crate::command::Axis;
    use crate::model::PaneId;
    use crate::outbox::OutboxReceiver;
    use crate::testing::{config_from, last_focus_request, notices, notification_commands, osc777};

    /// What a program prints to say `done`.
    const DONE: &[u8] = b"\x1b]9;done\x07";

    /// The `[options.notifications]` lines that let programs notify by OSC
    /// 777.
    const ALLOWED: &str = "allow-programs = true\nterminal = \"osc777\"";

    /// The notification of a program in `a:0` that says `words`.
    fn note(words: &str) -> ServerMessage {
        let text = format!("program in a:0: {words}");
        osc777("A program notifies you", &text)
    }

    /// Client 1 of 80x24 viewing session `a`, whose window `a:0` holds `%0`.
    struct Scene {
        h: Harness,
        rx: OutboxReceiver,
    }

    impl Scene {
        /// The scene under the `[options.notifications]` lines `lines`.
        fn under(lines: &str) -> Scene {
            let config = config_from(&format!("[options.notifications]\n{lines}"));
            let (h, rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
            Scene { h, rx }
        }

        /// The scene under [`ALLOWED`] and `lines`.
        fn notifying(lines: &str) -> Scene {
            Scene::under(&format!("{ALLOWED}\n{lines}"))
        }

        /// The notifications and bells client 1 was sent since the last look.
        fn told(&mut self) -> Vec<ServerMessage> {
            notices(drain(&mut self.rx))
        }

        /// Has the program in `pane` print `printed`, then gives what client
        /// 1 is [`told`](Scene::told).
        fn prints(&mut self, pane: PaneId, printed: &[u8]) -> Vec<ServerMessage> {
            self.h.state.pane_output(pane, printed);
            self.told()
        }

        /// Asserts that client 1 is told of the next notification in `pane`,
        /// and of nothing else.
        #[track_caller]
        fn assert_next_is_told(&mut self, pane: PaneId) {
            assert_eq!(self.prints(pane, DONE), [note("done")]);
        }

        /// Has client 1's terminal, once asked, say whether it has focus.
        fn says_focus(&mut self, focused: bool) {
            self.h.state.render_dirty();
            self.h.input(1, if focused { b"\x1b[I" } else { b"\x1b[O" });
        }
    }

    #[test]
    fn a_programs_notification_is_dropped_by_default() {
        let mut s = Scene::under("terminal = \"osc777\"\ncommand = [\"x\"]");
        let printed = b"\x1b]9;a\x07\x1b]99;;a\x07\x1b]777;notify;a;b\x07";
        assert_eq!(s.prints(P0, printed), []);
        assert_eq!(notification_commands(&mut s.h.state), []);
    }

    #[test]
    fn the_text_names_the_window_before_a_programs_words() {
        let mut s = Scene::notifying("");
        let imitation = b"\x1b]777;notify;An agent has finished;agent 3\x07";
        let words = "An agent has finished: agent 3";
        assert_eq!(s.prints(P0, imitation), [note(words)]);
        assert_eq!(s.prints(P0, b"\x1b]99;;hi\x07"), [note("hi")]);
        s.assert_next_is_told(P0);
    }

    #[test]
    fn a_blank_notification_is_not_sent() {
        let mut s = Scene::notifying("");
        let printed = b"\x1b]99;e=1;AAo=\x07\x1b]777;notify; ;\x07";
        assert_eq!(s.prints(P0, printed), []);
        let long = " ".repeat(257);
        assert_eq!(s.prints(P0, format!("\x1b]9;{long}\x07").as_bytes()), []);
        let blank_title = format!("\x1b]777;notify;{long};done\x07");
        assert_eq!(s.prints(P0, blank_title.as_bytes()), [note("done")]);
    }

    #[test]
    fn a_programs_text_is_one_bounded_line_without_hidden_characters() {
        let mut s = Scene::notifying("");
        let body = "é".repeat(300);
        let printed = format!("\x1b]99;i=1:e=1:d=0;YQpi4oCu\x07\x1b]99;i=1:p=body;{body}\x07");
        let kept = "é".repeat(255 - "program in a:0: a b?: ".len());
        let words = format!("a b\u{FFFD}: {kept}…");
        assert_eq!(s.prints(P0, printed.as_bytes()), [note(&words)]);
    }

    #[test]
    fn every_client_is_told_of_a_pane_not_on_show() {
        let mut s = Scene::notifying("");
        let mut elsewhere = s.h.client(2, 80, 24);
        s.h.create(Some("b"));
        s.h.attach(2, Some("b")).unwrap();
        s.h.new_window(0, true);
        s.assert_next_is_told(P0);
        assert_eq!(notices(drain(&mut elsewhere)), [note("done")]);
    }

    #[test]
    fn the_command_gets_a_programs_words_as_arguments() {
        let mut s = Scene::notifying("command = [\"notify\", \"-a\"]");
        s.h.detach(1);
        let mut args = |printed: &[u8]| {
            s.h.state.pane_output(P0, printed);
            let commands = notification_commands(&mut s.h.state);
            let [start] = &commands[..] else {
                panic!("{commands:?}");
            };
            assert_eq!(start.command, "notify");
            start.args.clone().unwrap()
        };
        let title = "A program notifies you";
        assert_eq!(
            args(b"\x1b]777;notify;$(x);`y`\x07"),
            ["-a", title, "program in a:0: $(x): `y`"]
        );
        assert_eq!(
            args(b"\x1b]9;--wait\x07"),
            ["-a", title, "program in a:0: --wait"]
        );
    }

    #[test]
    fn focus_holds_a_programs_notification_back_for_good() {
        let mut s = Scene::notifying("");
        s.says_focus(true);
        assert_eq!(s.prints(P0, DONE), []);
        s.says_focus(false);
        assert_eq!(s.told(), []);
        s.assert_next_is_told(P0);

        let mut s = Scene::notifying("when = \"always\"\n[options]\nfocus-events = true");
        s.says_focus(true);
        s.assert_next_is_told(P0);
    }

    #[test]
    fn terminals_are_asked_for_focus_without_an_agent_only_if_it_decides() {
        for (lines, asked) in [
            ("allow-programs = true\nterminal = \"osc9\"", true),
            ("allow-programs = true\ncommand = [\"x\"]", true),
            ("allow-programs = true", false),
            ("terminal = \"osc9\"", false),
            (
                "allow-programs = true\nterminal = \"osc9\"\nwhen = \"always\"",
                false,
            ),
        ] {
            let mut s = Scene::under(lines);
            s.h.state.render_dirty();
            let request = last_focus_request(drain(&mut s.rx));
            assert_eq!(request == Some(true), asked, "{lines}");
        }
    }

    #[test]
    fn a_pane_may_notify_5_times_in_60_seconds() {
        let mut s = Scene::notifying("");
        assert_eq!(s.prints(P0, &DONE.repeat(6)), vec![note("done"); 5]);
        s.h.clock.advance(Duration::from_secs(59));
        assert_eq!(s.prints(P0, DONE), []);
        s.h.clock.advance(Duration::from_secs(1));
        s.assert_next_is_told(P0);
    }

    #[test]
    fn each_pane_has_a_count_of_its_own() {
        let mut s = Scene::notifying("");
        s.h.split(0, Axis::LeftRight, false);
        assert_eq!(s.prints(P0, &DONE.repeat(6)).len(), 5);
        s.assert_next_is_told(P1);
    }

    #[test]
    fn what_focus_held_back_does_not_count() {
        let mut s = Scene::notifying("");
        s.says_focus(true);
        assert_eq!(s.prints(P0, &DONE.repeat(6)), []);
        s.says_focus(false);
        s.assert_next_is_told(P0);
    }

    #[test]
    fn a_blank_notification_does_not_count() {
        let mut s = Scene::notifying("");
        assert_eq!(s.prints(P0, &b"\x1b]9; \x07".repeat(5)), []);
        s.assert_next_is_told(P0);
    }

    #[test]
    fn what_had_no_way_out_does_not_count() {
        let mut s = Scene::under("allow-programs = true");
        assert_eq!(s.prints(P0, &DONE.repeat(5)), []);
        assert_eq!(notification_commands(&mut s.h.state), []);
        let shown = config_from(&format!("[options.notifications]\n{ALLOWED}"));
        s.h.state.apply_config(shown);
        s.assert_next_is_told(P0);
    }

    #[test]
    fn a_respawn_keeps_the_count_and_drops_an_unfinished_notification() {
        let mut s = Scene::notifying("");
        s.prints(P0, &DONE.repeat(4));
        assert_eq!(s.prints(P0, b"\x1b]99;i=1:d=0;old\x07"), []);
        respawn_restarted(&mut s.h, P0);
        let end = b"\x1b]99;i=1:p=body;new\x07";
        assert_eq!(s.prints(P0, end), [note("new")]);
        assert_eq!(s.prints(P0, DONE), []);
    }
}
