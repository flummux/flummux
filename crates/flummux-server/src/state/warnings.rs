//! Showing the configuration's warnings to the person: a message that
//! lasts until a key, and the notices built from it.

use super::State;
use crate::command::{CommandError, Outcome};
use crate::model::ClientId;

/// `lead` (if any) followed by `warning: W` for each warning, joined by
/// `"; "`.
pub(super) fn notice(lead: Option<&str>, warnings: &[String]) -> String {
    let parts = lead
        .map(str::to_owned)
        .into_iter()
        .chain(warnings.iter().map(|warning| format!("warning: {warning}")));
    parts.collect::<Vec<_>>().join("; ")
}

impl State {
    /// Shows `text` to `client` as [`State::display_message`] does, but it
    /// stays, on the row or in a box, until the client types a key,
    /// whatever `display-time` is.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is not connected.
    pub(in crate::state) fn display_lasting(
        &mut self,
        client: ClientId,
        text: String,
    ) -> Result<Outcome, CommandError> {
        self.display_message_for(client, text, None)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use flummux_protocol::Size;

    use super::super::harness::{Harness, INPUT_BACKLOG};
    use super::*;
    use crate::model::ClientId;

    const LONG: &str = "0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789";

    fn row(h: &Harness, n: u64) -> Option<(String, Option<Instant>)> {
        let message = h.state.clients.get(&ClientId(n))?.message.as_ref()?;
        Some((message.text(), message.expiry))
    }

    fn boxed(h: &Harness, n: u64) -> Option<(String, Option<Duration>)> {
        let float = &h.state.clients.get(&ClientId(n))?.floats.shown()?.float;
        Some((float.content.body.clone(), float.lasts))
    }

    #[test]
    fn notice_joins_the_lead_and_each_warning() {
        let warnings = ["a".to_owned(), "b".to_owned()];
        assert_eq!(
            notice(Some("Reloaded /c.toml"), &warnings),
            "Reloaded /c.toml; warning: a; warning: b"
        );
        assert_eq!(notice(None, &warnings[..1]), "warning: a");
    }

    #[test]
    fn a_lasting_message_on_the_row_waits_for_a_key() {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(200, 24));
        h.state.display_message(ClientId(1), "plain".into()).unwrap();
        assert!(row(&h, 1).unwrap().1.is_some(), "display-time applies to a plain message");
        h.state.display_lasting(ClientId(1), "warning: x".into()).unwrap();
        assert_eq!(row(&h, 1), Some(("warning: x".to_owned(), None)));
        h.press(1, b"x");
        assert_eq!(row(&h, 1), None);
    }

    #[test]
    fn a_lasting_message_too_wide_for_the_row_is_a_box_that_waits_for_a_key() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.display_lasting(ClientId(1), LONG.into()).unwrap();
        assert_eq!(boxed(&h, 1), Some((LONG.to_owned(), None)));
    }

    #[test]
    fn a_lasting_box_that_cannot_show_falls_back_to_a_lasting_row() {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(20, 5));
        h.state.display_lasting(ClientId(1), LONG.into()).unwrap();
        assert_eq!(boxed(&h, 1), None);
        assert_eq!(row(&h, 1).map(|(_, expiry)| expiry), Some(None));
    }
}
