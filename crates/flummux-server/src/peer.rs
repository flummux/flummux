//! What the kernel says about the process behind a connection, and who that
//! can make its sender.

use flummux_pty::process_parent;
use rustix::process::{Pid, getpgid, getsid};
use tokio::net::UnixStream;

use crate::model::{AgentId, PaneId};

/// The most parents a process is followed through. A chain this long is not a
/// real one: it was read while processes ended and their pids were given out
/// again.
const MAX_ANCESTORS: usize = 1024;

/// Where a process stands among its parents, as it was when read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lineage {
    /// The process, then its parent, that one's parent and so on, without the
    /// server or init. It ends early at a parent that cannot be read.
    pub(crate) pids: Vec<u32>,
    /// The process's session.
    pub(crate) session: Option<u32>,
    /// The child of the server the process is or descends from, if that child
    /// leads a session, as the program of a pane does.
    pub(crate) child: Option<u32>,
    /// The process an agent's processes all descend from, if this one is the
    /// bridge of an agent in a pane: the job of the pane's shell the bridge is
    /// in, or the pane's program when that is no shell with job control.
    pub(crate) root: Option<u32>,
}

/// Who sends a command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sender {
    /// A person, as far as can be told.
    Person,
    /// A process in a pane an agent made.
    OwnedPane {
        /// The pane.
        pane: PaneId,
        /// The agent that made it, which may have gone since.
        agent: AgentId,
    },
    /// A process of a connected agent, in the pane the agent runs in.
    Agent(AgentId),
    /// It cannot be told, and it may be an agent's.
    Unknown,
}

impl Lineage {
    /// The lineage of the process at the other end of `stream`, or `None`
    /// when it is gone or the kernel does not name it.
    pub(crate) fn of_peer(stream: &UnixStream) -> Option<Lineage> {
        let cred = stream
            .peer_cred()
            .inspect_err(|err| tracing::debug!(%err, "a peer has no credentials"))
            .ok()?;
        let lineage = cred
            .pid()
            .and_then(|pid| u32::try_from(pid).ok())
            .and_then(|pid| trace(pid, std::process::id(), &Kernel));
        if lineage.is_none() {
            tracing::debug!(pid = cred.pid(), "a peer's process cannot be read");
        }
        lineage
    }
}

/// What [`trace`] asks about processes. Each answer is `None` when there is no
/// such process or it cannot be read.
trait Processes {
    /// The parent of the process `pid`.
    fn parent(&self, pid: u32) -> Option<u32>;
    /// The process group of the process `pid`.
    fn group(&self, pid: u32) -> Option<u32>;
    /// The session of the process `pid`.
    fn session(&self, pid: u32) -> Option<u32>;
}

/// The processes of this machine.
struct Kernel;

impl Processes for Kernel {
    fn parent(&self, pid: u32) -> Option<u32> {
        process_parent(pid)
    }

    fn group(&self, pid: u32) -> Option<u32> {
        from_pid(getpgid(Some(to_pid(pid)?)).ok()?)
    }

    fn session(&self, pid: u32) -> Option<u32> {
        from_pid(getsid(Some(to_pid(pid)?)).ok()?)
    }
}

/// `pid` as the kernel calls take it; `None` for 0, which they read as the
/// calling process.
pub(crate) fn to_pid(pid: u32) -> Option<Pid> {
    Pid::from_raw(i32::try_from(pid).ok()?)
}

fn from_pid(pid: Pid) -> Option<u32> {
    u32::try_from(pid.as_raw_nonzero().get()).ok()
}

/// The lineage of `peer`, for the server whose pid is `server`. `None` when
/// there is no such process, or its parents have no end.
fn trace(peer: u32, server: u32, processes: &impl Processes) -> Option<Lineage> {
    let (pids, below_server) = ancestry(peer, server, processes)?;
    let child = below_server.filter(|&pid| processes.session(pid) == Some(pid));
    Some(Lineage {
        session: processes.session(peer),
        root: child.map(|program| agent_root(program, &pids, processes)),
        child,
        pids,
    })
}

/// `peer` and its parents up to the server or init, and the last of them if
/// its parent is the server. `None` as for [`trace`].
fn ancestry(peer: u32, server: u32, processes: &impl Processes) -> Option<(Vec<u32>, Option<u32>)> {
    if peer == 0 {
        return None;
    }
    let mut pids = vec![peer];
    if peer == server {
        return Some((pids, None));
    }
    let mut next = Some(processes.parent(peer)?);
    while let Some(parent) = next {
        // Before the test for init: in a container the server can be pid 1.
        if parent == server {
            let below = pids.last().copied();
            return Some((pids, below));
        }
        if parent <= 1 {
            break;
        }
        if pids.len() > MAX_ANCESTORS {
            return None;
        }
        pids.push(parent);
        next = processes.parent(parent);
    }
    Some((pids, None))
}

