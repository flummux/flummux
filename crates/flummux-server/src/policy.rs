//! The safe-by-default policy for agents. This is the only place that decides
//! whether an actor may run a command, which only `State::authorize` asks, and
//! whether a process may use the command line, which only
//! `State::authorize_command_line` asks.
//!
//! The first decides what an `Actor::Agent` may do. Key bindings and the
//! command line dispatch as `Actor::Human`, which it never restricts, so an
//! agent's process is refused the command line before anything dispatches.

use std::collections::BTreeMap;
use std::time::Duration;

use flummux_config::{Agents, CommandLineAccess, InputMode};

use crate::command::{Actor, CommandKind};
use crate::model::{AgentId, PaneId};
use crate::peer::Sender;
use crate::settings::SettingsError;

/// The reason an agent is refused typing into a pane it did not create under
/// `[agents] input = "own-panes"`.
pub(crate) const OWN_PANES_INPUT: &str =
    "agents may only type into panes they created ([agents] input = \"own-panes\")";

/// The shortest `[agents] confirm-timeout` in milliseconds, which leaves time
/// to read a prompt after its answer guard.
pub(crate) const MIN_CONFIRM_TIMEOUT: u32 = 5_000;
/// The longest `[agents] confirm-timeout` in milliseconds, the longest wait an
/// agent may ask for.
pub(crate) const MAX_CONFIRM_TIMEOUT: u32 = 600_000;

/// What an agent may do with a kind when the config says nothing about it.
/// [`CommandKind::access`] gives each kind's class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Allowed.
    Safe,
    /// Denied unless the config allows it.
    Dangerous,
    /// Allowed on panes the agent created (for the paste buffer kinds, on
    /// buffers it wrote), denied on others unless the config allows it.
    OwnPanes,
    /// Governed by `[agents] input`, not by the lists.
    Input,
    /// Denied unless the config requests it, and never allowed outright.
    ConfirmOnly,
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
    /// Overrides of the defaults in [`CommandKind::access`].
    rules: BTreeMap<CommandKind, Rule>,
    /// Which panes agents may type into.
    input: InputMode,
    /// Whether agents' processes may use the command line.
    command_line: CommandLineAccess,
    /// The most panes one agent may own at once.
    pane_limit: u32,
    /// How many milliseconds the user has to answer a confirmation prompt.
    confirm_timeout: u32,
    /// What the config grants that the user should be told about.
    warnings: Vec<String>,
}

impl Policy {
    /// The default: every kind as [`CommandKind::access`] classes it, typing
    /// only into panes the agent created, and the default limits.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn safe() -> Policy {
        Policy {
            rules: BTreeMap::new(),
            input: InputMode::OwnPanes,
            command_line: CommandLineAccess::Deny,
            pane_limit: Agents::default().pane_limit,
            confirm_timeout: Agents::default().confirm_timeout,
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
            command_line: CommandLineAccess::Deny,
            pane_limit: Agents::default().pane_limit,
            confirm_timeout: Agents::default().confirm_timeout,
            warnings: Vec::new(),
        }
    }

    /// Builds the policy from the `[agents]` table.
    ///
    /// # Errors
    /// A `confirm-timeout` outside `MIN_CONFIRM_TIMEOUT` to
    /// `MAX_CONFIRM_TIMEOUT`, an unknown kind, a kind in two lists,
    /// `pane.input` in a list, or a kind that can only be requested
    /// (`config.reload`) in `allow`.
    pub(crate) fn from_config(agents: &Agents) -> Result<Policy, SettingsError> {
        if !(MIN_CONFIRM_TIMEOUT..=MAX_CONFIRM_TIMEOUT).contains(&agents.confirm_timeout) {
            return Err(SettingsError {
                at: "[agents] confirm-timeout".to_owned(),
                message: format!("must be from {MIN_CONFIRM_TIMEOUT} to {MAX_CONFIRM_TIMEOUT}"),
            });
        }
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
                        message: format!("kind \"{name}\" is in both {first} and {list}"),
                    });
                }
                if rule == Rule::Allow
                    && matches!(kind.access(), Access::Dangerous | Access::OwnPanes)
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
            warnings.push(
                "agents may type into any pane, and so run any flummux command as you from your shell"
                    .to_owned(),
            );
        }
        if agents.command_line == CommandLineAccess::Allow {
            warnings.push(
                "agents may run any flummux command as you: command-line = \"allow\"".to_owned(),
            );
        }
        let hint = "(set warning = false in [agents] to hide this)";
        Ok(Policy {
            rules: rules
                .into_iter()
                .map(|(kind, (_, rule))| (kind, rule))
                .collect(),
            input: agents.input,
            command_line: agents.command_line,
            pane_limit: agents.pane_limit,
            confirm_timeout: agents.confirm_timeout,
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

    /// How long the user has to answer a confirmation prompt.
    #[must_use]
    pub(crate) fn confirm_timeout(&self) -> Duration {
        Duration::from_millis(u64::from(self.confirm_timeout))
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
    let kind = CommandKind::from_name(name).ok_or_else(|| {
        error(format!(
            "unknown kind \"{name}\"; valid kinds: {}",
            listable_kinds()
        ))
    })?;
    match kind.access() {
        Access::Input => Err(error(format!(
            "\"{name}\" is governed by `input` in [agents], not by this list"
        ))),
        Access::ConfirmOnly if rule == Rule::Allow => Err(error(format!(
            "\"{name}\" can only be requested, not allowed"
        ))),
        _ => Ok(kind),
    }
}

/// The names a list in `[agents]` accepts, sorted and comma-separated: every
/// kind except the one `[agents] input` governs.
fn listable_kinds() -> String {
    let mut names: Vec<String> = CommandKind::ALL
        .into_iter()
        .filter(|kind| kind.access() != Access::Input)
        .map(|kind| kind.to_string())
        .collect();
    names.sort();
    names.join(", ")
}

/// Why a command was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Denied {
    /// The refused command.
    pub kind: CommandKind,
    /// A short, user-facing explanation.
    pub reason: &'static str,
}

/// The agent that created every pane, or wrote every paste buffer, a check
/// is about. `None` when a person (or, for a buffer, a pane's program) made
/// one, two agents did, or the pane, window, session or buffer does not
/// exist.
///
/// A named type because `Option<Option<AgentId>>` trips
/// `clippy::option_option`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneOwner(pub(crate) Option<AgentId>);

/// Why an agent may not unzoom a window whose zoomed pane it did not create.
const UNZOOM: &str =
    "this would unzoom a pane the agent did not create, which needs pane.zoom in [agents] allow";

/// What the policy answers when it does not refuse a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The actor may run it.
    Allow,
    /// The actor may run it only once the user confirms it.
    Ask,
}

