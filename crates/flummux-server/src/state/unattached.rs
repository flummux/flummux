//! Sessions that end once no client shows them: `destroy-unattached`.

use super::State;
use crate::command::{Actor, Command, CommandError};
use crate::model::{ClientId, SessionId};
use crate::policy::PaneOwner;
use crate::session_options::turns_on_destroy_unattached;

impl State {
    /// A client that showed `session` no longer does: the session is fitted
    /// to the clients it has left, then ends if `destroy-unattached` says so
    /// ([`State::end_if_unattached`]). The one place that learns a client
    /// left a live session: anything that moves or detaches clients must go
    /// through it.
    pub(super) fn client_left(&mut self, session: SessionId) {
        self.recompute_size(session);
        self.end_if_unattached(session);
    }

    /// Ends `session` as `kill-session` does if `destroy-unattached` is on
    /// for it and no client shows it, and the actor who turned it on may
    /// still kill it without asking. Otherwise the session stays, with the
    /// option on: a confirmation cannot be asked for, as nobody is left to
    /// see it.
    pub(super) fn end_if_unattached(&mut self, session: SessionId) {
        if !self.clients_attached_to(session).is_empty() {
            return;
        }
        let Some((by, permitted)) = self.unattached_end(session) else {
            return;
        };
        match permitted {
            Ok(()) => {
                tracing::info!(%session, ?by, "destroy-unattached: ending the session");
                self.end_session(session);
            }
            Err(err) => {
                tracing::info!(%session, ?by, %err, "destroy-unattached: keeping the session");
            }
        }
    }

    /// What `destroy-unattached` does to `session` once no client shows it:
    /// who turned it on, and whether they may still kill the session without
    /// asking, so that it ends, or why not, so that it stays. `None` while
    /// the option is off.
    fn unattached_end(&self, session: SessionId) -> Option<(Actor, Result<(), CommandError>)> {
        let by = self.sessions.get(&session)?.options.destroy_unattached()?;
        let permitted = self.permit(&by, &Command::KillSession { session }, None);
        Some((by, permitted))
    }

    /// Whether `cmd`, run once every command of `before` has, ends a session
    /// by taking its last client off it, as things stand now. Unlike
    /// [`State::ended_owner`], which judges what a command may end, this
    /// counts the clients that would stay.
    pub(super) fn ends_by_leaving(&self, cmd: &Command, before: &[Command]) -> bool {
        let Some((client, session)) = self.taken_off(cmd) else {
            return false;
        };
        let leaves = |shown: &ClientId| {
            *shown == client
                || before
                    .iter()
                    .any(|cmd| self.taken_off(cmd) == Some((*shown, session)))
        };
        self.clients_attached_to(session).iter().all(leaves)
            && matches!(self.unattached_end(session), Some((_, Ok(()))))
    }

    /// The client `cmd` takes off the session it shows now, and that
    /// session. `None` for a command that would leave the client where it is
    /// or fail: a detach from another session than the one shown, or a move
    /// to the session shown or to none that exists.
    fn taken_off(&self, cmd: &Command) -> Option<(ClientId, SessionId)> {
        let shown_by = |client: ClientId| self.clients.get(&client)?.attached;
        match cmd {
            Command::DetachClient { client, from } => {
                let shown = shown_by(*client)?;
                from.is_none_or(|from| from == shown)
                    .then_some((*client, shown))
            }
            Command::AttachClient { client, target } => {
                let shown = shown_by(*client)?;
                let to = self.find_session(target.clone()).ok()?;
                (to != shown).then_some((*client, shown))
            }
            _ => None,
        }
    }

    /// Who created every pane of the session `cmd` may end by leaving it
    /// unattached: one it turns `destroy-unattached` on for, or one with the
    /// option on that it takes a client off. Ending it is what `kill-session`
    /// does, so it is judged as `session.kill` too, however many clients show
    /// the session. Showing a client the session it is already on takes it
    /// off nothing, but a target that names no session is judged like a move
    /// away.
    pub(super) fn ended_owner(&self, cmd: &Command) -> Option<PaneOwner> {
        let session = match cmd {
            Command::SetOption {
                session,
                name,
                value,
            } if turns_on_destroy_unattached(name, value.as_deref()) => *session,
            Command::DetachClient { client, .. } => self.ephemeral_shown_by(*client)?,
            Command::AttachClient { client, target } => {
                let shown = self.ephemeral_shown_by(*client)?;
                if self
                    .find_session(target.clone())
                    .is_ok_and(|to| to == shown)
                {
                    return None;
                }
                shown
            }
            _ => return None,
        };
        Some(self.session_owner(session))
    }

