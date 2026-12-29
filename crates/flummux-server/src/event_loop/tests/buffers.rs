//! The paste buffer commands from a shell and from keys: which need a
//! session, which client's host clipboard `set-buffer -w` sets, and where
//! `prefix ]` pastes.

use super::wire::Wire;
use super::*;
use crate::command::{Actor, Axis, Command};
use crate::testing::config_from;

/// Command-line client 1 and the detached sessions `names`, each with its
/// pane started, `%0` first.
pub(super) fn detached(config: ServerConfig, names: &[&str]) -> Wire {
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
    assert_eq!(wire.clipboards(2), [text]);
    assert_eq!(wire.clipboards(3), [] as [&str; 0]);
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
    assert_eq!(wire.run(1, &["delete-buffer"], None), no_buffer);
    let no_sessions = Some("no sessions".to_owned());
    for line in [&["set-buffer", "-w", "x"][..], &["paste-buffer"]] {
        assert_eq!(wire.run(1, line, None), no_sessions, "{line:?}");
    }
}

#[test]
fn set_buffer_w_from_the_cli_goes_to_the_sessions_latest_client() {
    let mut wire = attached_twice();
    assert_eq!(wire.command_line(1, &["set-buffer", "-w", "x"]), "");
    assert_only_the_latest_got(&mut wire, "x");
}

/// Has client 1 copy the `hello` that the pane `target` names shows, or with
/// no `target` the current pane, with command lines run in `pane`.
fn copies_hello(wire: &mut Wire, target: &[&str], pane: Option<u32>) {
    wire.state.pane_output(PaneId(0), b"hello");
    let enter = [&["copy-mode"], target].concat();
    assert_eq!(wire.run(1, &enter, pane), None);
    for name in ["begin-selection", "start-of-line", "copy-selection"] {
        let line = [&["send-keys"], target, &["-X", name]].concat();
        assert_eq!(wire.run(1, &line, pane), None, "{line:?}");
    }
}

#[test]
fn a_copy_from_the_cli_goes_to_the_sessions_latest_client() {
    let mut wire = attached_twice();
    copies_hello(&mut wire, &[], None);
    assert_only_the_latest_got(&mut wire, "hello");
}

#[test]
fn a_copy_in_a_named_pane_goes_to_the_client_of_its_session() {
    let mut wire = detached(test_config(), &["w", "b"]);
    wire.attach(2, "w");
    wire.attach(3, "b");
    copies_hello(&mut wire, &["-t", "%0"], Some(1));
    assert_only_the_latest_got(&mut wire, "hello");
}

#[test]
fn a_copy_from_the_cli_in_a_detached_session_only_sets_the_buffer() {
    let mut wire = detached(test_config(), &["w", "b"]);
    wire.attach(2, "b");
    copies_hello(&mut wire, &[], Some(0));
    let listed = wire.command_line(1, &["list-buffers"]);
    assert_eq!(listed, "buffer0: 5 bytes: \"hello\"\n");
    assert_eq!(wire.clipboards(2), [] as [&str; 0]);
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
    assert_eq!(wire.clipboards(2), ["yank"]);
    assert_eq!(wire.clipboards(3), [] as [&str; 0]);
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
    assert_eq!(wire.typed(1), b"a\rb");
    assert_eq!(wire.command_line(1, &["pasteb", "-r", "-t", "%0"]), "");
    assert_eq!(wire.typed(0), b"a\nb");
    assert_eq!(wire.typed(1), b"");
    let gone = wire.run(1, &["paste-buffer", "-t", "%9"], None);
    assert_eq!(gone, Some("can't find pane: %9".to_owned()));
}

#[test]
fn prefix_bracket_pastes_into_the_pressing_clients_pane() {
    let mut wire = detached(test_config(), &["a", "b"]);
    wire.attach(2, "b");
    wire.state.pane_output(PaneId(1), b"\x1b[?2004h");
    wire.command_line(1, &["set-buffer", "ls\n"]);
    press(&mut wire, 2, b']');
    assert_eq!(wire.typed(1), b"\x1b[200~ls\r\x1b[201~");
    assert_eq!(wire.typed(0), b"");
    press(&mut wire, 2, b'-');
    assert_eq!(wire.command_line(1, &["list-buffers"]), "");
}

#[test]
fn paste_buffer_s_types_control_characters_as_they_are() {
    let mut wire = detached(test_config(), &["w"]);
    wire.command_line(1, &["set-buffer", "a\x1b[201~b\x03\nc"]);
    let mut pasted = |flags: &[&str]| {
        wire.command_line(1, &[&["paste-buffer"][..], flags].concat());
        wire.typed(0)
    };
    assert_eq!(pasted(&[]), b"a^[[201~b^C\rc");
    assert_eq!(pasted(&["-S"]), b"a\x1b[201~b\x03\rc");
    assert_eq!(pasted(&["-S", "-r"]), b"a\x1b[201~b\x03\nc");
    wire.state.pane_output(PaneId(0), b"\x1b[?2004h");
    wire.command_line(1, &["pasteb", "-pS"]);
    assert_eq!(wire.typed(0), b"\x1b[200~a\x1b[201~b\x03\rc\x1b[201~");
}
