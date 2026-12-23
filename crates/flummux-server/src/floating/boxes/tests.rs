//! Tests of one client's store of boxes.

use std::time::Duration;

use flummux_config::MessageType;
use flummux_protocol::Size;

mod question;

use super::*;
use crate::command::{Actor, QuestionText, TreeOptions};
use crate::floating::question::tests::{asks, question_box};
use crate::floating::tests::{
    CENTER, MODES, N, SIZE, Y, float, forward, line_box, mouse_press, prefix_key, root_key,
};
use crate::floating::tree::{Collapsed, Item, Tree, TreeView};
use crate::floating::{ANSWER_GUARD, Body, BoxSize, Content, NOTICE_TITLE};
use crate::format::{Format, Scope, Span};
use crate::keys::BoxKind;
use crate::layout::Rect;
use crate::model::{ClientId, PaneId};
use crate::render::{BorderStyle, MESSAGE_STYLE};

const SMALL: Size = Size { cols: 20, rows: 5 };
const FIVE_SECONDS: Duration = Duration::from_secs(5);
/// No box ended.
const NOTHING: [(Float, Ending); 0] = [];

fn body(f: &Boxes) -> Option<&str> {
    f.shown().map(|s| s.float.content().body.as_str())
}

/// A queue holding `shown` on screen and `waiting` behind it, in order.
fn queued(shown: Float, waiting: impl IntoIterator<Item = Float>, now: Instant) -> Boxes {
    let mut f = Boxes::default();
    assert_eq!(f.open(shown, SIZE, CENTER, now), NOTHING);
    for w in waiting {
        assert_eq!(f.open(w, SIZE, CENTER, now), NOTHING);
    }
    f
}

#[test]
fn boxes_show_one_at_a_time_oldest_first() {
    let t0 = Instant::now();
    let mut f = Boxes::default();
    assert_eq!(f.open(float("a", &[Y], None), SIZE, CENTER, t0), NOTHING);
    assert_eq!(f.open(float("b", &[Y], None), SIZE, CENTER, t0), NOTHING);
    assert_eq!(body(&f), Some("a"));
    let ended = f.end(Ending::Dismissed, SIZE, CENTER, t0);
    assert_eq!(ended, [(float("a", &[Y], None), Ending::Dismissed)]);
    assert_eq!(body(&f), Some("b"));
}

#[test]
fn a_full_queue_refuses_the_new_box() {
    let t0 = Instant::now();
    let waiting = (1..8).map(|n| float(&n.to_string(), &[Y], None));
    let mut f = queued(float("0", &[Y], None), waiting, t0);
    let ninth = float("9", &[Y, N], None);
    let ended = f.open(ninth.clone(), SIZE, CENTER, t0);
    assert_eq!(ended, [(ninth, Ending::Displaced)]);
    assert_eq!(f.len(), MAX_FLOATS);
    assert_eq!(body(&f), Some("0"));
}

#[test]
fn a_box_times_out_from_when_it_is_shown() {
    let t0 = Instant::now();
    let second = Duration::from_secs(1);
    let mut f = Boxes::default();
    f.open(float("a", &[Y], Some(second)), SIZE, CENTER, t0);
    f.open(float("b", &[Y], Some(second)), SIZE, CENTER, t0);
    assert_eq!(f.due(), Some(t0 + second));
    let later = t0 + FIVE_SECONDS;
    let ended = f.expire(SIZE, CENTER, later);
    assert_eq!(ended, [(float("a", &[Y], Some(second)), Ending::TimedOut)]);
    assert_eq!(body(&f), Some("b"));
    assert_eq!(f.due(), Some(later + second));
    let just_before = later + Duration::from_millis(999);
    assert_eq!(f.expire(SIZE, CENTER, just_before), NOTHING);
    assert_eq!(f.expire(SIZE, CENTER, later + second).len(), 1);
    assert_eq!((f.len(), f.due()), (0, None));
}

