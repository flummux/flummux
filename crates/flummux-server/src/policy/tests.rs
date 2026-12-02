use super::*;
use crate::model::{ClientId, PaneId};

const DANGEROUS_ONLY: [CommandKind; 5] = [
    CommandKind::AttachClient,
    CommandKind::DetachClient,
    CommandKind::ResizeClient,
    CommandKind::SelectPane,
    CommandKind::SelectWindow,
];

const SAFE: [CommandKind; 5] = [
    CommandKind::NewSession,
    CommandKind::SplitPane,
    CommandKind::NewWindow,
    CommandKind::ResizePane,
    CommandKind::ZoomPane,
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
}

#[test]
fn focus_moves_are_denied_with_their_own_reason() {
    for kind in [CommandKind::SelectPane, CommandKind::SelectWindow] {
        let denied = check(&Policy::safe(), &agent(1), kind, None);
        assert_eq!(
            denied.map_err(|d| d.reason),
            Err("agents may not move a human's focus unless allowed under [dangerous]")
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
    assert_eq!(CommandKind::SplitPane.to_string(), "split-window");
    assert_eq!(CommandKind::NewWindow.to_string(), "new-window");
    assert_eq!(CommandKind::SelectPane.to_string(), "select-pane");
    assert_eq!(CommandKind::SelectWindow.to_string(), "select-window");
    assert_eq!(CommandKind::ResizePane.to_string(), "resize-pane");
    assert_eq!(CommandKind::ZoomPane.to_string(), "zoom-pane");
}