/// The root of the agent whose bridge is the first of `pids`, in a pane that
/// runs `program`, the last of them.
///
/// A shell with job control gives each job a process group of its own in the
/// shell's session, so a process just below `program` that has one is a job,
/// and only it and its children are the agent's. Otherwise `program` is the
/// agent's host, or a script that started it. The bridge itself is never a job
/// that stands for the agent: whoever started it is the host.
fn agent_root(program: u32, pids: &[u32], processes: &impl Processes) -> u32 {
    let below = match pids {
        [_bridge, .., below, _program] => *below,
        _ => return program,
    };
    let in_session = processes.session(below) == Some(program);
    let own_group = processes.group(below).is_some_and(|group| group != program);
    if in_session && own_group {
        below
    } else {
        program
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pid of the server, unless a test says otherwise.
    const SERVER: u32 = 100;

    /// A process as `(pid, parent, group, session)`.
    type Row = (u32, u32, u32, u32);

    /// A shell that is a pane's program.
    const SHELL: Row = (200, SERVER, 200, 200);
    /// An agent the person started at the prompt of [`SHELL`].
    const AGENT: Row = (300, 200, 300, 200);

    struct Table<'a>(&'a [Row]);

    impl Table<'_> {
        fn row(&self, pid: u32) -> Option<Row> {
            self.0.iter().copied().find(|row| row.0 == pid)
        }
    }

    impl Processes for Table<'_> {
        fn parent(&self, pid: u32) -> Option<u32> {
            self.row(pid).map(|row| row.1)
        }

        fn group(&self, pid: u32) -> Option<u32> {
            self.row(pid).map(|row| row.2)
        }

        fn session(&self, pid: u32) -> Option<u32> {
            self.row(pid).map(|row| row.3)
        }
    }

    /// The lineage with `pids`, in the session of the first process.
    fn lineage(pids: &[u32], session: u32, child: Option<u32>, root: Option<u32>) -> Lineage {
        Lineage {
            pids: pids.to_vec(),
            session: Some(session),
            child,
            root,
        }
    }

    /// The lineage of `peer` when `rows` are the processes there are.
    fn traced(rows: &[Row], peer: u32) -> Option<Lineage> {
        trace(peer, SERVER, &Table(rows))
    }

    /// Asserts that a bridge the pane's program started, in process group
    /// `group`, has that program as its root.
    #[track_caller]
    fn assert_program_is_root_of_its_child(group: u32) {
        assert_eq!(
            traced(&[SHELL, (400, 200, group, 200)], 400),
            Some(lineage(&[400, 200], 200, Some(200), Some(200)))
        );
    }

    #[test]
    fn a_job_of_a_shell_is_the_agents_root() {
        assert_eq!(
            traced(&[SHELL, AGENT, (400, 300, 300, 200)], 400),
            Some(lineage(&[400, 300, 200], 200, Some(200), Some(300)))
        );
    }

    #[test]
    fn a_tool_shell_in_its_own_session_still_reaches_the_pane() {
        let tools = [(500, 300, 500, 500), (600, 500, 500, 500)];
        assert_eq!(
            traced(&[SHELL, AGENT, tools[0], tools[1]], 600),
            Some(lineage(&[600, 500, 300, 200], 500, Some(200), Some(300)))
        );
    }

    #[test]
    fn a_pane_that_runs_the_agent_is_its_own_root() {
        assert_program_is_root_of_its_child(200);
    }

    #[test]
    fn a_host_that_gives_its_bridge_a_session_is_the_root() {
        assert_eq!(
            traced(&[SHELL, (300, 200, 300, 300), (400, 300, 300, 300)], 400),
            Some(lineage(&[400, 300, 200], 300, Some(200), Some(200)))
        );
    }

    #[test]
    fn a_script_without_job_control_is_the_root() {
        assert_eq!(
            traced(&[SHELL, (300, 200, 200, 200), (400, 300, 200, 200)], 400),
            Some(lineage(&[400, 300, 200], 200, Some(200), Some(200)))
        );
    }

    #[test]
    fn a_bridge_run_from_the_prompt_makes_the_shell_the_root() {
        assert_program_is_root_of_its_child(400);
    }

    #[test]
    fn an_orphan_keeps_its_session() {
        assert_eq!(
            traced(&[SHELL, (500, 1, 500, 200)], 500),
            Some(lineage(&[500], 200, None, None))
        );
    }

    #[test]
    fn a_status_command_is_in_no_pane() {
        assert_eq!(
            traced(&[(700, SERVER, 700, SERVER)], 700),
            Some(lineage(&[700], SERVER, None, None))
        );
    }

    #[test]
    fn a_process_outside_the_server_has_no_child() {
        assert_eq!(
            traced(&[(800, 1, 800, 800)], 800),
            Some(lineage(&[800], 800, None, None))
        );
    }

    #[test]
    fn an_unreadable_ancestor_ends_the_chain() {
        assert_eq!(
            traced(&[(800, 801, 800, 800)], 800),
            Some(lineage(&[800, 801], 800, None, None))
        );
    }

    #[test]
    fn a_server_that_is_pid_1_is_still_found() {
        assert_eq!(
            trace(200, 1, &Table(&[(200, 1, 200, 200)])),
            Some(lineage(&[200], 200, Some(200), Some(200)))
        );
    }

    #[test]
    fn the_server_itself_is_in_no_pane() {
        assert_eq!(
            traced(&[(SERVER, 1, SERVER, SERVER)], SERVER),
            Some(lineage(&[SERVER], SERVER, None, None))
        );
    }

    #[test]
    fn a_peer_that_is_gone_has_no_lineage() {
        assert_eq!(traced(&[SHELL], 900), None);
        assert_eq!(traced(&[SHELL, (0, 0, 0, 0)], 0), None);
    }

    #[test]
    fn a_chain_without_end_has_no_lineage() {
        let circle = [(300, 301, 300, 300), (301, 300, 300, 300)];
        assert_eq!(traced(&circle, 300), None);
    }
}