#[test]
fn no_time_means_no_deadline() {
    let t0 = Instant::now();
    let mut f = queued(float("a", &[Y], None), [], t0);
    assert_eq!(f.due(), None);
    assert_eq!(
        f.expire(SIZE, CENTER, t0 + Duration::from_secs(86_400)),
        NOTHING
    );
    assert_eq!(body(&f), Some("a"));
}

#[test]
fn a_box_that_cannot_be_drawn_ends_and_the_next_comes_forward() {
    let t0 = Instant::now();
    let long = "x".repeat(200);
    let mut f = Boxes::default();
    let ended = f.open(float(&long, &[Y], None), SMALL, CENTER, t0);
    assert_eq!(ended, [(float(&long, &[Y], None), Ending::CannotShow)]);
    assert_eq!(f.open(float("hi", &[Y], None), SMALL, CENTER, t0), NOTHING);
    assert_eq!(body(&f), Some("hi"));
    assert_eq!(
        f.resize(SIZE, CENTER, t0).ended,
        NOTHING,
        "a box that still fits stays"
    );
    let ended = f.resize(Size::new(5, 5), CENTER, t0).ended;
    assert_eq!(ended, [(float("hi", &[Y], None), Ending::CannotShow)]);
    assert!(f.shown().is_none());
    assert_eq!(f.len(), 0);
}

#[test]
fn a_resize_lays_the_shown_box_out_again_and_keeps_its_time() {
    let t0 = Instant::now();
    let mut f = queued(float("hi", &[Y], Some(FIVE_SECONDS)), [], t0);
    let later = t0 + Duration::from_secs(1);
    assert_eq!(f.resize(SMALL, CENTER, later).ended, NOTHING);
    let shown = f.shown().unwrap();
    assert_eq!(
        shown.panel.rect.col,
        (SMALL.cols - shown.panel.rect.cols) / 2
    );
    assert_eq!((shown.since, shown.due), (t0, Some(t0 + FIVE_SECONDS)));
}

fn titled(title: &str) -> impl Fn(&Float) -> bool + use<'_> {
    move |f| f.content().body == title
}

/// A queue holding `shown` with `waiting` behind it, after withdrawing
/// the box whose body is `title`, and what that ended.
fn withdrawn(
    shown: Float,
    waiting: impl IntoIterator<Item = Float>,
    title: &str,
) -> (Boxes, Ended) {
    let t0 = Instant::now();
    let mut f = queued(shown, waiting, t0);
    let ended = f.withdraw(titled(title), SIZE, CENTER, t0);
    (f, ended)
}

#[test]
fn withdrawing_the_shown_box_shows_the_next() {
    let (f, ended) = withdrawn(float("a", &[Y], None), [float("b", &[Y], None)], "a");
    assert_eq!(
        ended.as_slice(),
        [(float("a", &[Y], None), Ending::Withdrawn)]
    );
    assert_eq!(body(&f), Some("b"));
}

#[test]
fn withdrawing_a_waiting_box_leaves_the_shown_one() {
    let (f, ended) = withdrawn(float("a", &[Y], None), [float("b", &[Y], None)], "b");
    assert_eq!(
        ended.as_slice(),
        [(float("b", &[Y], None), Ending::Withdrawn)]
    );
    assert_eq!((body(&f), f.len()), (Some("a"), 1));
}

#[test]
fn withdrawing_what_is_not_there_ends_nothing() {
    let (f, ended) = withdrawn(float("a", &[Y], None), [float("b", &[Y], None)], "c");
    assert_eq!(ended.as_slice(), NOTHING);
    assert_eq!((body(&f), f.len()), (Some("a"), 2));
}

#[test]
fn close_all_ends_every_box_as_gone() {
    let t0 = Instant::now();
    let mut f = queued(
        float("a", &[Y], None),
        [float("b", &[Y], None), float("c", &[Y], None)],
        t0,
    );
    let ended = f.close_all(t0);
    let gone = |text: &str| (float(text, &[Y], None), Ending::Gone);
    assert_eq!(ended, [gone("a"), gone("b"), gone("c")]);
    assert_eq!((f.len(), f.due()), (0, None));
    assert!(f.shown().is_none());
}