    /// The session `client` shows, if `destroy-unattached` is on for it.
    fn ephemeral_shown_by(&self, client: ClientId) -> Option<SessionId> {
        let shown = self.clients.get(&client)?.attached?;
        let options = &self.sessions.get(&shown)?.options;
        options.destroy_unattached().map(|_| shown)
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::InputMode;
    use flummux_protocol::{AgentReply, DetachReason, ServerMessage, WaitEnd};

    use super::super::harness::{
        Command, Harness, P0, Policy, agent, asked, assert_start_answered, denied_kind, drain,
        human, row_message, set_option,
    };
    use crate::command::{Actor, Ask, Axis, CommandKind, Outcome};
    use crate::model::{ClientId, PaneId, SessionId};
    use crate::outbox::OutboxReceiver;
    use crate::state::authorize::Confirmed;
    use crate::testing::{config_from, test_config};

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
            let _shows_1 = h.client(2, 80, 24);
            h.attach(2, Some("$1")).unwrap();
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
            Command::DetachClient { client, from: None },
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

    /// The yes of the person at client 1 to `ask`, which agent 7 made.
    fn yes_to(ask: Ask) -> Confirmed {
        Confirmed::new(agent(7), vec![ask.command], ask.kinds, ClientId(1))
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
        h.state.dispatch_confirmed(yes_to(ask)).unwrap();
        assert_eq!(set_by(&h, 0), Some(human(1)));
    }

    /// A way client 1, whose outbox is given, leaves session `$0` for good.
    type Leave = fn(&mut Harness, OutboxReceiver);

    /// Every [`Leave`], by name.
    const WAYS: [(&str, Leave); 6] = [
        ("detached", |h, _rx| h.detach(1)),
        ("hung up", |h, _rx| h.state.remove_client(ClientId(1))),
        ("dropped", |h, rx| {
            drop(rx);
            h.state.render_dirty();
        }),
        ("moved", |h, _rx| drop(h.attach(1, Some("b")).unwrap())),
        ("moved by choose-tree", |h, _rx| h.input(1, b"\x02sj\r")),
        ("moved by switch-client", |h, _rx| {
            bind_switch_client(h);
            h.input(1, b"\x02g");
        }),
    ];

    /// Binds `g` to `switch-client -t b` and `a` to `switch-client -t a`.
    fn bind_switch_client(h: &mut Harness) {
        let keys = "[bindings]\ng = \"switch-client -t b\"\na = \"switch-client -t a\"\n";
        h.state.apply_config(config_from(keys));
    }

    /// Client 1 on the person's `a` (`$0`), whose `destroy-unattached` the
    /// person set to each of `values` in turn, beside `b` (`$1`). The
    /// receiver is client 1's outbox.
    fn on_a(values: &[Option<&str>]) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::client_and_a_and_b();
        h.attach(1, Some("a")).unwrap();
        for value in values {
            h.run(human(1), destroy_unattached(0, *value)).unwrap();
        }
        (h, rx)
    }

    /// Whether session `$n` exists.
    fn alive(h: &Harness, n: u32) -> bool {
        h.state.sessions.contains_key(&SessionId(n))
    }

    /// The session client `n` shows, if it is still connected and attached.
    fn attached(h: &Harness, n: u64) -> Option<SessionId> {
        h.state.clients.get(&ClientId(n)).and_then(|c| c.attached)
    }

    #[test]
    fn a_session_ends_with_its_last_client_however_it_leaves() {
        for (way, leave) in WAYS {
            let (mut h, rx) = on_a(&[Some("on")]);
            leave(&mut h, rx);
            assert_eq!((alive(&h, 0), alive(&h, 1)), (false, true), "{way}");
            let moved = way.starts_with("moved").then_some(SessionId(1));
            assert_eq!(attached(&h, 1), moved, "{way}");
        }
    }

