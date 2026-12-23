//! How a read is split never changes what its keys do: each case is fed as it
//! is written, with each of its reads in two at every offset, and a byte a
//! read.

use std::time::Duration;

use flummux_protocol::Size;

use crate::command::Axis;
use crate::floating::ANSWER_GUARD;
use crate::floating::Renaming;
use crate::floating::tests::{Y, float, line_box};
use crate::model::{ClientId, PaneExit, PaneId, WindowId};
use crate::state::harness::{Command, Harness, INPUT_BACKLOG, P0, P1, human};
use crate::testing::config_from;

/// Something that happens to client 1.
#[derive(Debug, Clone, Copy)]
enum Event {
    /// These bytes arrive, in one read or split.
    Keys(&'static [u8]),
    /// The client's screen becomes this size.
    Resize(Size),
    /// This much time passes, and what is due by then is done.
    Wait(Duration),
    /// Another client, a script say, runs `display-panes` for this one.
    Numbers,
    /// The config warns `w`, in a box that takes input.
    Warning,
}

/// The default `escape-time`.
const ESCAPE: Duration = Duration::from_millis(10);

/// `[` at the root enters `t`, where `2` opens a window.
const BRACKET: &str =
    "[root-bindings]\n\"[\" = \"switch-client -T t\"\n[key-tables.t]\n2 = \"new-window\"\n";

/// A screen too small for the rename prompt.
const SMALL: Size = Size { cols: 80, rows: 2 };

/// How long a box, or the pane numbers by default, stay up.
const SECOND: Duration = Duration::from_secs(1);

/// An `escape-time` under which a key is still held when the 1 s of a box,
/// or of the default `display-panes-time`, is up.
const LONG_ESCAPE: &str = "[options]\nescape-time = 2000\n";

/// Alt-[ at the root puts the pane numbers up, under an `escape-time` that
/// outlasts them.
const LONG_ESCAPE_TO_NUMBERS: &str =
    "[options]\nescape-time = 2000\n[root-bindings]\n\"M-[\" = \"display-panes\"\n";

/// The `escape-time` of [`LONG_ESCAPE_TO_NUMBERS`].
const LONG_WAIT: Duration = Duration::from_secs(2);

/// `t` opens a tree whose choice puts the pane numbers up.
const TREE_OF_NUMBERS: &str = "[bindings]\nt = \"choose-tree display-panes\"\n";

/// `remain-on-exit` under which typing into a dead pane closes it.
const KEY_CLOSES: &str = "[options]\nremain-on-exit = \"key\"\n";

/// What came of a case, apart from how many writes it took and the message
/// row, which any key of a later read clears.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// What each pane was typed, in all, for the panes typed into.
    typed: Vec<(u32, Vec<u8>)>,
    windows: usize,
    active: u32,
    /// How many columns `%0` has.
    width: Option<u16>,
    /// The name of the window on show.
    name: String,
    /// The titles of its boxes, the one on screen first, then what its
    /// message boxes say.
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
        let titles = floats.iter().map(|f| f.content().title.clone());
        Seen {
            typed: typed_since_last_look(h),
            windows: h.session(0).windows.len(),
            active,
            width: h.window_of(0).layout.rect_of(P0).map(|rect| rect.cols),
            name: h.window_of(active).name.clone(),
            boxes: titles.chain(h.state.notices_on(ClientId(1))).collect(),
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

struct Case<'a> {
    name: &'a str,
    config: &'a str,
    /// Puts the state where the case starts.
    before: fn(&mut Harness),
    events: &'a [Event],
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
        other => vec![*other],
    });
    ways.push(singly.collect());
    ways
}

fn happen(h: &mut Harness, event: Event) {
    match event {
        Event::Keys(bytes) => h.input(1, bytes),
        Event::Resize(size) => {
            h.resize(1, size).expect("client 1 is connected");
        }
        Event::Wait(by) => {
            h.clock.advance(by);
            h.state.on_deadline();
            h.state.start_queued_panes();
        }
        Event::Numbers => {
            let numbers = Command::DisplayPanes {
                client: ClientId(1),
            };
            h.run(human(2), numbers).expect("client 1 is connected");
        }
        Event::Warning => warn(h),
    }
}

