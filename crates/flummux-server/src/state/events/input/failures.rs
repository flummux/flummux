//! What failed in one read of a client's input, and which of it is shown.

use crate::command::CommandError;
use crate::model::{ClientId, PaneId};

/// The failures of one read's actions, kept until every action has run.
#[derive(Default)]
pub(super) struct Failures {
    /// The last bound key's failure.
    failed_key: Option<CommandError>,
    /// The first busy pane that refused typing.
    refused: Option<PaneId>,
    /// The last other failure to forward typing.
    lost: Option<CommandError>,
}

impl Failures {
    /// Keeps `err`, the failure of `client`'s key when `is_key`, else of its
    /// typing, logging the failure it replaces.
    pub(super) fn note(&mut self, client: ClientId, err: CommandError, is_key: bool) {
        if is_key {
            if let Some(replaced) = self.failed_key.replace(err) {
                tracing::debug!(%client, "key press failed: {replaced}");
            }
        } else if let (CommandError::PaneBusy(pane), None) = (&err, self.refused) {
            self.refused = Some(*pane);
        } else if let Some(dropped) = self.lost.replace(err) {
            tracing::debug!(%client, "key press failed: {dropped}");
        }
    }

    /// The failure to show on `client`'s screen, the last key's else a busy
    /// pane's refusal, and the failure to return when none is shown, with
    /// the rest logged.
    pub(super) fn settle(self, client: ClientId) -> (Option<CommandError>, Option<CommandError>) {
        let busy = self.refused.map(CommandError::PaneBusy);
        if let (Some(_), Some(busy)) = (&self.failed_key, &busy) {
            tracing::debug!(%client, "key press failed: {busy}");
        }
        let shown = self.failed_key.or(busy);
        if let (Some(_), Some(lost)) = (&shown, &self.lost) {
            tracing::debug!(%client, "key press failed: {lost}");
        }
        (shown, self.lost)
    }
}
