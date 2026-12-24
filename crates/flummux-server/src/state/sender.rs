//! Whose command line a client's is: its process, matched to the panes agents
//! made and to the agents that run in panes.

use super::State;
use crate::model::{ClientId, Pane};
use crate::peer::{Lineage, Sender};

impl State {
    /// Who sends what `client` asks on the command line, told by the process
    /// behind its connection and never by the pane it names, which a program
    /// may choose. Not meant for an agent's own connection, whose requests
    /// are no command lines.
    pub(super) fn sender(&self, client: ClientId) -> Sender {
        let peer = self
            .clients
            .get(&client)
            .and_then(|entry| entry.peer.as_ref());
        if let Some(placed) = peer.and_then(|peer| self.place(peer)) {
            return placed;
        }
        if self.has_agents_in_panes() && peer.is_none_or(|peer| self.may_be_starting(peer)) {
            return Sender::Unknown;
        }
        Sender::Person
    }

    /// The agent's pane `peer` runs in, else the agent it belongs to, if
    /// either is known.
    fn place(&self, peer: &Lineage) -> Option<Sender> {
        let in_pane = self.panes().find_map(|pane| {
            let agent = pane.owner?;
            let program = program_of(pane);
            let runs_it = program.is_some() && [peer.child, peer.session].contains(&program);
            runs_it.then_some(Sender::OwnedPane {
                pane: pane.id,
                agent,
            })
        });
        in_pane.or_else(|| {
            let mut seats = self.seats();
            let its = seats.find(|seat| {
                seat.root
                    .is_some_and(|root| peer.pids.contains(&root) || peer.session == Some(root))
            })?;
            Some(Sender::Agent(its.id))
        })
    }

    /// Whether an agent made a pane that is still there, or runs in one.
    fn has_agents_in_panes(&self) -> bool {
        self.panes().any(|pane| pane.owner.is_some())
            || self.seats().any(|seat| seat.root.is_some())
    }

    /// Whether `peer` may run in an agent's pane whose program has started
    /// before the state has heard so: a pane program that is no known pane's
    /// is above it while such a pane starts.
    fn may_be_starting(&self, peer: &Lineage) -> bool {
        peer.child.is_some()
            && self.panes().all(|pane| program_of(pane) != peer.child)
            && self
                .panes()
                .any(|pane| pane.starting && pane.owner.is_some())
    }
}

/// The pid of the program `pane` runs, once its start is known.
fn program_of(pane: &Pane) -> Option<u32> {
    pane.handle.probe.as_deref()?.pid()
}
