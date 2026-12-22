//! `set-option` from a shell and from a key: whose option it sets, what the
//! formats read back, and what it refuses.

use super::scripting::{self, configured_state, one_session, printed, run, split};
use super::wire::Wire;
use super::*;
use crate::testing::config_from;

const TAGS: &str = "#{session_name}\t#{@picker-ephemeral}";

/// The issue's use: a picker tags a session and filters on the tag.
#[test]
fn a_picker_tags_one_session_and_reads_the_tag_back() {
    let mut state = one_session(Limits::default(), "a", b"");
    scripting::new_session(&mut state, "b");
    let tag = ["set-option", "-t", "$1", "@picker-ephemeral", "1"];
    assert_eq!(printed(&mut state, &tag, None), "");
    let tags = ["list-sessions", "-F", TAGS];
    assert_eq!(printed(&mut state, &tags, None), "a\t\nb\t1\n");
    for target in ["b", "=b"] {
        printed(
            &mut state,
            &["set", "-t", target, "-u", "@picker-ephemeral"],
            None,
        );
        assert_eq!(printed(&mut state, &tags, None), "a\t\nb\t\n");
        printed(&mut state, &tag, None);
    }
}

#[test]
fn set_option_without_a_target_is_for_the_current_session() {
    let mut state = one_session(Limits::default(), "a", b"");
    scripting::new_session(&mut state, "b");
    printed(&mut state, &["set", "@x", "1"], Some(0));
    split(&mut state, 0);
    let panes = ["list-panes", "-a", "-F", "#{pane_id}#{@x}"];
    assert_eq!(printed(&mut state, &panes, None), "%01\n%21\n%1\n");
    let windows = ["list-windows", "-a", "-F", "#{window_id}#{@x}"];
    assert_eq!(printed(&mut state, &windows, None), "@01\n@1\n");
    let message = ["display-message", "-p", "#S#{@x}"];
    assert_eq!(printed(&mut state, &message, Some(0)), "a1\n");
    assert_eq!(printed(&mut state, &message, Some(1)), "b\n");
}

#[test]
fn an_options_value_is_escaped_and_never_expanded() {
    let mut state = one_session(Limits::default(), "a", b"");
    printed(&mut state, &["set", "@x", "#{pane_id}\n\x1b[31m"], None);
    let line = ["list-sessions", "-F", "#{@x}|#{E:@x}"];
    let text = "#{pane_id}\\012\\033[31m";
    assert_eq!(printed(&mut state, &line, None), format!("{text}|{text}\n"));
}

/// A listing is whole or an error, so one session's value can fail it for all.
#[test]
fn a_value_that_makes_no_style_fails_the_whole_listing() {
    let config = config_from("[user-options]\naccent = \"blue\"\n");
    let mut state = configured_state(config, Limits::default(), Foreground::default());
    scripting::new_session(&mut state, "a");
    scripting::new_session(&mut state, "b");
    let styled = ["list-sessions", "-F", "#[fg=#{@accent}]#S"];
    let whole = "#[fg=blue]a\n#[fg=blue]b\n";
    assert_eq!(printed(&mut state, &styled, None), whole);
    for value in ["nope", ""] {
        printed(&mut state, &["set", "-t", "b", "@accent", value], None);
        let error = format!("invalid style #[fg={value}]: unknown colour \"{value}\"");
        assert_eq!(run(&mut state, &styled, None), (Some(error), String::new()));
    }
    printed(&mut state, &["set", "-t", "b", "-u", "@accent"], None);
    assert_eq!(printed(&mut state, &styled, None), whole);
}

#[test]
fn set_option_names_a_missing_session() {
    let mut state = one_session(Limits::default(), "a", b"");
    let missing = run(&mut state, &["set", "-t", "nope", "@x", "1"], None);
    assert_eq!(
        missing,
        (Some("can't find session: nope".into()), String::new())
    );
    let mut empty = configured_state(test_config(), Limits::default(), Foreground::default());
    let none = run(&mut empty, &["set", "@x", "1"], None);
    assert_eq!(none, (Some("no sessions".into()), String::new()));
}

#[test]
fn a_key_sets_an_option_its_message_shows() {
    let config = config_from(
        "[options.message]\ntype = \"line\"\n[bindings]\n\"T\" = \"set-option @x from-a-key\"\n",
    );
    let mut wire = Wire::connect(config, INPUT_BACKLOG, 2);
    wire.request(1, new_session(true));
    wire.state.start_queued_panes();
    wire.queued(1);
    wire.request(1, ClientMessage::Input(b"\x02T".to_vec()));
    wire.queued(1);
    wire.request(2, command(&["display-message", "[#{@x}]"], None));
    assert!(
        wire.shown(1)
            .0
            .is_some_and(|row| row.contains("[from-a-key]"))
    );
}

/// Client 2 runs `set-option destroy-unattached on` from a shell in `%0`,
/// is told it succeeded, and leaves.
async fn set_from_a_shell(rig: &Rig) {
    let mut rx = rig.connect(2, OUTBOX).await;
    let line = ["set-option", "destroy-unattached", "on"];
    rig.request(2, command(&line, Some(0))).await;
    assert_eq!(result(&mut rx).await, None);
    let client = ClientId(2);
    rig.send(StateMsg::ClientGone { client }).await;
}

#[tokio::test]
async fn the_server_exits_with_the_last_session_of_its_last_client() {
    let rig = Rig::start();
    let _rx = rig.create(1).await;
    set_from_a_shell(&rig).await;
    rig.ends_once_gone(1).await;
}

#[tokio::test]
async fn the_server_exits_when_a_client_that_reads_nothing_is_dropped() {
    let rig = Rig::start();
    let rx = rig.create(1).await;
    set_from_a_shell(&rig).await;
    drop(rx);
    rig.output(b"x").await;
    rig.ends().await;
}

#[tokio::test]
async fn the_server_exits_when_its_last_session_is_set_while_detached() {
    let rig = Rig::start();
    let _rx = rig.create_detached(1).await;
    let client = ClientId(1);
    rig.send(StateMsg::ClientGone { client }).await;
    set_from_a_shell(&rig).await;
    rig.ends().await;
}