#[test]
fn an_asking_box_ends_every_way_it_can() {
    let t0 = Instant::now();
    let q = || float("q", &[Y, N], Some(FIVE_SECONDS));
    let long = || float(&"x".repeat(200), &[Y, N], Some(FIVE_SECONDS));
    let asking = || queued(q(), [], t0);

    let answered = asking().end(Ending::Answered(N), SIZE, CENTER, t0);
    assert_eq!(answered, [(q(), Ending::Answered(N))]);

    let timed_out = asking().expire(SIZE, CENTER, t0 + FIVE_SECONDS);
    assert_eq!(timed_out, [(q(), Ending::TimedOut)]);

    let gone = queued(q(), [q()], t0).close_all(t0);
    assert_eq!(gone, [(q(), Ending::Gone), (q(), Ending::Gone)]);

    let mut full = queued(q(), std::iter::repeat_with(q).take(MAX_FLOATS - 1), t0);
    assert_eq!(full.open(q(), SIZE, CENTER, t0), [(q(), Ending::Displaced)]);

    let cannot = Boxes::default().open(long(), SMALL, CENTER, t0);
    assert_eq!(cannot, [(long(), Ending::CannotShow)]);

    let shrunk = asking().resize(Size::new(5, 5), CENTER, t0).ended;
    assert_eq!(shrunk, [(q(), Ending::CannotShow)]);
}

#[test]
fn a_box_with_a_line_takes_keys_as_text() {
    let mut f = Boxes::default();
    f.open(line_box("sh"), SIZE, CENTER, Instant::now());
    assert_eq!(
        f.type_into(&forward(b"ell"), MODES, SIZE, CENTER),
        Some(Take::Swallow)
    );
    assert_eq!(f.shown().unwrap().float.content().body, "shell");
    assert_eq!(
        f.type_into(&prefix_key('d'), MODES, SIZE, CENTER),
        Some(Take::Swallow)
    );
    assert_eq!(
        f.type_into(&mouse_press(), MODES, SIZE, CENTER),
        Some(Take::Pass)
    );
    assert_eq!(
        f.type_into(&root_key(Y), MODES, SIZE, CENTER),
        Some(Take::Swallow)
    );
    assert_eq!(f.shown().unwrap().float.content().body, "shelly");
    assert_eq!(
        f.type_into(&forward(b"\r"), MODES, SIZE, CENTER),
        Some(Take::End(Ending::Entered))
    );
    assert_eq!(
        f.type_into(&forward(b"\x1b"), MODES, SIZE, CENTER),
        Some(Take::End(Ending::Dismissed))
    );
    let mut plain = Boxes::default();
    plain.open(float("q", &[Y], None), SIZE, CENTER, Instant::now());
    assert_eq!(plain.type_into(&forward(b"y"), MODES, SIZE, CENTER), None);
    assert_eq!(
        Boxes::default().type_into(&forward(b"y"), MODES, SIZE, CENTER),
        None
    );
}

#[test]
fn a_box_with_a_line_follows_its_text_and_takes_none_it_cannot_show() {
    let mut f = Boxes::default();
    f.open(line_box(""), SMALL, CENTER, Instant::now());
    let rows = |f: &Boxes| f.shown().unwrap().panel.rect.rows;
    assert_eq!(rows(&f), 3);
    let sixteen = forward(b"abcdefghijklmnop");
    assert_eq!(
        f.type_into(&sixteen, MODES, SMALL, CENTER),
        Some(Take::Swallow)
    );
    assert_eq!(rows(&f), 4, "the text wraps onto a second line");
    let before = f.shown().unwrap().float.clone();
    let thirty_two = forward(b"abcdefghijklmnopqrstuvwxyzabcdef");
    assert_eq!(
        f.type_into(&thirty_two, MODES, SMALL, CENTER),
        Some(Take::Swallow)
    );
    assert_eq!(f.shown().unwrap().float, before, "the text is as it was");
    assert_eq!(rows(&f), 4);
    let backspace = forward(b"\x7f");
    assert_eq!(
        f.type_into(&backspace, MODES, SMALL, CENTER),
        Some(Take::Swallow)
    );
    assert_eq!(f.shown().unwrap().float.content().body, "abcdefghijklmno");
    let enter = forward(b"\r");
    let entered = f.type_into(&enter, MODES, SMALL, CENTER);
    assert_eq!(entered, Some(Take::End(Ending::Entered)));
}

