//! Tests of the pause a tree makes after a prompt or a question over it goes,
//! in which the keys typed there do nothing to the tree.

use std::time::Duration;

use flummux_protocol::Size;

use super::choice::{open, two_sessions};
use super::trees;
use crate::floating::question::tests::{asks, question_box};
use crate::floating::tests::{Y, float};
use crate::floating::{ANSWER_GUARD, Float};
use crate::model::ClientId;
use crate::outbox::OutboxReceiver;
use crate::settings::ServerConfig;
use crate::state::harness::{Harness, human};
use crate::testing::{config_from, test_config};

const MS_1: Duration = Duration::from_millis(1);
const MS_100: Duration = Duration::from_millis(100);
/// How long the confirmations here wait for an answer.
const LASTS: Duration = Duration::from_secs(5);

/// Client 1 under a tree whose choice opens a third window.
fn under_a_tree() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = two_sessions(test_config());
    open(&mut h, human(1), Some("new-window"));
    (h, rx)
}

/// [`under_a_tree`] with a confirmation over it that `y` can answer now.
fn asked_over_a_tree() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = under_a_tree();
    ask(&mut h);
    (h, rx)
}

/// Shows client 1 a confirmation that `y` can answer now.
fn ask(h: &mut Harness) {
    h.state
        .open_float(ClientId(1), float("ok?", &[Y], Some(LASTS)));
    h.clock.advance(ANSWER_GUARD);
}

/// Asserts that the tree alone is up and has chosen nothing.
fn assert_waits(h: &Harness, when: &str) {
    assert_eq!(h.session(0).windows.len(), 2, "the template ran {when}");
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 1, "{when}");
    assert_eq!(trees(h), 1, "{when}");
}

/// Types Enter on client 1 and asserts that the tree chose its line.
fn assert_enter_chooses(h: &mut Harness, when: &str) {
    h.input(1, b"\r");
    assert_eq!(trees(h), 0, "{when}");
    assert_eq!(h.session(0).windows.len(), 3, "no template ran {when}");
}

/// Asserts that the tree does nothing with Enter for [`ANSWER_GUARD`] from
/// now, though one is typed in that time, and then chooses.
fn assert_pauses(h: &mut Harness, after: &str) {
    let until_its_last_ms = ANSWER_GUARD.saturating_sub(MS_100 + MS_1);
    for passes in [MS_100, until_its_last_ms] {
        h.clock.advance(passes);
        h.input(1, b"\r");
        assert_waits(h, after);
    }
    h.clock.advance(MS_1);
    assert_enter_chooses(h, after);
}

/// Asserts that the tree pauses after `y` answers the prompt over it.
fn assert_y_starts_a_pause(h: &mut Harness) {
    h.input(1, b"y");
    assert_pauses(h, "after y");
}

#[test]
fn enter_just_after_the_y_that_answers_a_prompt_chooses_nothing() {
    let (mut h, _rx) = asked_over_a_tree();
    assert_y_starts_a_pause(&mut h);
}

#[test]
fn a_read_of_y_and_enter_neither_answers_the_prompt_nor_reaches_the_tree() {
    let (mut h, _rx) = asked_over_a_tree();
    h.input(1, b"y\r");
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 2, "both are up");
    assert_eq!(h.session(0).windows.len(), 2);
}

#[test]
fn enter_in_the_read_of_the_enter_that_ends_a_prompt_chooses_nothing() {
    let (mut h, _rx) = under_a_tree();
    h.input(1, b"\x02,");
    h.input(1, b"\r\r");
    assert_waits(&h, "in the read of Enter");
    assert_pauses(&mut h, "after two Enters");
}

#[test]
fn a_tree_pauses_after_a_confirmation_that_times_out_or_is_withdrawn() {
    let (mut h, _rx) = asked_over_a_tree();
    h.clock.advance(LASTS.saturating_sub(ANSWER_GUARD));
    h.state.on_deadline();
    assert_pauses(&mut h, "after the time ran out");

    let (mut h, _rx) = asked_over_a_tree();
    h.state
        .withdraw_float(ClientId(1), |float| float.tree().is_none());
    assert_pauses(&mut h, "after a withdrawal");
}

#[test]
fn a_tree_pauses_after_a_rename_prompt_that_ends() {
    for keys in [&b"\r"[..], b"\x07"] {
        let (mut h, _rx) = under_a_tree();
        h.input(1, b"\x02,");
        h.input(1, keys);
        assert_pauses(&mut h, "after the rename prompt");
    }
}

#[test]
fn a_tree_pauses_after_a_resize_closes_the_prompt_over_it() {
    let (mut h, _rx) = under_a_tree();
    h.input(1, b"\x02,");
    h.input(1, "j".repeat(40).as_bytes());
    h.resize(1, Size::new(12, 4)).unwrap();
    assert_waits(&h, "at the resize");
    assert_pauses(&mut h, "after the resize");
}

#[test]
fn each_prompt_that_goes_starts_the_pause_again() {
    let (mut h, _rx) = asked_over_a_tree();
    h.state.open_float(ClientId(1), float("sure?", &[Y], None));
    h.input(1, b"y");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"y");
    assert_pauses(&mut h, "after the second y");
}