/// Decides whether `actor` may run a command of `kind`, or must first ask the
/// user: a kind in `[agents] request`, or typing into a pane the agent did
/// not create under `[agents] input = "confirm"`, asks.
///
/// `pane_owner` is `Some` for `SendInput` and every [`Access::OwnPanes`]
/// kind, naming who created the panes, or wrote the paste buffers, the
/// command is about.
pub(crate) fn check(
    policy: &Policy,
    actor: &Actor,
    kind: CommandKind,
    pane_owner: Option<PaneOwner>,
) -> Result<Verdict, Denied> {
    let Actor::Agent { id, .. } = actor else {
        return Ok(Verdict::Allow);
    };
    let denied = |reason| Err(Denied { kind, reason });
    let own = pane_owner == Some(PaneOwner(Some(*id)));
    match (kind.access(), policy.rules.get(&kind)) {
        (Access::Input, _) => match policy.input {
            InputMode::Any => Ok(Verdict::Allow),
            _ if own => Ok(Verdict::Allow),
            InputMode::Confirm => Ok(Verdict::Ask),
            InputMode::OwnPanes => denied(OWN_PANES_INPUT),
        },
        (Access::ConfirmOnly, Some(Rule::Allow) | None) => denied(
            "agents may not run this command: it needs the user's confirmation, so it can only be put in [agents] request",
        ),
        (_, Some(Rule::Allow)) | (Access::Safe, None) => Ok(Verdict::Allow),
        (Access::OwnPanes, None) if own => Ok(Verdict::Allow),
        (_, Some(Rule::Request)) => Ok(Verdict::Ask),
        (_, Some(Rule::Deny)) => denied("agents may not run this command: denied in [agents] deny"),
        (_, None) => denied(dangerous_reason(kind)),
    }
}

/// Decides whether `actor` may run a command that unzooms a window, or must
/// first ask the user: checked as `pane.zoom` on `zoomed`, the zoomed pane.
/// A refusal that no list in `[agents]` caused names the unzoom, since the
/// command's own kind was allowed.
pub(crate) fn check_unzoom(
    policy: &Policy,
    actor: &Actor,
    zoomed: PaneOwner,
) -> Result<Verdict, Denied> {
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

/// Decides whether `actor` may create another pane when it already owns
/// `owned`, for a command of `kind`, which a refusal names. Humans are never
/// limited, no list lifts the limit, and it never asks the user.
pub(crate) fn check_pane_limit(
    policy: &Policy,
    actor: &Actor,
    kind: CommandKind,
    owned: usize,
) -> Result<(), Denied> {
    if matches!(actor, Actor::Agent { .. }) && owned >= policy.pane_limit as usize {
        return Err(Denied {
            kind,
            reason: PANE_LIMIT,
        });
    }
    Ok(())
}

/// Why a command line was refused: whose process sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CommandLineRefused {
    /// One in a pane an agent made.
    #[error(
        "command line refused: this process belongs to an agent's pane ({0}); use the flummux MCP tools ([agents] command-line = \"deny\")"
    )]
    OwnedPane(PaneId),
    /// One of an agent's own.
    #[error(
        "command line refused: this process belongs to {0}; use the flummux MCP tools ([agents] command-line = \"deny\")"
    )]
    Agent(AgentId),
    /// One that may be an agent's.
    #[error(
        "command line refused: cannot tell whether an agent's process sent this ([agents] command-line = \"deny\")"
    )]
    Unknown,
}

