//! Text a pane's program puts on the clipboard with OSC 52.

use flummux_config::SetClipboard;

use super::State;
use crate::model::PaneId;

impl State {
    /// Takes `text`, which `pane`'s program put on the clipboard. Only under
    /// `set-clipboard = "on"`: it becomes the newest automatic buffer,
    /// written by no agent, and goes to the host clipboard of every client
    /// attached to the pane's session whose active window holds the pane.
    /// Otherwise it is dropped.
    pub(super) fn pane_clipboard(&mut self, pane: PaneId, text: String) {
        if self.config.buffers.clipboard != SetClipboard::On {
            return;
        }
        let Some(loc) = self.locate(pane) else {
            return;
        };
        let name = match self.buffers.add(text, None, self.config.buffers.limit) {
            Ok(Some(name)) => name,
            Ok(None) => return,
            Err(e) => {
                tracing::debug!(%pane, error = %e, "clipboard from a pane dropped");
                return;
            }
        };
        let shown = self
            .sessions
            .get(&loc.session)
            .is_some_and(|session| session.active == loc.window);
        if !shown {
            return;
        }
        let Some(buffer) = self.buffers.find(&name) else {
            return;
        };
        for client in self.clients_attached_to(loc.session) {
            self.send_clipboard(client, &buffer.text);
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_config::SetClipboard;

    use super::super::buffers::tests::{clipboards, list, names};
    use super::super::harness::{Harness, INPUT_BACKLOG, P0, PaneId, drain};
    use crate::outbox::OutboxReceiver;

    /// An OSC 52 putting `hi` on the clipboard.
    const HI: &[u8] = b"\x1b]52;c;aGk=\x07";

    /// Clients 1 and 2 attached to the person's sessions `a` (`$0`, holding
    /// `%0`) and `b` (`$1`), under `set-clipboard = clipboard`, with every
    /// message so far drained.
    fn two_sessions(clipboard: SetClipboard) -> (Harness, [OutboxReceiver; 2]) {
        let mut h = Harness::with_options(|options| options.set_clipboard = clipboard);
        let mut rxs = [h.client(1, 80, 24), h.client(2, 80, 24)];
        h.create(Some("a"));
        h.create(Some("b"));
        h.attach(1, Some("a")).unwrap();
        h.attach(2, Some("b")).unwrap();
        h.settle();
        for rx in &mut rxs {
            drain(rx);
        }
        (h, rxs)
    }

    #[test]
    fn pane_osc52_is_ignored_by_default() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        drain(&mut rx);
        h.state.pane_output(P0, HI);
        assert_eq!(clipboards(drain(&mut rx)), [] as [&str; 0]);
        assert_eq!(list(&mut h), []);
        for clipboard in [SetClipboard::External, SetClipboard::Off] {
            let (mut h, [mut rx, _]) = two_sessions(clipboard);
            h.state.pane_output(P0, HI);
            assert_eq!(clipboards(drain(&mut rx)), [] as [&str; 0]);
            assert_eq!(list(&mut h), [], "{clipboard:?}");
        }
    }

    #[test]
    fn pane_osc52_under_on_adds_a_buffer_and_reaches_the_viewers() {
        let (mut h, [mut viewer, mut elsewhere]) = two_sessions(SetClipboard::On);
        h.state.pane_output(P0, HI);
        assert_eq!(clipboards(drain(&mut viewer)), ["hi"]);
        assert_eq!(clipboards(drain(&mut elsewhere)), [] as [&str; 0]);
        let rows = list(&mut h);
        assert_eq!(
            (rows[0].name.as_str(), rows[0].sample.as_str()),
            ("buffer0", "hi")
        );
        assert!(rows[0].automatic && rows[0].writer.is_none());

        h.new_window(0, true);
        drain(&mut viewer);
        h.state.pane_output(P0, b"\x1b]52;c;dHdv\x07");
        assert_eq!(clipboards(drain(&mut viewer)), [] as [&str; 0]);
        assert_eq!(names(&mut h), ["buffer1", "buffer0"]);
    }

    #[test]
    fn pane_osc52_under_on_from_an_agents_pane_is_not_the_agents() {
        let (mut h, [mut viewer, _]) = two_sessions(SetClipboard::On);
        let pane = h.agent_split(7, 0);
        drain(&mut viewer);
        h.state.pane_output(pane, HI);
        assert_eq!(clipboards(drain(&mut viewer)), ["hi"]);
        let rows = list(&mut h);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].writer, None);
        assert_ne!(pane, PaneId(0));
    }
}