#[test]
fn a_box_with_a_line_keeps_its_position_until_it_outgrows_the_window_area() {
    let screen = Screen {
        size: Size::new(20, 4),
        window: Rect {
            col: 0,
            row: 1,
            cols: 20,
            rows: 3,
        },
    };
    let position = BoxPosition::TopLeft;
    let mut f = Boxes::default();
    f.open(line_box(""), screen, position, Instant::now());
    let place = |f: &Boxes| {
        let rect = f.shown().unwrap().panel.rect;
        (rect.col, rect.row, rect.rows)
    };
    assert_eq!(place(&f), (0, 1, 3));
    let mut typed = |bytes| f.type_into(&forward(bytes), MODES, screen, position);
    assert_eq!(typed(b"a"), Some(Take::Swallow));
    assert_eq!(place(&f), (0, 1, 3));
    let mut typed = |bytes| f.type_into(&forward(bytes), MODES, screen, position);
    assert_eq!(typed(b"bcdefghijklmnop"), Some(Take::Swallow));
    assert_eq!(place(&f), (1, 0, 4), "centred over the bar");
}

#[test]
fn a_box_with_a_line_has_no_key_that_answers_it() {
    let mut f = Boxes::default();
    f.open(line_box("x"), SIZE, CENTER, Instant::now());
    let shown = f.shown().unwrap();
    assert_eq!(
        shown.takes(&forward(b"z"), MODES, shown.since + ANSWER_GUARD),
        Take::Swallow
    );
}

// Messages and warnings.

/// Too small for any box.
const TINY: Size = Size { cols: 5, rows: 5 };
const SECOND: Duration = Duration::from_secs(1);
/// Nothing for the line.
const NO_LINE: [Unshown; 0] = [];

/// A message, and the layer its box goes in.
type Said = (Notice, MessageLayer);

/// An ordinary message saying `text` for `lasts`.
fn ordinary(text: &str, lasts: Option<Duration>) -> Said {
    let spans = |style| {
        vec![Span {
            style,
            text: text.to_owned(),
        }]
    };
    let notice = Notice {
        boxed: spans(BorderStyle::PLAIN),
        line: spans(MESSAGE_STYLE),
        kind: MessageType::Box,
        position: BoxPosition::TopRight,
        lasts,
        title: NOTICE_TITLE.to_owned(),
        title_needs: 0,
    };
    (notice, MessageLayer::Message)
}

/// A warning saying `text`, which any key closes.
fn warning(text: &str) -> Said {
    (ordinary(text, None).0, MessageLayer::Warning)
}

/// Shows `said` on `boxes`, on a screen of `size`, and gives back what must
/// go on the line.
fn push(boxes: &mut Boxes, said: Said, size: Size, now: Instant) -> Vec<Unshown> {
    let (notice, layer) = said;
    boxes.show_message(notice, layer, size, now)
}

/// `said` for the line as the `nth` message, until `expiry`.
fn for_the_line(said: Said, expiry: Option<Instant>, nth: u64) -> Unshown {
    let (notice, layer) = said;
    Unshown {
        notice,
        layer,
        expiry,
        nth,
    }
}

/// Boxes holding `said`, opened at `now`.
fn holding(said: Said, now: Instant) -> Boxes {
    stacked([said], SIZE, now)
}

fn stacked(notices: impl IntoIterator<Item = Said>, size: Size, now: Instant) -> Boxes {
    let mut boxes = Boxes::default();
    for said in notices {
        assert_eq!(push(&mut boxes, said, size, now), NO_LINE);
    }
    boxes
}