/// `config`, under which keys may be forwarded as they are typed, and the
/// same with `M-h` bound at the root, under which every key is decoded.
fn decoding_modes(config: &str) -> [String; 2] {
    let header = "[root-bindings]\n";
    let bound = format!("{header}\"M-h\" = \"select-pane -L\"\n");
    let decoded = if config.contains(header) {
        config.replace(header, &bound)
    } else {
        format!("{config}{bound}")
    };
    [config.to_owned(), decoded]
}

/// Asserts that each of `cases` comes to what it expects in each of its
/// [`ways`], under each of its [`decoding_modes`].
fn check(cases: &[Case<'_>]) {
    for case in cases {
        for config in decoding_modes(case.config) {
            check_under(&config, case);
        }
    }
}

fn check_under(text: &str, case: &Case<'_>) {
    for events in ways(case.events) {
        let config = config_from(text);
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        (case.before)(&mut h);
        typed_since_last_look(&h);
        let mut expected = Seen::of(&h);
        (case.expect)(&mut expected);
        for &event in &events {
            happen(&mut h, event);
        }
        assert_eq!(
            Seen::of(&h),
            expected,
            "{}: {events:?} under {text:?}",
            case.name
        );
    }
}

/// Splits `%0` side by side with `%1`, leaving `%0` active.
fn split(h: &mut Harness) {
    h.split(0, Axis::LeftRight, false);
    h.settle();
}

/// Splits as [`split`] does, and puts the pane numbers up.
fn numbered(h: &mut Harness) {
    split(h);
    h.input(1, b"\x02q");
}

/// Splits as [`split`] does, and shows a warning, whose box any key closes.
fn warned(h: &mut Harness) {
    split(h);
    warn(h);
}

/// Shows client 1 a warning, whose box any key closes.
fn warn(h: &mut Harness) {
    h.state
        .display_lasting(ClientId(1), "w".into())
        .expect("client 1 is connected");
}

/// Opens the prompt for a new name of client 1's window.
fn renaming(h: &mut Harness) {
    h.input(1, b"\x02,");
}

/// Shows a box that `y` answers for 1 s.
fn boxed_for_a_second(h: &mut Harness) {
    h.state
        .open_float(ClientId(1), float("q", &[Y], Some(SECOND)));
}

/// Splits as [`split`] does, and opens a tree whose choice puts the pane
/// numbers up.
fn numbers_tree(h: &mut Harness) {
    split(h);
    h.input(1, b"\x02t");
}

/// Shows a prompt that Enter ends, with another for a new name of `@0`
/// waiting behind it.
fn prompt_behind_a_prompt(h: &mut Harness) {
    h.state.open_float(ClientId(1), line_box("sh"));
    h.state
        .open_rename_prompt(ClientId(1), Renaming::Window(WindowId(0)))
        .expect("@0 exists");
}

/// Shows a box that `y` answers, past its answer guard.
fn asking(h: &mut Harness) {
    h.state.open_float(ClientId(1), float("q", &[Y], None));
    h.clock.advance(ANSWER_GUARD);
}

/// What a case comes to when what took the keys went away, nothing reached
/// a binding or the pane, and only `x` was typed into `%0` after it.
fn gone_then_x(seen: &mut Seen) {
    seen.boxes.clear();
    seen.numbers = false;
    seen.typed = vec![(0, b"x".to_vec())];
}

/// What a case comes to when any box went, a key opened a window and `x` was
/// typed into its pane.
fn gone_then_a_window(seen: &mut Seen) {
    seen.boxes.clear();
    seen.windows = 2;
    seen.active = 1;
    seen.typed = vec![(1, b"x".to_vec())];
}

/// Splits `%0`, leaving `%1` active and its process exited.
fn dead(h: &mut Harness) {
    split(h);
    h.human_selects(1);
    h.state.process_exited(P1, PaneExit::Status(0));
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

#[test]
fn the_pane_numbers_take_one_key_however_a_read_is_split() {
    check(&[
        Case {
            name: "a prefix that closes the numbers is spent",
            config: "",
            before: split,
            events: &[Event::Keys(b"\x02q\x02\x1b[1;5C\x1b[1;5C")],
            expect: |seen| {
                seen.typed = vec![(0, b"\x1b[1;5C\x1b[1;5C".to_vec())];
            },
        },
        Case {
            name: "a chord typed at the numbers",
            config: "",
            before: numbered,
            events: &[Event::Keys(b"\x02c")],
            expect: |seen| {
                seen.numbers = false;
                seen.typed = vec![(0, b"c".to_vec())];
            },
        },
        Case {
            name: "the numbers take one digit",
            config: "",
            before: numbered,
            events: &[Event::Keys(b"12")],
            expect: |seen| {
                seen.numbers = false;
                seen.active = 1;
                seen.typed = vec![(1, b"2".to_vec())];
            },
        },
        Case {
            name: "the numbers take an arrow whole",
            config: "",
            before: numbered,
            events: &[Event::Keys(b"\x1b[Ax")],
            expect: |seen| {
                seen.numbers = false;
                seen.typed = vec![(0, b"x".to_vec())];
            },
        },
        Case {
            name: "a lone Escape closes the numbers",
            config: "",
            before: numbered,
            events: &[Event::Keys(b"\x1b"), Event::Wait(ESCAPE), Event::Keys(b"x")],
            expect: |seen| {
                seen.numbers = false;
                seen.typed = vec![(0, b"x".to_vec())];
            },
        },
    ]);
}

#[test]
fn a_box_takes_one_key_however_a_read_is_split() {
    check(&[
        Case {
            name: "a warning takes one key",
            config: "",
            before: warned,
            events: &[Event::Keys(b"xy")],
            expect: |seen| {
                seen.boxes.clear();
                seen.typed = vec![(0, b"y".to_vec())];
            },
        },
        Case {
            name: "a repeatable key a warning took opens no window",
            config: "",
            before: warned,
            events: &[Event::Keys(b"\x02\x1b[1;5C\x1b[1;5C")],
            expect: |seen| {
                seen.boxes.clear();
                seen.typed = vec![(0, b"\x1b[1;5C".to_vec())];
            },
        },
        Case {
            name: "a paste begun by the Escape that cancelled a prompt",
            config: "",
            before: renaming,
            events: &[
                Event::Keys(b"\x1b"),
                Event::Wait(ESCAPE),
                Event::Keys(b"[200~hello\x1b[201~"),
            ],
            expect: |seen| {
                seen.boxes.clear();
                seen.typed = vec![(0, b"\x1b[200~hello\x1b[201~".to_vec())];
            },
        },
        Case {
            name: "an arrow begun by the Escape that cancelled a prompt",
            config: "",
            before: renaming,
            events: &[
                Event::Keys(b"\x1b"),
                Event::Wait(ESCAPE),
                Event::Keys(b"[A"),
            ],
            expect: |seen| {
                seen.boxes.clear();
                seen.typed = vec![(0, b"[A".to_vec())];
            },
        },
    ]);
}

#[test]
fn a_key_closes_a_dead_pane_and_the_rest_goes_on_however_a_read_is_split() {
    check(&[
        Case {
            name: "typing closes a dead pane, then goes on",
            config: KEY_CLOSES,
            before: dead,
            events: &[Event::Keys(b"xyz")],
            expect: |seen| {
                seen.active = 0;
                seen.width = Some(80);
                seen.typed = vec![(0, b"yz".to_vec())];
            },
        },
        Case {
            name: "an arrow closes a dead pane whole",
            config: KEY_CLOSES,
            before: dead,
            events: &[Event::Keys(b"\x1b[Ax")],
            expect: |seen| {
                seen.active = 0;
                seen.width = Some(80);
                seen.typed = vec![(0, b"x".to_vec())];
            },
        },
    ]);
}

#[test]
fn a_key_a_resize_cut_off_is_swallowed_however_a_read_is_split() {
    for (name, config, half, given_up, rest) in [
        (
            "a key cut off by a resize that closed the prompt",
            "[root-bindings]\n\"C-Up\" = \"new-window\"\n",
            &b"\x1b[1"[..],
            false,
            &b";5Ax"[..],
        ),
        (
            "a character cut off by a resize",
            "",
            b"\xc3",
            false,
            b"\xa9x",
        ),
        (
            "a half key a resize cut off, given up on",
            "",
            b"\x1b[1",
            true,
            b"x",
        ),
        (
            "a chord a resize cut off",
            "",
            b"\x02\x1b[1",
            false,
            b";5Ax",
        ),
        (
            "a chord a resize cut off, given up on",
            "",
            b"\x02\x1b[1",
            true,
            b"x",
        ),
    ] {
        let mut events = vec![Event::Keys(half), Event::Resize(SMALL)];
        if given_up {
            events.push(Event::Wait(ESCAPE));
        }
        events.push(Event::Keys(rest));
        check(&[Case {
            name,
            config,
            before: renaming,
            events: &events,
            expect: gone_then_x,
        }]);
    }
}

#[test]
fn a_prefix_typed_into_a_prompt_a_resize_closed_is_forgotten_however_a_read_is_split() {
    check(&[Case {
        name: "a prefix typed into a prompt a resize closed",
        config: "",
        before: renaming,
        events: &[
            Event::Keys(b"\x02"),
            Event::Resize(SMALL),
            Event::Keys(b"d"),
        ],
        expect: |seen| {
            seen.boxes.clear();
            seen.typed = vec![(0, b"d".to_vec())];
        },
    }]);
}

#[test]
fn a_key_cut_off_by_a_timeout_is_swallowed_however_a_read_is_split() {
    check(&[
        Case {
            name: "a key cut off by a box timing out",
            config: LONG_ESCAPE,
            before: boxed_for_a_second,
            events: &[
                Event::Keys(b"\x1b[1"),
                Event::Wait(SECOND),
                Event::Keys(b";5Ax"),
            ],
            expect: gone_then_x,
        },
        Case {
            name: "a key cut off by the numbers timing out",
            config: LONG_ESCAPE,
            before: numbered,
            events: &[
                Event::Keys(b"\x1b[1"),
                Event::Wait(SECOND),
                Event::Keys(b";5Ax"),
            ],
            expect: gone_then_x,
        },
    ]);
}

/// The digit may carry on the start bracket that Alt-[ began, so it is still
/// held when the numbers go, and until `escape-time` if nothing follows it.
#[test]
fn a_digit_held_when_the_numbers_time_out_is_swallowed_however_a_read_is_split() {
    for until_x in [SECOND, LONG_WAIT] {
        check(&[Case {
            name: "a digit held when the numbers time out",
            config: LONG_ESCAPE_TO_NUMBERS,
            before: split,
            events: &[
                Event::Keys(b"\x1b["),
                Event::Wait(LONG_WAIT),
                Event::Keys(b"2"),
                Event::Wait(until_x),
                Event::Keys(b"x"),
            ],
            expect: gone_then_x,
        }]);
    }
}

/// The pane is given a paste whole, its start bracket included.
fn a_whole_paste(seen: &mut Seen) {
    seen.boxes.clear();
    seen.typed = vec![(0, b"\x1b[200~hi\x1b[201~".to_vec())];
}

#[test]
fn a_paste_begun_before_a_resize_closed_the_prompt_is_whole_however_a_read_is_split() {
    check(&[
        Case {
            name: "a paste begun before a resize closed the prompt",
            config: "",
            before: renaming,
            events: &[
                Event::Keys(b"\x1b[20"),
                Event::Resize(SMALL),
                Event::Keys(b"0~hi\x1b[201~"),
            ],
            expect: a_whole_paste,
        },
        Case {
            name: "a paste begun before a resize closed the prompt, then escape-time",
            config: "",
            before: renaming,
            events: &[
                Event::Keys(b"\x1b[20"),
                Event::Resize(SMALL),
                Event::Wait(ESCAPE),
                Event::Keys(b"0~hi\x1b[201~"),
            ],
            expect: a_whole_paste,
        },
    ]);
}

#[test]
fn a_paste_is_judged_by_where_it_began_when_the_numbers_come_up() {
    check(&[
        Case {
            name: "numbers put up during a paste",
            config: "",
            before: split,
            events: &[
                Event::Keys(b"\x1b[200~ab"),
                Event::Numbers,
                Event::Keys(b"1d\x1b[201~"),
            ],
            expect: |seen| {
                seen.numbers = true;
                seen.typed = vec![(0, b"\x1b[200~ab1d\x1b[201~".to_vec())];
            },
        },
        Case {
            name: "the keys after a paste that left the numbers up",
            config: "",
            before: split,
            events: &[
                Event::Keys(b"\x1b[200~ab"),
                Event::Numbers,
                Event::Keys(b"cd\x1b[201~1x"),
            ],
            expect: |seen| {
                seen.active = 1;
                seen.typed = vec![(0, b"\x1b[200~abcd\x1b[201~".to_vec()), (1, b"x".to_vec())];
            },
        },
        Case {
            name: "numbers whose time runs out during a paste begun before them",
            config: "",
            before: split,
            events: &[
                Event::Keys(b"\x1b[200~ab"),
                Event::Numbers,
                Event::Keys(b"c"),
                Event::Wait(SECOND),
                Event::Keys(b"d\x1b[201~"),
            ],
            expect: |seen| seen.typed = vec![(0, b"\x1b[200~abcd\x1b[201~".to_vec())],
        },
        Case {
            name: "a paste begun at the numbers",
            config: "",
            before: numbered,
            events: &[Event::Keys(b"\x1b[200~1\x1b[201~x")],
            expect: gone_then_x,
        },
        Case {
            name: "numbers put up again during a paste begun at them",
            config: "",
            before: numbered,
            events: &[
                Event::Keys(b"\x1b[200~a"),
                Event::Numbers,
                Event::Keys(b"b\x1b[201~"),
            ],
            expect: |_| {},
        },
        Case {
            name: "a paste begun under a box over the numbers",
            config: "",
            before: |h| {
                numbered(h);
                h.state.open_float(ClientId(1), float("q", &[Y], None));
            },
            events: &[Event::Keys(b"\x1b[200~1\x1b[201~")],
            expect: |_| {},
        },
    ]);
}

#[test]
fn a_paste_begun_under_a_warning_or_the_numbers_is_theirs_to_its_end() {
    check(&[
        Case {
            name: "numbers put up during a paste begun under a warning",
            config: "",
            before: warned,
            events: &[
                Event::Keys(b"\x1b[200~a"),
                Event::Numbers,
                Event::Keys(b"1\x1b[201~"),
            ],
            expect: |seen| seen.numbers = true,
        },
        Case {
            name: "numbers put up once the warning a paste began under has gone",
            config: "",
            before: warned,
            events: &[
                Event::Keys(b"\x1b[200~a"),
                Event::Resize(SMALL),
                Event::Numbers,
                Event::Keys(b"1\x1b[201~"),
            ],
            expect: |seen| {
                seen.boxes.clear();
                seen.numbers = true;
            },
        },
        Case {
            name: "a warning during a paste begun at the numbers",
            config: "",
            before: numbered,
            events: &[
                Event::Keys(b"\x1b[200~a"),
                Event::Warning,
                Event::Keys(b"b\x1b[201~"),
            ],
            expect: |seen| {
                seen.numbers = false;
                seen.boxes = vec!["w".into()];
            },
        },
        Case {
            name: "the keys after a paste begun at the numbers and a warning",
            config: "",
            before: numbered,
            events: &[
                Event::Keys(b"\x1b[200~a"),
                Event::Warning,
                Event::Keys(b"b\x1b[201~"),
                Event::Keys(b"yx"),
            ],
            expect: gone_then_x,
        },
    ]);
}

#[test]
fn a_paste_on_its_way_to_the_pane_reaches_it_whatever_comes_up() {
    check(&[
        Case {
            name: "a warning during a paste on its way to the pane",
            config: "",
            before: split,
            events: &[
                Event::Keys(b"\x1b[200~a"),
                Event::Warning,
                Event::Keys(b"b\x1b[201~"),
            ],
            expect: |seen| {
                seen.boxes = vec!["w".into()];
                seen.typed = vec![(0, b"\x1b[200~ab\x1b[201~".to_vec())];
            },
        },
        Case {
            name: "numbers and a warning during a paste on its way to the pane",
            config: "",
            before: split,
            events: &[
                Event::Keys(b"\x1b[200~a"),
                Event::Numbers,
                Event::Warning,
                Event::Keys(b"1\x1b[201~"),
            ],
            expect: |seen| {
                seen.numbers = true;
                seen.boxes = vec!["w".into()];
                seen.typed = vec![(0, b"\x1b[200~a1\x1b[201~".to_vec())];
            },
        },
    ]);
}

#[test]
fn keys_after_a_prompt_closes_act_however_a_read_is_split() {
    check(&[
        Case {
            name: "typing after a prompt's Enter",
            config: "",
            before: renaming,
            events: &[Event::Keys(b"\x15logs\rls\r")],
            expect: |seen| {
                seen.name = "logs".into();
                seen.boxes.clear();
                seen.typed = vec![(0, b"ls\r".to_vec())];
            },
        },
        Case {
            name: "a chord after a prompt's cancel",
            config: "",
            before: renaming,
            events: &[Event::Keys(b"\x03\x02cx")],
            expect: gone_then_a_window,
        },
        Case {
            name: "an arrow after a prompt's Enter",
            config: "",
            before: renaming,
            events: &[Event::Keys(b"\r\x1b[A")],
            expect: |seen| {
                seen.boxes.clear();
                seen.typed = vec![(0, b"\x1b[A".to_vec())];
            },
        },
    ]);
}

#[test]
fn keys_after_a_box_closes_act_however_a_read_is_split() {
    check(&[
        Case {
            name: "keys after q in a tree",
            config: "",
            before: |h| {
                h.input(1, b"\x02s");
            },
            events: &[Event::Keys(b"qls")],
            expect: |seen| {
                seen.boxes.clear();
                seen.typed = vec![(0, b"ls".to_vec())];
            },
        },
        Case {
            name: "a digit after a choice that opens the numbers",
            config: TREE_OF_NUMBERS,
            before: numbers_tree,
            events: &[Event::Keys(b"\r1")],
            expect: |seen| {
                seen.boxes.clear();
                seen.active = 1;
            },
        },
        Case {
            name: "a chord after the answer to a box that asks",
            config: "",
            before: asking,
            events: &[Event::Keys(b"y\x02cx")],
            expect: gone_then_a_window,
        },
        Case {
            name: "keys after a key that uncovers a prompt",
            config: "",
            before: prompt_behind_a_prompt,
            events: &[Event::Keys(b"\r\x15logs\r")],
            expect: |seen| {
                seen.boxes.clear();
                seen.name = "logs".into();
            },
        },
    ]);
}

/// How many bytes client 1's decoder looked at to act on `read`.
fn examined(config: &str, read: &[u8]) -> usize {
    let (mut h, _rx) =
        Harness::viewing_configured(config_from(config), INPUT_BACKLOG, Size::new(80, 24));
    h.input(1, read);
    h.state.clients[&ClientId(1)].keys.examined()
}

/// A read is searched once for a paste, and each of its bytes is decoded
/// once, or twice when it cut another key short.
#[test]
fn the_bytes_looked_at_grow_with_the_read_and_not_faster() {
    let root = "[root-bindings]\nF6 = \"select-pane -L\"\n";
    for (config, unit) in [
        ("", &b"a"[..]),
        (root, b"\x1b[17~"),
        (root, b"\x1b[1\x03"),
        ("", b"\x02;"),
    ] {
        let (once, twice) = (unit.repeat(1000), unit.repeat(2000));
        let (few, many) = (examined(config, &once), examined(config, &twice));
        assert_eq!(many, 2 * few, "{unit:?}");
        assert!(few <= 3 * once.len(), "{unit:?}: {few}");
    }
}

#[test]
fn a_large_read_of_text_is_one_write() {
    let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
    let text = vec![b'a'; 64 * 1024];
    h.input(1, &text);
    assert_eq!(h.typed(0), [text]);
}

#[test]
fn alt_bracket_and_alt_o_are_keys_however_a_read_is_split() {
    check(&[
        Case {
            name: "typing after a prefix and an unbound Alt-[",
            config: "",
            before: |_| {},
            events: &[
                Event::Keys(b"\x02\x1b["),
                Event::Wait(ESCAPE),
                Event::Keys(b"123 ls"),
            ],
            expect: |seen| seen.typed = vec![(0, b"123 ls".to_vec())],
        },
        Case {
            name: "Alt-[ bound at the root",
            config: "[root-bindings]\n\"M-[\" = \"new-window\"\n",
            before: |_| {},
            events: &[
                Event::Keys(b"\x1b["),
                Event::Wait(ESCAPE),
                Event::Keys(b"x"),
            ],
            expect: gone_then_a_window,
        },
        Case {
            name: "Alt-O bound after the prefix",
            config: "[bindings]\n\"M-O\" = \"new-window\"\n",
            before: |_| {},
            events: &[
                Event::Keys(b"\x02\x1bO"),
                Event::Wait(ESCAPE),
                Event::Keys(b"x"),
            ],
            expect: gone_then_a_window,
        },
    ]);
}
