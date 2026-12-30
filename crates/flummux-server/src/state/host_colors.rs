//! The colours of clients' terminals, which panes are told when they ask for
//! theirs.

use flummux_protocol::HostColors;

use super::State;
use crate::model::{ClientId, SessionId};

impl State {
    /// Records the colours of a client's terminal, which its panes are told
    /// from their next output on. Like [`State::set_erase`], this is a fact
    /// about the sender's own terminal, so it is no command.
    pub(crate) fn set_host_colors(&mut self, client: ClientId, colors: HostColors) {
        if let Some(entry) = self.clients.get_mut(&client) {
            entry.host_colors = colors;
        }
    }

    /// The colours the panes of `session` are told: each, on its own, from the
    /// client that connected first of those attached to it that know it.
    pub(super) fn session_colors(&self, session: SessionId) -> HostColors {
        let first = |color: fn(HostColors) -> Option<[u8; 3]>| {
            self.clients
                .iter()
                .filter(|(_, entry)| entry.attached == Some(session))
                .filter_map(|(&id, entry)| Some((id, color(entry.host_colors)?)))
                .min()
                .map(|(_, rgb)| rgb)
        };
        HostColors {
            fg: first(|colors| colors.fg),
            bg: first(|colors| colors.bg),
        }
    }
}

#[cfg(test)]
mod tests {
    use flummux_protocol::{HostColors, Size};

    use super::super::harness::{Harness, P0};
    use crate::model::ClientId;

    /// What `%0` is answered when it asks for both colours.
    fn asked(h: &mut Harness) -> String {
        h.state.pane_output(P0, b"\x1b]10;?\x07\x1b]11;?\x07");
        String::from_utf8(h.typed(0).concat()).unwrap()
    }

    #[test]
    fn the_first_client_that_knows_a_colour_gives_it() {
        let (mut h, _rxs) = Harness::viewed_twice(Size::new(80, 24));
        assert_eq!(asked(&mut h), "", "nobody has told a colour");
        let both = HostColors {
            fg: Some([2; 3]),
            bg: Some([2; 3]),
        };
        h.state.set_host_colors(ClientId(2), both);
        let background = HostColors {
            fg: None,
            bg: Some([1; 3]),
        };
        h.state.set_host_colors(ClientId(1), background);
        let mixed = "\x1b]10;rgb:0202/0202/0202\x07\x1b]11;rgb:0101/0101/0101\x07";
        assert_eq!(asked(&mut h), mixed);
        h.detach(1);
        let second = "\x1b]10;rgb:0202/0202/0202\x07\x1b]11;rgb:0202/0202/0202\x07";
        assert_eq!(asked(&mut h), second);
        h.detach(2);
        assert_eq!(asked(&mut h), "", "no client is attached");
        h.attach(1, Some("a")).unwrap();
        let first = "\x1b]11;rgb:0101/0101/0101\x07";
        assert_eq!(asked(&mut h), first, "attached again");
    }

    #[test]
    fn a_client_of_another_session_gives_no_colour() {
        let (mut h, _rxs) = Harness::viewed_twice(Size::new(80, 24));
        let known = HostColors {
            fg: Some([1; 3]),
            bg: None,
        };
        h.state.set_host_colors(ClientId(1), known);
        h.create(Some("b"));
        h.attach(1, Some("b")).unwrap();
        assert_eq!(asked(&mut h), "");
        h.attach(1, Some("a")).unwrap();
        assert_eq!(asked(&mut h), "\x1b]10;rgb:0101/0101/0101\x07");
    }
}
