//! The safe-by-default policy for agents. This is the only place that decides
//! whether an actor may run a command; `State::dispatch` is its only caller.

use std::collections::BTreeSet;

use crate::command::{Actor, CommandKind};
use crate::model::AgentId;

/// Which panes an agent may type into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputPolicy {
    /// Only panes the agent created.
    OwnPanes,
    /// Any pane.
    Any,
}

/// What agents may do. Humans are never restricted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// Destructive command kinds agents are allowed to run.
    dangerous: BTreeSet<CommandKind>,
    /// Which panes agents may type into.
    input: InputPolicy,
}

impl Policy {
    /// The default: agents may create sessions and type into their own panes.
    #[must_use]
    pub fn safe() -> Policy {
        Policy {
            dangerous: BTreeSet::new(),
            input: InputPolicy::OwnPanes,
        }
    }

    /// A policy that additionally lets agents run `kinds` and applies `input`.
    #[must_use]
    pub fn with_dangerous(
        kinds: impl IntoIterator<Item = CommandKind>,
        input: InputPolicy,
    ) -> Policy {
        Policy {
            dangerous: kinds.into_iter().collect(),
            input,
        }
    }
}

/// Why a command was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Denied {
    /// The refused command.
    pub kind: CommandKind,
    /// A short, user-facing explanation.
    pub reason: &'static str,
}

/// The owner of the pane a `SendInput` targets, `None` for an unowned pane.
///
/// A named type because `Option<Option<AgentId>>` trips `clippy::option_option`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneOwner(pub(crate) Option<AgentId>);

/// Decides whether `actor` may run a command of `kind`.
///
/// `pane_owner` is `Some` only for `SendInput`, describing the target pane.
pub(crate) fn check(
    policy: &Policy,
    actor: &Actor,
    kind: CommandKind,
    pane_owner: Option<PaneOwner>,
) -> Result<(), Denied> {
    let Actor::Agent { id, .. } = actor else {
        return Ok(());
    };
    match kind {
        CommandKind::NewSession
        | CommandKind::SplitPane
        | CommandKind::NewWindow
        | CommandKind::ResizePane
        | CommandKind::ZoomPane => Ok(()),
        CommandKind::AttachClient | CommandKind::DetachClient | CommandKind::ResizeClient => {
            dangerous_only(
                policy,
                kind,
                "agents may not control clients unless allowed under [dangerous]",
            )
        }
        CommandKind::SelectPane | CommandKind::SelectWindow => dangerous_only(
            policy,
            kind,
            "agents may not move a human's focus unless allowed under [dangerous]",
        ),
        CommandKind::SendInput => {
            let own = pane_owner == Some(PaneOwner(Some(*id)));
            if policy.input == InputPolicy::Any || own {
                Ok(())
            } else {
                Err(Denied {
                    kind,
                    reason: "agents may only type into panes they created",
                })
            }
        }
    }
}

/// Allows `kind` only if the policy lists it under `[dangerous]`.
fn dangerous_only(policy: &Policy, kind: CommandKind, reason: &'static str) -> Result<(), Denied> {
    if policy.dangerous.contains(&kind) {
        Ok(())
    } else {
        Err(Denied { kind, reason })
    }
}

#[cfg(test)]
mod tests;
