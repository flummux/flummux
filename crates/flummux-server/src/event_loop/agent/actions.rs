//! The action requests an agent sends (issue #16): splitting, creating,
//! selecting, resizing, zooming, scrolling, breaking, joining, killing and
//! renaming panes, windows and sessions, respawning and highlighting a pane,
//! setting an option of a session, showing a message, asking a person a
//! question, detaching clients, stopping the server and sourcing a file. Each
//! maps to the [`Command`] it stands for, and its outcome to the reply the
//! agent gets.

use flummux_protocol::{AgentReply, AgentRequest, PaneDirection, PaneStep, SplitAxis};

use super::{Reply, unmapped};
use crate::command::{
    Actor, Command, CommandError, CommandKind, CommandTarget, Direction, Outcome, PaneTarget,
    WindowTarget,
};
use crate::model::{PaneId, SessionId, WindowId};
use crate::state::{Reload, Start, State};
use flummux_protocol::excerpt;

mod arrange;
mod clients;
mod create;

/// A `match` on an [`AgentRequest`] whose first arms come from rows, and
/// whose other arms follow `and`, written out.
///
/// A row `Kind => resolve(target), field, ..;` maps the request `Kind` to
/// the [`Command`] of the same name and fields: `target` is resolved by
/// `resolve` (into a `Result`), and the other fields are passed on as they
/// are.
macro_rules! same_named {
    (
        match $request:ident {
            $($kind:ident => $resolve:ident($target:ident) $(, $field:ident)*;)*
        }
        and { $($arms:tt)* }
    ) => {
        match $request {
            $(AgentRequest::$kind { $target $(, $field)* } => {
                $resolve($target).map(|$target| Command::$kind { $target $(, $field)* })
            })*
            $($arms)*
        }
    };
}

/// Every request that is not an action, as a pattern: [`State::admit`] answers
/// it, or [`State::route`] sends it to another group.
macro_rules! no_action {
    () => {
        (AgentRequest::SendKeys { .. }
            | AgentRequest::CapturePane { .. }
            | AgentRequest::ListSessions
            | AgentRequest::ListWindows { .. }
            | AgentRequest::ListPanes { .. }
            | AgentRequest::WaitPane { .. }
            | AgentRequest::SetBuffer { .. }
            | AgentRequest::RenameBuffer { .. }
            | AgentRequest::PasteBuffer { .. }
            | AgentRequest::DeleteBuffer { .. }
            | AgentRequest::ListBuffers
            | AgentRequest::Cancel { .. }
            | AgentRequest::WithdrawPrompt { .. }
            | AgentRequest::AwaitPrompt { .. })
    };
}

