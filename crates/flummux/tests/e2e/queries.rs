//! What a pane's program is told of the terminal it runs in.

use crate::harness::{DETACH, Harness, Terminal};

/// Detaches `term`, attached to session `w`, and stops the server.
async fn leave(h: &Harness, mut term: Terminal) {
    term.write(DETACH).await;
    term.release_after("[detached (from session w)]").await;
    h.stop_server().await;
}

#[tokio::test]
async fn a_program_is_told_the_version_the_command_line_prints() {
    let h = Harness::new("xv");
    let version = env!("CARGO_PKG_VERSION");
    let len = format!("\x1bP>|flummux {version}\x1b\\").len();
    let script = format!(
        "stty raw -echo; printf '\\033[>q'; dd bs=1 count={len} 2>/dev/null | cat -v; exec cat"
    );
    let mut term = h.run_held(&["new", "-s", "w", "--", "/bin/sh", "-c", &script]);
    let shown = format!("^[P>|flummux {version}^[\\");
    term.read_until_screen(|rows| rows[0] == shown).await;
    leave(&h, term).await;
}

/// The pane waits for one typed byte before it asks. The terminal's answers
/// come first, one of them cut, so had any of it been typed, that byte would
/// be an ESC and not `g`.
#[tokio::test]
async fn a_program_is_told_the_colours_of_the_clients_terminal() {
    let h = Harness::new("oc");
    let script = "stty raw -echo; printf READY; dd bs=1 count=1 2>/dev/null; \
                  printf '\\033]11;?\\033\\\\'; dd bs=1 count=25 2>/dev/null | cat -v; exec cat";
    let mut term = h.run_held(&["new", "-s", "w", "--", "/bin/sh", "-c", script]);
    term.read_until("\x1b]10;?\x1b\\\x1b]11;?\x1b\\").await;
    term.read_until("READY").await;
    term.write(b"\x1b]10;rgb:ffff/ffff/ffff\x1b").await;
    term.write(b"\\\x1b]11;rgb:1212/3434/5656\x07g").await;
    let shown = "READYg^[]11;rgb:1212/3434/5656^[\\";
    term.read_until_screen(|rows| rows[0] == shown).await;
    leave(&h, term).await;
}
