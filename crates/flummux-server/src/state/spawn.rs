//! Starting a pane's process: the one path every new pane takes.

use std::path::PathBuf;

use flummux_protocol::Size;

use super::State;
use crate::command::{Actor, CommandError};
use crate::model::{Pane, PaneId, SessionId};
use crate::pty::{PaneHandle, PaneStart, SpawnSpec};
use crate::screen::new_screen;

/// What a pane added to an existing session runs, and where.
pub(super) struct Start {
    /// The program and arguments; the default command when `None`.
    pub(super) command: Option<Vec<String>>,
    /// The working directory; the session's when `None`.
    pub(super) cwd: Option<PathBuf>,
}

impl State {
    /// The id the next pane to start will get.
    pub(super) fn next_pane_id(&self) -> PaneId {
        PaneId(self.next_pane)
    }

    /// Starts a pane for `session` at `size`, in the session's working
    /// directory unless `start` names one.
    pub(super) fn spawn_in(
        &mut self,
        actor: &Actor,
        session: SessionId,
        start: Start,
        size: Size,
    ) -> Result<Pane, CommandError> {
        let session_cwd = self.session(session)?.cwd.clone();
        self.spawn_pane(actor, start.command, start.cwd.or(session_cwd), size)
    }

    /// Starts `command` (the default command when `None`) in `cwd` at `size`,
    /// owned by `actor` if it is an agent. The pane id is used up only when
    /// the process starts.
    pub(super) fn spawn_pane(
        &mut self,
        actor: &Actor,
        command: Option<Vec<String>>,
        cwd: Option<PathBuf>,
        size: Size,
    ) -> Result<Pane, CommandError> {
        let id = self.next_pane_id();
        let mut env = self.pane_env.clone();
        env.push(("TERM".to_owned(), self.config.panes.term.clone()));
        env.push(("FLUMMUX_PANE".to_owned(), id.to_string()));
        let spec = SpawnSpec {
            argv: command.unwrap_or_else(|| self.config.panes.command.clone()),
            cwd,
            env,
        };
        spec.check()?;
        let (mut handle, io) = PaneHandle::starting(size, self.input_backlog);
        let start = PaneStart { pane: id, spec, io };
        handle.probe = Some(self.spawner.spawn(start)?);
        self.next_pane += 1;
        let owner = match actor {
            Actor::Agent { id, .. } => Some(*id),
            Actor::Human { .. } => None,
        };
        Ok(Pane {
            id,
            owner,
            handle,
            screen: new_screen(size, self.config.panes.history),
            size,
            highlight: None,
            sync_since: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::harness::{
        CWD, Command, Harness, INPUT_BACKLOG, P1, Policy, SpawnError, WindowId, agent, denied_kind,
        new_session, new_window, split, type_into,
    };
    use super::*;
    use crate::command::{Axis, CommandKind};

    #[test]
    fn new_session_spawns_default_command_with_pane_env() {
        let h = Harness::with_session();
        let spawned = h.spawned.lock().unwrap();
        let (pane, spec, size) = &spawned[0];
        assert_eq!(*pane, PaneId(0));
        assert_eq!(spec.argv, ["/bin/sh"]);
        assert_eq!(spec.cwd.as_deref(), Some(Path::new(CWD)));
        assert!(spec.env.contains(&("FLUMMUX_PANE".into(), "%0".into())));
        assert!(spec.env.contains(&("FLUMMUX".into(), "sock,1".into())));
        assert_eq!(*size, Size::new(80, 24));
    }

    #[test]
    fn default_terminal_reaches_panes() {
        let mut h = Harness::with_options(|o| o.default_terminal = "tmux-256color".into());
        h.create(None);
        let spawned = h.spawned.lock().unwrap();
        let term: Vec<_> = spawned[0]
            .1
            .env
            .iter()
            .filter(|(k, _)| k == "TERM")
            .collect();
        assert_eq!(term, [&("TERM".to_owned(), "tmux-256color".to_owned())]);
    }

    #[test]
    fn failed_spawn_uses_up_no_ids() {
        let mut h = Harness::safe();
        let Command::NewSession {
            name, cwd, size, ..
        } = new_session(None)
        else {
            unreachable!("new_session builds a NewSession");
        };
        let empty = Command::NewSession {
            name,
            command: Some(Vec::new()),
            cwd,
            size,
        };
        assert!(matches!(
            h.run(agent(1), empty),
            Err(CommandError::Spawn(SpawnError::EmptyCommand))
        ));
        assert!(h.spawned.lock().unwrap().is_empty());
        h.create(None);
        assert_eq!(h.spawned.lock().unwrap()[0].0, PaneId(0));
        let session = h.session(0);
        assert_eq!(session.active, WindowId(0));
    }

    #[test]
    fn agent_created_pane_is_owned_by_agent() {
        let mut h = Harness::safe();
        h.run(agent(7), new_session(None)).unwrap();
        assert!(h.run(agent(7), type_into(0)).is_ok());
        assert!(matches!(
            h.run(agent(8), type_into(0)),
            Err(CommandError::Denied(_))
        ));
    }

    #[test]
    fn an_agent_at_its_pane_limit_creates_nothing_until_it_closes_one() {
        const REASON: &str =
            "agents may not own more panes at once than [agents] pane-limit allows";
        let agents = flummux_config::Agents {
            pane_limit: 2,
            ..flummux_config::Agents::default()
        };
        let mut h = Harness::new(Policy::from_config(&agents).unwrap(), INPUT_BACKLOG);
        h.run(agent(7), new_session(None)).unwrap();
        let second = h.agent_split(7, 0);
        assert_eq!(second, P1);

        for (cmd, kind) in [
            (split(0, Axis::LeftRight, false), CommandKind::SplitPane),
            (new_window(0, false), CommandKind::NewWindow),
            (new_session(Some("x")), CommandKind::NewSession),
        ] {
            let result = h.run(agent(7), cmd);
            assert_eq!(denied_kind(&result), Some(kind));
            assert!(
                matches!(result, Err(CommandError::Denied(d)) if d.reason == REASON),
                "{kind}"
            );
        }
        assert_eq!(h.spawned.lock().unwrap().len(), 2);

        h.agent_split(8, 0);
        h.split(0, Axis::LeftRight, false);

        let kill = Command::KillPane { pane: P1 };
        h.run(agent(7), kill).unwrap();
        h.agent_split(7, 0);
    }
}
