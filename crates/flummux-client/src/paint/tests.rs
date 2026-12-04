use super::*;
use flummux_protocol::{CellRun, Cursor, Size};

fn cell(ch: char) -> Cell {
    Cell {
        ch,
        ..Cell::blank()
    }
}

fn styled(ch: char, fg: Color, attrs: Attrs) -> Cell {
    Cell {
        fg,
        attrs,
        ..cell(ch)
    }
}

fn text(s: &str) -> Vec<Cell> {
    s.chars().map(cell).collect()
}

fn frame(full: bool, runs: Vec<(u16, u16, Vec<Cell>)>) -> FrameUpdate {
    FrameUpdate {
        size: Size::new(80, 24),
        full,
        runs: runs
            .into_iter()
            .map(|(row, col, cells)| CellRun { row, col, cells })
            .collect(),
        cursor: Cursor {
            row: 0,
            col: 0,
            visible: false,
        },
        modes: TermModes::default(),
    }
}

fn paint_all(painter: &mut Painter, f: &FrameUpdate) -> String {
    let mut out = Vec::new();
    painter.paint(&mut out, f).expect("vec write cannot fail");
    String::from_utf8(out).expect("painter emits utf-8")
}

fn render(f: &FrameUpdate) -> String {
    paint_all(&mut Painter::new(), f)
}

#[test]
fn full_frame_clears_first() {
    let out = render(&frame(true, vec![(0, 0, text("hi"))]));
    let clear = out.find("\x1b[2J").expect("clear emitted");
    assert!(clear < out.find("hi").expect("text emitted"));
    assert!(!render(&frame(false, vec![])).contains("\x1b[2J"));
}

#[test]
fn run_moves_then_prints() {
    let out = render(&frame(false, vec![(2, 5, text("ok"))]));
    assert!(out.contains("\x1b[3;6Hok"), "{out:?}");
}

#[test]
fn style_emitted_once_per_change() {
    let red = |ch| styled(ch, Color::Indexed(1), Attrs::EMPTY);
    let out = render(&frame(
        false,
        vec![(0, 0, vec![red('a'), red('b'), red('c')])],
    ));
    assert_eq!(out.matches("\x1b[38;5;1m").count(), 1, "{out:?}");
    assert!(out.contains("abc"));
}

#[test]
fn style_changes_are_emitted_in_both_directions() {
    let bold = styled('a', Color::Rgb(1, 2, 3), Attrs::BOLD | Attrs::STRIKE);
    let out = render(&frame(false, vec![(0, 0, vec![bold, cell('b')])]));
    let (a, b) = (out.find('a').unwrap(), out.find('b').unwrap());
    assert!(out[..a].contains("\x1b[38;2;1;2;3m"), "{out:?}");
    assert!(out[..a].contains("\x1b[1m") && out[..a].contains("\x1b[9m"));
    // Attributes and colour must be switched off before the plain cell.
    assert!(out[a..b].contains("\x1b[0m"), "{out:?}");
    assert!(!out[a..b].contains("\x1b[1m"));
}

#[test]
fn every_attribute_has_its_own_code() {
    let all = [
        (Attrs::BOLD, "\x1b[1m"),
        (Attrs::DIM, "\x1b[2m"),
        (Attrs::ITALIC, "\x1b[3m"),
        (Attrs::UNDERLINE, "\x1b[4m"),
        (Attrs::BLINK, "\x1b[5m"),
        (Attrs::REVERSE, "\x1b[7m"),
        (Attrs::HIDDEN, "\x1b[8m"),
        (Attrs::STRIKE, "\x1b[9m"),
    ];
    for (attr, code) in all {
        let out = render(&frame(
            false,
            vec![(0, 0, vec![styled('x', Color::Default, attr)])],
        ));
        assert!(out.contains(code), "{code:?} missing in {out:?}");
    }
}

/// Colours are raw SGR, not crossterm's `NO_COLOR`-aware commands, so the
/// exact bytes below hold whatever the host environment says.
#[test]
fn colours_are_exact_sgr_regardless_of_no_color() {
    let both = |fg, bg| Cell {
        fg,
        bg,
        ..cell('x')
    };
    let out = render(&frame(
        false,
        vec![(
            0,
            0,
            vec![
                both(Color::Indexed(9), Color::Indexed(4)),
                both(Color::Rgb(1, 2, 3), Color::Rgb(4, 5, 6)),
                both(Color::Indexed(4), Color::Default),
            ],
        )],
    ));
    let expected = "\x1b[0m\x1b[1;1H\x1b[0m\x1b[38;5;9m\x1b[48;5;4mx\
                    \x1b[0m\x1b[38;2;1;2;3m\x1b[48;2;4;5;6mx\
                    \x1b[0m\x1b[38;5;4mx\x1b[0m";
    assert!(out.contains(expected), "{out:?}");
}