fn at(mut said: Said, position: BoxPosition) -> Said {
    said.0.position = position;
    said
}

fn start_rows(boxes: &Boxes) -> Vec<u16> {
    boxes.panels().map(|(_, panel)| panel.rect.row).collect()
}

#[test]
fn feed_positions_touch() {
    let t0 = Instant::now();
    for position in [
        BoxPosition::TopLeft,
        BoxPosition::Top,
        BoxPosition::TopRight,
        BoxPosition::Center,
        BoxPosition::BottomLeft,
        BoxPosition::Bottom,
        BoxPosition::BottomRight,
    ] {
        let messages = ["old", "new"].map(|text| at(ordinary(text, None), position));
        let boxes = stacked(messages, SIZE, t0);
        let rows = start_rows(&boxes);
        assert_eq!(
            rows,
            match position {
                BoxPosition::Center => [13, 10],
                BoxPosition::BottomLeft | BoxPosition::Bottom | BoxPosition::BottomRight =>
                    [18, 21],
                _ => [3, 0],
            }
        );
    }
}

#[test]
fn independent_stacks() {
    let t0 = Instant::now();
    let mut boxes = holding(ordinary("a", None), t0);
    let b = at(ordinary("b", None), BoxPosition::BottomLeft);
    assert_eq!(push(&mut boxes, b, SIZE, t0), NO_LINE);
    assert_eq!(
        push(&mut boxes, ordinary("c", Some(SECOND)), SIZE, t0),
        NO_LINE
    );
    let rows = start_rows(&boxes);
    assert_eq!(rows, [3, 21, 0]);
    assert!(times_out(&mut boxes, t0 + SECOND));
    let rows = start_rows(&boxes);
    assert_eq!(rows, [0, 21]);
}

fn top_corner(n: usize) -> BoxPosition {
    [BoxPosition::TopRight, BoxPosition::TopLeft][n % 2]
}

#[test]
fn global_limit_prefers_warnings() {
    let t0 = Instant::now();
    let mut boxes = holding(warning("w"), t0);
    for n in 1..=8 {
        let said = at(ordinary(&n.to_string(), None), top_corner(n));
        assert_eq!(push(&mut boxes, said, SIZE, t0), NO_LINE);
    }
    assert_eq!(boxes.texts(), ["2", "3", "4", "5", "6", "7", "8", "w"]);
}

#[test]
fn warning_only_limit() {
    let t0 = Instant::now();
    let warnings = (0..=8).map(|n| at(warning(&n.to_string()), top_corner(n)));
    let mut boxes = stacked(warnings, SIZE, t0);
    assert_eq!(boxes.texts(), ["1", "2", "3", "4", "5", "6", "7", "8"]);
    let x = ordinary("x", Some(SECOND));
    assert_eq!(
        push(&mut boxes, x.clone(), SIZE, t0),
        [for_the_line(x, Some(t0 + SECOND), 10)]
    );
    assert_eq!(boxes.texts(), ["1", "2", "3", "4", "5", "6", "7", "8"]);
}

#[test]
fn blocked_arrival_is_atomic() {
    let t0 = Instant::now();
    let size = Size::new(80, 6);
    let mut boxes = stacked([warning("w"), ordinary("old", None)], size, t0);
    let tall = ordinary("x\ny", Some(SECOND));
    let lost = push(&mut boxes, tall.clone(), size, t0);
    assert_eq!(lost, [for_the_line(tall, Some(t0 + SECOND), 3)]);
    assert_eq!(boxes.texts(), ["old", "w"]);
    assert_eq!(start_rows(&boxes), [0, 3]);
}

#[test]
fn height_pressure_is_local() {
    let notices = [
        at(ordinary("a", None), BoxPosition::TopLeft),
        ordinary("b", None),
        warning("w"),
        ordinary("c", None),
    ];
    let boxes = stacked(notices, Size::new(80, 6), Instant::now());
    assert_eq!(boxes.texts(), ["a", "c", "w"]);
    let rows = start_rows(&boxes);
    assert_eq!(rows, [0, 0, 3]);
}

