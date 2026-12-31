//! Creating sessions and attaching clients to them.

use flummux_config::WindowSize;
use flummux_protocol::{DetachReason, Size};

use super::State;
use crate::bindings::SessionRef;
use crate::command::{Actor, CommandError, Outcome};
use crate::model::{ClientId, History, Session, SessionId, Window, is_hidden};
use crate::session_options::SessionOptions;
use crate::start_dir::StartDir;

/// The longest session or window name a person may give, in bytes.
pub(super) const MAX_NAME_BYTES: usize = 64;

/// Whether `name` follows the rules every name a person gives a session or
/// window follows: not empty, at most [`MAX_NAME_BYTES`] bytes, and no
/// control, bidi or zero-width character.
///
/// A name is printed to the user's terminal, by the exit line and by
/// listings, where a control character would be interpreted as an escape
/// sequence and a bidi or zero-width character can make one name look like
/// another.
pub(crate) fn is_safe_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(is_hidden)
}

impl State {
    /// Creates a session at `size`, or at `default-size` under
    /// `window-size = "manual"`, where no client sizes a session. It takes
    /// the variables of the client that creates it.
    pub(super) fn new_session(
        &mut self,
        actor: &Actor,
        name: Option<String>,
        command: Option<Vec<String>>,
        cwd: StartDir,
        size: Size,
    ) -> Result<Outcome, CommandError> {
        let name = match name {
            Some(name) => self.validate_name(name)?,
            None => self.default_name(),
        };
        let size = match self.config.sizing.mode {
            WindowSize::Manual => self.default_size(),
            _ => Size::new(size.cols, size.rows),
        };
        let environment = self.environment_for(actor);
        let pane = self.spawn_pane(actor, command, cwd.clone(), size, environment.clone())?;
        let pane_id = pane.id;
        let id = SessionId(self.next_session);
        self.next_session += 1;
        let window = self.take_window_id();
        let session = Session {
            id,
            name: name.clone(),
            windows: [(
                window,
                Window::new(window, self.config.windows.base_index, pane),
            )]
            .into(),
            first_pane: pane_id,
            active: window,
            last_windows: History::new(),
            size,
            cwd: cwd.into_path(),
            environment,
            options: SessionOptions::default(),
            activity: self.clock.unix_seconds(),
            dirty: false,
            printed: false,
        };
        self.sessions.insert(id, session);
        match actor {
            Actor::Agent { .. } => self.usage.insert(0, id),
            Actor::Human { .. } => self.touch(id),
        }
        Ok(Outcome::SessionCreated {
            session: id,
            name,
            window,
            pane: pane_id,
        })
    }

    /// `name` if a session may take it: it is a safe name ([`is_safe_name`]),
    /// holds no `:` or `.`, which a target uses to name a window and a
    /// pane, and no other session has it.
    pub(super) fn validate_name(&self, name: String) -> Result<String, CommandError> {
        if !is_safe_name(&name) || name.contains(':') || name.contains('.') {
            return Err(CommandError::InvalidSessionName(name));
        }
        if self.session_named(&name).is_some() {
            return Err(CommandError::DuplicateSession(name));
        }
        Ok(name)
    }

    /// The session whose whole name is `name`.
    fn session_named(&self, name: &str) -> Option<&Session> {
        self.sessions.values().find(|s| s.name == name)
    }

    /// The session `new -A` uses instead of creating one, if there is one:
    /// the one called `name`, or without a name the one a person created or
    /// attached to last. `name` is not a target: it is compared whole, as
    /// creating a session compares it to refuse a duplicate, so `$0` is no id
    /// and `wor` does not find `work`.
    pub(crate) fn session_to_reuse(&self, name: Option<&str>) -> Option<&Session> {
        match name {
            Some(name) => self.session_named(name),
            None => self.sessions.get(self.usage.last()?),
        }
    }