#[test]
fn first_frame_with_default_modes_emits_no_mode_sequences() {
    let out = render(&frame(false, vec![]));
    for seq in ["\x1b[?1", "\x1b=", "\x1b>", "\x1b[?2004"] {
        assert!(!out.contains(seq), "{seq:?} in {out:?}");
    }
}

/// The first off is the end of a synchronized update, so a paint cut short
/// after its start cannot leave the host terminal's display held.
#[test]
fn reset_modes_from_default_state_still_emits_offs() {
    let mut out = Vec::new();
    Painter::new().reset_modes(&mut out).expect("vec write");
    let out = String::from_utf8(out).unwrap();
    assert_eq!(
        out,
        "\x1b[?2026l\x1b[?1l\x1b>\x1b[?2004l\x1b[?1006l\x1b[?1002l\x1b[?1000l\x1b[?1004l"
    );
}

#[test]
fn background_colour_is_painted() {
    let c = Cell {
        bg: Color::Indexed(4),
        ..cell('x')
    };
    assert!(render(&frame(false, vec![(0, 0, vec![c])])).contains("\x1b[48;5;4m"));
}

#[test]
fn style_resets_at_each_run_start() {
    let red = styled('a', Color::Indexed(1), Attrs::EMPTY);
    let out = render(&frame(
        false,
        vec![(0, 0, vec![red.clone()]), (1, 0, vec![red])],
    ));
    assert_eq!(out.matches("\x1b[38;5;1m").count(), 2, "{out:?}");
}

#[test]
fn wide_spacer_is_not_printed() {
    let wide = Cell {
        width: CellWidth::Wide,
        ..cell('界')
    };
    let spacer = Cell {
        width: CellWidth::WideSpacer,
        ..cell(' ')
    };
    let out = render(&frame(false, vec![(0, 0, vec![wide, spacer, cell('x')])]));
    assert!(out.contains("界x"), "{out:?}");
}

#[test]
fn zerowidth_chars_follow_the_base() {
    let c = Cell {
        zerowidth: vec!['\u{301}'],
        ..cell('e')
    };
    assert!(render(&frame(false, vec![(0, 0, vec![c])])).contains("e\u{301}"));
}

#[test]
fn modes_change_only_on_transition() {
    let mut f = frame(false, vec![]);
    f.modes.app_cursor = true;
    let mut painter = Painter::new();
    assert_eq!(paint_all(&mut painter, &f).matches("\x1b[?1h").count(), 1);
    assert_eq!(paint_all(&mut painter, &f).matches("\x1b[?1h").count(), 0);
    f.modes = TermModes {
        app_cursor: false,
        app_keypad: true,
        bracketed_paste: true,
    };
    let out = paint_all(&mut painter, &f);
    for seq in ["\x1b[?1l", "\x1b=", "\x1b[?2004h"] {
        assert!(out.contains(seq), "{seq:?} missing in {out:?}");
    }
}

#[test]
fn cursor_is_positioned_and_shown_when_visible() {
    let mut f = frame(false, vec![(0, 0, text("a"))]);
    f.cursor = Cursor {
        row: 4,
        col: 9,
        visible: true,
    };
    let out = render(&f);
    assert!(out.ends_with("\x1b[5;10H\x1b[?25h\x1b[?2026l"), "{out:?}");
    assert!(out.starts_with("\x1b[?2026h\x1b[?25l"), "{out:?}");
}

#[test]
fn paint_wraps_the_frame_in_a_synchronized_update() {
    let out = render(&frame(true, vec![(0, 0, text("hi"))]));
    assert!(out.starts_with("\x1b[?2026h"), "{out:?}");
    assert!(out.ends_with("\x1b[?2026l"), "{out:?}");
    assert_eq!(out.matches("\x1b[?2026h").count(), 1, "{out:?}");
    assert_eq!(out.matches("\x1b[?2026l").count(), 1, "{out:?}");
}

#[test]
fn hidden_cursor_stays_hidden() {
    let out = render(&frame(false, vec![(0, 0, text("a"))]));
    assert!(out.contains("\x1b[?25l"));
    assert!(!out.contains("\x1b[?25h"), "{out:?}");
}

#[test]
fn reset_modes_turns_everything_off() {
    let mut painter = Painter::new();
    let mut f = frame(false, vec![]);
    f.modes = TermModes {
        app_cursor: true,
        app_keypad: true,
        bracketed_paste: true,
    };
    paint_all(&mut painter, &f);
    let mut out = Vec::new();
    painter
        .reset_modes(&mut out)
        .expect("vec write cannot fail");
    let out = String::from_utf8(out).unwrap();
    for seq in ["\x1b[?1l", "\x1b>", "\x1b[?2004l"] {
        assert!(out.contains(seq), "{seq:?} missing in {out:?}");
    }
    // Modes are mirrored as off afterwards, so a repaint re-enables them.
    assert!(paint_all(&mut painter, &f).contains("\x1b[?1h"));
}