#[test]
fn a_message_that_fits_nowhere_is_handed_back_and_leaves_what_is_up() {
    let t0 = Instant::now();
    let mut boxes = holding(ordinary("up", None), t0);
    let unshown = for_the_line(warning("w"), None, 2);
    assert_eq!(push(&mut boxes, warning("w"), TINY, t0), [unshown]);
    assert_eq!(boxes.texts(), ["up"]);
}

#[test]
fn a_box_with_no_room_for_an_agents_id_is_a_line_that_starts_with_it() {
    let (notice, layer) = ordinary("x", None);
    let sent = (notice.sent_by("agent 0", "agent 0 claude"), layer);
    let now = Instant::now();
    // The title gets the terminal's columns less 8: 2 beside the box, 4
    // for its sides and 2 for the spaces around the title.
    for (cols, boxed) in [(20, true), (19, false)] {
        let mut boxes = Boxes::default();
        let unshown = push(&mut boxes, sent.clone(), Size::new(cols, 24), now);
        assert_eq!(boxes.panels().count() == 1, boxed, "{cols} columns");
        for lost in unshown {
            assert_eq!(lost.notice.line[0].text, "From agent 0 claude: ");
        }
    }
}

/// Takes down what is due at `now`, and says whether that was anything.
fn times_out(boxes: &mut Boxes, now: Instant) -> bool {
    !boxes.expire(SIZE, CENTER, now).is_empty()
}

#[test]
fn a_message_goes_when_its_time_is_up_and_one_with_no_time_stays() {
    let t0 = Instant::now();
    let mut boxes = holding(ordinary("x", Some(SECOND)), t0);
    assert!(!times_out(&mut boxes, t0 + Duration::from_millis(999)));
    assert_eq!(boxes.texts(), ["x"]);
    assert!(times_out(&mut boxes, t0 + SECOND));
    assert_eq!(boxes.panels().count(), 0);
    assert_eq!(boxes.due(), None);
    assert!(!times_out(&mut boxes, t0 + SECOND), "nothing left to end");

    let mut lasting = holding(ordinary("x", None), t0);
    assert_eq!(lasting.due(), None);
    assert!(!times_out(&mut lasting, t0 + 3600 * SECOND));
}

#[test]
fn a_resize_moves_a_box_and_hands_back_one_that_no_longer_fits_with_its_own_time() {
    let t0 = Instant::now();
    let mut boxes = holding(ordinary("x", Some(SECOND)), t0);
    assert_eq!(boxes.resize(Size::new(60, 20), CENTER, t0).unshown, NO_LINE);
    let right: Vec<u16> = boxes.panels().map(|(_, p)| p.rect.right()).collect();
    assert_eq!(right, [60]);
    let unshown = for_the_line(ordinary("x", Some(SECOND)), Some(t0 + SECOND), 1);
    assert_eq!(boxes.resize(TINY, CENTER, t0).unshown, [unshown]);
    assert_eq!(boxes.panels().count(), 0);
}

#[test]
fn the_last_warnings_to_wait_have_the_line_first_and_are_bounded() {
    let mut boxes = Boxes::default();
    let now = Instant::now();
    for n in 0..=MAX_WAITING {
        let (notice, layer) = warning(&n.to_string());
        let lost = boxes.on_the_line(notice, layer, now);
        boxes.wait_for_the_line(lost);
    }
    let given = std::iter::from_fn(|| boxes.next_waiting());
    let texts: Vec<String> = given.map(|w| w.notice.line[0].text.clone()).collect();
    assert_eq!(texts, ["8", "7", "6", "5", "4", "3", "2", "1"]);
}

/// Ends the box that takes the keys, as any key does to a warning.
fn close_by_key(boxes: &mut Boxes, now: Instant) -> Ended {
    boxes.end(Ending::Dismissed, SIZE, CENTER, now)
}