/// Decides whether `sender` may use the command line, for any command at all:
/// under `[agents] command-line = "deny"` only a person may.
pub(crate) fn check_command_line(
    policy: &Policy,
    sender: Sender,
) -> Result<(), CommandLineRefused> {
    if policy.command_line == CommandLineAccess::Allow {
        return Ok(());
    }
    match sender {
        Sender::Person => Ok(()),
        Sender::OwnedPane { pane, .. } => Err(CommandLineRefused::OwnedPane(pane)),
        Sender::Agent(agent) => Err(CommandLineRefused::Agent(agent)),
        Sender::Unknown => Err(CommandLineRefused::Unknown),
    }
}

/// The most highlights one agent may start in any [`HIGHLIGHT_WINDOW`].
pub(crate) const HIGHLIGHT_LIMIT: usize = 5;

/// The span in which an agent may start at most [`HIGHLIGHT_LIMIT`]
/// highlights.
pub(crate) const HIGHLIGHT_WINDOW: Duration = Duration::from_secs(60);

/// Why an agent may not start another highlight.
const HIGHLIGHT_RATE: &str = "agents may highlight at most 5 panes a minute";

/// Decides whether `actor` may start another highlight when it started
/// `recent` in the last [`HIGHLIGHT_WINDOW`], for a command of `kind`, which a
/// refusal names. Humans are never limited, no list lifts the limit, and it
/// never asks the user.
pub(crate) fn check_highlight_rate(
    actor: &Actor,
    kind: CommandKind,
    recent: usize,
) -> Result<(), Denied> {
    if matches!(actor, Actor::Agent { .. }) && recent >= HIGHLIGHT_LIMIT {
        return Err(Denied {
            kind,
            reason: HIGHLIGHT_RATE,
        });
    }
    Ok(())
}