    #[test]
    fn a_session_stays_while_another_client_shows_it() {
        for (way, leave) in WAYS {
            let (mut h, rx) = on_a(&[Some("on")]);
            let _two = h.client(2, 80, 24);
            h.attach(2, Some("a")).unwrap();
            leave(&mut h, rx);
            assert!(alive(&h, 0), "{way}");
            h.detach(2);
            assert!(!alive(&h, 0), "{way}");
        }
    }

    #[test]
    fn without_the_option_a_session_outlives_its_clients() {
        let never: &[Option<&str>] = &[];
        for values in [never, &[Some("on"), Some("off")], &[Some("on"), None]] {
            for (way, leave) in WAYS {
                let (mut h, rx) = on_a(values);
                leave(&mut h, rx);
                assert!(alive(&h, 0) && alive(&h, 1), "{values:?} {way}");
            }
        }
    }

    #[test]
    fn turning_it_on_for_a_session_nobody_shows_ends_it_at_once() {
        let (mut h, _rx) = Harness::client_and_a_and_b();
        for value in [Some("off"), None] {
            h.run(human(1), destroy_unattached(1, value)).unwrap();
            assert!(alive(&h, 1), "{value:?}");
        }
        let on = h.run(human(1), destroy_unattached(0, Some("on")));
        assert_eq!(on.ok(), Some(Outcome::OptionSet));
        assert_eq!((alive(&h, 0), alive(&h, 1)), (false, true));
    }

    #[test]
    fn the_option_follows_a_rename_and_a_reload() {
        let (mut h, _rx) = on_a(&[Some("on")]);
        let rename = Command::RenameSession {
            session: SessionId(0),
            name: "c".into(),
        };
        h.run(human(1), rename).unwrap();
        h.state.apply_config(test_config());
        h.detach(1);
        assert!(!alive(&h, 0));
        h.create(Some("a"));
        h.create(Some("c"));
        assert_eq!((set_by(&h, 2), set_by(&h, 3)), (None, None));
    }

    #[test]
    fn the_last_client_is_told_it_detached() {
        let detached = |reason| ServerMessage::Detached { reason };
        let (mut h, mut rx) = on_a(&[Some("on")]);
        h.detach(1);
        let told = drain(&mut rx);
        let requested = detached(DetachReason::Requested {
            session: "a".into(),
        });
        assert_eq!(told.iter().filter(|msg| **msg == requested).count(), 1);
        assert!(!told.contains(&detached(DetachReason::SessionExited)));

        let (mut h, mut rx) = on_a(&[Some("on")]);
        h.attach(1, Some("b")).unwrap();
        let told = drain(&mut rx);
        assert!(
            !told
                .iter()
                .any(|msg| matches!(msg, ServerMessage::Detached { .. }))
        );
    }

    #[test]
    fn switch_client_ends_nothing_where_it_stays_and_tells_nothing_where_it_ends() {
        let (mut h, mut rx) = on_a(&[Some("on")]);
        bind_switch_client(&mut h);
        h.input(1, b"\x02a");
        assert_eq!((alive(&h, 0), attached(&h, 1)), (true, Some(SessionId(0))));
        drain(&mut rx);
        h.input(1, b"\x02g");
        assert_eq!((alive(&h, 0), attached(&h, 1)), (false, Some(SessionId(1))));
        assert_eq!(row_message(&h), None);
        let told = drain(&mut rx);
        let detached = |msg: &ServerMessage| matches!(msg, ServerMessage::Detached { .. });
        assert!(!told.iter().any(detached), "{told:?}");
    }

    #[test]
    fn a_wait_in_the_session_ends_as_when_its_pane_closes() {
        let (mut h, _rx) = on_a(&[Some("on")]);
        let mut waiting = h.agent_waiting_on(P0, 9);
        h.detach(1);
        let closed = AgentReply::Waited {
            ended: WaitEnd::PaneClosed,
            text: String::new(),
            cut: false,
        };
        let reply = ServerMessage::AgentReply {
            id: 9,
            result: Ok(closed),
        };
        assert_eq!(drain(&mut waiting), [reply]);
    }