#[test]
fn each_way_to_close_picks_its_own_kind_of_box() {
    let t0 = Instant::now();
    let mut taking = holding(warning("w"), t0);
    assert!(
        !taking.close_untimed(SIZE.into()),
        "a warning is not transparent"
    );
    assert_eq!(close_by_key(&mut taking, t0).len(), 1);
    assert_eq!(taking.taker(), None);
    assert_eq!(close_by_key(&mut taking, t0), NOTHING);

    let mut untimed = holding(ordinary("x", None), t0);
    assert_eq!(close_by_key(&mut untimed, t0), NOTHING);
    assert!(untimed.close_untimed(SIZE.into()));
    assert!(!untimed.close_untimed(SIZE.into()));

    let mut timed = holding(ordinary("x", Some(SECOND)), t0);
    assert_eq!(timed.taker(), None);
    assert!(!timed.close_untimed(SIZE.into()));
    assert_eq!(timed.texts(), ["x"]);
    timed.close_all(t0);
    assert_eq!(timed.panels().count(), 0);
}

#[test]
fn only_a_box_a_key_closes_says_so() {
    let timed = || ordinary("x", Some(SECOND));
    let timed_warning = (timed().0, MessageLayer::Warning);
    for ((notice, layer), says) in [
        (timed(), false),
        (ordinary("x", None), true),
        (warning("x"), true),
        (timed_warning, true),
    ] {
        let float = Float::message(notice.clone(), layer);
        let has_footer = notice.footer(&float.keys).is_some();
        assert_eq!(has_footer, says, "{notice:?} in {layer:?}");
    }
}

// How big a box is.

/// A question of 30 lines, which scrolls where it is too tall.
fn scrolling_box() -> Float {
    question_box(&QuestionText {
        text: ["x"; 30].join("\n"),
        ..asks(&["a"])
    })
}

#[test]
fn a_box_that_scrolls_shows_down_to_its_least_screen() {
    let t0 = Instant::now();
    let least = Size::new(24, 5);
    for small in [Size::new(23, 24), Size::new(80, 4)] {
        let mut f = Boxes::default();
        let refused = f.open(scrolling_box(), small, CENTER, t0);
        assert_eq!(refused, [(scrolling_box(), Ending::CannotShow)]);
        assert_eq!(f.open(scrolling_box(), least, CENTER, t0), NOTHING);
        assert_eq!(f.resize(SIZE, CENTER, t0).ended, NOTHING);
        let squeezed = f.resize(small, CENTER, t0).ended;
        assert_eq!(squeezed, [(scrolling_box(), Ending::CannotShow)]);
    }
}

#[test]
fn a_confirmation_too_tall_is_still_refused() {
    let asking = |lines: usize| {
        let text = vec!["kill it?"; lines].join("\n");
        float(&text, &[Y], None)
    };
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    let screen = Size::new(80, 12);
    let refused = boxes.open(asking(11), screen, CENTER, t0);
    assert_eq!(refused, [(asking(11), Ending::CannotShow)]);
    assert_eq!(boxes.open(asking(10), screen, CENTER, t0), NOTHING);
}

// Several layers at once.

/// A tree that opens on `%0`.
fn tree_box() -> Float {
    let format = Format::parse("#{pane_id}", Scope::Pane, "choose-tree").unwrap();
    let tree = Tree {
        view: TreeView::new(Collapsed::Nothing, Item::Pane(PaneId(0))),
        options: TreeOptions::new(Collapsed::Nothing, format, None),
        actor: Actor::Human {
            client: ClientId(1),
        },
    };
    Float {
        body: Body::Tree {
            content: Content::new("choose-tree", "", None),
            tree: Box::new(tree),
        },
        keys: KeyRule::Unprefixed,
        mouse: true,
        size: BoxSize::Fill,
        layer: Layer::Tree,
        ..float("", &[], None)
    }
}

/// How the box that takes the keys takes them, if there is one.
fn taking(boxes: &Boxes) -> Option<BoxKind> {
    match boxes.taker()? {
        Taker::Box { kind, .. } => Some(kind),
        _ => None,
    }
}

