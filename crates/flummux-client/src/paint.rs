//! Turns server frames into escape sequences for the host terminal.

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::{Attribute, Print, SetAttribute};
use crossterm::terminal::{Clear, ClearType};
use flummux_protocol::{Attrs, Cell, CellRun, CellWidth, Color, FrameUpdate, TermModes};
use std::io::{self, Write};

/// Attribute flags paired with the SGR parameter that turns each one on.
const SGR_ATTRIBUTES: [(Attrs, u8); 8] = [
    (Attrs::BOLD, 1),
    (Attrs::DIM, 2),
    (Attrs::ITALIC, 3),
    (Attrs::UNDERLINE, 4),
    (Attrs::BLINK, 5),
    (Attrs::REVERSE, 7),
    (Attrs::HIDDEN, 8),
    (Attrs::STRIKE, 9),
];

/// The visual style of a cell, compared to avoid redundant escape sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Style {
    fg: Color,
    bg: Color,
    attrs: Attrs,
}

impl Style {
    const PLAIN: Style = Style {
        fg: Color::Default,
        bg: Color::Default,
        attrs: Attrs::EMPTY,
    };

    fn of(cell: &Cell) -> Style {
        Style {
            fg: cell.fg,
            bg: cell.bg,
            attrs: cell.attrs,
        }
    }
}

/// Writes a colour as raw SGR; `layer` is 38 for foreground, 48 for
/// background. Written by hand rather than with crossterm's colour commands
/// because those silently emit nothing when the host sets `NO_COLOR`, and a
/// multiplexer must relay its children's colours regardless. Default needs no
/// sequence: callers reset first.
fn write_color<W: Write>(out: &mut W, layer: u8, color: Color) -> io::Result<()> {
    match color {
        Color::Default => Ok(()),
        Color::Indexed(i) => write!(out, "\x1b[{layer};5;{i}m"),
        Color::Rgb(r, g, b) => write!(out, "\x1b[{layer};2;{r};{g};{b}m"),
    }
}

/// Moves from the terminal's plain state to `style`. Callers reset first:
/// a full reset is the one sequence that reliably clears every attribute.
fn queue_style<W: Write>(out: &mut W, style: Style) -> io::Result<()> {
    write_color(out, 38, style.fg)?;
    write_color(out, 48, style.bg)?;
    for (flag, code) in SGR_ATTRIBUTES {
        if style.attrs.contains(flag) {
            write!(out, "\x1b[{code}m")?;
        }
    }
    Ok(())
}

fn queue_run<W: Write>(out: &mut W, run: &CellRun) -> io::Result<()> {
    queue!(
        out,
        SetAttribute(Attribute::Reset),
        MoveTo(run.col, run.row)
    )?;
    let mut current = Style::PLAIN;
    for cell in &run.cells {
        // The server never splits a wide character across runs, so skipping
        // the spacer cannot leave the cursor misplaced.
        if cell.width == CellWidth::WideSpacer {
            continue;
        }
        let style = Style::of(cell);
        if style != current {
            queue!(out, SetAttribute(Attribute::Reset))?;
            queue_style(out, style)?;
            current = style;
        }
        queue!(out, Print(cell.ch))?;
        for &mark in &cell.zerowidth {
            queue!(out, Print(mark))?;
        }
    }
    queue!(out, SetAttribute(Attribute::Reset))
}

/// Queues the sequence for one mode, `on` or off.
fn queue_mode<W: Write>(out: &mut W, on: bool, enable: &str, disable: &str) -> io::Result<()> {
    queue!(out, Print(if on { enable } else { disable }))
}

/// Paints frames and remembers which terminal modes are currently on, so each
/// mode is only toggled when the server's state changes.
#[derive(Debug, Default)]
pub(crate) struct Painter {
    modes: TermModes,
}

impl Painter {
    /// A painter that assumes the host terminal has every mode off.
    pub(crate) fn new() -> Painter {
        Painter::default()
    }

    /// Draws `frame` into `out` and flushes once.
    pub(crate) fn paint<W: Write>(&mut self, out: &mut W, frame: &FrameUpdate) -> io::Result<()> {
        // Hidden while drawing so the cursor does not flicker across the screen.
        queue!(out, Hide)?;
        if frame.full {
            queue!(out, Clear(ClearType::All))?;
        }
        for run in &frame.runs {
            queue_run(out, run)?;
        }
        self.queue_modes(out, frame.modes)?;
        queue!(out, MoveTo(frame.cursor.col, frame.cursor.row))?;
        if frame.cursor.visible {
            queue!(out, Show)?;
        }
        out.flush()
    }

    /// Turns every mirrored mode off; used when the client exits.
    pub(crate) fn reset_modes<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        // Unconditional: on exit the terminal must be clean even if our
        // mirror of its state has drifted.
        self.modes = TermModes::default();
        queue_mode(out, false, "\x1b[?1h", "\x1b[?1l")?;
        queue_mode(out, false, "\x1b=", "\x1b>")?;
        queue_mode(out, false, "\x1b[?2004h", "\x1b[?2004l")?;
        out.flush()
    }

    fn queue_modes<W: Write>(&mut self, out: &mut W, new: TermModes) -> io::Result<()> {
        let old = self.modes;
        if new.app_cursor != old.app_cursor {
            queue_mode(out, new.app_cursor, "\x1b[?1h", "\x1b[?1l")?;
        }
        if new.app_keypad != old.app_keypad {
            queue_mode(out, new.app_keypad, "\x1b=", "\x1b>")?;
        }
        if new.bracketed_paste != old.bracketed_paste {
            queue_mode(out, new.bracketed_paste, "\x1b[?2004h", "\x1b[?2004l")?;
        }
        self.modes = new;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn reset_modes_from_default_state_still_emits_offs() {
        let mut out = Vec::new();
        Painter::new().reset_modes(&mut out).expect("vec write");
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out, "\x1b[?1l\x1b>\x1b[?2004l");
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
        assert!(out.ends_with("\x1b[5;10H\x1b[?25h"), "{out:?}");
        assert!(out.starts_with("\x1b[?25l"), "{out:?}");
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
}