#[test]
fn an_escape_typed_in_the_pause_closes_no_tree_once_it_is_due() {
    let (mut h, _rx) = asked_over_a_tree();
    h.input(1, b"y");
    h.clock.advance(ANSWER_GUARD.saturating_sub(MS_1));
    h.input(1, b"\x1b");
    h.clock.advance(Duration::from_secs(1));
    h.state.on_deadline();
    assert_waits(&h, "after Escape");
}

/// Asserts that `keys`, typed in the pause of a tree under `config`, run a
/// binding that opens a window, and leave the tree up.
fn assert_opens_a_window(config: ServerConfig, keys: &[u8]) {
    let (mut h, _rx) = two_sessions(config);
    open(&mut h, human(1), None);
    ask(&mut h);
    h.input(1, b"y");
    h.input(1, keys);
    assert_eq!(h.session(0).windows.len(), 3, "{keys:?}");
    assert_eq!(trees(&h), 1);
}

#[test]
fn a_chord_in_the_pause_runs_its_binding() {
    assert_opens_a_window(test_config(), b"\x02c");
}

#[test]
fn a_key_of_a_switched_to_table_runs_its_binding_in_the_pause() {
    let toml = "[bindings]\nT = \"switch-client -T t\"\n[key-tables.t]\nEnter = \"new-window\"\n";
    assert_opens_a_window(config_from(toml), b"\x02T\r");
}

#[test]
fn a_tree_opened_under_a_prompt_pauses_when_the_prompt_goes() {
    let (mut h, _rx) = two_sessions(test_config());
    ask(&mut h);
    open(&mut h, human(1), Some("new-window"));
    assert_y_starts_a_pause(&mut h);
}

#[test]
fn a_tree_opened_in_the_pause_of_another_takes_keys_at_once() {
    let (mut h, _rx) = asked_over_a_tree();
    h.input(1, b"y");
    open(&mut h, human(1), Some("new-window"));
    assert_enter_chooses(&mut h, "in a new tree");
}

#[test]
fn a_tree_takes_keys_at_once_after_the_key_that_closes_a_warning() {
    let (mut h, _rx) = under_a_tree();
    h.state
        .display_lasting(ClientId(1), "careful".to_owned())
        .unwrap();
    h.input(1, b"\r");
    assert_waits(&h, "at the key that closes the warning");
    assert_enter_chooses(&mut h, "after the warning");
}

/// A way for the question on client 1's screen to go.
type End = dyn Fn(&mut Harness);

/// [`under_a_tree`] with a question over it that `1` and then Enter answer
/// now, and that goes after [`LASTS`].
fn questioned_over_a_tree() -> (Harness, OutboxReceiver) {
    let (mut h, rx) = under_a_tree();
    let question = Float {
        lasts: Some(LASTS),
        ..question_box(&asks(&["a"]))
    };
    h.state.open_float(ClientId(1), question);
    h.clock.advance(ANSWER_GUARD);
    (h, rx)
}

#[test]
fn a_tree_pauses_after_a_question_over_it_goes_however_it_ended() {
    let answered = |h: &mut Harness| {
        h.input(1, b"1");
        h.state.render_dirty();
        h.input(1, b"\r");
    };
    let dismissed = |h: &mut Harness| h.input(1, b"\x07");
    let times_out = |h: &mut Harness| {
        h.clock.advance(LASTS);
        h.state.on_deadline();
    };
    let withdrawn = |h: &mut Harness| {
        h.state
            .withdraw_float(ClientId(1), |float| float.tree().is_none());
    };
    let resized = |h: &mut Harness| {
        h.resize(1, Size::new(20, 10)).unwrap();
    };
    let ways: [(&str, &End); 2] = [("an answer", &answered), ("C-g", &dismissed)];
    for (after, end) in ways {
        let (mut h, _rx) = questioned_over_a_tree();
        end(&mut h);
        assert_waits(&h, after);
        assert_pauses(&mut h, after);
    }
    let ways_of_its_own: [(&str, &End); 3] = [
        ("the time ran out", &times_out),
        ("a withdrawal", &withdrawn),
        ("a resize", &resized),
    ];
    for (after, end) in ways_of_its_own {
        let (mut h, _rx) = questioned_over_a_tree();
        end(&mut h);
        h.clock.advance(ANSWER_GUARD.saturating_sub(MS_1));
        h.input(1, b"\r");
        assert_waits(&h, after);
        h.clock.advance(ANSWER_GUARD);
        assert_enter_chooses(&mut h, after);
    }
}

#[test]
fn a_prompt_over_a_question_over_a_tree_leaves_each_its_own_pause() {
    let (mut h, _rx) = questioned_over_a_tree();
    ask(&mut h);
    h.input(1, b"y");
    h.clock.advance(ANSWER_GUARD.saturating_sub(MS_1));
    h.input(1, b"\x07");
    assert_eq!(h.state.floats_on(ClientId(1)).len(), 2, "it pauses");
    h.clock.advance(ANSWER_GUARD);
    h.input(1, b"\x07");
    assert_waits(&h, "after the question");
    assert_pauses(&mut h, "after the question");
}