/// The layers of the boxes on screen, in the order they are drawn.
fn layers(boxes: &Boxes) -> Vec<Layer> {
    boxes.panels().map(|(layer, _)| layer).collect()
}

#[test]
fn keys_go_to_the_topmost_box_that_takes_them() {
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    let hi = || ordinary("hi", None);
    assert_eq!(boxes.open(tree_box(), SIZE, CENTER, t0), NOTHING);
    assert_eq!(push(&mut boxes, hi(), SIZE, t0), NO_LINE);
    assert_eq!(taking(&boxes), Some(BoxKind::Unprefixed));
    assert_eq!(layers(&boxes), [Layer::Tree, Layer::Message]);
    assert_eq!(push(&mut boxes, warning("w"), SIZE, t0), NO_LINE);
    assert_eq!(taking(&boxes), Some(BoxKind::AnyCloses));
    let asked = boxes.open(float("ok?", &[Y], None), SIZE, CENTER, t0);
    assert_eq!(asked, NOTHING);
    assert_eq!(
        layers(&boxes),
        [Layer::Tree, Layer::Message, Layer::Warning, Layer::Prompt]
    );

    assert_eq!(taking(&boxes), Some(BoxKind::Named));
    close_by_key(&mut boxes, t0);
    assert_eq!(taking(&boxes), Some(BoxKind::AnyCloses));
    close_by_key(&mut boxes, t0);
    assert_eq!(taking(&boxes), Some(BoxKind::Unprefixed));
    assert_eq!(push(&mut boxes, hi(), SIZE, t0), NO_LINE);
    close_by_key(&mut boxes, t0);
    assert_eq!(taking(&boxes), None, "never the message");
    assert_eq!(layers(&boxes), [Layer::Message, Layer::Message]);
}

#[test]
fn a_box_that_comes_back_to_the_top_is_the_same_box() {
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    boxes.open(tree_box(), SIZE, CENTER, t0);
    let tree = boxes.taker();
    boxes.open(float("ok?", &[Y], None), SIZE, CENTER, t0);
    assert_ne!(boxes.taker(), tree);
    close_by_key(&mut boxes, t0);
    assert_eq!(boxes.taker(), tree);
}

#[test]
fn messages_neither_fill_the_queue_nor_wait_in_it() {
    let t0 = Instant::now();
    let mut boxes = Boxes::default();
    boxes.open(tree_box(), SIZE, CENTER, t0);
    push(&mut boxes, warning("w"), SIZE, t0);
    for n in 1..MAX_FLOATS {
        let prompt = float(&n.to_string(), &[Y], None);
        assert_eq!(boxes.open(prompt, SIZE, CENTER, t0), NOTHING, "{n}");
    }
    let refused = boxes.open(float("x", &[Y], None), SIZE, CENTER, t0);
    assert_eq!(refused, [(float("x", &[Y], None), Ending::Displaced)]);
    assert_eq!(push(&mut boxes, warning("new"), SIZE, t0), NO_LINE);
    assert_eq!(boxes.texts(), ["w", "new"]);
}

#[test]
fn a_box_that_ends_shows_the_next_of_its_own_layer() {
    let t0 = Instant::now();
    let second_tree = || Float {
        lasts: Some(SECOND),
        ..tree_box()
    };
    let mut boxes = Boxes::default();
    for float in [
        tree_box(),
        second_tree(),
        float("a", &[Y], None),
        float("b", &[Y], None),
    ] {
        assert_eq!(boxes.open(float, SIZE, CENTER, t0), NOTHING);
    }
    assert_eq!(boxes.due(), None, "the second tree is not timed yet");
    close_by_key(&mut boxes, t0);
    assert_eq!((body(&boxes), boxes.due()), (Some("b"), None));
    let is_first_tree = |f: &Float| f.tree().is_some() && f.lasts.is_none();
    boxes.withdraw(is_first_tree, SIZE, CENTER, t0);
    assert_eq!((body(&boxes), boxes.due()), (Some("b"), Some(t0 + SECOND)));
}
