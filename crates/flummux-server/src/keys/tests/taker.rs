//! What takes the keys: a tree, which is given every key typed without the
//! prefix as a key, the pane numbers, a box that asks and a dead pane that a
//! key closes.

use super::*;

/// A decoder whose keys `taker` takes.
fn under(taker: Taker) -> PrefixDecoder {
    let mut d = PrefixDecoder::default();
    d.set_taker(taker);
    d
}

/// A decoder whose keys a tree takes.
fn under_a_tree() -> PrefixDecoder {
    under(Taker::Box {
        nth: 1,
        kind: BoxKind::Unprefixed,
    })
}

#[test]
fn each_box_kind_decodes_as_its_rule_says() {
    for (kind, gives_keys, takes_chords, covers_pane) in [
        (BoxKind::AnyCloses, true, true, true),
        (BoxKind::Named, false, true, true),
        (BoxKind::Every, true, true, true),
        (BoxKind::Unprefixed, true, false, true),
    ] {
        let taker = Taker::Box { nth: 1, kind };
        assert_eq!(taker.gives_keys(), gives_keys, "{kind:?}");
        assert_eq!(taker.takes_chords(), takes_chords, "{kind:?}");
        assert_eq!(taker.covers_pane(), covers_pane, "{kind:?}");
    }
}

#[test]
fn a_tree_is_given_unbound_root_keys_as_keys() {
    let actions = under_a_tree().feed(b"j\x1b[B", t0(), &table());
    assert_eq!(actions, [root_key("j"), root_key("Down")]);
}

#[test]
fn the_prefix_is_still_honoured_under_a_tree() {
    assert_eq!(under_a_tree().feed(b"\x02d", t0(), &table()), [key("d")]);
}

#[test]
fn typing_is_forwarded_again_once_a_tree_is_gone() {
    let mut d = under_a_tree();
    d.set_taker(Taker::Pane);
    assert_eq!(d.feed(b"j", t0(), &table()), [forward(b"j")]);
}

#[test]
fn a_lone_escape_under_a_tree_is_held_then_given_as_a_key() {
    let mut d = under_a_tree();
    assert_eq!(d.feed(b"\x1b", t0(), &table()), []);
    assert_eq!(d.expire(ms(10_000), &table()), [root_key("Escape")]);
}

#[test]
fn a_paste_under_a_tree_is_kept_whole() {
    let bytes = b"\x1b[200~jj\x1b[201~";
    let actions = under_a_tree().feed(bytes, t0(), &table());
    assert_eq!(
        actions,
        [InputAction::Paste {
            bytes: bytes.to_vec(),
            starts: true,
        }]
    );
}

#[test]
fn a_held_arrow_in_one_read_is_two_keys() {
    let actions = under_a_tree().feed(b"\x1b[B\x1b[B", t0(), &table());
    assert_eq!(actions, [root_key("Down"), root_key("Down")]);
}

#[test]
fn a_key_after_a_repeat_under_a_tree_is_a_key() {
    let mut d = under_a_tree();
    let after_repeat = d.feed(b"\x02\x1b[1;5Aj", t0(), &table());
    assert_eq!(after_repeat, [key("C-Up"), root_key("j")]);
}

#[test]
fn the_numbers_are_given_the_prefix_as_a_key() {
    let mut d = under(Taker::Numbers { nth: 1 });
    assert_eq!(d.feed(b"\x02", t0(), &table()), [root_key("C-b")]);
    assert!(!d.take_prefix_press());
}

/// A decoder whose keys a box that asks takes.
fn under_a_question() -> PrefixDecoder {
    under(Taker::Box {
        nth: 1,
        kind: BoxKind::Named,
    })
}

#[test]
fn a_box_that_asks_is_given_a_run_of_typing_whole() {
    let actions = under_a_question().feed(b"yes", t0(), &table());
    assert_eq!(actions, [forward(b"yes")]);
}

#[test]
fn typing_that_runs_into_part_of_a_key_is_told_from_typing_alone() {
    for (read, inside) in [
        (&b"y"[..], false),
        (b"y\x02", false),
        (b"y\x1b", true),
        (b"y\x1b[20", true),
        (b"y\x1bO", true),
        (b"y\xc3", true),
        (b"y\x1b\x1b\xc3", true),
        (b"y\x02\x1b", true),
    ] {
        let mut d = under_a_question();
        assert_eq!(d.feed(read, t0(), &table()), [forward(b"y")], "{read:?}");
        assert_eq!(d.is_inside_key(), inside, "{read:?}");
    }
}

