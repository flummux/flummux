//! The paste buffer commands from a shell and from keys: which need a
//! session, which client's host clipboard `set-buffer -w` sets, and where
//! `prefix ]` pastes.

use super::wire::Wire;
use super::*;
use crate::command::{Actor, Axis, Command};
use crate::testing::config_from;

/// The texts of the clipboards queued for client `n` since the last look.
fn clipboards(wire: &mut Wire, n: u64) -> Vec<String> {
    wire.queued(n)
        .into_iter()
        .filter_map(|msg| match msg {
            ServerMessage::SetClipboard { text } => Some(text),
            _ => None,
        })
        .collect()
}

/// The error the command line `line` from client `n` gives.
fn refusal(wire: &mut Wire, n: u64, line: &[&str]) -> Option<String> {
    wire.request(n, command(line, None));
    match wire.queued(n).as_slice() {
        [ServerMessage::CommandResult { error, .. }] => error.clone(),
        told => panic!("{line:?}: {told:?}"),
    }
}

/// What has been typed into `%pane` since the last look.
fn typed(wire: &Wire, pane: u32) -> Vec<u8> {
    let mut receivers = wire.receivers.lock().unwrap();
    let writer = receivers.get_mut(&PaneId(pane)).expect("the pane started");
    writer.take_written()
}

/// Command-line client 1 and the detached sessions `names`, each with its
/// pane started, `%0` first.
fn detached(config: ServerConfig, names: &[&str]) -> Wire {
    let mut wire = Wire::connect(config, INPUT_BACKLOG, 1);
    for name in names {
        wire.request(1, new_detached(name));
    }
    wire.state.start_queued_panes();
    wire.queued(1);
    wire
}

/// Has client `n` press the prefix and then `key`.
fn press(wire: &mut Wire, n: u64, key: u8) {
    wire.request(n, ClientMessage::Input(vec![0x02, key]));
}

/// Command-line client 1, and clients 2 and then 3 attached to the
/// session `w`; client 2 was used last though client 3 connected last.
fn attached_twice() -> Wire {
    let mut wire = detached(test_config(), &["w"]);
    wire.attach(2, "w");
    wire.attach(3, "w");
    wire.request(2, ClientMessage::Input(b"x".to_vec()));
    wire.queued(2);
    wire.queued(3);
    wire
}

/// Asserts that client 2, used last, was sent `text` for its clipboard and
/// client 3 nothing.
fn assert_only_the_latest_got(wire: &mut Wire, text: &str) {
    assert_eq!(clipboards(wire, 2), [text]);
    assert_eq!(clipboards(wire, 3), [] as [&str; 0]);
}

#[test]
fn set_buffer_from_the_cli_needs_no_session() {
    let mut wire = Wire::connect(test_config(), INPUT_BACKLOG, 1);
    assert_eq!(wire.command_line(1, &["set-buffer", "x"]), "");
    assert_eq!(wire.command_line(1, &["setb", "-b", "n", "a\tb"]), "");
    let both = "n: 3 bytes: \"a\\011b\"\nbuffer0: 1 bytes: \"x\"\n";
    assert_eq!(wire.command_line(1, &["list-buffers"]), both);
    assert_eq!(
        wire.command_line(1, &["set-buffer", "-n", "m", "-b", "n"]),
        ""
    );
    assert_eq!(wire.command_line(1, &["delete-buffer"]), "");
    assert_eq!(wire.command_line(1, &["lsb"]), "m: 3 bytes: \"a\\011b\"\n");
    let no_buffer = Some("no buffer".to_owned());
    assert_eq!(refusal(&mut wire, 1, &["delete-buffer"]), no_buffer);
    let no_sessions = Some("no sessions".to_owned());
    for line in [&["set-buffer", "-w", "x"][..], &["paste-buffer"]] {
        assert_eq!(refusal(&mut wire, 1, line), no_sessions, "{line:?}");
    }
}

#[test]
fn set_buffer_w_from_the_cli_goes_to_the_sessions_latest_client() {
    let mut wire = attached_twice();
    assert_eq!(wire.command_line(1, &["set-buffer", "-w", "x"]), "");
    assert_only_the_latest_got(&mut wire, "x");
}

#[test]
fn a_copy_from_the_cli_goes_to_the_sessions_latest_client() {
    let mut wire = attached_twice();
    wire.state.pane_output(PaneId(0), b"hello");
    assert_eq!(wire.command_line(1, &["copy-mode"]), "");
    for name in ["begin-selection", "start-of-line", "copy-selection"] {
        assert_eq!(wire.command_line(1, &["send-keys", "-X", name]), "");
    }
    assert_only_the_latest_got(&mut wire, "hello");
}

#[test]
fn set_buffer_w_with_no_client_sets_the_buffer() {
    let mut wire = detached(test_config(), &["w"]);
    assert_eq!(wire.command_line(1, &["set-buffer", "-w", "x"]), "");
    let listed = wire.command_line(1, &["list-buffers"]);
    assert_eq!(listed, "buffer0: 1 bytes: \"x\"\n");
}

#[test]
fn set_buffer_w_from_a_key_goes_to_the_pressing_client() {
    let config = config_from("[bindings]\ny = \"set-buffer -w yank\"\n");
    let mut wire = detached(config, &["w"]);
    wire.attach(2, "w");
    wire.attach(3, "w");
    press(&mut wire, 2, b'y');
    assert_eq!(clipboards(&mut wire, 2), ["yank"]);
    assert_eq!(clipboards(&mut wire, 3), [] as [&str; 0]);
}

#[test]
fn paste_buffer_from_the_cli_targets_the_active_pane() {
    let mut wire = detached(test_config(), &["w"]);
    let person = Actor::Human {
        client: ClientId(1),
    };
    let split = Command::SplitPane {
        pane: PANE,
        axis: Axis::LeftRight,
        command: None,
        cwd: None,
        focus: true,
    };
    wire.state
        .dispatch(&person, split)
        .expect("the pane splits");
    wire.state.start_queued_panes();
    wire.command_line(1, &["set-buffer", "a\nb"]);
    assert_eq!(wire.command_line(1, &["paste-buffer"]), "");
    assert_eq!(typed(&wire, 1), b"a\rb");
    assert_eq!(wire.command_line(1, &["pasteb", "-r", "-t", "%0"]), "");
    assert_eq!(typed(&wire, 0), b"a\nb");
    assert_eq!(typed(&wire, 1), b"");
    let gone = refusal(&mut wire, 1, &["paste-buffer", "-t", "%9"]);
    assert_eq!(gone, Some("can't find pane: %9".to_owned()));
}

#[test]
fn prefix_bracket_pastes_into_the_pressing_clients_pane() {
    let mut wire = detached(test_config(), &["a", "b"]);
    wire.attach(2, "b");
    wire.state.pane_output(PaneId(1), b"\x1b[?2004h");
    wire.command_line(1, &["set-buffer", "ls\n"]);
    press(&mut wire, 2, b']');
    assert_eq!(typed(&wire, 1), b"\x1b[200~ls\r\x1b[201~");
    assert_eq!(typed(&wire, 0), b"");
    press(&mut wire, 2, b'-');
    assert_eq!(wire.command_line(1, &["list-buffers"]), "");
}
