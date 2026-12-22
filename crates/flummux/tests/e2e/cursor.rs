//! The cursor shape a pane's program asks for, on the terminal of the client
//! that looks at the pane.

use crate::harness::{DETACH, Harness};

#[tokio::test]
async fn a_programs_cursor_shape_reaches_the_terminal_and_is_undone_on_detach() {
    let h = Harness::new("cu");
    let script = "printf '\\033[6 qREADY'; exec cat";
    let mut term = h.run_held(&["new", "-s", "w", "--", "/bin/sh", "-c", script]);
    term.read_until("\x1b[6 q").await;
    term.write(DETACH).await;
    let (out, status) = term.release().await;
    assert!(status.success(), "{status}: {out:?}");
    let undone = out.rfind("\x1b[0 q").expect("the style is undone");
    assert!(undone > out.find("\x1b[6 q").expect("the style is written"));
    assert!(undone < out.find("\x1b[?1049l").expect("the screen is left"));
    h.script_ok(&["kill-server"]).await;
    h.server_exits().await;
}