/// Why a dangerous kind, or an own-pane kind on a pane or buffer the agent
/// did not make, is refused when the config did not allow it.
fn dangerous_reason(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::SelectPane | CommandKind::SelectWindow => {
            "agents may not move a human's focus unless allowed in [agents] allow"
        }
        CommandKind::ResizePane
        | CommandKind::ZoomPane
        | CommandKind::ScrollPane
        | CommandKind::BreakPane
        | CommandKind::JoinPane => {
            "agents may not change a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::KillPane => {
            "agents may not close a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::KillSession | CommandKind::KillWindow => {
            "agents may not close a session or window with a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::RenameSession | CommandKind::RenameWindow => {
            "agents may not rename a session or window with a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::SetOption => {
            "agents may not set an option of a session with a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::CapturePane => {
            "agents may not read a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::RespawnPane => {
            "agents may not start a program in a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::HighlightPane => {
            "agents may not highlight a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::DisplayMessage => {
            "agents may not put text on a human's screen unless allowed in [agents] allow"
        }
        CommandKind::KillServer => {
            "agents may not stop the server unless allowed in [agents] allow"
        }
        CommandKind::BufferWrite => {
            "agents may only change paste buffers they wrote, and must give a new one a name, unless allowed in [agents] allow"
        }
        CommandKind::BufferRead => {
            "agents may not read a paste buffer they did not write unless allowed in [agents] allow"
        }
        CommandKind::ClientClipboard => {
            "agents may not set the system clipboard unless allowed in [agents] allow"
        }
        CommandKind::WindowLayout => {
            "agents may not rearrange a window with a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::SwapPane => {
            "agents may not move a pane they did not create unless allowed in [agents] allow"
        }
        CommandKind::PromptUser => {
            "agents may not ask a person questions unless allowed in [agents] allow"
        }
        _ => "agents may not control clients unless allowed in [agents] allow",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::CommandError;
    use crate::model::{ClientId, PaneId};
    use flummux_config::Agents;

    const DANGEROUS_ONLY: [CommandKind; 10] = [
        CommandKind::AttachClient,
        CommandKind::DetachClient,
        CommandKind::ResizeClient,
        CommandKind::SelectPane,
        CommandKind::SelectWindow,
        CommandKind::DisplayMessage,
        CommandKind::KillServer,
        CommandKind::SwitchClient,
        CommandKind::ClientClipboard,
        CommandKind::PromptUser,
    ];

    const SAFE: [CommandKind; 4] = [
        CommandKind::NewSession,
        CommandKind::SplitPane,
        CommandKind::NewWindow,
        CommandKind::ServerList,
    ];

    const OWN_PANES: [CommandKind; 16] = [
        CommandKind::ResizePane,
        CommandKind::ZoomPane,
        CommandKind::ScrollPane,
        CommandKind::BreakPane,
        CommandKind::JoinPane,
        CommandKind::KillPane,
        CommandKind::KillSession,
        CommandKind::KillWindow,
        CommandKind::RenameSession,
        CommandKind::RenameWindow,
        CommandKind::CapturePane,
        CommandKind::WindowLayout,
        CommandKind::SwapPane,
        CommandKind::RespawnPane,
        CommandKind::HighlightPane,
        CommandKind::SetOption,
    ];

    /// The own-object kinds whose objects are paste buffers: allowed on the
    /// buffers the agent wrote, which the check is told as their owner.
    const OWN_BUFFERS: [CommandKind; 2] = [CommandKind::BufferWrite, CommandKind::BufferRead];

    /// Every kind allowed on what the agent made and dangerous otherwise.
    fn own_kinds() -> impl Iterator<Item = CommandKind> {
        OWN_PANES.into_iter().chain(OWN_BUFFERS)
    }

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

    /// Asserts agent 1 is refused `kind` on panes `owner` created by
    /// default, and allowed it once `[agents] allow` lists it.
    fn assert_denied_until_listed(kind: CommandKind, owner: Option<PaneOwner>) {
        let denied = check(&Policy::safe(), &agent(1), kind, owner);
        assert_eq!(denied.map_err(|d| d.kind), Err(kind));
        let listed = check(&dangerous(kind), &agent(1), kind, owner);
        assert_eq!(listed, Ok(Verdict::Allow));
    }

    /// A dangerous-only command is denied when safe and allowed once listed.
    fn assert_dangerous_only(kind: CommandKind) {
        assert_denied_until_listed(kind, None);
        // Listing is per kind: other kinds, listed or not, must not leak
        // through.
        for other in DANGEROUS_ONLY.into_iter().filter(|other| *other != kind) {
            let result = check(&dangerous(kind), &agent(1), other, None);
            assert_eq!(result.map_err(|d| d.kind), Err(other));
        }
        for unrelated in SAFE
            .into_iter()
            .chain(own_kinds())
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
        assert_eq!(
            check(&Policy::safe(), &agent(1), kind, OWN),
            Ok(Verdict::Allow)
        );
        for other in [None, Some(AgentId(2))] {
            let other = Some(PaneOwner(other));
            assert_denied_until_listed(kind, other);
            for unrelated in own_kinds().filter(|k| *k != kind) {
                let result = check(&dangerous(kind), &agent(1), unrelated, other);
                assert_eq!(result.map_err(|d| d.kind), Err(unrelated));
            }
        }
        let unknown = check(&Policy::safe(), &agent(1), kind, None);
        assert_eq!(unknown.map_err(|d| d.kind), Err(kind));
    }

    /// Every kind but `pane.input` and `config.reload`, each with the owners
    /// its check is made with: none, or for an own-pane kind both an
    /// agent's and a person's.
    fn kinds_with_owners() -> impl Iterator<Item = (CommandKind, Option<PaneOwner>)> {
        let unowned = SAFE.into_iter().chain(DANGEROUS_ONLY).map(|k| (k, None));
        let owned = own_kinds().flat_map(|k| [(k, OWN), (k, A_PERSONS)]);
        unowned.chain(owned)
    }

    #[test]
    fn humans_may_do_everything() {
        let all = kinds_with_owners().chain([(CommandKind::SendInput, A_PERSONS)]);
        for (kind, owner) in all {
            assert_eq!(
                check(&Policy::safe(), &human(), kind, owner),
                Ok(Verdict::Allow)
            );
        }
    }

    #[test]
    fn agent_new_session_allowed_in_safe_mode() {
        let result = check(&Policy::safe(), &agent(1), CommandKind::NewSession, None);
        assert_eq!(result, Ok(Verdict::Allow));
    }

    fn assert_safe(kinds: &[CommandKind]) {
        for &kind in kinds {
            assert_eq!(
                check(&Policy::safe(), &agent(1), kind, None),
                Ok(Verdict::Allow)
            );
        }
    }

    #[test]
    fn agent_split_and_new_window_allowed_in_safe_mode() {
        assert_safe(&[CommandKind::SplitPane, CommandKind::NewWindow]);
    }

    #[test]
    fn agent_listing_allowed_in_safe_mode() {
        assert_safe(&[CommandKind::ServerList]);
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
        agent_kill_server_denied_by_default_allowed_when_listed: KillServer,
        agent_switch_client_denied_by_default_allowed_when_listed: SwitchClient,
        agent_client_clipboard_denied_by_default_allowed_when_listed: ClientClipboard,
        agent_prompt_user_denied_by_default_allowed_when_listed: PromptUser,
    });

    kind_tests!(assert_own_panes_only {
        agent_resize_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: ResizePane,
        agent_zoom_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: ZoomPane,
        agent_scroll_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: ScrollPane,
        agent_break_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: BreakPane,
        agent_join_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: JoinPane,
        agent_kill_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: KillPane,
        agent_capture_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed: CapturePane,
    });

    kind_tests!(assert_own_panes_only {
        agent_kill_session_allowed_on_own_panes_denied_on_others_allowed_when_listed: KillSession,
        agent_kill_window_allowed_on_own_panes_denied_on_others_allowed_when_listed: KillWindow,
        agent_rename_session_allowed_on_own_panes_denied_on_others_allowed_when_listed:
            RenameSession,
        agent_rename_window_allowed_on_own_panes_denied_on_others_allowed_when_listed: RenameWindow,
    });

    kind_tests!(assert_own_panes_only {
        agent_buffer_write_allowed_on_own_buffers_denied_on_others_allowed_when_listed: BufferWrite,
        agent_buffer_read_allowed_on_own_buffers_denied_on_others_allowed_when_listed: BufferRead,
        agent_window_layout_allowed_on_own_panes_denied_on_others_allowed_when_listed: WindowLayout,
        agent_swap_pane_allowed_on_own_panes_denied_on_others_allowed_when_listed: SwapPane,
        agent_highlight_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed:
            HighlightPane,
        agent_set_option_allowed_on_own_panes_denied_on_others_allowed_when_listed: SetOption,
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

    /// Asserts that each of `kinds`, run by agent 1 on a person's pane, is
    /// denied with `reason`.
    fn assert_denied_on_a_persons(kinds: &[CommandKind], reason: &str) {
        for &kind in kinds {
            let denied = check(&Policy::safe(), &agent(1), kind, A_PERSONS);
            assert_eq!(denied.map_err(|d| d.reason), Err(reason), "{kind}");
        }
    }

    #[test]
    fn changes_to_others_panes_are_denied_with_their_own_reason() {
        assert_denied_on_a_persons(
            &[
                CommandKind::ResizePane,
                CommandKind::ZoomPane,
                CommandKind::ScrollPane,
                CommandKind::BreakPane,
                CommandKind::JoinPane,
            ],
            "agents may not change a pane they did not create unless allowed in [agents] allow",
        );
        assert_denied_on_a_persons(
            &[CommandKind::KillPane],
            "agents may not close a pane they did not create unless allowed in [agents] allow",
        );
    }

    #[test]
    fn kills_and_renames_of_what_others_made_are_denied_with_their_own_reason() {
        assert_denied_on_a_persons(
            &[CommandKind::KillSession, CommandKind::KillWindow],
            "agents may not close a session or window with a pane they did not create unless allowed in [agents] allow",
        );
        assert_denied_on_a_persons(
            &[CommandKind::RenameSession, CommandKind::RenameWindow],
            "agents may not rename a session or window with a pane they did not create unless allowed in [agents] allow",
        );
        assert_denied_on_a_persons(
            &[CommandKind::SetOption],
            "agents may not set an option of a session with a pane they did not create unless allowed in [agents] allow",
        );
    }

    /// Asserts that an agent is refused `kind` by default, for `reason`.
    fn assert_refused_by_default(kind: CommandKind, reason: &'static str) {
        let denied = check(&Policy::safe(), &agent(1), kind, None);
        assert_eq!(denied.map_err(|d| d.reason), Err(reason));
    }

    #[test]
    fn rearranging_and_moving_others_panes_are_denied_with_their_own_reasons() {
        assert_denied_on_a_persons(
            &[CommandKind::WindowLayout],
            "agents may not rearrange a window with a pane they did not create unless allowed in [agents] allow",
        );
        assert_denied_on_a_persons(
            &[CommandKind::SwapPane],
            "agents may not move a pane they did not create unless allowed in [agents] allow",
        );
    }

    #[test]
    fn stopping_the_server_is_denied_with_its_own_reason() {
        assert_refused_by_default(
            CommandKind::KillServer,
            "agents may not stop the server unless allowed in [agents] allow",
        );
    }

    #[test]
    fn allowing_client_switch_warns_and_denies_with_the_client_reason() {
        assert_refused_by_default(
            CommandKind::SwitchClient,
            "agents may not control clients unless allowed in [agents] allow",
        );
        let policy = Policy::from_config(&agents(&["client.switch"], &[], &[])).unwrap();
        assert_eq!(
            policy.warnings(),
            [
                "agents may run dangerous actions: client.switch (set warning = false in [agents] to hide this)"
            ]
        );
    }

    #[test]
    fn reading_others_panes_is_denied_with_its_own_reason() {
        let denied = check(
            &Policy::safe(),
            &agent(1),
            CommandKind::CapturePane,
            A_PERSONS,
        );
        assert_eq!(
            denied.map_err(|d| d.reason),
            Err("agents may not read a pane they did not create unless allowed in [agents] allow")
        );
    }

    #[test]
    fn buffer_and_clipboard_kinds_are_denied_with_their_own_reasons() {
        assert_denied_on_a_persons(
            &[CommandKind::BufferWrite],
            "agents may only change paste buffers they wrote, and must give a new one a name, unless allowed in [agents] allow",
        );
        assert_denied_on_a_persons(
            &[CommandKind::BufferRead],
            "agents may not read a paste buffer they did not write unless allowed in [agents] allow",
        );
        let denied = check(
            &Policy::safe(),
            &agent(1),
            CommandKind::ClientClipboard,
            None,
        );
        assert_eq!(
            denied.map_err(|d| d.reason),
            Err("agents may not set the system clipboard unless allowed in [agents] allow")
        );
    }

    #[test]
    fn allowing_a_buffer_or_clipboard_kind_warns() {
        let policy = from_lists(
            &["buffer.write", "buffer.read", "client.clipboard"],
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(
            policy.warnings(),
            [
                "agents may run dangerous actions: buffer.write, buffer.read, client.clipboard (set warning = false in [agents] to hide this)"
            ]
        );
    }

    #[test]
    fn agent_respawn_pane_allowed_on_own_pane_denied_on_others_allowed_when_listed() {
        assert_own_panes_only(CommandKind::RespawnPane);
        assert_denied_on_a_persons(
            &[CommandKind::RespawnPane],
            "agents may not start a program in a pane they did not create unless allowed in [agents] allow",
        );
    }

    #[test]
    fn a_highlight_of_a_persons_pane_is_denied_with_its_own_reason() {
        assert_denied_on_a_persons(
            &[CommandKind::HighlightPane],
            "agents may not highlight a pane they did not create unless allowed in [agents] allow",
        );
    }

    #[test]
    fn the_highlight_rate_bounds_agents_only() {
        let kind = CommandKind::HighlightPane;
        assert!(check_highlight_rate(&agent(1), kind, HIGHLIGHT_LIMIT - 1).is_ok());
        let over = check_highlight_rate(&agent(1), kind, HIGHLIGHT_LIMIT).unwrap_err();
        assert_eq!(
            (over.kind, over.reason),
            (kind, "agents may highlight at most 5 panes a minute")
        );
        assert!(check_highlight_rate(&human(), kind, 100).is_ok());
    }

    #[test]
    fn deny_and_request_apply_to_own_panes_too() {
        let denied = from_lists(&[], &[], &["pane.kill"]).unwrap();
        let result = check(&denied, &agent(1), CommandKind::KillPane, OWN);
        assert_eq!(
            result.map_err(|d| d.reason),
            Err("agents may not run this command: denied in [agents] deny")
        );
        let requested = from_lists(&[], &["pane.kill"], &[]).unwrap();
        let result = check(&requested, &agent(1), CommandKind::KillPane, OWN);
        assert_eq!(result, Ok(Verdict::Ask));
    }

    #[test]
    fn agent_input_to_own_pane_allowed_in_safe_mode() {
        let result = check(
            &Policy::safe(),
            &agent(1),
            CommandKind::SendInput,
            Some(PaneOwner(Some(AgentId(1)))),
        );
        assert_eq!(result, Ok(Verdict::Allow));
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
            assert_eq!(
                result.map_err(|d| d.reason),
                Err(OWN_PANES_INPUT),
                "{owner:?}"
            );
        }
        assert_eq!(
            OWN_PANES_INPUT,
            "agents may only type into panes they created ([agents] input = \"own-panes\")"
        );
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
            assert_eq!(result, Ok(Verdict::Allow));
        }
    }

    #[test]
    fn kind_names_are_object_dot_verb() {
        let names: Vec<String> = CommandKind::ALL.iter().map(ToString::to_string).collect();
        assert_eq!(
            names,
            [
                "session.new",
                "client.attach",
                "client.detach",
                "client.resize",
                "pane.input",
                "pane.split",
                "window.new",
                "pane.focus",
                "window.focus",
                "pane.resize",
                "pane.zoom",
                "pane.kill",
                "pane.break",
                "pane.scroll",
                "client.message",
                "config.reload",
                "session.kill",
                "window.kill",
                "session.rename",
                "window.rename",
                "server.kill",
                "server.list",
                "pane.read",
                "client.switch",
                "buffer.write",
                "buffer.read",
                "pane.join",
                "window.layout",
                "pane.swap",
                "pane.respawn",
                "pane.highlight",
                "session.option",
                "client.prompt",
                "client.clipboard",
            ]
        );
    }

    fn unknown_kind_message(name: &str) -> String {
        format!(
            "unknown kind \"{name}\"; valid kinds: buffer.read, buffer.write, client.attach, client.clipboard, client.detach, client.message, client.prompt, client.resize, client.switch, config.reload, pane.break, pane.focus, pane.highlight, pane.join, pane.kill, pane.read, pane.resize, pane.respawn, pane.scroll, pane.split, pane.swap, pane.zoom, server.kill, server.list, session.kill, session.new, session.option, session.rename, window.focus, window.kill, window.layout, window.new, window.rename"
        )
    }

    #[test]
    fn old_kind_names_are_unknown() {
        let allowed = from_lists(&["zoom-pane"], &[], &[]).unwrap_err();
        assert_eq!(allowed.at, "[agents] allow");
        assert_eq!(allowed.message, unknown_kind_message("zoom-pane"));
        let denied = from_lists(&[], &[], &["select-pane"]).unwrap_err();
        assert_eq!(denied.at, "[agents] deny");
        assert_eq!(denied.message, unknown_kind_message("select-pane"));
    }

    #[test]
    fn denials_name_the_kind_as_the_config_spells_it() {
        for kind in CommandKind::ALL {
            let text = CommandError::Denied(Denied { kind, reason: "r" }).to_string();
            assert_eq!(text, format!("{kind} denied: r"));
            let name = text.split(" denied: ").next().unwrap();
            assert_eq!(CommandKind::from_name(name), Some(kind));
        }
        let denied = check(&Policy::safe(), &agent(1), CommandKind::SelectPane, None).unwrap_err();
        assert_eq!(
            CommandError::Denied(denied).to_string(),
            "pane.focus denied: agents may not move a human's focus unless allowed in [agents] allow"
        );
    }

    #[test]
    fn confirm_timeout_defaults_to_thirty_seconds() {
        assert_eq!(Policy::safe().confirm_timeout(), Duration::from_secs(30));
        let policy = Policy::from_config(&Agents::default()).expect("default config");
        assert_eq!(policy.confirm_timeout(), Duration::from_secs(30));
        let dangerous = Policy::with_dangerous([], InputMode::OwnPanes);
        assert_eq!(dangerous.confirm_timeout(), Duration::from_secs(30));
    }

    #[test]
    fn confirm_timeout_outside_its_bounds_is_an_error() {
        let with = |confirm_timeout| {
            Policy::from_config(&Agents {
                confirm_timeout,
                ..Agents::default()
            })
        };
        for bad in [0, 4_999, 600_001] {
            let error = with(bad).expect_err("out of bounds");
            assert_eq!(
                error.to_string(),
                "[agents] confirm-timeout: must be from 5000 to 600000"
            );
        }
        let low = with(5_000).expect("lowest");
        assert_eq!(low.confirm_timeout(), Duration::from_secs(5));
        let high = with(600_000).expect("highest");
        assert_eq!(high.confirm_timeout(), Duration::from_secs(600));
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

        let none = Policy::from_config(&Agents {
            pane_limit: 0,
            ..Agents::default()
        })
        .unwrap();
        let session = CommandKind::NewSession;
        let denied = check_pane_limit(&none, &agent(1), session, 0);
        assert_eq!(denied.map_err(|d| d.kind), Err(session));

        let allowed = Policy::from_config(&agents(&["pane.split"], &[], &[])).unwrap();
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
            Ok(_) => Err(()),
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
                reason: "this would unzoom a pane the agent did not create, which needs pane.zoom in [agents] allow",
            })
        );
        assert_eq!(
            zoomed(&Policy::safe(), Some(AgentId(1))),
            Ok(Verdict::Allow)
        );
        let allowed = dangerous(CommandKind::ZoomPane);
        assert_eq!(zoomed(&allowed, None), Ok(Verdict::Allow));
        let denying = from_lists(&[], &[], &["pane.zoom"]).unwrap();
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
        let policy = from_lists(&["pane.focus", "client.detach"], &[], &[]).unwrap();
        assert_eq!(
            check(&policy, &agent(1), CommandKind::SelectPane, None),
            Ok(Verdict::Allow)
        );
        assert_eq!(
            policy.warnings(),
            [
                "agents may run dangerous actions: pane.focus, client.detach (set warning = false in [agents] to hide this)"
            ]
        );
        let mut quiet = agents(&["pane.focus", "client.detach"], &[], &[]);
        quiet.warning = false;
        let quiet = Policy::from_config(&quiet).unwrap();
        assert_eq!(quiet.warnings(), [] as [String; 0]);
        assert_eq!(quiet.rules, policy.rules);
    }

    #[test]
    fn allowing_an_own_pane_kind_warns() {
        let policy = from_lists(&["pane.kill", "pane.zoom"], &[], &[]).unwrap();
        assert_eq!(
            policy.warnings(),
            [
                "agents may run dangerous actions: pane.kill, pane.zoom (set warning = false in [agents] to hide this)"
            ]
        );
    }

    #[test]
    fn allowing_a_safe_kind_does_not_warn() {
        let policy = from_lists(&["pane.split"], &[], &[]).unwrap();
        assert_eq!(policy.warnings(), [] as [String; 0]);
    }

    #[test]
    fn deny_tightens_safe_kind() {
        let policy = from_lists(&[], &[], &["pane.split"]).unwrap();
        let denied = check(&policy, &agent(1), CommandKind::SplitPane, None);
        assert_eq!(denied.map_err(|d| d.kind), Err(CommandKind::SplitPane));
        assert!(
            reason(&policy, CommandKind::SplitPane)
                .unwrap()
                .contains("[agents] deny")
        );
        assert_eq!(
            check(&policy, &human(), CommandKind::SplitPane, None),
            Ok(Verdict::Allow)
        );
    }

    #[test]
    fn a_requested_kind_asks() {
        let policy = from_lists(&[], &["pane.kill"], &[]).unwrap();
        for owner in [OWN, A_PERSONS, Some(PaneOwner(Some(AgentId(2))))] {
            let result = check(&policy, &agent(1), CommandKind::KillPane, owner);
            assert_eq!(result, Ok(Verdict::Ask), "{owner:?}");
        }
        assert_eq!(
            check(&policy, &human(), CommandKind::KillPane, A_PERSONS),
            Ok(Verdict::Allow)
        );
        for name in ["pane.focus", "pane.split"] {
            let policy = from_lists(&[], &[name], &[]).unwrap();
            let kind = CommandKind::from_name(name).unwrap();
            assert_eq!(check(&policy, &agent(1), kind, None), Ok(Verdict::Ask));
            assert_eq!(policy.warnings(), [] as [String; 0]);
        }
    }

    #[test]
    fn kind_in_two_lists_is_an_error() {
        let err = from_lists(&["pane.focus"], &[], &["pane.focus"]).unwrap_err();
        assert_eq!(err.at, "[agents]");
        assert_eq!(err.message, "kind \"pane.focus\" is in both allow and deny");
    }

    #[test]
    fn send_input_is_governed_by_input() {
        let lists = [
            ("allow", (&["pane.input"][..], &[][..], &[][..])),
            ("request", (&[][..], &["pane.input"][..], &[][..])),
            ("deny", (&[][..], &[][..], &["pane.input"][..])),
        ];
        for (list, (allow, request, deny)) in lists {
            let err = from_lists(allow, request, deny).unwrap_err();
            assert_eq!(err.at, format!("[agents] {list}"));
            assert_eq!(
                err.message,
                "\"pane.input\" is governed by `input` in [agents], not by this list"
            );
        }
    }

    #[test]
    fn unknown_kind_is_an_error() {
        let err = from_lists(&[], &["kill-server"], &[]).unwrap_err();
        assert_eq!(err.at, "[agents] request");
        assert_eq!(err.message, unknown_kind_message("kill-server"));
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
            Ok(Verdict::Allow)
        );
        assert_eq!(
            any.warnings(),
            [
                "agents may type into any pane, and so run any flummux command as you from your shell (set warning = false in [agents] to hide this)"
            ]
        );

        let confirm = with_input(InputMode::Confirm);
        assert_eq!(
            check(&confirm, &agent(1), CommandKind::SendInput, own),
            Ok(Verdict::Allow)
        );
        for other in [unowned, Some(PaneOwner(Some(AgentId(2))))] {
            let asked = check(&confirm, &agent(1), CommandKind::SendInput, other);
            assert_eq!(asked, Ok(Verdict::Ask), "{other:?}");
        }
        assert_eq!(confirm.warnings(), [] as [String; 0]);
    }

    #[test]
    fn allowing_the_command_line_warns() {
        let warnings = |command_line, warning| {
            let agents = Agents {
                command_line,
                warning,
                ..Agents::default()
            };
            Policy::from_config(&agents).unwrap().warnings().to_vec()
        };
        assert_eq!(
            warnings(CommandLineAccess::Allow, true),
            [
                "agents may run any flummux command as you: command-line = \"allow\" (set warning = false in [agents] to hide this)"
            ]
        );
        assert_eq!(warnings(CommandLineAccess::Allow, false), [] as [String; 0]);
        assert_eq!(warnings(CommandLineAccess::Deny, true), [] as [String; 0]);
    }

    #[test]
    fn the_command_line_is_checked_by_sender() {
        let (pane, agent) = (PaneId(3), AgentId(0));
        let refusals = [
            (
                Sender::OwnedPane { pane, agent },
                CommandLineRefused::OwnedPane(pane),
                "command line refused: this process belongs to an agent's pane (%3); use the flummux MCP tools ([agents] command-line = \"deny\")",
            ),
            (
                Sender::Agent(agent),
                CommandLineRefused::Agent(agent),
                "command line refused: this process belongs to agent 0; use the flummux MCP tools ([agents] command-line = \"deny\")",
            ),
            (
                Sender::Unknown,
                CommandLineRefused::Unknown,
                "command line refused: cannot tell whether an agent's process sent this ([agents] command-line = \"deny\")",
            ),
        ];
        let deny = Policy::from_config(&Agents::default()).unwrap();
        let allow = Policy::from_config(&Agents {
            command_line: CommandLineAccess::Allow,
            ..Agents::default()
        })
        .unwrap();
        for (sender, refused, text) in refusals {
            assert_eq!(refused.to_string(), text);
            assert_eq!(check_command_line(&deny, sender), Err(refused));
            assert_eq!(check_command_line(&allow, sender), Ok(()));
        }
        for policy in [deny, allow] {
            assert_eq!(check_command_line(&policy, Sender::Person), Ok(()));
        }
    }

    #[test]
    fn source_file_may_be_requested_or_denied_but_not_allowed() {
        for (allow, request, deny, accepted) in [
            (&["config.reload"][..], &[][..], &[][..], false),
            (&[][..], &["config.reload"][..], &[][..], true),
            (&[][..], &[][..], &["config.reload"][..], true),
        ] {
            let result = from_lists(allow, request, deny);
            assert_eq!(result.is_ok(), accepted, "{allow:?} {request:?} {deny:?}");
        }
        let error = from_lists(&["config.reload"], &[], &[]).unwrap_err();
        assert_eq!(error.at, "[agents] allow");
        assert_eq!(
            error.message,
            "\"config.reload\" can only be requested, not allowed"
        );
    }

    #[test]
    fn source_file_is_denied_by_default_and_when_denied() {
        let default = from_lists(&[], &[], &[]).unwrap();
        assert_eq!(
            reason(&default, CommandKind::SourceFile),
            Ok(
                "agents may not run this command: it needs the user's confirmation, so it can only be put in [agents] request"
            )
        );
        assert_eq!(default.warnings(), [] as [String; 0]);

        let denied = from_lists(&[], &[], &["config.reload"]).unwrap();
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

    #[test]
    fn source_file_is_never_allowed_without_the_prompt() {
        let policies = [
            (from_lists(&[], &[], &[]).unwrap(), false),
            (from_lists(&[], &["config.reload"], &[]).unwrap(), true),
            (from_lists(&[], &[], &["config.reload"]).unwrap(), false),
            (
                Policy::with_dangerous([CommandKind::SourceFile], InputMode::OwnPanes),
                false,
            ),
        ];
        for (policy, asks) in policies {
            let result = check(&policy, &agent(1), CommandKind::SourceFile, None);
            assert_ne!(result, Ok(Verdict::Allow), "{policy:?}");
            assert_eq!(result == Ok(Verdict::Ask), asks, "{policy:?}");
            assert_eq!(policy.warnings(), [] as [String; 0]);
        }
    }
}
