//! The action requests an agent sends (issue #16): splitting, creating,
//! selecting, resizing, zooming, scrolling, breaking, joining, killing and
//! renaming panes, windows and sessions, respawning and highlighting a pane,
//! setting an option of a session, showing a message, asking a person a
//! question, detaching clients, stopping the server and sourcing a file. Each
//! maps to the [`Command`] it stands for, and its outcome to the reply the
//! agent gets.

use flummux_protocol::{AgentReply, AgentRequest, PaneDirection, PaneStep, SplitAxis};

use super::{Reply, unmapped};
use crate::command::{Actor, Command, CommandError, Direction, Outcome, PaneTarget, WindowTarget};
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
    state.run(actor, cmd, |_, outcome| reply(outcome))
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
            NewWindow => session_id(session), command, cwd, focus;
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

/// The reply to an action's `outcome`.
///
/// A pane that is started, by a split, a new session, a new window or a
/// respawn, is answered only once its process has started, and a
/// source-file, which runs only once the user confirms it, only once the file
/// has been applied or has failed. The other actions are answered at once. An
/// outcome that no action has is handed back. The per-client actions
/// (display-message, detach-client) do not come through here.
fn reply(outcome: Outcome) -> Result<Reply, Outcome> {
    let (pane, started) = match outcome {
        Outcome::PaneCreated { pane } => (pane, AgentReply::PaneCreated { pane: pane.0 }),
        Outcome::SessionCreated {
            session,
            window,
            pane,
            ..
        } => {
            let created = AgentReply::SessionCreated {
                session: session.0,
                window: window.0,
                pane: pane.0,
            };
            (pane, created)
        }
        Outcome::WindowCreated { window, pane } => (pane, window_created(window, pane)),
        Outcome::PaneRespawned { pane } => (pane, AgentReply::Done),
        Outcome::PaneBroken { window, pane } => {
            return Ok(Reply::Now(Ok(window_created(window, pane))));
        }
        Outcome::ReloadQueued => return Ok(Reply::Later(Box::new(Reload))),
        Outcome::PaneSelected { .. }
        | Outcome::WindowSelected { .. }
        | Outcome::PaneResized
        | Outcome::ZoomToggled { .. }
        | Outcome::PaneScrolled
        | Outcome::PaneKilled
        | Outcome::SessionKilled
        | Outcome::WindowKilled
        | Outcome::SessionRenamed
        | Outcome::WindowRenamed
        | Outcome::ServerKilled
        | Outcome::PaneJoined
        | Outcome::PanesArranged
        | Outcome::PaneHighlighted
        | Outcome::OptionSet => return Ok(Reply::Now(Ok(AgentReply::Done))),
        other => return Err(other),
    };
    Ok(Reply::Later(Start::agent(pane, started)))
}

/// The reply that names `window`, just made, and its pane, `pane`.
fn window_created(window: WindowId, pane: PaneId) -> AgentReply {
    AgentReply::WindowCreated {
        window: window.0,
        pane: pane.0,
    }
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

    #[test]
    fn an_outcome_that_no_action_has_is_not_answered() {
        assert!(matches!(reply(Outcome::Detached), Err(Outcome::Detached)));
        let created = reply(Outcome::PaneCreated { pane: PaneId(0) });
        assert!(matches!(created, Ok(Reply::Later(_))));
    }
}