    #[test]
    fn a_start_still_owed_is_answered() {
        let (mut h, _viewer, mut cli) = Harness::owing_a_start();
        h.run(human(1), destroy_unattached(0, Some("on"))).unwrap();
        h.detach(1);
        assert_start_answered(&mut h, &mut cli);
    }

    #[test]
    fn what_is_typed_after_the_detach_goes_nowhere() {
        let (mut h, _rx) = on_a(&[Some("on")]);
        h.input(1, b"\x02dx");
        assert_eq!((alive(&h, 0), alive(&h, 1)), (false, true));
        assert_eq!(attached(&h, 1), None);
        assert_eq!(h.typed(1), [] as [Vec<u8>; 0]);
    }

    /// Agent 7's own `$1`, shown by client 2 (80x24), with
    /// `destroy-unattached` turned on there by agent 7, beside the person's
    /// `$0` ([`Harness::an_agents_session_beside_a_persons`]). The receiver
    /// is client 2's outbox.
    fn an_agents_ephemeral() -> (Harness, OutboxReceiver) {
        let mut h = Harness::an_agents_session_beside_a_persons();
        let rx = h.client(2, 80, 24);
        h.attach(2, Some("$1")).unwrap();
        h.run(agent(7), destroy_unattached(1, Some("on"))).unwrap();
        assert_eq!(set_by(&h, 1), Some(agent(7)));
        (h, rx)
    }

    /// The person splits agent 7's `%2`, making a pane of their own in `$1`.
    fn person_splits_the_agents(h: &mut Harness) -> PaneId {
        h.split(2, Axis::LeftRight, false)
    }

    #[test]
    fn an_agents_setting_ends_its_own_session() {
        let (mut h, _rx) = an_agents_ephemeral();
        h.detach(2);
        assert_eq!((alive(&h, 0), alive(&h, 1)), (true, false));
    }

    #[test]
    fn an_agents_setting_ends_its_own_unshown_session_at_once() {
        let mut h = Harness::an_agents_session_beside_a_persons();
        let on = h.run(agent(7), destroy_unattached(1, Some("on")));
        assert_eq!(on.ok(), Some(Outcome::OptionSet));
        assert_eq!((alive(&h, 0), alive(&h, 1)), (true, false));
    }

    #[test]
    fn a_persons_pane_keeps_an_agents_session() {
        let (mut h, _rx) = an_agents_ephemeral();
        let persons = person_splits_the_agents(&mut h);
        h.detach(2);
        assert!(alive(&h, 1));
        assert!(h.state.locate(persons).is_some() && h.state.locate(PaneId(2)).is_some());
        assert_eq!(set_by(&h, 1), Some(agent(7)));
        h.attach(2, Some("$1")).unwrap();
        h.run(human(2), Command::KillPane { pane: persons })
            .unwrap();
        h.detach(2);
        assert!(!alive(&h, 1));

        let (mut h, _rx) = an_agents_ephemeral();
        person_splits_the_agents(&mut h);
        h.detach(2);
        h.run(human(1), destroy_unattached(1, Some("on"))).unwrap();
        assert!(!alive(&h, 1));
    }

    #[test]
    fn a_stricter_policy_keeps_an_agents_session() {
        for agents in ["deny", "request"] {
            let (mut h, _rx) = an_agents_ephemeral();
            let stricter = format!("[agents]\n{agents} = [\"session.kill\"]\n");
            h.state.apply_config(config_from(&stricter));
            h.detach(2);
            assert!(alive(&h, 1), "{agents}");
            h.state.apply_config(test_config());
            assert!(alive(&h, 1), "{agents}: a reload ends nothing");
            h.attach(2, Some("$1")).unwrap();
            h.detach(2);
            assert!(!alive(&h, 1), "{agents}: the next to leave ends it");
        }
    }

    #[test]
    fn a_persons_setting_is_never_judged() {
        let (mut h, _rx) = an_agents_ephemeral();
        person_splits_the_agents(&mut h);
        h.run(human(1), destroy_unattached(1, Some("on"))).unwrap();
        assert_eq!(set_by(&h, 1), Some(human(1)));
        h.detach(2);
        assert!(!alive(&h, 1));

        let (mut h, _rx) = an_agents_ephemeral();
        h.run(human(1), destroy_unattached(1, Some("on"))).unwrap();
        h.run(agent(7), destroy_unattached(1, Some("on"))).unwrap();
        assert_eq!(set_by(&h, 1), Some(agent(7)));
        person_splits_the_agents(&mut h);
        h.detach(2);
        assert!(alive(&h, 1));
    }

