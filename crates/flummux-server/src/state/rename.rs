//! Renaming sessions and windows, and the rules the names follow.
//!
//! A session's name follows the rules of `new-session -s`. A window's name
//! follows the rules every name a person gives follows ([`is_safe_name`]),
//! but may hold `:` and `.` and need not be unique, since no target or
//! attach names a window by it. A name that breaks the rules is refused,
//! never filtered or cut short, so what is set is exactly what was asked
//! for.

use super::State;
use super::sessions::is_safe_name;
use crate::command::{CommandError, Outcome};
use crate::model::{SessionId, WindowId};

impl State {
    /// Names `session` `name`. Its own name is accepted as it is.
    pub(super) fn rename_session(
        &mut self,
        session: SessionId,
        name: String,
    ) -> Result<Outcome, CommandError> {
        if self.session(session)?.name == name {
            return Ok(Outcome::SessionRenamed);
        }
        let name = self.validate_name(name)?;
        self.session_mut(session)?.name = name;
        Ok(Outcome::SessionRenamed)
    }

    /// Names `window` `name`.
    pub(super) fn rename_window(
        &mut self,
        window: WindowId,
        name: String,
    ) -> Result<Outcome, CommandError> {
        let (_, found) = self.window_by_id_mut(window)?;
        if !is_safe_name(&name) {
            return Err(CommandError::InvalidWindowName(name));
        }
        found.name = name;
        found.automatic = false;
        found.name_due = None;
        Ok(Outcome::WindowRenamed)
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Command, Harness, INPUT_BACKLOG, WindowId, human};
    use crate::command::{CommandError, Outcome};
    use crate::model::SessionId;

    fn rename_session(session: u32, name: &str) -> Command {
        Command::RenameSession {
            session: SessionId(session),
            name: name.into(),
        }
    }

    fn rename_window(window: u32, name: &str) -> Command {
        Command::RenameWindow {
            window: WindowId(window),
            name: name.into(),
        }
    }

    #[test]
    fn rename_session_follows_the_new_session_rules() {
        let (mut h, _rx) = Harness::client_and_a_and_b();
        let renamed = h.run(human(1), rename_session(0, "c"));
        assert_eq!(renamed.ok(), Some(Outcome::SessionRenamed));
        let Ok(Outcome::Attached { session, .. }) = h.attach(1, Some("c")) else {
            panic!("expected the renamed session to be found");
        };
        assert_eq!(session, SessionId(0));
        let again = h.run(human(1), rename_session(0, "c"));
        assert_eq!(again.ok(), Some(Outcome::SessionRenamed));

        let mut error = |cmd: Command| h.run(human(1), cmd).unwrap_err();
        let taken = error(rename_session(0, "b"));
        assert_eq!(taken.to_string(), "duplicate session: b");
        for bad in ["", "a:b", "a.b", "a\x1b[2J", "a\u{202e}b", &"x".repeat(65)] {
            let refused = error(rename_session(0, bad));
            assert!(
                matches!(&refused, CommandError::InvalidSessionName(name) if name == bad),
                "{bad:?}: {refused:?}"
            );
        }
        let missing = error(rename_session(9, "d"));
        assert_eq!(missing.to_string(), "can't find session: $9");
        assert_eq!(h.session(0).name, "c");
    }

    #[test]
    fn rename_window_follows_the_session_name_rules() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        for name in ["build 2", "app.rs:12", "🙂", &"é".repeat(32)] {
            let renamed = h.run(human(1), rename_window(0, name));
            assert_eq!(renamed.ok(), Some(Outcome::WindowRenamed), "{name:?}");
            assert_eq!(h.window_of(0).name, name);
        }
        let (window, pane) = h.new_window(0, false);
        for id in [0, window.0] {
            let renamed = h.run(human(1), rename_window(id, "same"));
            assert_eq!(renamed.ok(), Some(Outcome::WindowRenamed));
        }
        assert_eq!(h.window_of(pane.0).name, "same");

        let mut error = |cmd: Command| h.run(human(1), cmd).unwrap_err();
        for bad in [
            "",
            "a\x1b[2J",
            "a\tb",
            "a\u{202e}b",
            "a\u{200b}b",
            &"x".repeat(65),
            &"é".repeat(33),
        ] {
            let refused = error(rename_window(0, bad));
            assert!(
                matches!(&refused, CommandError::InvalidWindowName(name) if name == bad),
                "{bad:?}: {refused:?}"
            );
        }
        let shown = error(rename_window(0, "a\u{202e}b"));
        assert_eq!(shown.to_string(), r#"invalid window name: "a\u{202e}b""#);
        let missing = error(rename_window(9, "w"));
        assert_eq!(missing.to_string(), "can't find window: @9");
        assert_eq!(h.window_of(0).name, "same");
    }
}
