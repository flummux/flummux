//! What a pane's program is told of the terminal it runs in.

use crate::harness::{DETACH, Harness};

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
    term.write(DETACH).await;
    let (out, status) = term.release().await;
    assert!(status.success(), "{status}: {out:?}");
    h.stop_server().await;
}