    /// Client 1 on the person's `$0` (`a`) and client 2 on agent 7's `$1`
    /// (`b`), with `destroy-unattached` turned on by a person for both.
    fn both_ephemeral() -> Harness {
        let mut h = Harness::an_agents_session_beside_a_persons();
        h.client(2, 80, 24);
        h.attach(2, Some("$1")).unwrap();
        for session in [0, 1] {
            let on = destroy_unattached(session, Some("on"));
            h.run(human(1), on).unwrap();
        }
        h
    }

    /// Shows the session `target` on client 1.
    fn show_on_client_1(target: Option<&str>) -> Command {
        Command::AttachClient {
            client: ClientId(1),
            target: target.map(str::to_owned),
        }
    }

    #[test]
    fn showing_a_client_the_session_it_is_on_is_no_kill() {
        let kill = Some(CommandKind::KillSession);
        for (used_last, target, denied) in [
            (2, Some("a"), None),
            (2, Some("=a"), None),
            (2, Some("$0"), None),
            (1, None, None),
            (2, None, kill),
            (1, Some("b"), kill),
            (1, Some("gone"), kill),
        ] {
            let mut h = both_ephemeral();
            let shown = if used_last == 1 { "a" } else { "b" };
            h.attach(used_last, Some(shown)).unwrap();
            allow(&mut h, &[CommandKind::AttachClient]);
            let result = h.run(agent(7), show_on_client_1(target));
            let row = format!("{target:?}, {shown} used last: {result:?}");
            assert_eq!(denied_kind(&result), denied, "{row}");
            assert_eq!(result.is_ok(), denied.is_none(), "{row}");
            assert_eq!((alive(&h, 0), alive(&h, 1)), (true, true), "{row}");
            assert_eq!(attached(&h, 1), Some(SessionId(0)), "{row}");
        }
    }

    /// [`both_ephemeral`] under a policy that asks, and the ask agent 7 gets
    /// for showing client 1 the session `a` it is on.
    fn asking_to_stay() -> (Harness, Ask) {
        let mut h = both_ephemeral();
        let request = "[agents]\nrequest = [\"client.attach\", \"session.kill\"]";
        h.state.config.policy = config_from(request).policy;
        let ask = asked(h.run(agent(7), show_on_client_1(Some("a"))));
        (h, ask)
    }

    #[test]
    fn a_confirmed_stay_asks_about_the_attach_alone_and_ends_nothing() {
        let (mut h, ask) = asking_to_stay();
        assert_eq!(ask.kinds, [CommandKind::AttachClient]);
        h.state.dispatch_confirmed(yes_to(ask)).unwrap();
        assert_eq!((alive(&h, 0), alive(&h, 1)), (true, true));
        assert_eq!(attached(&h, 1), Some(SessionId(0)));
    }

    #[test]
    fn a_confirmed_stay_takes_no_client_off_a_session_it_moved_to() {
        let (mut h, ask) = asking_to_stay();
        h.client(3, 80, 24);
        h.attach(3, Some("a")).unwrap();
        h.attach(1, Some("b")).unwrap();
        h.detach(2);
        let err = h.state.dispatch_confirmed(yes_to(ask)).unwrap_err();
        let changed = "session.kill denied: the action changed while it waited for the \
                       user's confirmation";
        assert_eq!(err.to_string(), changed);
        assert_eq!((alive(&h, 0), alive(&h, 1)), (true, true));
        assert_eq!(attached(&h, 1), Some(SessionId(1)));
    }

    /// Whether the line of each of `commands`, of which the policy asked
    /// about `asks`, says that a session ends. None says it twice.
    fn said(h: &Harness, commands: &[Command], asks: &[CommandKind]) -> Vec<bool> {
        let lines = h.state.describe_all(commands, asks);
        let ends = |line: &String| {
            let count = line.matches(", and ends ").count();
            assert!(count <= 1, "{line}");
            count == 1
        };
        lines.iter().map(ends).collect()
    }

