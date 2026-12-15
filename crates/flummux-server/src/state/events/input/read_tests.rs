//! How a read is split never changes what its keys do: each case is fed as it
//! is written, with each of its reads in two at every offset, and a byte a
//! read.

use std::time::Duration;

use flummux_protocol::Size;

use crate::command::Axis;
use crate::model::{ClientId, PaneId};
use crate::state::harness::{Harness, INPUT_BACKLOG};
use crate::testing::config_from;

/// Something that happens to client 1.
#[derive(Debug, Clone, Copy)]
enum Event {
    /// These bytes arrive, in one read or split.
    Keys(&'static [u8]),
    /// This much time passes, and what is due by then is done.
    Wait(Duration),
}

/// The default `escape-time`.
const ESCAPE: Duration = Duration::from_millis(10);

/// `[` at the root enters `t`, where `2` opens a window.
const BRACKET: &str =
    "[root-bindings]\n\"[\" = \"switch-client -T t\"\n[key-tables.t]\n2 = \"new-window\"\n";

/// What came of a case, apart from how many writes it took and the message
/// row, which any key of a later read clears.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// What each pane was typed, in all, for the panes typed into.
    typed: Vec<(u32, Vec<u8>)>,
    windows: usize,
    active: u32,
    /// The name of the window on show.
    name: String,
    /// The titles of its boxes, the one on screen first.
    boxes: Vec<String>,
    numbers: bool,
    copying: bool,
}

impl Seen {
    /// What client 1 sees of `h`, and what its panes were typed since the
    /// last look.
    fn of(h: &Harness) -> Seen {
        let focus = h.state.focus(ClientId(1)).expect("client 1 is attached");
        let active = focus.pane.0;
        let floats = h.state.floats_on(ClientId(1));
        Seen {
            typed: typed_since_last_look(h),
            windows: h.session(0).windows.len(),
            active,
            name: h.window_of(active).name.clone(),
            boxes: floats.iter().map(|f| f.content.title.clone()).collect(),
            numbers: h.state.clients[&ClientId(1)].picker.is_some(),
            copying: h.pane(active).copy.is_some(),
        }
    }
}

/// The bytes each of the first panes was typed, for those typed into.
fn typed_since_last_look(h: &Harness) -> Vec<(u32, Vec<u8>)> {
    (0..8)
        .filter(|&pane| h.receivers.lock().unwrap().contains_key(&PaneId(pane)))
        .map(|pane| (pane, h.typed(pane).concat()))
        .filter(|(_, bytes)| !bytes.is_empty())
        .collect()
}

struct Case {
    name: &'static str,
    config: &'static str,
    /// Puts the state where the case starts.
    before: fn(&mut Harness),
    events: &'static [Event],
    /// What `events` come to, given what `before` left.
    expect: fn(&mut Seen),
}

/// `events` as they are, with each of their reads in two at each offset
/// inside it, and with every read a byte at a time.
fn ways(events: &[Event]) -> Vec<Vec<Event>> {
    let mut ways = vec![events.to_vec()];
    for (at, event) in events.iter().enumerate() {
        let Event::Keys(bytes) = event else { continue };
        for offset in 1..bytes.len() {
            let (first, second) = bytes.split_at(offset);
            let mut split = events.to_vec();
            split.splice(at..=at, [Event::Keys(first), Event::Keys(second)]);
            ways.push(split);
        }
    }
    let singly = events.iter().flat_map(|event| match event {
        Event::Keys(bytes) => bytes.chunks(1).map(Event::Keys).collect(),
        Event::Wait(by) => vec![Event::Wait(*by)],
    });
    ways.push(singly.collect());
    ways
}

fn happen(h: &mut Harness, event: Event) {
    match event {
        Event::Keys(bytes) => h.input(1, bytes),
        Event::Wait(by) => {
            h.clock.advance(by);
            h.state.on_deadline();
            h.state.start_queued_panes();
        }
    }
}

/// Asserts that each of `cases` comes to what it expects in each of its
/// [`ways`].
fn check(cases: &[Case]) {
    for case in cases {
        for events in ways(case.events) {
            let config = config_from(case.config);
            let (mut h, _rx) =
                Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
            (case.before)(&mut h);
            typed_since_last_look(&h);
            let mut expected = Seen::of(&h);
            (case.expect)(&mut expected);
            for &event in &events {
                happen(&mut h, event);
            }
            assert_eq!(Seen::of(&h), expected, "{}: {events:?}", case.name);
        }
    }
}

/// Splits `%0` side by side with `%1`, leaving `%0` active.
fn split(h: &mut Harness) {
    h.split(0, Axis::LeftRight, false);
    h.settle();
}

#[test]
fn a_read_acts_the_same_however_it_is_split() {
    check(&[
        Case {
            name: "keys after the one that opens the rename prompt",
            config: "",
            before: |_| {},
            events: &[Event::Keys(b"\x02,\x15logs\r")],
            expect: |seen| seen.name = "logs".into(),
        },
        Case {
            name: "keys after the one that opens the numbers",
            config: "",
            before: split,
            events: &[Event::Keys(b"\x02q1")],
            expect: |seen| seen.active = 1,
        },
        Case {
            name: "a key after a change of focus out of copy mode",
            config: "",
            before: |h| {
                split(h);
                h.input(1, b"\x02[");
            },
            events: &[Event::Keys(b"\x02ox")],
            expect: |seen| {
                seen.active = 1;
                seen.copying = false;
                seen.typed = vec![(1, b"x".to_vec())];
            },
        },
        Case {
            name: "a bracket given back when a byte breaks it",
            config: BRACKET,
            before: |_| {},
            events: &[
                Event::Keys(b"\x02\x1b"),
                Event::Wait(ESCAPE),
                Event::Keys(b"[2x"),
            ],
            expect: |seen| {
                seen.windows = 2;
                seen.active = 1;
                seen.typed = vec![(1, b"x".to_vec())];
            },
        },
        Case {
            name: "a bracket given back when escape-time breaks it",
            config: BRACKET,
            before: |_| {},
            events: &[
                Event::Keys(b"\x02\x1b"),
                Event::Wait(ESCAPE),
                Event::Keys(b"[2"),
                Event::Wait(ESCAPE),
            ],
            expect: |seen| {
                seen.windows = 2;
                seen.active = 1;
            },
        },
    ]);
}
