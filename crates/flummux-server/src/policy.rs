//! The safe-by-default policy for agents. This is the only place that decides
//! whether an actor may run a command; `State::dispatch` is its only caller.

use std::collections::BTreeMap;

use flummux_config::{Agents, InputMode};

use crate::command::{Actor, CommandKind};
use crate::model::AgentId;
use crate::settings::SettingsError;

const NEEDS_CONFIRMATION: &str = "needs the user's confirmation, which flummux cannot ask for yet";

/// What an agent may do with a kind when the config says nothing about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Allowed.
    Safe,
    /// Denied unless the config allows it.
    Dangerous,
    /// Governed by `[agents] input`, not by the lists.
    Input,
    /// Denied unless the config requests it, and never allowed outright.
    ConfirmOnly,
}

/// The default access class of `kind`. The only place a kind's class is written.
pub(crate) fn access(kind: CommandKind) -> Access {
    match kind {
        CommandKind::NewSession
        | CommandKind::SplitPane
        | CommandKind::NewWindow
        | CommandKind::ResizePane
        | CommandKind::ZoomPane
        | CommandKind::ScrollPane
        | CommandKind::BreakPane => Access::Safe,
        CommandKind::AttachClient
        | CommandKind::DetachClient
        | CommandKind::ResizeClient
        | CommandKind::SelectPane
        | CommandKind::SelectWindow
        | CommandKind::KillPane
        | CommandKind::DisplayMessage => Access::Dangerous,
        CommandKind::SendInput => Access::Input,
        CommandKind::SourceFile => Access::ConfirmOnly,
    }
}

/// How the config overrides a kind's default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// Agents may run it.
    Allow,
    /// Agents need the user's confirmation.
    Request,
    /// Agents may not run it.
    Deny,
}

/// What agents may do. Humans are never restricted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Policy {
    /// Overrides of the defaults in [`access`].
    rules: BTreeMap<CommandKind, Rule>,
    /// Which panes agents may type into.
    input: InputMode,
    /// What the config grants that the user should be told about.
    warnings: Vec<String>,
}

impl Policy {
    /// The default: agents may create sessions and windows, split, resize and
    /// zoom panes, and type into their own panes. Everything else is refused.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn safe() -> Policy {
        Policy {
            rules: BTreeMap::new(),
            input: InputMode::OwnPanes,
            warnings: Vec::new(),
        }
    }

    /// A policy that additionally lets agents run `kinds` and applies `input`,
    /// without warnings.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_dangerous(
        kinds: impl IntoIterator<Item = CommandKind>,
        input: InputMode,
    ) -> Policy {
        Policy {
            rules: kinds.into_iter().map(|kind| (kind, Rule::Allow)).collect(),
            input,
            warnings: Vec::new(),
        }
    }

    /// Builds the policy from the `[agents]` table.
    ///
    /// # Errors
    /// An unknown kind, a kind in two lists, `send-input` in a list, or a kind
    /// that can only be requested (`source-file`) in `allow`.
    pub(crate) fn from_config(agents: &Agents) -> Result<Policy, SettingsError> {
        let lists = [
            ("allow", Rule::Allow, &agents.allow),
            ("request", Rule::Request, &agents.request),
            ("deny", Rule::Deny, &agents.deny),
        ];
        let mut rules: BTreeMap<CommandKind, (&str, Rule)> = BTreeMap::new();
        let mut allowed = Vec::new();
        for (list, rule, names) in lists {
            for name in names {
                let kind = list_entry(list, rule, name)?;
                if let Some((first, _)) = rules.insert(kind, (list, rule))
                    && first != list
                {
                    return Err(SettingsError {
                        at: "[agents]".to_owned(),
                        message: format!("command kind \"{name}\" is in both {first} and {list}"),
                    });
                }
                if rule == Rule::Allow
                    && access(kind) == Access::Dangerous
                    && !allowed.contains(&name.as_str())
                {
                    allowed.push(name.as_str());
                }
            }
        }
        let mut warnings = Vec::new();
        if !allowed.is_empty() {
            warnings.push(format!(
                "agents may run dangerous actions: {}",
                allowed.join(", ")
            ));
        }
        if agents.input == InputMode::Any {
            warnings.push("agents may type into any pane".to_owned());
        }
        let hint = "(set warning = false in [agents] to hide this)";
        Ok(Policy {
            rules: rules
                .into_iter()
                .map(|(kind, (_, rule))| (kind, rule))
                .collect(),
            input: agents.input,
            warnings: if agents.warning {
                warnings
                    .into_iter()
                    .map(|w| format!("{w} {hint}"))
                    .collect()
            } else {
                Vec::new()
            },
        })
    }

    /// What the config grants that the user should be told about.
    #[must_use]
    pub(crate) fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

/// Resolves a name in the `list` list to a kind the list may hold.
fn list_entry(list: &str, rule: Rule, name: &str) -> Result<CommandKind, SettingsError> {
    let at = format!("[agents] {list}");
    let error = |message: String| SettingsError {
        at: at.clone(),
        message,
    };
    let kind = CommandKind::from_name(name)
        .ok_or_else(|| error(format!("unknown command kind \"{name}\"")))?;
    match access(kind) {
        Access::Input => Err(error(format!(
            "\"{name}\" is governed by `input` in [agents], not by this list"
        ))),
        Access::ConfirmOnly if rule == Rule::Allow => Err(error(format!(
            "\"{name}\" can only be requested, not allowed"
        ))),
        _ => Ok(kind),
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
    let denied = |reason| Err(Denied { kind, reason });
    match (access(kind), policy.rules.get(&kind)) {
        (Access::Input, _) => {
            let own = pane_owner == Some(PaneOwner(Some(*id)));
            match policy.input {
                InputMode::Any => Ok(()),
                _ if own => Ok(()),
                InputMode::Confirm => denied(NEEDS_CONFIRMATION),
                InputMode::OwnPanes => denied("agents may only type into panes they created"),
            }
        }
        (Access::ConfirmOnly, Some(Rule::Allow) | None) => denied(
            "agents may not run this command: it needs the user's confirmation, so it can only be put in [agents] request",
        ),
        (_, Some(Rule::Allow)) | (Access::Safe, None) => Ok(()),
        (_, Some(Rule::Request)) => denied(NEEDS_CONFIRMATION),
        (_, Some(Rule::Deny)) => denied("agents may not run this command: denied in [agents] deny"),
        (_, None) => denied(dangerous_reason(kind)),
    }
}

/// Why a dangerous kind the config did not allow is refused.
fn dangerous_reason(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::SelectPane | CommandKind::SelectWindow => {
            "agents may not move a human's focus unless allowed in [agents] allow"
        }
        CommandKind::KillPane => "agents may not close panes unless allowed in [agents] allow",
        CommandKind::DisplayMessage => {
            "agents may not put text on a human's screen unless allowed in [agents] allow"
        }
        _ => "agents may not control clients unless allowed in [agents] allow",
    }
}

#[cfg(test)]
mod tests;
