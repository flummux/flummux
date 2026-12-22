//! A wait begun on a pane whose program has already exited and that
//! `remain-on-exit` keeps: nothing will print there, so it is answered at
//! once, or once the program's last read is fed.

use super::after::{after, reading_in_the_backlog, remaining_on_exit, respawn, typed};
use super::*;

/// Has `%pane`'s program exit, which leaves the pane dead.
fn die(w: &mut Watch, pane: u32) {
    w.wire.state.handle(process_exit(PaneId(pane)));
}

#[test]
fn every_wait_on_a_dead_pane_ends_exit_at_once() {
    let mut w = remaining_on_exit();
    w.print(P1, b"ok\n");
    die(&mut w, P1);
    for msg in [
        wait_ok(1, P1),
        wait(1, Some(P1), None, Some(500), false, LONG),
        until_exit(1, LONG),
        wait(1, Some(P1), Some("ok"), Some(500), true, LONG),
        wait(1, Some(P1), None, None, false, LONG),
    ] {
        assert_eq!(w.send(AGENT, msg), [exited()]);
        w.ends(&[]);
    }
}

#[test]
fn a_wait_from_a_cursor_on_a_dead_pane_reads_what_was_printed_from_it() {
    let mut w = remaining_on_exit();
    w.print(P1, b"old\n");
    let n = typed(&mut w, 10, P1);
    w.print(P1, b"\x1b[31mall ok\x1b[0m\n");
    die(&mut w, P1);
    let from = |w: &mut Watch, cursor| w.send(AGENT, after(wait_ok(1, P1), cursor));
    assert_eq!(
        from(&mut w, n),
        [waited(1, WaitEnd::Exited, "all ok\n", false)]
    );
    let older = waited(1, WaitEnd::Exited, "all ok\n", true);
    assert_eq!(from(&mut w, 0), [older], "the old line was not kept");
    w.ends(&[]);
}

#[test]
fn a_cursor_ahead_of_a_dead_panes_output_is_refused() {
    let mut w = remaining_on_exit();
    let n = typed(&mut w, 10, P1);
    die(&mut w, P1);
    let told = w.send(AGENT, after(wait_ok(1, P1), n + 1));
    let ahead = format!("after {} is ahead of %1's output, which is at {n}", n + 1);
    assert_eq!(refusal(&told, 1), ahead);
    w.ends(&[]);
}

#[test]
fn a_wait_on_a_dead_pane_the_agent_may_not_read_is_denied_as_on_a_live_one() {
    let mut w = remaining_on_exit();
    die(&mut w, P0);
    assert_eq!(w.send(AGENT, wait_ok(1, P0)), [refused(1, NOT_YOURS)]);
    w.ends(&[]);
}

#[test]
fn a_wait_begun_before_a_dead_panes_last_read_is_fed_ends_after_it() {
    let (mut w, k) = reading_in_the_backlog();
    die(&mut w, P1);
    w.hold(until_exit(1, LONG));
    w.hold(after(
        wait(2, Some(P1), Some("never"), None, false, LONG),
        k,
    ));
    w.feed_turns();
    w.ends_in_any_order(&[exited(), waited(2, WaitEnd::Exited, "kay", false)]);
}

#[test]
fn a_wait_begun_after_a_dead_pane_is_respawned_is_held() {
    let mut w = remaining_on_exit();
    die(&mut w, P1);
    respawn(&mut w, false);
    w.hold(wait_ok(1, P1));
    w.ok_ends(P1, 1);
}