    /// The smallest non-negative integer no session is named after (one of
    /// `0..=len` is always free), so names freed by exited sessions are reused
    /// like tmux does.
    fn default_name(&self) -> String {
        (0..=self.sessions.len())
            .map(|n| n.to_string())
            .find(|n| self.sessions.values().all(|s| &s.name != n))
            .unwrap_or_default()
    }

    /// Shows `session` on `client`, which counts as a use of the session and
    /// of the client, and gives the session the client's variables. Only if it
    /// showed another session or none are its pane numbers taken down and its
    /// screen redrawn whole.
    pub(super) fn attach_client(
        &mut self,
        client: ClientId,
        session: SessionId,
    ) -> Result<Outcome, CommandError> {
        if !self.clients.contains_key(&client) {
            return Err(CommandError::ClientNotFound(client));
        }
        self.session(session)?;
        self.update_environment(session, client);
        let old = self.clients.get_mut(&client).and_then(|c| {
            let old = c.attached.replace(session);
            if old != Some(session) {
                c.picker = None;
                c.needs_full = true;
            }
            if old.is_none() {
                c.host_focused = None;
            }
            old
        });
        if let Some(old) = old.filter(|old| *old != session) {
            self.client_left(old);
        }
        self.recompute_size(session);
        self.touch(session);
        self.mark_active(session);
        self.touch_client(client);
        self.owe_status_commands(false);
        self.start_status_commands();
        let name = self.session_name(session);
        self.show_start_warnings(client);
        Ok(Outcome::Attached { session, name })
    }

    /// The name of session `id`, or an empty string if it is gone.
    fn session_name(&self, id: SessionId) -> String {
        self.sessions
            .get(&id)
            .map(|s| s.name.clone())
            .unwrap_or_default()
    }

    /// The session `target` names, or the one a person created or attached to
    /// last when it is `None`.
    pub(crate) fn find_session(&self, target: Option<String>) -> Result<SessionId, CommandError> {
        if self.sessions.is_empty() {
            return Err(CommandError::NoSessions);
        }
        match target {
            None => self.usage.last().copied().ok_or(CommandError::NoSessions),
            Some(text) => text.parse::<SessionRef>()?.resolve(&self.sessions),
        }
    }

    pub(super) fn detach_client(&mut self, client: ClientId) -> Result<Outcome, CommandError> {
        self.close_floats(client);
        self.end_gesture(client);
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.message = None;
        entry.picker = None;
        if let Some(old) = entry.attached.take() {
            let session = self.session_name(old);
            self.send_detached(client, DetachReason::Requested { session });
            self.client_left(old);
        }
        Ok(Outcome::Detached)
    }