#[test]
fn a_dead_pane_that_a_key_closes_is_given_one_key_a_step() {
    let mut d = under(Taker::ClosingPane);
    let one = step(&mut d, b"xy", t0(), &table());
    assert_eq!(one, (vec![forward(b"x")], 1, false));
}

/// A box was given the start of a bracket as keys or bytes, so if it
/// completes the paste is whole, and if not the box is given only the rest.
#[test]
fn a_bracket_begun_by_bytes_a_taker_was_given_is_held_from_there() {
    let end = b"0~hi\x1b[201~";
    let whole = InputAction::Paste {
        bytes: b"\x1b[200~hi\x1b[201~".to_vec(),
        starts: true,
    };
    for (rest, expected) in [
        (&end[..], vec![whole]),
        (b"0x", vec![root_key("0"), root_key("x")]),
    ] {
        let mut d = under_a_tree();
        assert_eq!(d.feed(b"\x1b[20", t0(), &table()), []);
        assert_eq!(d.expire(ms(10), &table()), [forward(b"\x1b[20")]);
        assert_eq!(d.feed(rest, ms(11), &table()), expected);
    }
}

#[test]
fn a_bracket_begun_by_bytes_the_pane_was_given_is_held_once_something_covers_it() {
    for (rest, expected) in [
        (
            &b"[200~hi\x1b[201~"[..],
            InputAction::Paste {
                bytes: b"\x1b[200~hi\x1b[201~".to_vec(),
                starts: true,
            },
        ),
        (b"[", root_key("[")),
    ] {
        let mut d = PrefixDecoder::default();
        assert_eq!(d.feed(b"\x1b", t0(), &table()), [forward(b"\x1b")]);
        d.set_taker(Taker::Numbers { nth: 1 });
        let mut given = d.feed(rest, t0(), &table());
        given.extend(d.expire(ms(10), &table()));
        assert_eq!(given, [expected]);
    }
}

#[test]
fn a_repeatable_key_that_never_ran_opens_no_window() {
    let mut d = PrefixDecoder::default();
    let (taken, ..) = step(&mut d, b"\x02\x1b[1;5A", t0(), &table());
    assert_eq!(taken, [key("C-Up")]);
    assert_eq!(
        d.feed(b"\x1b[1;5A", t0(), &table()),
        [forward(b"\x1b[1;5A")]
    );
}

const PROMPT: Taker = Taker::Box {
    nth: 1,
    kind: BoxKind::Every,
};
const NEXT: Taker = Taker::Box {
    nth: 2,
    kind: BoxKind::Every,
};

/// What a decoder makes of `then` under `after`, having read `first` while
/// `before` took the keys.
fn across(before: Taker, first: &[u8], after: Taker, then: &[u8]) -> Vec<InputAction> {
    let mut d = under(before);
    assert_eq!(d.feed(first, t0(), &table()), []);
    d.set_taker(after);
    d.feed(then, t0(), &table())
}

#[test]
fn a_key_whose_taker_is_gone_is_swallowed_to_its_end() {
    assert_eq!(
        across(PROMPT, b"\x1b[1", Taker::Pane, b";5Ax"),
        [forward(b"x")]
    );
    assert_eq!(across(PROMPT, b"\x1b[1", NEXT, b";5Ax"), [root_key("x")]);
    assert_eq!(
        across(Taker::Numbers { nth: 1 }, b"\x1b", Taker::Pane, b"[Ax"),
        [forward(b"x")]
    );
    assert_eq!(
        across(PROMPT, b"\x1b[1", PROMPT, b";5A"),
        [root_key("C-Up")]
    );
}

#[test]
fn a_prefix_or_a_chord_is_forgotten_with_the_box_it_was_typed_into_but_outlives_a_tree() {
    let line = Taker::Box {
        nth: 1,
        kind: BoxKind::Every,
    };
    let asks = Taker::Box {
        nth: 1,
        kind: BoxKind::Named,
    };
    let tree = Taker::Box {
        nth: 1,
        kind: BoxKind::Unprefixed,
    };
    for taker in [line, asks] {
        assert_eq!(across(taker, b"\x02", Taker::Pane, b"d"), [forward(b"d")]);
        let rest = across(taker, b"\x02\x1b[1", Taker::Pane, b";5Ax");
        assert_eq!(rest, [forward(b"x")], "{taker:?}");
    }
    assert_eq!(across(tree, b"\x02", Taker::Pane, b"d"), [key("d")]);
    let chord = across(tree, b"\x02\x1b[1", Taker::Pane, b";5Ax");
    assert_eq!(chord, [key("C-Up"), forward(b"x")]);
    assert_eq!(across(Taker::Pane, b"\x02", PROMPT, b"d"), [key("d")]);
}

