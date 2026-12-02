//! Typing into panes.

use tokio::sync::mpsc::error::TrySendError;

use super::State;
use crate::command::{CommandError, Outcome};
use crate::model::PaneId;
use crate::pty::PaneRequest;

impl State {
    pub(super) fn send_input(
        &mut self,
        pane: PaneId,
        bytes: Vec<u8>,
    ) -> Result<Outcome, CommandError> {
        let target = self
            .pane_mut(pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        match target.handle.tx.try_send(PaneRequest::Write(bytes)) {
            Ok(()) => Ok(Outcome::InputSent),
            Err(TrySendError::Full(_)) => Err(CommandError::PaneBusy(pane)),
            Err(TrySendError::Closed(_)) => Err(CommandError::PaneNotFound(pane)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::harness::{Harness, human, type_into};
    use super::*;
    use crate::policy::Policy;

    #[test]
    fn send_input_writes_to_pane() {
        let mut h = Harness::safe();
        h.create(None);
        assert!(matches!(
            h.run(human(0), type_into(0)),
            Ok(Outcome::InputSent)
        ));
        assert_eq!(h.requests(0), [PaneRequest::Write(b"x".to_vec())]);
        assert!(matches!(
            h.run(human(0), type_into(5)),
            Err(CommandError::PaneNotFound(PaneId(5)))
        ));
    }

    #[test]
    fn full_pane_queue_is_pane_busy_not_a_panic() {
        let mut h = Harness::new(Policy::safe(), 1);
        h.create(None);
        h.run(human(0), type_into(0)).unwrap();
        assert!(matches!(
            h.run(human(0), type_into(0)),
            Err(CommandError::PaneBusy(PaneId(0)))
        ));
        h.receivers.lock().unwrap().clear();
        assert!(matches!(
            h.run(human(0), type_into(0)),
            Err(CommandError::PaneNotFound(PaneId(0)))
        ));
    }
}
