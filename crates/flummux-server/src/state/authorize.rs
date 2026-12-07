//! Asking the policy whether an actor may run a command: what the command
//! touches, whose panes those are, and which side effects it has.

use super::State;
use crate::command::{Actor, Command, CommandError, CommandTarget};
use crate::model::{AgentId, Pane, PaneId, SessionId, Window, WindowId};
use crate::policy::{self, PaneOwner};

impl State {
    /// Refuses `cmd` unless `actor` may run it: its own kind on the panes it
    /// alters (every pane inside a session or window it kills or renames),
    /// then the focus move it makes, then the unzoom that splitting,
    /// resizing, killing or breaking out a pane causes, then the panes it
    /// adds. The only place the server asks `policy`.
    ///
    /// # Errors
    ///
    /// [`CommandError::Denied`] with the first refusal.
    pub(super) fn authorize(&self, actor: &Actor, cmd: &Command) -> Result<(), CommandError> {
        let policy = &self.config.policy;
        policy::check(policy, actor, cmd.kind(), self.target_owner(cmd))
            .map_err(CommandError::Denied)?;
        if let Some(kind) = cmd.focus_kind() {
            policy::check(policy, actor, kind, None).map_err(CommandError::Denied)?;
        }
        if let Some(zoomed) = self.unzoom_owner(cmd) {
            policy::check_unzoom(policy, actor, zoomed).map_err(CommandError::Denied)?;
        }
        if let Actor::Agent { id, .. } = actor
            && policy::creates_pane(cmd.kind())
        {
            policy::check_pane_limit(policy, actor, cmd.kind(), self.panes_owned_by(*id))
                .map_err(CommandError::Denied)?;
        }
        Ok(())
    }

    /// Who created the zoomed pane `cmd` would unzoom: the commands that
    /// unzoom their window, in a window that is zoomed.
    fn unzoom_owner(&self, cmd: &Command) -> Option<PaneOwner> {
        let (Command::SplitPane { pane, .. }
        | Command::ResizePane { pane, .. }
        | Command::KillPane { pane }
        | Command::BreakPane { pane, .. }) = cmd
        else {
            return None;
        };
        let window = self.window(self.locate(*pane)?)?;
        window.zoomed.then(|| self.owner_of(window.active))
    }

    /// Who created every pane `cmd` alters, for the kinds whose policy
    /// depends on it. There are three paths: a command whose
    /// [`Command::target`] is a pane is judged by that pane's owner,
    /// `ZoomPane`, whose target is a window, by [`Self::zoom_owner`] of the
    /// panes the zoom changes, and the session and window kills and renames
    /// by [`Self::session_owner`] or [`Self::window_owner`] of every pane
    /// inside. A split has no owner here, because the pane it splits is not
    /// altered.
    fn target_owner(&self, cmd: &Command) -> Option<PaneOwner> {
        match (cmd, cmd.target()) {
            (Command::SplitPane { .. }, _) => None,
            (Command::ZoomPane { window }, _) => Some(self.zoom_owner(*window)),
            (Command::KillSession { session } | Command::RenameSession { session, .. }, _) => {
                Some(self.session_owner(*session))
            }
            (Command::KillWindow { window } | Command::RenameWindow { window, .. }, _) => {
                Some(self.window_owner(*window))
            }
            (_, Some(CommandTarget::Pane(pane))) => Some(self.owner_of(pane)),
            _ => None,
        }
    }

    /// Who created every pane that zooming `window` changes. Zooming out
    /// changes the zoomed pane, and zooming in hides every pane but the
    /// active one. A window with one pane, which zooming leaves as it is,
    /// is judged by that pane.
    fn zoom_owner(&self, window: WindowId) -> PaneOwner {
        let Some(found) = self.find_window(window) else {
            return PaneOwner(None);
        };
        if found.zoomed || found.panes.len() < 2 {
            return self.owner_of(found.active);
        }
        sole_owner(found.panes.values().filter(|pane| pane.id != found.active))
    }

    /// Who created every pane of `window`; unowned when it does not exist.
    fn window_owner(&self, window: WindowId) -> PaneOwner {
        self.find_window(window)
            .map_or(PaneOwner(None), |found| sole_owner(found.panes.values()))
    }

    /// Who created every pane of every window of `session`; unowned when it
    /// does not exist.
    fn session_owner(&self, session: SessionId) -> PaneOwner {
        self.sessions
            .get(&session)
            .map_or(PaneOwner(None), |found| {
                sole_owner(
                    found
                        .windows
                        .values()
                        .flat_map(|window| window.panes.values()),
                )
            })
    }

    /// Window `id`, in whichever session holds it.
    fn find_window(&self, id: WindowId) -> Option<&Window> {
        self.sessions
            .values()
            .find_map(|session| session.windows.get(&id))
    }

    /// How many live panes, in every session, `agent` created.
    fn panes_owned_by(&self, agent: AgentId) -> usize {
        self.sessions
            .values()
            .flat_map(|session| session.windows.values())
            .flat_map(|window| window.panes.values())
            .filter(|pane| pane.owner == Some(agent))
            .count()
    }

    /// Who owns `pane`; unowned when it does not exist, so an agent probing
    /// unknown ids is refused by policy rather than told what exists.
    fn owner_of(&self, pane: PaneId) -> PaneOwner {
        let owner = self
            .locate(pane)
            .and_then(|loc| self.window(loc)?.panes.get(&pane)?.owner);
        PaneOwner(owner)
    }
}

/// The agent that created every one of `panes`; unowned when there are none,
/// a person created one, or two agents did.
fn sole_owner<'a>(mut panes: impl Iterator<Item = &'a Pane>) -> PaneOwner {
    let first = panes.next().and_then(|pane| pane.owner);
    PaneOwner(first.filter(|agent| panes.all(|pane| pane.owner == Some(*agent))))
}
