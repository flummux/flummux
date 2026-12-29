//! Tests of scrolling the view of what agents did.

use super::*;

fn key(name: &str) -> Key {
    name.parse().unwrap()
}

/// One line for each of `serials`.
fn of(serials: &[u64]) -> Vec<ActivityLine> {
    let line = |&serial| ActivityLine {
        serial,
        text: String::new(),
    };
    serials.iter().map(line).collect()
}

/// Types the key `name` into `view`, which shows `lines` in `rows` rows.
fn press(view: &mut ActivityView, name: &str, lines: &[ActivityLine], rows: usize) -> Press {
    view.press(key(name), rows, |_| lines.to_vec())
}

#[test]
fn keys_and_the_wheel_scroll_and_stop_at_the_ends() {
    let lines = of(&[9, 8, 7, 6, 5, 4, 3, 2, 1]);
    let mut view = ActivityView::new(PaneId(0));
    let moves = [
        ("Up", 0),
        ("Down", 1),
        ("j", 2),
        ("C-n", 3),
        ("C-p", 2),
        ("k", 1),
        ("PageDown", 5),
        ("PageDown", 5),
        ("PageUp", 1),
        ("End", 5),
        ("Down", 5),
        ("Home", 0),
        ("G", 5),
        ("g", 0),
    ];
    for (name, top) in moves {
        press(&mut view, name, &lines, 4);
        assert_eq!(view.top(&lines, 4), top, "{name}");
    }
    for (back, pressed, top) in [(true, Press::Ignored, 0), (false, Press::Redraw, 1)] {
        let wheel = BoxMouse::Wheel { back };
        assert_eq!(view.point(wheel, 4, |_| lines.clone()), pressed);
        assert_eq!(view.top(&lines, 4), top);
    }
}

#[test]
fn a_key_that_neither_scrolls_nor_filters_makes_no_lines() {
    let mut view = ActivityView::new(PaneId(0));
    let keys = [
        ("Enter", Press::Ignored),
        ("x", Press::Ignored),
        ("q", Press::Quit),
    ];
    for (name, pressed) in keys {
        let made = view.press(key(name), 4, |_| panic!("{name} needs no lines"));
        assert_eq!(made, pressed, "{name}");
    }
    let click = BoxMouse::Press { row: 2 };
    let made = view.point(click, 4, |_| panic!("a click does not scroll"));
    assert_eq!(made, Press::Ignored);
}

#[test]
fn new_entries_push_in_at_the_newest_and_move_nothing_further_down() {
    let mut view = ActivityView::new(PaneId(0));
    assert_eq!(view.top(&of(&[4, 3, 2, 1]), 2), 0);
    assert_eq!(view.top(&of(&[5, 4, 3, 2, 1]), 2), 0);
    press(&mut view, "j", &of(&[5, 4, 3, 2, 1]), 2);
    assert_eq!(view.top(&of(&[7, 6, 5, 4, 3, 2, 1]), 2), 3, "4 is on top");
    press(&mut view, "g", &of(&[7, 6, 5, 4, 3, 2, 1]), 2);
    assert_eq!(view.top(&of(&[8, 7, 6, 5]), 2), 0, "it follows again");
}

#[test]
fn the_next_older_entry_takes_the_place_of_one_that_goes() {
    let mut view = ActivityView::new(PaneId(0));
    press(&mut view, "j", &of(&[5, 4, 3, 2, 1]), 2);
    assert_eq!(
        view.top(&of(&[6, 5, 3, 2, 1]), 2),
        2,
        "4 was counted again as 6"
    );
    assert_eq!(
        view.top(&of(&[9, 8, 7, 6]), 2),
        2,
        "all older ones were dropped"
    );
}

#[test]
fn the_place_is_a_row_of_an_entry() {
    let mut view = ActivityView::new(PaneId(0));
    let narrow = of(&[3, 2, 2, 2, 1, 1, 1]);
    for _ in 0..3 {
        press(&mut view, "j", &narrow, 2);
    }
    assert_eq!(
        view.top(&of(&[4, 4, 3, 2, 2, 2, 1, 1, 1]), 2),
        5,
        "its third row"
    );
    assert_eq!(
        view.top(&of(&[3, 2, 1, 1]), 2),
        1,
        "its only row on a wider screen"
    );
}

#[test]
fn a_key_that_moves_nothing_keeps_the_place() {
    let mut view = ActivityView::new(PaneId(0));
    let all = of(&[5, 4, 3, 2, 1]);
    press(&mut view, "j", &all, 2);
    for name in ["Down", "Up", "PageUp", "End"] {
        let pressed = press(&mut view, name, &of(&[5, 2]), 2);
        assert_eq!(
            pressed,
            Press::Ignored,
            "{name}: all of it is on the screen"
        );
        assert_eq!(view.top(&all, 2), 1, "{name}");
    }
    assert_eq!(press(&mut view, "g", &of(&[5, 2]), 2), Press::Redraw);
    assert_eq!(view.top(&all, 2), 0);
}