    pub(super) fn resize_client(
        &mut self,
        client: ClientId,
        size: Size,
    ) -> Result<Outcome, CommandError> {
        let entry = self
            .clients
            .get_mut(&client)
            .ok_or(CommandError::ClientNotFound(client))?;
        entry.size = Size::new(size.cols, size.rows);
        if let Some(message) = &mut entry.message {
            message.relayout(entry.size.cols);
        }
        entry.needs_full = true;
        if let Some(session) = entry.attached {
            self.recompute_size(session);
        }
        self.resize_floats(client);
        Ok(Outcome::Resized)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use flummux_protocol::ServerMessage;

    use super::super::harness::{
        CWD, Command, Harness, INPUT_BACKLOG, PaneId, PaneRequest, WindowId, agent, drain, human,
        new_session, session_name,
    };
    use super::*;

    #[test]
    fn new_session_has_window_zero_with_its_pane_active() {
        let mut h = Harness::with_session();
        let session = h.session(0);
        assert_eq!(session.windows.len(), 1);
        let window = session.active_window().unwrap();
        assert_eq!((window.id, window.index), (WindowId(0), 0));
        assert_eq!(window.active, PaneId(0));
        assert_eq!(window.last_panes.previous(), None);
        assert!(!window.zoomed);
        assert_eq!(session.last_windows.previous(), None);
        assert_eq!(h.pane(0).size, Size::new(80, 24));
        assert_eq!(session.cwd.as_deref(), Some(Path::new(CWD)));
        h.create(None);
        let second = h.session(1).active_window().unwrap();
        assert_eq!((second.id, second.index), (WindowId(1), 0));
    }

    #[test]
    fn session_names_default_to_lowest_free_integer() {
        let mut h = Harness::safe();
        let first = h.create(None);
        let second = h.create(None);
        assert_eq!(session_name(&first), "0");
        assert_eq!(session_name(&second), "1");
        let Outcome::SessionCreated { session, .. } = first else {
            panic!("expected a created session");
        };
        h.state.remove_session(session);
        assert_eq!(session_name(&h.create(None)), "0");
    }

    #[test]
    fn duplicate_and_invalid_names_are_rejected() {
        let mut h = Harness::safe();
        h.create(Some("a"));
        let again = h.run(human(0), new_session(Some("a")));
        assert!(matches!(again, Err(CommandError::DuplicateSession(n)) if n == "a"));
        for bad in [
            "a:b",
            "a.b",
            "",
            "a\x1b[2J",
            "a\nb",
            "\u{9b}",
            "a\u{202e}b",
            "\u{2066}a",
            "a\u{200b}",
            "a\u{200d}b",
            "\u{feff}a",
            "\u{61c}",
            &"x".repeat(65),
        ] {
            let result = h.run(human(0), new_session(Some(bad)));
            assert!(matches!(result, Err(CommandError::InvalidSessionName(_))));
        }
        assert_eq!(h.spawned.lock().unwrap().len(), 1);
    }

    #[test]
    fn format_characters_are_shown_escaped_and_other_text_is_accepted() {
        let mut h = Harness::safe();
        let err = h
            .run(human(0), new_session(Some("a\u{202e}b")))
            .unwrap_err();
        assert_eq!(err.to_string(), r#"invalid session name: "a\u{202e}b""#);
        for name in ["e\u{301}", "🙂", "作業"] {
            assert!(h.run(human(0), new_session(Some(name))).is_ok(), "{name}");
        }
    }

    #[test]
    fn attach_without_target_uses_last_used() {
        let (mut h, _rx) = Harness::client_and_a_and_b();
        let outcome = h.attach(1, None).unwrap();
        assert_eq!(session_name(&outcome), "b");
        h.attach(1, Some("a")).unwrap();
        h.detach(1);
        assert_eq!(session_name(&h.attach(1, None).unwrap()), "a");
    }

    #[test]
    fn attach_without_target_falls_back_to_the_most_recently_used_survivor() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        let Outcome::SessionCreated { session: a, .. } = h.create(Some("a")) else {
            panic!("expected a created session");
        };
        h.create(Some("b"));
        h.create(Some("c"));
        h.attach(1, Some("b")).unwrap();
        h.attach(1, Some("a")).unwrap();
        h.detach(1);
        h.state.remove_session(a);
        // `c` has the highest id, but `b` was used more recently.
        assert_eq!(session_name(&h.attach(1, None).unwrap()), "b");
    }

    #[test]
    fn attach_without_a_name_prefers_sessions_a_person_used() {
        let (mut h, _rxs) = Harness::two_clients_and_a();
        h.run(agent(7), new_session(Some("b"))).unwrap();
        assert_eq!(session_name(&h.attach(1, None).unwrap()), "a");
        h.attach(1, Some("b")).unwrap();
        assert_eq!(session_name(&h.attach(2, None).unwrap()), "b");

        let mut only = Harness::safe();
        let _rx = only.client(1, 80, 24);
        only.run(agent(7), new_session(Some("b"))).unwrap();
        assert_eq!(session_name(&only.attach(1, None).unwrap()), "b");
    }

    #[test]
    fn attach_to_missing_session_errors() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        assert!(matches!(h.attach(1, None), Err(CommandError::NoSessions)));
        assert!(matches!(
            h.attach(1, Some("x")),
            Err(CommandError::NoSessions)
        ));
        h.create(Some("a"));
        assert!(matches!(
            h.attach(1, Some("x")),
            Err(CommandError::SessionNotFound(n)) if n == "x"
        ));
        assert!(matches!(
            h.attach(9, Some("a")),
            Err(CommandError::ClientNotFound(ClientId(9)))
        ));
    }