#[test]
fn a_prefix_handed_on_belongs_to_what_takes_the_keys_next() {
    let mut d = under_a_question();
    assert_eq!(d.feed(b"y\x02", t0(), &table()), [forward(b"y")]);
    d.hand_on(Taker::Pane);
    d.set_taker(Taker::Pane);
    assert_eq!(d.feed(b"c", t0(), &table()), [key("c")]);

    let mut d = under_a_question();
    assert_eq!(d.feed(b"y\x02", t0(), &table()), [forward(b"y")]);
    d.hand_on(NEXT);
    d.set_taker(NEXT);
    d.set_taker(Taker::Pane);
    assert_eq!(d.feed(b"c", t0(), &table()), [forward(b"c")]);
}

#[test]
fn a_key_begun_after_the_prefix_belongs_to_what_took_the_keys_when_it_began() {
    let mut d = under(Taker::Pane);
    assert_eq!(d.feed(b"\x02", t0(), &table()), []);
    d.set_taker(Taker::Numbers { nth: 1 });
    assert_eq!(d.feed(b"\x1b[", t0(), &table()), []);
    d.set_taker(Taker::Pane);
    assert_eq!(d.feed(b"A", t0(), &table()), []);
}

#[test]
fn a_tree_is_given_an_introducer_alone_as_a_meta_key() {
    for (typed, name) in INTRODUCERS {
        let mut d = under_a_tree();
        assert_eq!(d.feed(typed, t0(), &table()), []);
        assert_eq!(d.expire(ms(10), &table()), [root_key(name)]);
    }
}

#[test]
fn an_introducer_whose_taker_is_gone_is_swallowed_after_escape_time() {
    for (typed, name) in INTRODUCERS {
        let mut d = under(PROMPT);
        assert_eq!(d.feed(typed, ms(0), &table()), []);
        d.set_taker(Taker::Pane);
        assert_eq!(d.deadline(), Some(ms(10)), "{name}");
        assert_eq!(d.expire(ms(10), &table()), [], "{name}");
        assert_eq!(d.feed(b"x", ms(20), &table()), [forward(b"x")], "{name}");
    }
}

/// Bytes held as the rest of a start bracket were typed into what took the
/// keys then: if that is gone, the pane gets them only as part of a paste.
#[test]
fn held_bytes_of_a_bracket_go_with_the_taker_they_were_typed_into() {
    let whole = InputAction::Paste {
        bytes: b"\x1b[200~hi\x1b[201~".to_vec(),
        starts: true,
    };
    for (rest, expected) in [
        (&b"00~hi\x1b[201~"[..], vec![whole]),
        (b"x", vec![forward(b"x")]),
        (b"0x", vec![forward(b"0x")]),
        (b"", vec![]),
    ] {
        for before in [
            Taker::Numbers { nth: 1 },
            Taker::Box {
                nth: 1,
                kind: BoxKind::AnyCloses,
            },
            PROMPT,
        ] {
            let mut d = PrefixDecoder::default();
            assert_eq!(d.feed(b"\x02\x1b[", ms(0), &table()), []);
            assert_eq!(d.expire(ms(10), &table()), [key("M-[")]);
            d.set_taker(before);
            assert_eq!(d.feed(b"2", ms(11), &table()), []);
            d.set_taker(Taker::Pane);
            let mut given = d.feed(rest, ms(12), &table());
            given.extend(d.expire(ms(30), &table()));
            assert_eq!(given, expected, "{rest:?} after {before:?}");
        }
    }
}

#[test]
fn held_bytes_of_a_bracket_reach_the_taker_they_were_typed_into() {
    let mut d = PrefixDecoder::default();
    assert_eq!(d.feed(b"\x02\x1b[", ms(0), &table()), []);
    assert_eq!(d.expire(ms(10), &table()), [key("M-[")]);
    d.set_taker(Taker::Numbers { nth: 1 });
    assert_eq!(d.feed(b"2", ms(11), &table()), []);
    d.set_taker(Taker::Numbers { nth: 1 });
    assert_eq!(d.expire(ms(21), &table()), [root_key("2")]);
}