    /// Detaches client `n`, from session `$from` if it is given.
    fn detach(n: u64, from: Option<u32>) -> Command {
        Command::DetachClient {
            client: ClientId(n),
            from: from.map(SessionId),
        }
    }

    #[test]
    fn the_prompt_says_so_where_the_last_client_leaves() {
        let own = [CommandKind::DetachClient, CommandKind::AttachClient];
        let mut h = both_ephemeral();
        h.client(3, 80, 24);
        for (cmd, ends) in [
            (detach(1, None), true),
            (detach(1, Some(0)), true),
            (detach(1, Some(1)), false),
            (detach(9, None), false),
            (detach(3, None), false),
            (show_on_client_1(Some("b")), true),
            (show_on_client_1(None), true),
            (show_on_client_1(Some("a")), false),
            (show_on_client_1(Some("=a")), false),
            (show_on_client_1(Some("$0")), false),
            (show_on_client_1(Some("gone")), false),
        ] {
            let alone = std::slice::from_ref(&cmd);
            assert_eq!(said(&h, alone, &own), [ends], "{cmd:?}");
        }

        h.attach(3, Some("a")).unwrap();
        for first in leaving() {
            let kinds = [first.kind(), CommandKind::KillSession];
            let both = [first, detach(3, Some(0))];
            assert_eq!(said(&h, &both[..1], &own), [false], "{both:?}");
            assert_eq!(said(&h, &both, &own), [false, true], "{both:?}");
            assert_eq!(said(&h, &both, &kinds), [true, true], "{both:?}");
        }

        h.detach(3);
        let stay = show_on_client_1(None);
        assert_eq!(said(&h, &[stay], &own), [false], "`a` was used last");
        h.run(human(1), destroy_unattached(0, None)).unwrap();
        for cmd in leaving() {
            let alone = std::slice::from_ref(&cmd);
            assert_eq!(said(&h, alone, &own), [false], "unset: {cmd:?}");
        }
    }

    #[test]
    fn a_yes_to_a_leave_that_ends_the_session_was_told_so() {
        let clauses = [
            ", and ends its session if no other client shows it",
            ", and ends the session it leaves if no other client shows it",
        ];
        let asking = "[agents]\nallow = [\"session.kill\"]\n\
                      request = [\"client.detach\", \"client.attach\"]";
        for (cmd, clause) in leaving().into_iter().zip(clauses) {
            let mut h = both_ephemeral();
            h.state.config.policy = config_from(asking).policy;
            let own = cmd.kind();
            let ask = asked(h.run(agent(7), cmd));
            assert_eq!(ask.kinds, [own]);
            let lines = h
                .state
                .describe_all(std::slice::from_ref(&ask.command), &ask.kinds);
            assert!(lines[0].ends_with(clause), "{lines:?}");
            h.state.dispatch_confirmed(yes_to(ask)).unwrap();
            assert_eq!((alive(&h, 0), alive(&h, 1)), (false, true), "{own}");
        }
    }

    #[test]
    fn the_prompt_says_so_only_if_the_setting_still_ends_the_session() {
        type Change = fn(&mut Harness);
        let rows: [(&str, Change, bool); 4] = [
            ("as the agent set it", |_| (), true),
            (
                "a person's pane",
                |h| {
                    person_splits_the_agents(h);
                },
                false,
            ),
            (
                "a person's pane and setting",
                |h| {
                    person_splits_the_agents(h);
                    h.run(human(1), destroy_unattached(1, Some("on"))).unwrap();
                },
                true,
            ),
            (
                "a stricter policy",
                |h| {
                    let stricter = "[agents]\nrequest = [\"session.kill\"]\n";
                    h.state.apply_config(config_from(stricter));
                },
                false,
            ),
        ];
        for (row, change, ends) in rows {
            let (mut h, _rx) = an_agents_ephemeral();
            change(&mut h);
            let own = [CommandKind::DetachClient];
            assert_eq!(said(&h, &[detach(2, Some(1))], &own), [ends], "{row}");
            h.detach(2);
            assert_eq!(alive(&h, 1), !ends, "{row}");
        }
    }
}
