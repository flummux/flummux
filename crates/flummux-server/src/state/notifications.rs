//! Telling the person outside flummux that an agent waits or has finished.

use flummux_config::{NotificationTerminal, NotificationWhen};

use super::State;

impl State {
    /// Whether clients' terminals are to report their focus: for the panes
    /// that ask, while `focus-events` is on, or to hold notifications back,
    /// while there is a way to send one and focus decides whether it is sent.
    /// The latter waits for the first agent to connect, since asking has
    /// every byte typed decoded, which someone without agents need not pay
    /// for.
    pub(super) fn host_reports_focus(&self) -> bool {
        let options = &self.config.notifications;
        let any_way = options.bell
            || options.terminal != NotificationTerminal::Off
            || !options.command.is_empty();
        self.config.keys.focus_events()
            || (self.next_agent > 0 && any_way && options.when == NotificationWhen::Unfocused)
    }
}
