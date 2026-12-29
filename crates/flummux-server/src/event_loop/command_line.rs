//! Commands sent by `flummux <command>` from a shell, rather than typed as
//! keys by an attached client.
//!
//! They run as the human who owns the socket (`Actor::Human`), whatever pane
//! they name. Of `[agents]` only `command-line` concerns them, and it is
//! checked before a command gets here: an agent's process is refused, and
//! nothing of it is parsed (`State::command_line_refusal`).

use flummux_protocol::ServerMessage;

mod listing;
mod output;

pub(super) use self::output::activity_listing;
use self::output::output;
use super::request::human;
use crate::bindings::{Binding, BufferBinding, CommandLineError, parse_args};
use crate::command::{Command, CommandError, Outcome, Requester};
use crate::format::Format;
use crate::model::{ClientId, Focus, PaneId};
use crate::state::{StartReply, State};

/// Why a command line did not run.
#[derive(Debug, thiserror::Error)]
enum CommandLineFailure {
    /// The line is not a command.
    #[error(transparent)]
    Parse(#[from] CommandLineError),
    /// The command ran and failed.
    #[error(transparent)]
    Command(#[from] CommandError),
    /// The command only makes sense for the client that typed it.
    #[error("{0} is not available from the command line")]
    Refused(&'static str),
    /// The command acts on an attached client and there is none.
    #[error("no client attached")]
    NoClient,
}

impl State {
    /// Runs the command line `args` as the human, for the command-line client
    /// `client`, aimed at `pane` or, without one, at the session a person
    /// created or attached to last.
    ///
    /// The result is the reply to send, except for a `source-file`, which
    /// replies once the file has been read, a command that creates a pane or
    /// starts a new process in one, which replies once that process has
    /// started or failed to, and a `list-agent-activity`, which replies once
    /// its text has been written.
    /// A `kill-server`'s reply is queued before the server stops, so it
    /// reaches the client before its connection closes.
    pub(super) fn command_line_request(
        &mut self,
        client: ClientId,
        args: &[String],
        pane: Option<u32>,
    ) -> Option<ServerMessage> {
        let (error, output) = match self.run_command_line(client, args, pane) {
            Ok(Some((Outcome::ReloadQueued, _))) => return None,
            Ok(Some((
                Outcome::PaneCreated { pane }
                | Outcome::WindowCreated { pane, .. }
                | Outcome::PaneRespawned { pane },
                _,
            ))) => {
                self.owe_start_reply(pane, client, StartReply::CommandResult);
                return None;
            }
            Ok(Some((Outcome::AgentActivityListed { rows, dropped }, _))) => {
                self.write_activity(client, rows, dropped);
                return None;
            }
            Ok(Some((outcome, format))) => {
                let user = |session| self.user_values(session);
                let (now, limit) = (self.unix_seconds(), self.output_bytes());
                match output(&outcome, format.as_ref(), &user, now, limit) {
                    Ok(text) => (None, text),
                    Err(err) => (Some(err.to_string()), String::new()),
                }
            }
            Ok(None) => (None, String::new()),
            Err(err) => (Some(err.to_string()), String::new()),
        };
        Some(ServerMessage::CommandResult { error, output })
    }

    /// Runs the command line `args`: its outcome, the last one if it runs
    /// several commands, and the `-F` format its output is written with, or
    /// `None` when it had nothing to run. A target that does not exist is
    /// reported before a missing client.
    fn run_command_line(
        &mut self,
        client: ClientId,
        args: &[String],
        pane: Option<u32>,
    ) -> Result<Option<(Outcome, Option<Format>)>, CommandLineFailure> {
        let binding = parse_args(args)?;
        binding.needs_an_argument()?;
        if let Some(cmd) = unaimed(&binding, client) {
            let outcome = self.dispatch(&human(client), cmd)?;
            return Ok(Some((outcome, binding.format().cloned())));
        }
        let focus = self.command_line_focus(pane)?;
        let Some(binding) = self.resolve_binding(&binding, focus) else {
            return Ok(None);
        };
        binding.needs_an_argument()?;
        let aimed = self.aim(binding, focus)?;
        let requester = self.command_line_requester(binding, client, focus, aimed)?;
        let action = self.aimed_action(binding, requester, aimed)?;
        let outcome = self.dispatch_all(&human(client), action.without_asking()?)?;
        Ok(outcome.map(|outcome| (outcome, binding.format().cloned())))
    }

    /// Who asks for `binding` when the command-line client `client` runs it
    /// at `focus`, `aimed` at what its target names: an attached client,
    /// for a command that acts on one, or `client` itself.
    ///
    /// A message, the pane numbers, a tree and `next-agent` go to a client of
    /// the session they are aimed at, and so does what a copy sends to the
    /// clipboard. `switch-client -t` moves a client of the session the command
    /// runs in, as the one it names is where that client goes. `detach-client`
    /// acts on one of the session it runs in too, and alone falls back to a
    /// client of any session when that one has none, as in tmux.
    ///
    /// Every binding is named here, so that a new one does not compile until
    /// it says whom it acts on: left out, one that acts on a client would act
    /// on the command line's own connection and report success.
    ///
    /// # Errors
    ///
    /// [`CommandLineFailure::Refused`] for a binding that only makes sense
    /// for the client that typed it, and [`CommandLineFailure::NoClient`] for
    /// a message, the pane numbers, a tree, `next-agent` or a
    /// `switch-client -t` when that session has no attached client, and for a
    /// `detach-client` when no session has one. A copy to the clipboard needs
    /// none.
    fn command_line_requester(
        &self,
        binding: &Binding,
        client: ClientId,
        focus: Focus,
        aimed: Focus,
    ) -> Result<Requester, CommandLineFailure> {
        Ok(match binding {
            Binding::Detach(_) => {
                let viewer = self
                    .latest_client_of(focus.session)
                    .or_else(|| self.most_recent_client());
                Requester::Attached(viewer.ok_or(CommandLineFailure::NoClient)?)
            }
            Binding::SendPrefix { .. } => return Err(CommandLineFailure::Refused("send-prefix")),
            Binding::SwitchClient(_) => {
                return Err(CommandLineFailure::Refused("switch-client -T"));
            }
            Binding::DisplayMessage { .. }
            | Binding::DisplayPanes
            | Binding::NextAgent
            | Binding::ChooseTree(_)
            | Binding::SwitchSession(_) => {
                let session = match binding {
                    Binding::SwitchSession(_) => focus.session,
                    _ => aimed.session,
                };
                let viewer = self.latest_client_of(session);
                Requester::Attached(viewer.ok_or(CommandLineFailure::NoClient)?)
            }
            Binding::Buffer(BufferBinding::Set {
                clipboard: true, ..
            }) => self
                .latest_client_of(focus.session)
                .map_or(Requester::Cli(client), Requester::Attached),
            Binding::Copy(copy) if copy.copies() => self
                .latest_client_of(aimed.session)
                .map_or(Requester::Cli(client), Requester::Attached),
            Binding::Launch(_)
            | Binding::SelectWindow(_)
            | Binding::SelectWindowAt(_)
            | Binding::SelectPane { .. }
            | Binding::ResizePane { .. }
            | Binding::ZoomPane(_)
            | Binding::Arrange(_)
            | Binding::KillPane(_)
            | Binding::HighlightPane(_)
            | Binding::SetOption(_)
            | Binding::KillSession(_)
            | Binding::KillWindow(_)
            | Binding::RenameSession { .. }
            | Binding::RenameWindow { .. }
            | Binding::SendKeys { .. }
            | Binding::IfPaneCommand { .. }
            | Binding::Server(_)
            | Binding::Read(_)
            | Binding::Buffer(_)
            | Binding::Paste(_)
            | Binding::Copy(_) => Requester::Cli(client),
        })
    }

    /// Where a command line aimed at `pane` runs.
    fn command_line_focus(&self, pane: Option<u32>) -> Result<Focus, CommandError> {
        match pane.map(PaneId) {
            Some(pane) => self
                .focus_of_pane(pane)
                .ok_or(CommandError::PaneNotFound(pane)),
            None => self.default_focus().ok_or(CommandError::NoSessions),
        }
    }
}

/// The command `binding` stands for when it needs no focus, so it runs
/// even with no session or with `$FLUMMUX_PANE` naming a pane that has gone.
/// The lists of the whole server are among them, so a server with no
/// sessions answers them with nothing rather than with `no sessions`, and
/// so are the paste buffer commands, which are server-wide, except a paste
/// and a `set-buffer -w`, which need a pane and a session.
fn unaimed(binding: &Binding, client: ClientId) -> Option<Command> {
    match binding {
        Binding::Server(server) => Some(server.command(Requester::Cli(client))),
        Binding::Buffer(buffer) if buffer.is_unaimed() => {
            Some(buffer.command(Requester::Cli(client)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{PasteBinding, ReadBinding, ServerBinding};
    use crate::command::{PaneFields, PaneScope, WindowScope};

    #[test]
    fn only_reloads_kill_server_and_the_lists_of_everything_need_no_focus() {
        let windows = Binding::Read(ReadBinding::ListWindows {
            target: None,
            format: None,
        });
        let panes = |session| {
            Binding::Read(ReadBinding::ListPanes {
                session,
                target: None,
                format: None,
            })
        };
        let all_windows = Command::ListWindows {
            scope: WindowScope::All,
        };
        let all_panes = Command::ListPanes {
            scope: PaneScope::All,
            fields: PaneFields::NONE,
        };
        let server = Binding::Server;
        let client = ClientId(1);
        let reload = Command::SourceFile {
            path: None,
            requester: Some(Requester::Cli(client)),
        };
        let activity = ServerBinding::ListAgentActivity {
            agent: None,
            refused: true,
        };
        let all_activity = Command::ListAgentActivity {
            agent: None,
            refused: true,
        };
        let table = [
            (server(ServerBinding::SourceFile(None)), Some(reload)),
            (server(ServerBinding::KillServer), Some(Command::KillServer)),
            (
                server(ServerBinding::ListSessions(None)),
                Some(Command::ListSessions),
            ),
            (server(ServerBinding::ListWindows(None)), Some(all_windows)),
            (windows, None),
            (server(ServerBinding::ListPanes(None)), Some(all_panes)),
            (server(activity), Some(all_activity)),
            (panes(true), None),
            (panes(false), None),
            (Binding::Read(ReadBinding::HasSession(None)), None),
            (Binding::KillSession(None), None),
            (Binding::ZoomPane(None), None),
        ];
        for (binding, command) in table {
            assert_eq!(unaimed(&binding, client), command, "{binding:?}");
        }
    }

    #[test]
    fn buffer_commands_need_no_focus_but_a_paste_and_a_clipboard() {
        let set = |clipboard| {
            Binding::Buffer(BufferBinding::Set {
                name: None,
                text: "x".into(),
                append: false,
                clipboard,
            })
        };
        let sets = Command::SetBuffer {
            name: None,
            text: "x".into(),
            append: false,
            clipboard: None,
            shown: None,
            pin: None,
        };
        let table = [
            (set(false), Some(sets)),
            (set(true), None),
            (
                Binding::Buffer(BufferBinding::Rename {
                    name: None,
                    new_name: "n".into(),
                }),
                Some(Command::RenameBuffer {
                    name: None,
                    new_name: "n".into(),
                    pin: None,
                }),
            ),
            (
                Binding::Buffer(BufferBinding::Delete(None)),
                Some(Command::DeleteBuffer {
                    name: None,
                    pin: None,
                }),
            ),
            (
                Binding::Buffer(BufferBinding::List),
                Some(Command::ListBuffers),
            ),
            (
                Binding::Paste(PasteBinding {
                    name: None,
                    delete: false,
                    bracket: true,
                    separator: None,
                    raw: false,
                    target: None,
                }),
                None,
            ),
        ];
        for (binding, command) in table {
            assert_eq!(unaimed(&binding, ClientId(1)), command, "{binding:?}");
        }
    }
}
