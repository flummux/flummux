//! Setting the options a session holds of its own.

use super::State;
use crate::command::{CommandError, Outcome};
use crate::model::SessionId;

impl State {
    /// Sets the option `name` of `session` to `value`, or unsets it when
    /// `value` is `None`.
    pub(super) fn set_option(
        &mut self,
        session: SessionId,
        name: &str,
        value: Option<String>,
    ) -> Result<Outcome, CommandError> {
        let options = &mut self.session_mut(session)?.options;
        match value {
            Some(value) => options.set(name, value)?,
            None => options.unset(name)?,
        }
        Ok(Outcome::OptionSet)
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Command, Harness, human};
    use crate::command::Outcome;
    use crate::model::SessionId;
    use crate::outbox::OutboxReceiver;
    use crate::testing::config_from;

    /// Sets the option `name` of session `$session` to `value`, or unsets it.
    fn set(session: u32, name: &str, value: Option<&str>) -> Command {
        Command::SetOption {
            session: SessionId(session),
            name: name.into(),
            value: value.map(str::to_owned),
        }
    }

    /// The value of `@x` that formats read for session `$n`.
    fn x(h: &Harness, n: u32) -> Option<&str> {
        h.state.user_values(SessionId(n)).text("x")
    }

    /// A person's sessions `$0`, whose own `@x` is `own`, and `$1`, with none.
    fn one_session_with_its_own() -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::client_and_a_and_b();
        let done = h.run(human(1), set(0, "@x", Some("own")));
        assert_eq!(done.ok(), Some(Outcome::OptionSet));
        (h, rx)
    }

    /// Loads a configuration whose `@x` is `value`.
    fn configure(h: &mut Harness, value: &str) {
        let config = format!("[user-options]\nx = \"{value}\"");
        h.state.apply_config(config_from(&config));
    }

    #[test]
    fn an_option_is_one_sessions_until_it_is_unset() {
        let (mut h, _rx) = one_session_with_its_own();
        configure(&mut h, "config");
        assert_eq!((x(&h, 0), x(&h, 1)), (Some("own"), Some("config")));
        h.run(human(1), set(0, "@x", Some(""))).unwrap();
        assert_eq!(x(&h, 0), Some(""));
        for _ in 0..2 {
            h.run(human(1), set(0, "@x", None)).unwrap();
            assert_eq!(x(&h, 0), Some("config"));
        }
        let missing = h.run(human(1), set(9, "@x", Some("1"))).unwrap_err();
        assert_eq!(missing.to_string(), "can't find session: $9");
    }

    #[test]
    fn a_refused_option_says_why_and_changes_nothing() {
        let (mut h, _rx) = one_session_with_its_own();
        let long = "v".repeat(1025);
        for (name, value, message) in [
            (
                "x",
                None,
                r#"set-option cannot set "x" (a user option is written @name)"#,
            ),
            (
                "@x",
                Some(long.as_str()),
                "the value of @x is longer than 1024 bytes",
            ),
        ] {
            let refused = h.run(human(1), set(0, name, value)).unwrap_err();
            assert_eq!(refused.to_string(), message);
            assert_eq!(x(&h, 0), Some("own"));
        }
    }

    #[test]
    fn a_reload_keeps_a_sessions_options_and_changes_what_shows_under_them() {
        let (mut h, _rx) = one_session_with_its_own();
        assert_eq!(x(&h, 1), None);
        configure(&mut h, "new");
        assert_eq!((x(&h, 0), x(&h, 1)), (Some("own"), Some("new")));
        h.run(human(1), set(0, "@x", None)).unwrap();
        assert_eq!(x(&h, 0), Some("new"));
    }

    #[test]
    fn options_follow_a_rename_and_go_with_the_session() {
        let (mut h, _rx) = one_session_with_its_own();
        let session = SessionId(0);
        let rename = Command::RenameSession {
            session,
            name: "c".into(),
        };
        h.run(human(1), rename).unwrap();
        assert_eq!(x(&h, 0), Some("own"));
        h.run(human(1), Command::KillSession { session }).unwrap();
        h.create(Some("c"));
        assert_eq!((x(&h, 0), x(&h, 2)), (None, None));
    }
}