/// A function `$name` that maps each variant of `$from` to the variant of
/// `$to` with the same name, for the variants listed.
macro_rules! same_variants {
    (
        $(#[$doc:meta])*
        fn $name:ident($from:ident => $to:ident) { $($variant:ident),+ $(,)? }
    ) => {
        $(#[$doc])*
        fn $name(value: $from) -> $to {
            match value {
                $($from::$variant => $to::$variant,)+
            }
        }
    };
}
pub(super) use same_variants;

/// The reply to `request`, an action from `actor`, whose origin pane is
/// `origin`.
pub(super) fn answer(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    request: AgentRequest,
) -> Reply {
    if let Some(refused) = relative_cwd(&request) {
        return refused;
    }
    let cmd = match command(state, actor, origin, request) {
        Ok(cmd) => cmd,
        Err(answered) => return answered,
    };
    let made = cmd.as_ref().ok().map(|cmd| (cmd.kind(), cmd.target()));
    state.run(actor, cmd, move |state, outcome| {
        reply(state, made, outcome)
    })
}

/// The command `request` stands for, or, as the error, the reply to a
/// request answered without one: a message shown, clients detached, a question
/// asked, or a request that is not an action.
///
/// The match names every request, so one added to the wire must be mapped
/// here to compile. Those that are not actions are answered by [`unmapped`].
fn command(
    state: &mut State,
    actor: &Actor,
    origin: Option<PaneId>,
    request: AgentRequest,
) -> Result<Result<Command, CommandError>, Reply> {
    let pane_id = |id| state.target(id, origin, PaneId, |f| f.pane);
    let window_id = |id| state.target(id, origin, WindowId, |f| f.window);
    let session_id = |id| state.target(id, origin, SessionId, |f| f.session);
    Ok(same_named! {
        match request {
            ZoomPane => window_id(window);
            ScrollPane => pane_id(pane), lines;
            BreakPane => pane_id(pane), focus;
            KillPane => pane_id(pane);
            RespawnPane => pane_id(pane), kill, command, cwd;
            HighlightPane => pane_id(pane), duration_ms;
            SetOption => session_id(session), name, value;
            KillSession => session_id(session);
            KillWindow => window_id(window);
            RenameSession => session_id(session), name;
            RenameWindow => window_id(window), name;
            RotateWindow => window_id(window), down;
        }
        and {
            AgentRequest::SplitPane {
                pane,
                axis,
                command,
                cwd,
                focus,
            } => pane_id(pane).map(|pane| create::split(pane, axis, command, cwd, focus)),
            AgentRequest::NewSession { name, command, cwd } => {
                Ok(create::new_session(name, command, cwd, state.default_size()))
            }
            AgentRequest::NewWindow {
                session,
                command,
                cwd,
                focus,
            } => session_id(session)
                .map(|session| create::new_window(session, command, cwd, focus)),
            AgentRequest::SelectPane { pane, step } => {
                pane_id(pane).and_then(|pane| select_pane(state, pane, step))
            }
            AgentRequest::SelectWindow { window } => {
                window_id(window).and_then(|window| select_window(state, window))
            }
            AgentRequest::ResizePane {
                pane,
                direction,
                cells,
            } => pane_id(pane).map(|pane| resize(pane, direction, cells)),
            AgentRequest::JoinPane {
                pane,
                beside,
                axis,
                focus,
            } => pane_id(pane).map(|pane| join(pane, beside, axis, focus)),
            AgentRequest::SelectLayout { window, layout } => {
                window_id(window).map(|window| arrange::layout(window, layout))
            }
            AgentRequest::SwapPane { pane, with, focus } => {
                pane_id(pane).map(|pane| arrange::swap(state, pane, with, focus))
            }
            AgentRequest::KillServer => Ok(Command::KillServer),
            AgentRequest::SourceFile { path } => Ok(Command::SourceFile {
                path,
                requester: None,
            }),
            request @ (AgentRequest::DisplayMessage { .. }
            | AgentRequest::DetachClient { .. }
            | AgentRequest::PromptUser { .. }) => {
                return Err(clients::answer(state, actor, origin, request));
            }
            request @ no_action!() => return Err(unmapped(state, actor, origin, request)),
        }
    })
}

/// The refusal of a request whose working directory is relative, made before
/// anything is created. It quotes the directory as [`excerpt`] gives it.
fn relative_cwd(request: &AgentRequest) -> Option<Reply> {
    let (AgentRequest::SplitPane { cwd: Some(cwd), .. }
    | AgentRequest::NewSession { cwd: Some(cwd), .. }
    | AgentRequest::NewWindow { cwd: Some(cwd), .. }
    | AgentRequest::RespawnPane { cwd: Some(cwd), .. }) = request
    else {
        return None;
    };
    if cwd.is_absolute() {
        return None;
    }
    let relative = format!(
        "cwd {} is relative: give an absolute directory",
        excerpt(&cwd.to_string_lossy())
    );
    Some(Reply::Now(Err(relative)))
}

/// The command that moves `pane`'s border `cells` cells `direction`.
fn resize(pane: PaneId, direction: PaneDirection, cells: u16) -> Command {
    Command::ResizePane {
        pane,
        direction: towards(direction),
        cells,
    }
}

/// The command that moves `pane` beside the pane with id `beside`, right of
/// it or below it as `axis` says.
fn join(pane: PaneId, beside: u32, axis: SplitAxis, focus: bool) -> Command {
    Command::JoinPane {
        pane,
        beside: PaneId(beside),
        axis: create::along(axis),
        focus,
    }
}

/// The command that selects `pane` in its window, or moves the selection
/// from it by `step`.
fn select_pane(
    state: &State,
    pane: PaneId,
    step: Option<PaneStep>,
) -> Result<Command, CommandError> {
    let focus = state
        .focus_of_pane(pane)
        .ok_or(CommandError::PaneNotFound(pane))?;
    let target = match step {
        None => PaneTarget::Id(pane),
        Some(PaneStep::Towards(direction)) => PaneTarget::Towards(towards(direction)),
        Some(PaneStep::Next) => PaneTarget::Next,
        Some(PaneStep::Previous) => PaneTarget::Previous,
        Some(PaneStep::Last) => PaneTarget::Last,
    };
    Ok(Command::SelectPane {
        window: focus.window,
        origin: Some(pane),
        target,
    })
}

/// The command that makes `window` its session's active window.
fn select_window(state: &State, window: WindowId) -> Result<Command, CommandError> {
    let session = state
        .session_of_window(window)
        .ok_or(CommandError::WindowNotFound(window))?;
    Ok(Command::SelectWindow {
        session,
        target: WindowTarget::Id(window),
    })
}

same_variants! {
    /// The direction `direction` names.
    fn towards(PaneDirection => Direction) { Up, Down, Left, Right }
}

/// The reply to `outcome`, made by a command of the kind and target `made`
/// holds. An outcome [`reply_to`] does not answer is handed back.
fn reply(
    state: &State,
    made: Option<(CommandKind, Option<CommandTarget>)>,
    outcome: Outcome,
) -> Result<Reply, Outcome> {
    made.and_then(|(kind, target)| reply_to(state, kind, target, &outcome))
        .ok_or(outcome)
}

/// The reply to `outcome` from a command of `kind` on `target`.
///
/// A creating kind (split, new session, new window, break) is answered only
/// with the outcome that carries its ids, a respawn only once its pane's new
/// process has started, and a source-file, which runs only once the user
/// confirms it, only once its reload is queued, and then late,
/// when the file has been applied or has failed; any other outcome gets
/// `None`. The other actions have nothing to tell but that they
/// happened, so any outcome of theirs is answered `Done`. A kind that is not
/// an action's gets `None`. The per-client actions (display-message,
/// detach-client) do not come through here.
fn reply_to(
    state: &State,
    kind: CommandKind,
    target: Option<CommandTarget>,
    outcome: &Outcome,
) -> Option<Reply> {
    let reply = match (kind, outcome) {
        (CommandKind::SplitPane, &Outcome::PaneCreated { pane }) => {
            Reply::Later(Start::agent(pane, AgentReply::PaneCreated { pane: pane.0 }))
        }
        (CommandKind::NewSession, &Outcome::SessionCreated { session, pane, .. }) => {
            let reply = AgentReply::SessionCreated {
                session: session.0,
                window: state.focus_of_pane(pane)?.window.0,
                pane: pane.0,
            };
            Reply::Later(Start::agent(pane, reply))
        }
        (CommandKind::NewWindow, &Outcome::WindowCreated { window, pane }) => {
            let reply = AgentReply::WindowCreated {
                window: window.0,
                pane: pane.0,
            };
            Reply::Later(Start::agent(pane, reply))
        }
        (CommandKind::RespawnPane, &Outcome::PaneRespawned { pane }) => {
            Reply::Later(Start::agent(pane, AgentReply::Done))
        }
        (CommandKind::BreakPane, &Outcome::PaneBroken { window }) => {
            let Some(CommandTarget::Pane(pane)) = target else {
                return None;
            };
            Reply::Now(Ok(AgentReply::WindowCreated {
                window: window.0,
                pane: pane.0,
            }))
        }
        (
            CommandKind::SelectPane
            | CommandKind::SelectWindow
            | CommandKind::ResizePane
            | CommandKind::ZoomPane
            | CommandKind::ScrollPane
            | CommandKind::KillPane
            | CommandKind::KillSession
            | CommandKind::KillWindow
            | CommandKind::RenameSession
            | CommandKind::RenameWindow
            | CommandKind::KillServer
            | CommandKind::JoinPane
            | CommandKind::WindowLayout
            | CommandKind::SwapPane
            | CommandKind::HighlightPane
            | CommandKind::SetOption,
            _,
        ) => Reply::Now(Ok(AgentReply::Done)),
        (CommandKind::SourceFile, Outcome::ReloadQueued) => Reply::Later(Reload::agent()),
        _ => return None,
    };
    Some(reply)
}

#[cfg(test)]
mod tests {
    use flummux_protocol::KeyInput;

    use super::super::UNSUPPORTED;
    use super::*;
    use crate::model::AgentId;
    use crate::pty::INPUT_BACKLOG;
    use crate::testing::{fake_state, test_config};

    #[test]
    fn a_request_with_no_mapping_is_not_supported_yet() {
        let (mut state, spawned, _receivers, _clock) = fake_state(test_config(), INPUT_BACKLOG);
        let actor = Actor::Agent {
            id: AgentId(0),
            origin_pane: None,
        };
        let request = AgentRequest::SendKeys {
            pane: Some(0),
            keys: vec![KeyInput::Text("x".into())],
        };
        let reply = answer(&mut state, &actor, None, request);
        assert!(matches!(reply, Reply::Now(Err(err)) if err == UNSUPPORTED));
        assert!(spawned.lock().unwrap().is_empty(), "nothing was run");
    }

    /// The reply to `outcome` from a command of `kind` on pane 0.
    fn reply_on_pane(kind: CommandKind, outcome: Outcome) -> Result<Reply, Outcome> {
        let (state, _spawned, _receivers, _clock) = fake_state(test_config(), INPUT_BACKLOG);
        let made = Some((kind, Some(CommandTarget::Pane(PaneId(0)))));
        reply(&state, made, outcome)
    }

    #[test]
    fn a_mismatched_outcome_is_not_answered() {
        let killed = reply_on_pane(CommandKind::SplitPane, Outcome::PaneKilled);
        assert!(matches!(killed, Err(Outcome::PaneKilled)));
        let pane = PaneId(0);
        let created = reply_on_pane(CommandKind::SplitPane, Outcome::PaneCreated { pane });
        assert!(matches!(created, Ok(Reply::Later(_))));
    }

    #[test]
    fn a_new_session_whose_pane_has_gone_is_not_answered() {
        let outcome = Outcome::SessionCreated {
            session: SessionId(0),
            name: "s".to_owned(),
            pane: PaneId(0),
        };
        let gone = reply_on_pane(CommandKind::NewSession, outcome);
        assert!(matches!(gone, Err(Outcome::SessionCreated { .. })));
    }

    #[test]
    fn a_done_kind_is_answered_done_whatever_its_outcome() {
        let pane = PaneId(0);
        for outcome in [Outcome::PaneKilled, Outcome::PaneSelected { pane }] {
            let done = reply_on_pane(CommandKind::KillPane, outcome);
            assert!(matches!(done, Ok(Reply::Now(Ok(AgentReply::Done)))));
        }
    }

    #[test]
    fn a_kind_that_no_action_has_is_not_answered() {
        let pane = PaneId(0);
        let selected = reply_on_pane(CommandKind::SendInput, Outcome::PaneSelected { pane });
        assert!(matches!(selected, Err(Outcome::PaneSelected { .. })));
    }
}
