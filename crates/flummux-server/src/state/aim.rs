//! From a binding to what it does, which is a command to run, several to run
//! in order, a question to ask or nothing: the branch of an
//! `if-pane-command`, the focus a target names, and the one conversion that
//! names every binding. All of it is read from the state on the human's
//! behalf. Key presses, command lines and `choose-tree` templates all come
//! through here.

use super::State;
use super::prompt::rename_command;
use crate::bindings::{Binding, BindingAction, BindingTarget, SendKey, send_keys_command};
use crate::command::{Command, CommandError, DisplayText, PaneTarget, Requester, WindowTarget};
use crate::floating::Renaming;
use crate::model::{Focus, PaneId, SessionId};

impl State {
    /// The name of the process in `pane`'s foreground or, when that cannot be
    /// read, of the one the pane started, if either can be read.
    pub(crate) fn pane_command(&self, pane: PaneId) -> Option<String> {
        self.probe(pane)?.command()
    }

    /// The binding that runs for `binding` when a client is looking at
    /// `focus`: `binding` itself, or the branch of each `if-pane-command` that
    /// the active pane's command ([`State::pane_command`]) selects. `None` when
    /// the branch taken is missing. A pane with no name to read matches nothing.
    pub(crate) fn resolve_binding<'a>(
        &self,
        binding: &'a Binding,
        focus: Focus,
    ) -> Option<&'a Binding> {
        let Binding::IfPaneCommand {
            pattern,
            then,
            otherwise,
        } = binding
        else {
            return Some(binding);
        };
        let matched = self
            .pane_command(focus.pane)
            .is_some_and(|name| pattern.is_match(&name));
        let branch = if matched {
            Some(then)
        } else {
            otherwise.as_ref()
        };
        self.resolve_binding(branch?, focus)
    }

    /// Where `binding` acts when it is run from `current`: the focus its
    /// target ([`Binding::target`]) names, or `current` for a binding without
    /// one, for an [`Arrange`](crate::bindings::Arrange) one and for a
    /// `new-window` ([`State::aimed_action`]).
    ///
    /// # Errors
    ///
    /// The [`CommandError`] naming the session, window or pane the target
    /// names that does not exist.
    pub(crate) fn aim(&self, binding: &Binding, current: Focus) -> Result<Focus, CommandError> {
        match binding.target() {
            Some(BindingTarget::Pane(pane)) => pane.resolve(&self.sessions, current.session),
            Some(BindingTarget::Window(window)) => window.resolve(&self.sessions, current.session),
            Some(BindingTarget::Session(session)) => session.focus(&self.sessions),
            None => Ok(current),
        }
    }

    /// What `binding` does when `requester` runs it from `current`: the
    /// branch an `if-pane-command` takes, aimed at the focus its target names.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a target that names nothing, or one of
    /// [`State::aimed_action`].
    pub(crate) fn action_for(
        &self,
        binding: &Binding,
        requester: Requester,
        current: Focus,
    ) -> Result<BindingAction, CommandError> {
        let Some(taken) = self.resolve_binding(binding, current) else {
            return Ok(BindingAction::Nothing);
        };
        let focus = self.aim(taken, current)?;
        self.aimed_action(taken, requester, focus)
    }

    /// What `binding` does when `requester` runs it. `focus` is what
    /// [`State::aim`] gave for it: where its target is, except for an
    /// [`Arrange`](crate::bindings::Arrange) binding, which can name two
    /// panes, and for a `new-window`, whose target need not exist yet. For
    /// those it is where the command runs, and [`State::arrange_command`] and
    /// [`State::launch_command`] resolve their targets.
    ///
    /// Every binding has an arm of its own, so that one left out does not
    /// compile.
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a target of an `Arrange` binding or of a
    /// `new-window`, or of the branch an `if-pane-command` takes, that names
    /// nothing, of a `-c` directory that cannot be told or is relative
    /// ([`State::launch_command`]), of a pane typed into that is gone, or
    /// of a `next-agent` when no agent waits.
    pub(crate) fn aimed_action(
        &self,
        binding: &Binding,
        requester: Requester,
        focus: Focus,
    ) -> Result<BindingAction, CommandError> {
        let client = requester.client();
        let Focus {
            session,
            window,
            pane,
        } = focus;
        Ok(BindingAction::Run(match binding {
            Binding::Detach(None) => Command::DetachClient { client, from: None },
            Binding::Detach(Some(_)) => return Ok(self.detach_everyone(session)),
            Binding::Launch(launch) => self.launch_command(launch, focus)?,
            Binding::SelectWindow(target) => Command::SelectWindow {
                session,
                target: *target,
            },
            Binding::SelectWindowAt(_) => Command::SelectWindow {
                session,
                target: WindowTarget::Id(window),
            },
            Binding::SelectPane { step, .. } => Command::SelectPane {
                window,
                origin: Some(pane),
                target: step.unwrap_or(PaneTarget::Id(pane)),
            },
            Binding::ResizePane {
                direction, cells, ..
            } => Command::ResizePane {
                pane,
                direction: *direction,
                cells: *cells,
            },
            Binding::ZoomPane(target) => Command::ZoomPane {
                window,
                pane: target.as_ref().map(|_| pane),
            },
            Binding::Arrange(arrange) => self.arrange_command(arrange, focus)?,
            Binding::KillPane(_) => Command::KillPane { pane },
            Binding::HighlightPane(highlight) => highlight.command(pane),
            Binding::SetOption(option) => option.command(session),
            Binding::KillSession(_) => Command::KillSession { session },
            Binding::KillWindow(_) => Command::KillWindow { window },
            Binding::RenameSession { name, .. } => {
                return Ok(rename_action(Renaming::Session(session), name.as_ref()));
            }
            Binding::RenameWindow { name, .. } => {
                return Ok(rename_action(Renaming::Window(window), name.as_ref()));
            }
            Binding::SendPrefix { second } => return Ok(self.prefix_action(*second, pane)),
            Binding::DisplayMessage {
                message, overrides, ..
            } => Command::DisplayMessage {
                client,
                text: DisplayText::format(message.clone(), pane),
                overrides: *overrides,
            },
            Binding::DisplayPanes => Command::DisplayPanes { client },
            Binding::NextAgent => {
                return self.steps_to_next_agent(client).map(BindingAction::Steps);
            }
            Binding::SendKeys { keys, .. } => return self.typing_action(keys, pane),
            Binding::IfPaneCommand { .. } => return self.action_for(binding, requester, focus),
            Binding::SwitchClient(table) => Command::SwitchClient {
                client,
                table: table.clone(),
            },
            Binding::SwitchSession(_) => Command::show_session(client, session),
            Binding::ChooseTree(options) => Command::ChooseTree {
                client,
                options: options.clone(),
            },
            Binding::Server(server) => server.command(requester),
            Binding::Read(read) => read.command(focus),
            Binding::Buffer(buffer) => buffer.command(requester),
            Binding::Paste(paste) => paste.command(pane),
            Binding::Copy(copy) => return Ok(copy.action(requester, pane)),
        }))
    }

    /// What `detach-client -s` of `session` does: detaches each client
    /// attached to it, by a command of its own.
    fn detach_everyone(&self, session: SessionId) -> BindingAction {
        let detach = |client| Command::DetachClient {
            client,
            from: Some(session),
        };
        let clients = self.clients_attached_to(session);
        BindingAction::Steps(clients.into_iter().map(detach).collect())
    }

    /// What `send-prefix` does on `pane`: types the prefix key, or `prefix2`
    /// for its `second` form, which does nothing when that is not set.
    fn prefix_action(&self, second: bool, pane: PaneId) -> BindingAction {
        let keys = &self.config.keys;
        let byte = if second {
            keys.prefix2()
        } else {
            Some(keys.prefix())
        };
        byte.map_or(BindingAction::Nothing, |byte| {
            BindingAction::Run(Command::SendInput {
                pane,
                bytes: vec![byte],
                typed: true,
            })
        })
    }

    /// What `send-keys` of `keys` does on `pane`: types them, or nothing
    /// when they are empty text.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] if the pane does not exist.
    fn typing_action(&self, keys: &[SendKey], pane: PaneId) -> Result<BindingAction, CommandError> {
        let modes = self
            .pane_modes(pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        let command = send_keys_command(pane, keys, modes);
        Ok(command.map_or(BindingAction::Nothing, BindingAction::Run))
    }
}

/// What a rename of what `renaming` names does: renames it to `name`, or
/// asks the person for one.
fn rename_action(renaming: Renaming, name: Option<&String>) -> BindingAction {
    match name {
        Some(name) => BindingAction::Run(rename_command(renaming, name.clone())),
        None => BindingAction::Prompt(renaming),
    }
}

#[cfg(test)]
mod tests;
