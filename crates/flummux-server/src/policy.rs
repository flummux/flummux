//! The safe-by-default policy for agents. This is the only place that decides
//! whether an actor may run a command; `State::authorize` is its only caller.
//!
//! The policy decides what an `Actor::Agent` may do. Key bindings and the
//! command line dispatch as `Actor::Human`, which it never restricts.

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
    /// Allowed on panes the agent created, denied on others unless the config allows it.
    OwnPanes,
    /// Governed by `[agents] input`, not by the lists.
    Input,
    /// Denied unless the config requests it, and never allowed outright.
    ConfirmOnly,
}

/// The default access class of `kind`. The only place a kind's class is written.
pub(crate) fn access(kind: CommandKind) -> Access {
    match kind {
        CommandKind::NewSession | CommandKind::SplitPane | CommandKind::NewWindow => Access::Safe,
        CommandKind::AttachClient
        | CommandKind::DetachClient
        | CommandKind::ResizeClient
        | CommandKind::SelectPane
        | CommandKind::SelectWindow
        | CommandKind::DisplayMessage => Access::Dangerous,
        CommandKind::ResizePane
        | CommandKind::ZoomPane
        | CommandKind::ScrollPane
        | CommandKind::BreakPane
        | CommandKind::KillPane => Access::OwnPanes,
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
    /// The most panes one agent may own at once.
    pane_limit: u32,
    /// What the config grants that the user should be told about.
    warnings: Vec<String>,
}

impl Policy {
    /// The default: agents may create sessions, windows and panes, and may
    /// type into, resize, scroll, break out and close the panes they
    /// created, but not anyone else's. They may zoom in only when they
    /// created every pane the zoom hides, or the window's only pane, and
    /// zoom out only when they created the zoomed pane. Everything else is
    /// refused.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn safe() -> Policy {
        Policy {
            rules: BTreeMap::new(),
            input: InputMode::OwnPanes,
            pane_limit: Agents::default().pane_limit,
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
            pane_limit: Agents::default().pane_limit,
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
                    && matches!(access(kind), Access::Dangerous | Access::OwnPanes)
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
            pane_limit: agents.pane_limit,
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

/// The agent that created every pane a check is about. `None` when a person
/// created one, two agents did, or the pane does not exist.
///
/// A named type because `Option<Option<AgentId>>` trips `clippy::option_option`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneOwner(pub(crate) Option<AgentId>);

/// Why an agent may not unzoom a window whose zoomed pane it did not create.
const UNZOOM: &str =
    "this would unzoom a pane the agent did not create, which needs zoom-pane in [agents] allow";

/// Decides whether `actor` may run a command of `kind`.
///
/// `pane_owner` is `Some` for `SendInput` and every [`Access::OwnPanes`]
/// kind, naming who created the panes the command is about.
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
    let own = pane_owner == Some(PaneOwner(Some(*id)));
    match (access(kind), policy.rules.get(&kind)) {
        (Access::Input, _) => match policy.input {
            InputMode::Any => Ok(()),
            _ if own => Ok(()),
            InputMode::Confirm => denied(NEEDS_CONFIRMATION),
            InputMode::OwnPanes => denied("agents may only type into panes they created"),
        },
        (Access::ConfirmOnly, Some(Rule::Allow) | None) => denied(
            "agents may not run this command: it needs the user's confirmation, so it can only be put in [agents] request",
        ),
        (_, Some(Rule::Allow)) | (Access::Safe, None) => Ok(()),
        (Access::OwnPanes, None) if own => Ok(()),
        (_, Some(Rule::Request)) => denied(NEEDS_CONFIRMATION),
        (_, Some(Rule::Deny)) => denied("agents may not run this command: denied in [agents] deny"),
        (_, None) => denied(dangerous_reason(kind)),
    }
}

/// Decides whether `actor` may run a command that unzooms a window: checked
/// as `zoom-pane` on `zoomed`, the zoomed pane. A refusal that no list in
/// `[agents]` caused names the unzoom, since the command's own kind was
/// allowed.
pub(crate) fn check_unzoom(
    policy: &Policy,
    actor: &Actor,
    zoomed: PaneOwner,
) -> Result<(), Denied> {
    check(policy, actor, CommandKind::ZoomPane, Some(zoomed)).map_err(|denied| {
        if policy.rules.contains_key(&CommandKind::ZoomPane) {
            denied
        } else {
            Denied {
                reason: UNZOOM,
                ..denied
            }
        }
    })
}

/// Why an agent may not create another pane.
const PANE_LIMIT: &str = "agents may not own more panes at once than [agents] pane-limit allows";

/// Whether a command of `kind` adds a pane: every session and window holds one.
pub(crate) fn creates_pane(kind: CommandKind) -> bool {
    matches!(
        kind,
        CommandKind::NewSession | CommandKind::NewWindow | CommandKind::SplitPane
    )
}

/// Decides whether `actor` may create another pane when it already owns
/// `owned`. Humans and kinds that create no pane are never limited, and no
/// list lifts the limit.
pub(crate) fn check_pane_limit(
    policy: &Policy,
    actor: &Actor,
    kind: CommandKind,
    owned: usize,
) -> Result<(), Denied> {
    if matches!(actor, Actor::Agent { .. })
        && creates_pane(kind)
        && owned >= policy.pane_limit as usize
    {
        return Err(Denied {
            kind,
            reason: PANE_LIMIT,
        });
    }
    Ok(())
}

/// Why a dangerous kind, or an own-pane kind on another's pane, is refused
/// when the config did not allow it.
fn dangerous_reason(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::SelectPane | CommandKind::SelectWindow => {
            "agents may not move a human's focus unless allowed in [agents] allow"
        }
        CommandKind::ResizePane
        | CommandKind::ZoomPane
        | CommandKind::ScrollPane
        | CommandKind::BreakPane => {
            "agents may not change a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::KillPane => {
            "agents may not close a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::DisplayMessage => {
            "agents may not put text on a human's screen unless allowed in [agents] allow"
        }
        _ => "agents may not control clients unless allowed in [agents] allow",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ClientId, PaneId};
    use flummux_config::Agents;

    const DANGEROUS_ONLY: [CommandKind; 6] = [
        CommandKind::AttachClient,
        CommandKind::DetachClient,
        CommandKind::ResizeClient,
        CommandKind::SelectPane,
        CommandKind::SelectWindow,
        CommandKind::DisplayMessage,
    ];

    const SAFE: [CommandKind; 3] = [
        CommandKind::NewSession,
        CommandKind::SplitPane,
        CommandKind::NewWindow,
    ];

    const OWN_PANES: [CommandKind; 5] = [
        CommandKind::ResizePane,
        CommandKind::ZoomPane,
        CommandKind::ScrollPane,
        CommandKind::BreakPane,
        CommandKind::KillPane,
    ];

    /// Panes agent 1 created.
    const OWN: Option<PaneOwner> = Some(PaneOwner(Some(AgentId(1))));

    /// A pane a person created.
    const A_PERSONS: Option<PaneOwner> = Some(PaneOwner(None));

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
        Policy::with_dangerous([kind], InputMode::OwnPanes)
    }

    /// A dangerous-only command is denied when safe and allowed once listed.
    fn assert_dangerous_only(kind: CommandKind) {
        let denied = check(&Policy::safe(), &agent(1), kind, None);
        assert_eq!(denied.map_err(|d| d.kind), Err(kind));
        assert_eq!(check(&dangerous(kind), &agent(1), kind, None), Ok(()));
        // Listing is per kind: other kinds, listed or not, must not leak through.
        for other in DANGEROUS_ONLY.into_iter().filter(|other| *other != kind) {
            let result = check(&dangerous(kind), &agent(1), other, None);
            assert_eq!(result.map_err(|d| d.kind), Err(other));
        }
        for unrelated in SAFE
            .into_iter()
            .chain(OWN_PANES)
            .chain([CommandKind::SendInput])
        {
            let policy = dangerous(unrelated);
            let result = check(&policy, &agent(1), kind, None);
            assert_eq!(result.map_err(|d| d.kind), Err(kind));
        }
    }

    /// Allowed on agent 1's own pane by default, denied on a person's or
    /// agent 2's, allowed everywhere once listed, and listing it leaks to no
    /// other kind.
    fn assert_own_panes_only(kind: CommandKind) {
        assert_eq!(check(&Policy::safe(), &agent(1), kind, OWN), Ok(()));
        for other in [None, Some(AgentId(2))] {
            let other = Some(PaneOwner(other));
            let denied = check(&Policy::safe(), &agent(1), kind, other);
            assert_eq!(denied.map_err(|d| d.kind), Err(kind));
            assert_eq!(check(&dangerous(kind), &agent(1), kind, other), Ok(()));
            for unrelated in OWN_PANES.into_iter().filter(|k| *k != kind) {
                let result = check(&dangerous(kind), &agent(1), unrelated, other);
                assert_eq!(result.map_err(|d| d.kind), Err(unrelated));
            }
        }
        let unknown = check(&Policy::safe(), &agent(1), kind, None);
        assert_eq!(unknown.map_err(|d| d.kind), Err(kind));
    }

    /// Every kind but `send-input` and `source-file`, each with the owners
    /// its check is made with: none, or for an own-pane kind both an
    /// agent's and a person's.
    fn kinds_with_owners() -> impl Iterator<Item = (CommandKind, Option<PaneOwner>)> {
        let unowned = SAFE.into_iter().chain(DANGEROUS_ONLY).map(|k| (k, None));
        let owned = OWN_PANES
            .into_iter()
            .flat_map(|k| [(k, OWN), (k, A_PERSONS)]);
        unowned.chain(owned)
    }

    #[test]
    fn humans_may_do_everything() {
        let all = kinds_with_owners().chain([(CommandKind::SendInput, A_PERSONS)]);
        for (kind, owner) in all {
            assert_eq!(check(&Policy::safe(), &human(), kind, owner), Ok(()));
        }
    }

    #[test]
    fn agent_new_session_allowed_in_safe_mode() {
        let result = check(&Policy::safe(), &agent(1), CommandKind::NewSession, None);
        assert_eq!(result, Ok(()));
    }

    fn assert_safe(kinds: &[CommandKind]) {
        for &kind in kinds {
            assert_eq!(check(&Policy::safe(), &agent(1), kind, None), Ok(()));
        }
    }

    #[test]
    fn agent_split_and_new_window_allowed_in_safe_mode() {
        assert_safe(&[CommandKind::SplitPane, CommandKind::NewWindow]);
    }

    /// One test per kind, each running `$assert` on its kind, so each kind's
    /// policy test is named after it.
    macro_rules! kind_tests {
    ($assert:ident { $($name:ident: $kind:ident,)* }) => {
        $(
            #[test]
            fn $name() {
                $assert(CommandKind::$kind);
            }
        )*
    };
}

    kind_tests!(assert_dangerous_only {
        agent_attach_client_denied_in_safe_mode_allowed_when_dangerous: AttachClient,
        agent_detach_client_denied_in_safe_mode_allowed_when_dangerous: DetachClient,
        agent_resize_client_denied_in_safe_mode_allowed_when_dangerous: ResizeClient,
        agent_select_pane_denied_in_safe_mode_allowed_when_dangerous: SelectPane,
        agent_select_window_denied_in_safe_mode_allowed_when_dangerous: SelectWindow,
        agent_display_message_denied_by_default: DisplayMessage,
    });

    kind_tests!(assert_own_panes_only {
        agent_resize_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: ResizePane,
        agent_zoom_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: ZoomPane,
        agent_scroll_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: ScrollPane,
        agent_break_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: BreakPane,
        agent_kill_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: KillPane,
    });

    #[test]
    fn focus_moves_are_denied_with_their_own_reason() {
        for kind in [CommandKind::SelectPane, CommandKind::SelectWindow] {
            let denied = check(&Policy::safe(), &agent(1), kind, None);
            assert_eq!(
                denied.map_err(|d| d.reason),
                Err("agents may not move a human's focus unless allowed in [agents] allow")
            );
        }
    }

    #[test]
    fn changes_to_others_panes_are_denied_with_their_own_reason() {
        let reason_on_a_persons =
            |kind| check(&Policy::safe(), &agent(1), kind, A_PERSONS).map_err(|d: Denied| d.reason);
        for kind in [
            CommandKind::ResizePane,
            CommandKind::ZoomPane,
            CommandKind::ScrollPane,
            CommandKind::BreakPane,
        ] {
            assert_eq!(
                reason_on_a_persons(kind),
                Err(
                    "agents may not change a pane they did not create unless allowed in [agents] allow"
                )
            );
        }
        assert_eq!(
            reason_on_a_persons(CommandKind::KillPane),
            Err("agents may not close a pane they did not create unless allowed in [agents] allow")
        );
    }

    #[test]
    fn deny_and_request_apply_to_own_panes_too() {
        let denied = from_lists(&[], &[], &["kill-pane"]).unwrap();
        let result = check(&denied, &agent(1), CommandKind::KillPane, OWN);
        assert_eq!(
            result.map_err(|d| d.reason),
            Err("agents may not run this command: denied in [agents] deny")
        );
        let requested = from_lists(&[], &["kill-pane"], &[]).unwrap();
        let result = check(&requested, &agent(1), CommandKind::KillPane, OWN);
        assert_eq!(result.map_err(|d| d.reason), Err(NEEDS_CONFIRMATION));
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
        let policy = Policy::with_dangerous([], InputMode::Any);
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
        assert_eq!(CommandKind::SplitPane.to_string(), "split-window");
        assert_eq!(CommandKind::NewWindow.to_string(), "new-window");
        assert_eq!(CommandKind::SelectPane.to_string(), "select-pane");
        assert_eq!(CommandKind::SelectWindow.to_string(), "select-window");
        assert_eq!(CommandKind::ResizePane.to_string(), "resize-pane");
        assert_eq!(CommandKind::ZoomPane.to_string(), "zoom-pane");
        assert_eq!(CommandKind::ScrollPane.to_string(), "scroll-pane");
        assert_eq!(CommandKind::SourceFile.to_string(), "source-file");
    }

    #[test]
    fn pane_limit_bounds_what_an_agent_creates() {
        const REASON: &str =
            "agents may not own more panes at once than [agents] pane-limit allows";
        let policy = Policy::safe();
        let split = CommandKind::SplitPane;
        assert_eq!(check_pane_limit(&policy, &agent(1), split, 31), Ok(()));
        let denied = check_pane_limit(&policy, &agent(1), split, 32);
        assert_eq!(
            denied,
            Err(Denied {
                kind: split,
                reason: REASON
            })
        );
        assert_eq!(check_pane_limit(&policy, &human(), split, 1000), Ok(()));
        let resize = CommandKind::ResizePane;
        assert_eq!(check_pane_limit(&policy, &agent(1), resize, 1000), Ok(()));

        let none = Policy::from_config(&Agents {
            pane_limit: 0,
            ..Agents::default()
        })
        .unwrap();
        let session = CommandKind::NewSession;
        let denied = check_pane_limit(&none, &agent(1), session, 0);
        assert_eq!(denied.map_err(|d| d.kind), Err(session));

        let allowed = Policy::from_config(&agents(&["split-window"], &[], &[])).unwrap();
        let denied = check_pane_limit(&allowed, &agent(1), split, 32);
        assert_eq!(denied.map_err(|d| d.reason), Err(REASON));
    }

    fn agents(allow: &[&str], request: &[&str], deny: &[&str]) -> Agents {
        let owned = |names: &[&str]| names.iter().map(ToString::to_string).collect();
        Agents {
            allow: owned(allow),
            request: owned(request),
            deny: owned(deny),
            ..Agents::default()
        }
    }

    fn from_lists(
        allow: &[&str],
        request: &[&str],
        deny: &[&str],
    ) -> Result<Policy, SettingsError> {
        Policy::from_config(&agents(allow, request, deny))
    }

    fn reason(policy: &Policy, kind: CommandKind) -> Result<&'static str, ()> {
        match check(policy, &agent(1), kind, None) {
            Ok(()) => Err(()),
            Err(denied) => Ok(denied.reason),
        }
    }

    #[test]
    fn unzooming_a_persons_pane_is_denied_with_its_own_reason() {
        let zoomed = |policy: &Policy, owner| check_unzoom(policy, &agent(1), PaneOwner(owner));
        assert_eq!(
            zoomed(&Policy::safe(), None),
            Err(Denied {
                kind: CommandKind::ZoomPane,
                reason: "this would unzoom a pane the agent did not create, which needs zoom-pane in [agents] allow",
            })
        );
        assert_eq!(zoomed(&Policy::safe(), Some(AgentId(1))), Ok(()));
        let allowed = dangerous(CommandKind::ZoomPane);
        assert_eq!(zoomed(&allowed, None), Ok(()));
        let denying = from_lists(&[], &[], &["zoom-pane"]).unwrap();
        for owner in [None, Some(AgentId(1))] {
            let denied = zoomed(&denying, owner).unwrap_err();
            assert_eq!(
                denied.reason,
                "agents may not run this command: denied in [agents] deny"
            );
        }
    }

    #[test]
    fn names_round_trip() {
        for kind in CommandKind::ALL {
            assert_eq!(CommandKind::from_name(&kind.to_string()), Some(kind));
        }
        assert_eq!(CommandKind::from_name("kill-server"), None);
    }

    #[test]
    fn empty_config_is_safe() {
        let policy = Policy::from_config(&Agents::default()).unwrap();
        assert_eq!(policy.warnings(), [] as [String; 0]);
        let all: Vec<_> = kinds_with_owners()
            .chain([
                (CommandKind::SendInput, OWN),
                (CommandKind::SendInput, A_PERSONS),
                (CommandKind::SourceFile, None),
            ])
            .collect();
        for kind in CommandKind::ALL {
            assert!(all.iter().any(|(k, _)| *k == kind), "{kind} is not checked");
        }
        for (kind, owner) in all {
            assert_eq!(
                check(&policy, &agent(1), kind, owner),
                check(&Policy::safe(), &agent(1), kind, owner),
            );
        }
    }

    #[test]
    fn allow_grants_dangerous_with_warning() {
        let policy = from_lists(&["select-pane", "detach-client"], &[], &[]).unwrap();
        assert_eq!(
            check(&policy, &agent(1), CommandKind::SelectPane, None),
            Ok(())
        );
        assert_eq!(
            policy.warnings(),
            [
                "agents may run dangerous actions: select-pane, detach-client (set warning = false in [agents] to hide this)"
            ]
        );
        let mut quiet = agents(&["select-pane", "detach-client"], &[], &[]);
        quiet.warning = false;
        let quiet = Policy::from_config(&quiet).unwrap();
        assert_eq!(quiet.warnings(), [] as [String; 0]);
        assert_eq!(quiet.rules, policy.rules);
    }

    #[test]
    fn allowing_an_own_pane_kind_warns() {
        let policy = from_lists(&["kill-pane", "zoom-pane"], &[], &[]).unwrap();
        assert_eq!(
            policy.warnings(),
            [
                "agents may run dangerous actions: kill-pane, zoom-pane (set warning = false in [agents] to hide this)"
            ]
        );
    }

    #[test]
    fn allowing_a_safe_kind_does_not_warn() {
        let policy = from_lists(&["split-window"], &[], &[]).unwrap();
        assert_eq!(policy.warnings(), [] as [String; 0]);
    }

    #[test]
    fn deny_tightens_safe_kind() {
        let policy = from_lists(&[], &[], &["split-window"]).unwrap();
        let denied = check(&policy, &agent(1), CommandKind::SplitPane, None);
        assert_eq!(denied.map_err(|d| d.kind), Err(CommandKind::SplitPane));
        assert!(
            reason(&policy, CommandKind::SplitPane)
                .unwrap()
                .contains("[agents] deny")
        );
        assert_eq!(
            check(&policy, &human(), CommandKind::SplitPane, None),
            Ok(())
        );
    }

    #[test]
    fn request_is_denied_until_prompt_exists() {
        for name in ["select-pane", "split-window"] {
            let policy = from_lists(&[], &[name], &[]).unwrap();
            let kind = CommandKind::from_name(name).unwrap();
            assert_eq!(
                reason(&policy, kind),
                Ok("needs the user's confirmation, which flummux cannot ask for yet")
            );
            assert_eq!(policy.warnings(), [] as [String; 0]);
        }
    }

    #[test]
    fn kind_in_two_lists_is_an_error() {
        let err = from_lists(&["select-pane"], &[], &["select-pane"]).unwrap_err();
        assert_eq!(err.at, "[agents]");
        assert!(err.message.contains("select-pane"));
        assert!(err.message.contains("allow") && err.message.contains("deny"));
    }

    #[test]
    fn send_input_is_governed_by_input() {
        let lists = [
            ("allow", (&["send-input"][..], &[][..], &[][..])),
            ("request", (&[][..], &["send-input"][..], &[][..])),
            ("deny", (&[][..], &[][..], &["send-input"][..])),
        ];
        for (list, (allow, request, deny)) in lists {
            let err = from_lists(allow, request, deny).unwrap_err();
            assert_eq!(err.at, format!("[agents] {list}"));
            assert_eq!(
                err.message,
                "\"send-input\" is governed by `input` in [agents], not by this list"
            );
        }
    }

    #[test]
    fn unknown_kind_is_an_error() {
        let err = from_lists(&[], &["kill-server"], &[]).unwrap_err();
        assert_eq!(err.at, "[agents] request");
        assert_eq!(err.message, "unknown command kind \"kill-server\"");
    }

    #[test]
    fn input_modes() {
        let unowned = Some(PaneOwner(None));
        let own = Some(PaneOwner(Some(AgentId(1))));
        let with_input = |input| {
            Policy::from_config(&Agents {
                input,
                ..Agents::default()
            })
            .unwrap()
        };

        let any = with_input(InputMode::Any);
        assert_eq!(
            check(&any, &agent(1), CommandKind::SendInput, unowned),
            Ok(())
        );
        assert_eq!(
            any.warnings(),
            ["agents may type into any pane (set warning = false in [agents] to hide this)"]
        );

        let confirm = with_input(InputMode::Confirm);
        assert_eq!(
            check(&confirm, &agent(1), CommandKind::SendInput, own),
            Ok(())
        );
        let denied = check(&confirm, &agent(1), CommandKind::SendInput, unowned);
        assert_eq!(
            denied.map_err(|d| d.reason),
            Err("needs the user's confirmation, which flummux cannot ask for yet")
        );
        assert_eq!(confirm.warnings(), [] as [String; 0]);
    }

    #[test]
    fn source_file_may_be_requested_or_denied_but_not_allowed() {
        for (allow, request, deny, accepted) in [
            (&["source-file"][..], &[][..], &[][..], false),
            (&[][..], &["source-file"][..], &[][..], true),
            (&[][..], &[][..], &["source-file"][..], true),
        ] {
            let result = from_lists(allow, request, deny);
            assert_eq!(result.is_ok(), accepted, "{allow:?} {request:?} {deny:?}");
        }
        let error = from_lists(&["source-file"], &[], &[]).unwrap_err();
        assert_eq!(error.at, "[agents] allow");
        assert_eq!(
            error.message,
            "\"source-file\" can only be requested, not allowed"
        );
    }

    #[test]
    fn source_file_is_denied_by_default_and_needs_a_request() {
        let default = from_lists(&[], &[], &[]).unwrap();
        assert_eq!(
            reason(&default, CommandKind::SourceFile),
            Ok(
                "agents may not run this command: it needs the user's confirmation, so it can only be put in [agents] request"
            )
        );
        assert_eq!(default.warnings(), [] as [String; 0]);

        let requested = from_lists(&[], &["source-file"], &[]).unwrap();
        assert_eq!(
            reason(&requested, CommandKind::SourceFile),
            Ok("needs the user's confirmation, which flummux cannot ask for yet")
        );
        assert_eq!(requested.warnings(), [] as [String; 0]);

        let denied = from_lists(&[], &[], &["source-file"]).unwrap();
        assert_eq!(
            reason(&denied, CommandKind::SourceFile),
            Ok("agents may not run this command: denied in [agents] deny")
        );
    }

    #[test]
    fn a_forced_allow_rule_still_denies_source_file() {
        let policy = Policy::with_dangerous([CommandKind::SourceFile], InputMode::OwnPanes);
        assert_eq!(
            reason(&policy, CommandKind::SourceFile),
            reason(&from_lists(&[], &[], &[]).unwrap(), CommandKind::SourceFile)
        );
        assert!(reason(&policy, CommandKind::SourceFile).is_ok());
    }
}
