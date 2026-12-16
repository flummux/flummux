//! Sessions that end once no client shows them: `destroy-unattached`.

use super::State;
use crate::command::Command;
use crate::policy::PaneOwner;
use crate::session_options::turns_on_destroy_unattached;

impl State {
    /// Who created every pane of the session `cmd` may end by leaving it
    /// unattached: one it turns `destroy-unattached` on for, or one with the
    /// option on that it takes a client off. Ending it is what `kill-session`
    /// does, so it is judged as `session.kill` too, however many clients show
    /// the session.
    pub(super) fn ended_owner(&self, cmd: &Command) -> Option<PaneOwner> {
        let session = match cmd {
            Command::SetOption {
                session,
                name,
                value,
            } if turns_on_destroy_unattached(name, value.as_deref()) => *session,
            Command::DetachClient { client } | Command::AttachClient { client, .. } => {
                let shown = self.clients.get(client)?.attached?;
                let options = &self.sessions.get(&shown)?.options;
                options.destroy_unattached().map(|_| shown)?
            }
            _ => return None,
        };
        Some(self.session_owner(session))
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::InputMode;

    use super::super::harness::{
        Command, Harness, Policy, agent, asked, denied_kind, human, set_option,
    };
    use crate::command::{Actor, CommandKind};
    use crate::model::{ClientId, SessionId};
    use crate::state::authorize::Confirmed;
    use crate::testing::config_from;

    /// Sets `destroy-unattached` of session `$session` to `value`, or unsets
    /// it.
    fn destroy_unattached(session: u32, value: Option<&str>) -> Command {
        set_option(session, "destroy-unattached", value)
    }

    /// Who turned `destroy-unattached` on for session `$session`.
    fn set_by(h: &Harness, session: u32) -> Option<Actor> {
        h.session(session).options.destroy_unattached()
    }

    /// Lets agents run `kinds` besides what the safe policy lets them run.
    fn allow(h: &mut Harness, kinds: &[CommandKind]) {
        h.state.config.policy = Policy::with_dangerous(kinds.iter().copied(), InputMode::OwnPanes);
    }

    #[test]
    fn agents_turn_it_on_only_where_they_may_kill() {
        use CommandKind::{KillSession, SetOption};
        type Row<'a> = (
            &'a [CommandKind],
            (u32, Option<&'a str>),
            Option<CommandKind>,
            Option<Actor>,
        );
        let (on, by_person, by_agent) = (Some("on"), Some(human(1)), Some(agent(7)));
        let rows: [Row<'_>; 6] = [
            (&[], (1, on), None, by_agent),
            (&[], (0, on), Some(SetOption), by_person),
            (&[SetOption], (0, on), Some(KillSession), by_person),
            (&[SetOption], (0, Some("off")), None, None),
            (&[SetOption], (0, None), None, None),
            (&[SetOption, KillSession], (0, on), None, by_agent),
        ];
        for (allowed, (session, value), denied, by) in rows {
            let mut h = Harness::an_agents_session_beside_a_persons();
            h.run(human(1), destroy_unattached(0, on)).unwrap();
            allow(&mut h, allowed);
            let result = h.run(agent(7), destroy_unattached(session, value));
            let row = format!("{allowed:?} ${session} {value:?}: {result:?}");
            assert_eq!(denied_kind(&result), denied, "{row}");
            assert_eq!(result.is_ok(), denied.is_none(), "{row}");
            assert_eq!(set_by(&h, session), by, "{row}");
        }
    }

    /// The commands that take client 1 off `$0`.
    fn leaving() -> [Command; 2] {
        let client = ClientId(1);
        let target = Some("$1".into());
        [
            Command::DetachClient { client },
            Command::AttachClient { client, target },
        ]
    }

    /// Clients 1 and 2 on the person's `$0`, for which a person turned
    /// `destroy-unattached` `value`, beside agent 7's `$1`.
    fn shown_twice(value: &str) -> Harness {
        let mut h = Harness::an_agents_session_beside_a_persons();
        h.client(2, 80, 24);
        h.attach(2, Some("$0")).unwrap();
        h.run(human(1), destroy_unattached(0, Some(value))).unwrap();
        h
    }

    /// Whether client 1 shows `$0`.
    fn shows_the_persons(h: &Harness) -> bool {
        h.state.clients[&ClientId(1)].attached == Some(SessionId(0))
    }

    #[test]
    fn agents_take_a_client_off_such_a_session_only_where_they_may_kill() {
        for cmd in leaving() {
            let (own, kill) = (cmd.kind(), CommandKind::KillSession);
            for (value, allowed, denied) in [
                ("on", vec![own], Some(kill)),
                ("off", vec![own], None),
                ("on", vec![own, kill], None),
            ] {
                let mut h = shown_twice(value);
                allow(&mut h, &allowed);
                let result = h.run(agent(7), cmd.clone());
                let row = format!("{value} {allowed:?}: {result:?}");
                assert_eq!(denied_kind(&result), denied, "{row}");
                assert_eq!(result.is_ok(), denied.is_none(), "{row}");
                assert_eq!(shows_the_persons(&h), denied.is_some(), "{row}");
            }
        }
    }

    #[test]
    fn people_turn_it_on_and_leave_such_a_session_under_the_safe_policy() {
        for cmd in leaving() {
            let mut h = shown_twice("on");
            h.run(human(1), cmd).unwrap();
            assert!(!shows_the_persons(&h));
            for (value, by) in [
                (Some("on"), Some(human(1))),
                (Some("off"), None),
                (None, None),
            ] {
                h.run(human(1), destroy_unattached(0, value)).unwrap();
                assert_eq!(set_by(&h, 0), by);
            }
        }
    }

    #[test]
    fn a_confirmed_setting_is_the_persons() {
        let mut h = Harness::an_agents_session_beside_a_persons();
        h.state.config.policy =
            config_from("[agents]\nrequest = [\"session.option\", \"session.kill\"]").policy;
        let ask = asked(h.run(agent(7), destroy_unattached(0, Some("on"))));
        assert_eq!(
            ask.kinds,
            [CommandKind::SetOption, CommandKind::KillSession]
        );
        let confirmed = Confirmed::new(agent(7), vec![ask.command], ask.kinds, ClientId(1));
        h.state.dispatch_confirmed(confirmed).unwrap();
        assert_eq!(set_by(&h, 0), Some(human(1)));
    }
}
