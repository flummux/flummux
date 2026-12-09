use std::time::Instant;

use super::super::sequence::char_key;
use super::Output;
use crate::bindings::{KeyTable, TableId};
use crate::keys::InputAction;

#[test]
fn reports_alone_are_nothing_typed_and_anything_else_is() {
    let keys = KeyTable::defaults();
    let reports = |out: &mut Output<'_>| {
        out.focus(true);
        out.focus(false);
    };
    let mut out = Output::new(&keys, Instant::now(), false);
    reports(&mut out);
    assert!(!out.typed());

    let typed: [fn(&mut Output<'_>); 4] = [
        |out| out.key(char_key('x', false), TableId::PREFIX),
        |out| out.forward.push(b'x'),
        |out| {
            out.forward.push(b'x');
            out.flush();
        },
        |out| {
            out.start_paste(b"\x1b[200~".to_vec());
            out.flush();
        },
    ];
    for add in typed {
        let mut out = Output::new(&keys, Instant::now(), false);
        reports(&mut out);
        add(&mut out);
        reports(&mut out);
        assert!(out.typed());
    }
}

/// The decoder asks after every key typed after the prefix while the pane
/// numbers are up: a scan of the actions would make one read of `n` reports
/// and `n` such keys cost about `n` squared steps.
#[test]
fn whether_anything_was_typed_is_recorded_not_found_by_scanning_the_actions() {
    let keys = KeyTable::defaults();
    let mut out = Output::new(&keys, Instant::now(), false);
    out.focus(true);
    out.actions.push(InputAction::Key {
        key: char_key('x', false),
        table: TableId::PREFIX,
    });
    assert!(
        !out.typed(),
        "an action added behind the record is not seen"
    );
}