    #[test]
    fn a_client_stays_where_it_is_when_the_session_to_show_has_gone() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let gone = Command::show_session(ClientId(1), SessionId(9));
        let err = h.run(human(1), gone).unwrap_err();
        assert_eq!(err.to_string(), "can't find session: $9");
        assert_eq!(h.state.clients[&ClientId(1)].attached, Some(SessionId(0)));
    }

    #[test]
    fn attach_resolves_its_target() {
        let mut h = Harness::safe();
        let _rx = h.client(9, 80, 24);
        assert_eq!(
            h.attach(9, Some("anything")).unwrap_err().to_string(),
            "no sessions"
        );
        for name in ["a", "$0", "3", "=x", "abc"] {
            h.create(Some(name));
        }
        for (target, id) in [("$0", 0), ("=$0", 1), ("3", 2), ("=3", 2), ("==x", 3)] {
            let Outcome::Attached { session, .. } = h.attach(9, Some(target)).unwrap() else {
                panic!("expected an attached client");
            };
            assert_eq!(session, SessionId(id), "{target:?}");
        }
        for (target, error) in [
            ("=x", "can't find session: x"),
            ("ab", "can't find session: ab"),
            ("$9", "can't find session: $9"),
            ("$x", "invalid id in target \"$x\""),
            ("", "empty target"),
        ] {
            let err = h.attach(9, Some(target)).unwrap_err();
            assert_eq!(err.to_string(), error, "{target:?}");
        }
    }

    #[test]
    fn a_message_is_laid_out_for_the_clamped_width() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.show_message(1, "hi");
        let resize = Command::ResizeClient {
            client: ClientId(1),
            size: Size { cols: 0, rows: 24 },
        };
        h.run(human(1), resize).unwrap();
        let entry = &h.state.clients[&ClientId(1)];
        assert_eq!(entry.size.cols, 1);
        assert_eq!(entry.message.as_ref().unwrap().cells.len(), 1);
    }

    #[test]
    fn a_detach_names_the_session_as_it_is_then() {
        let switch = Command::show_session(ClientId(1), SessionId(1));
        let rename = Command::RenameSession {
            session: SessionId(0),
            name: "c".into(),
        };
        for (before, name) in [(None, "a"), (Some(switch), "b"), (Some(rename), "c")] {
            let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
            h.create(Some("b"));
            if let Some(command) = before {
                h.run(human(1), command).unwrap();
            }
            drain(&mut rx);
            h.detach(1);
            let detached = ServerMessage::Detached {
                reason: DetachReason::Requested {
                    session: name.into(),
                },
            };
            let told = drain(&mut rx);
            assert!(told.contains(&detached), "{name}: {told:?}");
        }
    }

    #[test]
    fn removing_attached_client_detaches_it() {
        let (mut h, _rxs) = Harness::viewed_twice(Size::new(40, 10));
        h.requests(0);
        h.state.remove_client(ClientId(2));
        h.settle();
        assert_eq!(h.requests(0), [PaneRequest::Resize(Size::new(80, 24))]);
        assert!(h.state.locate(PaneId(0)).is_some());
        assert!(!h.state.is_empty());
        h.state.remove_client(ClientId(1));
        h.state.remove_client(ClientId(1));
        assert!(!h.state.is_empty());
        h.state.remove_session(SessionId(0));
        assert!(h.state.is_empty());
    }

    #[test]
    fn dispatch_denies_agent_detach_in_safe_mode() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 80, 24);
        let detach = Command::DetachClient {
            client: ClientId(1),
            from: None,
        };
        assert!(matches!(
            h.run(agent(7), detach),
            Err(CommandError::Denied(_))
        ));
    }
}
