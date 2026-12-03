use super::*;
use crate::model::{ClientId, PaneId};
use flummux_config::Agents;

const DANGEROUS_ONLY: [CommandKind; 7] = [
    CommandKind::AttachClient,
    CommandKind::DetachClient,
    CommandKind::ResizeClient,
    CommandKind::SelectPane,
    CommandKind::SelectWindow,
    CommandKind::KillPane,
    CommandKind::DisplayMessage,
];

const SAFE: [CommandKind; 6] = [
    CommandKind::NewSession,
    CommandKind::SplitPane,
    CommandKind::NewWindow,
    CommandKind::ResizePane,
    CommandKind::ZoomPane,
    CommandKind::BreakPane,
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
    for unrelated in SAFE.into_iter().chain([CommandKind::SendInput]) {
        let policy = dangerous(unrelated);
        let result = check(&policy, &agent(1), kind, None);
        assert_eq!(result.map_err(|d| d.kind), Err(kind));
    }
}

#[test]
fn humans_may_do_everything() {
    let all = SAFE
        .into_iter()
        .chain(DANGEROUS_ONLY)
        .chain([CommandKind::SendInput]);
    for kind in all {
        let owner = (kind == CommandKind::SendInput).then_some(PaneOwner(None));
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

#[test]
fn agent_resize_and_zoom_pane_allowed_in_safe_mode() {
    assert_safe(&[CommandKind::ResizePane, CommandKind::ZoomPane]);
}

#[test]
fn agent_scroll_pane_allowed() {
    assert_safe(&[CommandKind::ScrollPane]);
}

/// One `assert_dangerous_only` test per kind, so each kind's policy test
/// is named after it.
macro_rules! dangerous_only_tests {
    ($($name:ident: $kind:ident,)*) => {
        $(
            #[test]
            fn $name() {
                assert_dangerous_only(CommandKind::$kind);
            }
        )*
    };
}

dangerous_only_tests! {
    agent_attach_client_denied_in_safe_mode_allowed_when_dangerous: AttachClient,
    agent_detach_client_denied_in_safe_mode_allowed_when_dangerous: DetachClient,
    agent_resize_client_denied_in_safe_mode_allowed_when_dangerous: ResizeClient,
    agent_select_pane_denied_in_safe_mode_allowed_when_dangerous: SelectPane,
    agent_select_window_denied_in_safe_mode_allowed_when_dangerous: SelectWindow,
    agent_kill_pane_denied_by_default_allowed_when_listed: KillPane,
    agent_display_message_denied_by_default: DisplayMessage,
}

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

fn agents(allow: &[&str], request: &[&str], deny: &[&str]) -> Agents {
    let owned = |names: &[&str]| names.iter().map(ToString::to_string).collect();
    Agents {
        allow: owned(allow),
        request: owned(request),
        deny: owned(deny),
        ..Agents::default()
    }
}

fn from_lists(allow: &[&str], request: &[&str], deny: &[&str]) -> Result<Policy, SettingsError> {
    Policy::from_config(&agents(allow, request, deny))
}

fn reason(policy: &Policy, kind: CommandKind) -> Result<&'static str, ()> {
    match check(policy, &agent(1), kind, None) {
        Ok(()) => Err(()),
        Err(denied) => Ok(denied.reason),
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
    for kind in CommandKind::ALL {
        let owner = (kind == CommandKind::SendInput).then_some(PaneOwner(None));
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
