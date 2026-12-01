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
// Called only from `State::dispatch`, which is dead until the event loop (Task 9).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "reached only through State::dispatch, first used in Task 9"
    )
)]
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
        CommandKind::NewSession => Ok(()),
        CommandKind::AttachClient | CommandKind::DetachClient | CommandKind::ResizeClient => {
            if policy.dangerous.contains(&kind) {
                Ok(())
            } else {
                Err(Denied {
                    kind,
                    reason: "agents may not control clients unless allowed under [dangerous]",
                })
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ClientId, PaneId};

    const ALL: [CommandKind; 5] = [
        CommandKind::NewSession,
        CommandKind::AttachClient,
        CommandKind::DetachClient,
        CommandKind::ResizeClient,
        CommandKind::SendInput,
    ];

    const CLIENT_CONTROL: [CommandKind; 3] = [
        CommandKind::AttachClient,
        CommandKind::DetachClient,
        CommandKind::ResizeClient,
    ];

    fn agent(n: u64) -> Actor {
        Actor::Agent {
            id: AgentId(n),
            origin_pane: Some(PaneId(0)),
        }
    }

    fn human() -> Actor {
        Actor::Human {
            client: ClientId(1),
        }
    }

    fn dangerous(kind: CommandKind) -> Policy {
        Policy::with_dangerous([kind], InputPolicy::OwnPanes)
    }

    /// A client-control command is denied when safe and allowed once listed.
    fn assert_client_control_is_dangerous(kind: CommandKind) {
        let denied = check(&Policy::safe(), &agent(1), kind, None);
        assert_eq!(denied.map_err(|d| d.kind), Err(kind));
        assert_eq!(check(&dangerous(kind), &agent(1), kind, None), Ok(()));
        // Listing is per kind: other kinds, listed or not, must not leak through.
        for other in CLIENT_CONTROL.into_iter().filter(|other| *other != kind) {
            let result = check(&dangerous(kind), &agent(1), other, None);
            assert_eq!(result.map_err(|d| d.kind), Err(other));
        }
        for unrelated in [CommandKind::NewSession, CommandKind::SendInput] {
            let policy = dangerous(unrelated);
            let result = check(&policy, &agent(1), kind, None);
            assert_eq!(result.map_err(|d| d.kind), Err(kind));
        }
    }

    #[test]
    fn humans_may_do_everything() {
        for kind in ALL {
            let owner = (kind == CommandKind::SendInput).then_some(PaneOwner(None));
            assert_eq!(check(&Policy::safe(), &human(), kind, owner), Ok(()));
        }
    }

    #[test]
    fn agent_new_session_allowed_in_safe_mode() {
        let result = check(&Policy::safe(), &agent(1), CommandKind::NewSession, None);
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn agent_attach_client_denied_in_safe_mode_allowed_when_dangerous() {
        assert_client_control_is_dangerous(CommandKind::AttachClient);
    }

    #[test]
    fn agent_detach_client_denied_in_safe_mode_allowed_when_dangerous() {
        assert_client_control_is_dangerous(CommandKind::DetachClient);
    }

    #[test]
    fn agent_resize_client_denied_in_safe_mode_allowed_when_dangerous() {
        assert_client_control_is_dangerous(CommandKind::ResizeClient);
    }

    #[test]
    fn agent_input_to_own_pane_allowed_in_safe_mode() {
        let result = check(
            &Policy::safe(),
            &agent(1),
            CommandKind::SendInput,
            Some(PaneOwner(Some(AgentId(1)))),
        );
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn agent_input_to_other_pane_denied_in_safe_mode() {
        for owner in [None, Some(AgentId(2))] {
            let result = check(
                &Policy::safe(),
                &agent(1),
                CommandKind::SendInput,
                Some(PaneOwner(owner)),
            );
            assert!(matches!(
                result,
                Err(Denied {
                    kind: CommandKind::SendInput,
                    ..
                })
            ));
        }
    }

    #[test]
    fn agent_input_anywhere_allowed_under_dangerous_any() {
        let policy = Policy::with_dangerous([], InputPolicy::Any);
        for owner in [None, Some(AgentId(2))] {
            let result = check(
                &policy,
                &agent(1),
                CommandKind::SendInput,
                Some(PaneOwner(owner)),
            );
            assert_eq!(result, Ok(()));
        }
    }

    #[test]
    fn command_kind_names_are_kebab_case() {
        assert_eq!(CommandKind::AttachClient.to_string(), "attach-client");
        assert_eq!(CommandKind::NewSession.to_string(), "new-session");
        assert_eq!(CommandKind::SendInput.to_string(), "send-input");
        assert_eq!(CommandKind::DetachClient.to_string(), "detach-client");
        assert_eq!(CommandKind::ResizeClient.to_string(), "resize-client");
    }
}
