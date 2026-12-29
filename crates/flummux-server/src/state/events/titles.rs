//! The title each client's terminal should show (`set-titles`): worked out
//! from `set-titles-string` for the pane the client is looking at, and
//! offered whenever it differs from the last one queued.

use flummux_protocol::ServerMessage;

use super::offer;
use crate::command::PaneFields;
use crate::format::{Budget, Context, MAX_STEPS};
use crate::model::{ClientId, hidden_marked};
use crate::outbox::Delivery;
use crate::state::State;

/// The most bytes a title may have.
pub(crate) const MAX_HOST_TITLE_BYTES: usize = 1024;

impl State {
    /// The title `client`'s terminal should show: `set-titles-string`
    /// expanded for the pane it is looking at, every hidden character made
    /// U+FFFD, and cut to [`MAX_HOST_TITLE_BYTES`] at a character boundary.
    /// `None` while `set-titles` is off or the client is attached to
    /// nothing, and when the expansion passes a bound.
    pub(crate) fn host_title(&self, client: ClientId) -> Option<String> {
        let format = self.config.naming.titles.as_ref()?;
        let focus = self.focus(client)?;
        let row = self.pane_row(focus.pane, PaneFields::NONE).ok()?;
        let ctx = Context {
            row: &row,
            user: self.user_values(focus.session),
        };
        let mut title = String::new();
        if let Err(err) = format.expand_text(&ctx, &mut title, &mut Budget::new(MAX_STEPS)) {
            tracing::debug!(%client, "set-titles-string not expanded: {err}");
            return None;
        }
        let mut title = hidden_marked(title);
        let mut end = title.len().min(MAX_HOST_TITLE_BYTES);
        while !title.is_char_boundary(end) {
            end -= 1;
        }
        title.truncate(end);
        Some(title)
    }

    /// Offers each client the title it should show when it differs from the
    /// last one queued for it. A title its outbox refuses is offered again
    /// on the next pass; a client whose connection has gone is marked gone.
    pub(in crate::state) fn send_titles(&mut self) {
        let due: Vec<(ClientId, String)> = self
            .clients
            .iter()
            .filter_map(|(&id, client)| {
                let title = self.host_title(id)?;
                (client.title.as_ref() != Some(&title)).then_some((id, title))
            })
            .collect();
        for (id, title) in due {
            let Some(client) = self.clients.get_mut(&id) else {
                continue;
            };
            match offer(
                id,
                &client.tx,
                ServerMessage::Title {
                    title: title.clone(),
                },
            ) {
                Delivery::Sent => client.title = Some(title),
                Delivery::Full => {}
                Delivery::Closed => self.gone.push(id),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{ReportedState, ServerMessage, Size};

    use super::MAX_HOST_TITLE_BYTES;
    use crate::model::{ClientId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::settings::ServerConfig;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, P0, WindowId, drain, human};
    use crate::testing::config_from;

    /// A harness whose client 1 views session `a`, run by `config`.
    fn viewing_titled(config: &str) -> (Harness, OutboxReceiver) {
        Harness::viewing_configured(config_from(config), INPUT_BACKLOG, Size::new(80, 24))
    }

    /// The titles queued for the client since the last look.
    fn titles(rx: &mut OutboxReceiver) -> Vec<String> {
        drain(rx)
            .into_iter()
            .filter_map(|msg| match msg {
                ServerMessage::Title { title } => Some(title),
                _ => None,
            })
            .collect()
    }

    /// A harness whose client 1 views session `a` with `set-titles` on, and
    /// has been sent its first title.
    fn sent_its_first_title() -> (Harness, OutboxReceiver) {
        let (mut h, mut rx) = viewing_titled("[options]\nset-titles = true");
        h.state.render_dirty();
        assert_eq!(titles(&mut rx), [r#"a:0:sh - """#]);
        (h, rx)
    }

    /// Has `%0` set its title to `edit`, draws, and returns the titles the
    /// client was sent.
    fn titles_after_retitling(h: &mut Harness, rx: &mut OutboxReceiver) -> Vec<String> {
        h.state.pane_output(P0, b"\x1b]2;edit\x07");
        h.state.render_dirty();
        titles(rx)
    }

    #[test]
    fn a_client_is_sent_its_title_once_and_again_when_it_changes() {
        let (mut h, mut rx) = sent_its_first_title();
        h.state.render_dirty();
        assert!(titles(&mut rx).is_empty(), "unchanged");
        assert_eq!(
            titles_after_retitling(&mut h, &mut rx),
            [r#"a:0:sh - "edit""#]
        );
        let rename = Command::RenameWindow {
            window: WindowId(0),
            name: "w".into(),
        };
        h.run(human(1), rename).unwrap();
        h.state.render_dirty();
        assert_eq!(titles(&mut rx), [r#"a:0:w - "edit""#]);
    }

    #[test]
    fn a_title_follows_its_sessions_option() {
        let (mut h, mut rx) =
            viewing_titled("[options]\nset-titles = true\nset-titles-string = \"#{@x}\"");
        h.state.render_dirty();
        drain(&mut rx);
        let set = Command::SetOption {
            session: SessionId(0),
            name: "@x".into(),
            value: Some("1".into()),
        };
        h.run(human(1), set).unwrap();
        h.state.render_dirty();
        assert_eq!(titles(&mut rx), ["1"]);
    }

    #[test]
    fn a_title_follows_the_state_of_the_panes_agent() {
        let (mut h, mut rx) = viewing_titled(
            "[options]\nset-titles = true\nset-titles-string = \"#{pane_agent_state}\"",
        );
        h.state.render_dirty();
        drain(&mut rx);
        let _agent = h.client(2, 80, 24);
        h.state
            .register_agent(ClientId(2), Some(P0.0), None)
            .unwrap();
        h.state.render_dirty();
        assert_eq!(titles(&mut rx), ["unknown"]);
        let reporter = h.state.agent_actor(ClientId(2)).unwrap();
        let report = Command::ReportState {
            state: ReportedState::Working,
        };
        h.run(reporter, report).unwrap();
        h.state.settle_agent_states();
        h.state.render_dirty();
        assert_eq!(titles(&mut rx), ["working"]);
    }

    #[test]
    fn no_title_is_sent_while_set_titles_is_off() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.render_dirty();
        assert_eq!(titles(&mut rx), Vec::<String>::new());
    }

    #[test]
    fn a_reload_that_turns_set_titles_off_stops_the_titles() {
        let (mut h, mut rx) = sent_its_first_title();
        h.state
            .apply_config(ServerConfig::defaults(Some("/bin/sh")));
        assert_eq!(
            titles_after_retitling(&mut h, &mut rx),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_title_marks_hidden_characters_and_is_bounded() {
        let only_title = "[options]\nset-titles = true\nset-titles-string = \"#{pane_title}\"";
        let (mut h, mut rx) = viewing_titled(only_title);
        h.state
            .pane_output(P0, "\x1b]2;a\u{202e}b\\c\x07".as_bytes());
        h.state.render_dirty();
        assert_eq!(titles(&mut rx), ["a\u{FFFD}b\\134c"]);

        let twice =
            "[options]\nset-titles = true\nset-titles-string = \"#{pane_title}#{pane_title}\"";
        let (mut h, mut rx) = viewing_titled(twice);
        let long = format!("\x1b]2;{}\x07", "é".repeat(600));
        h.state.pane_output(P0, long.as_bytes());
        h.state.render_dirty();
        let [title] = &titles(&mut rx)[..] else {
            panic!("one title");
        };
        assert_eq!(title, &"é".repeat(MAX_HOST_TITLE_BYTES / 2));
    }
}
