//! Turns server frames into escape sequences for the host terminal.

mod plain_marks;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::{Attribute, Print, SetAttribute};
use crossterm::terminal::{Clear, ClearType};
use flummux_protocol::{
    Attrs, Cell, CellRun, CellWidth, Color, CursorStyle, FrameUpdate, MouseReport, Style, TermModes,
};
use std::io::{self, Write};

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
    for (flag, code) in Attrs::SGR {
        if style.attrs.contains(flag) {
            write!(out, "\x1b[{code}m")?;
        }
    }
    Ok(())
}

/// The character to print for a cell's base character. The emulator keeps a
/// tab in the cell a tab started from (for copy mode), and the host terminal
/// would act on any control character instead of drawing it.
fn drawn(ch: char) -> char {
    if ch.is_control() { ' ' } else { ch }
}

/// Whether every host terminal is sure to draw `cell` as wide as the server
/// counts it. Only plain ASCII without marks is.
fn width_is_certain(cell: &Cell) -> bool {
    drawn(cell.ch).is_ascii() && cell.zerowidth.is_empty()
}

/// Whether `cell`, whose first column is `col` on a screen of `cols`, is to be
/// printed while the host terminal wraps lines. With wrapping off, tmux keeps
/// its cursor on the last column after printing there, and puts a mark on the
/// character before the one it belongs to, or drops it. Only a cell whose marks
/// are known to take no columns qualifies: others might wrap.
fn needs_wrapping(cell: &Cell, col: u16, cols: u16) -> bool {
    let last = match cell.width {
        CellWidth::Wide => col.saturating_add(1),
        CellWidth::Normal | CellWidth::WideSpacer => col,
    };
    last.saturating_add(1) == cols
        && !cell.zerowidth.is_empty()
        && plain_marks::take_no_columns(cell.zerowidth.as_slice())
}

/// Prints the characters of `cell` in one piece.
fn queue_characters<W: Write>(out: &mut W, cell: &Cell) -> io::Result<()> {
    queue!(out, Print(drawn(cell.ch)))?;
    for &mark in &cell.zerowidth {
        queue!(out, Print(mark))?;
    }
    Ok(())
}

/// Draws the cells of `run` on a screen of `cols` columns, with the host
/// terminal's line wrapping off before and after. Terminals disagree on the
/// width of anything but plain ASCII, so after such a cell the cursor is put
/// in place again before the next one is printed.
fn queue_run<W: Write>(out: &mut W, run: &CellRun, cols: u16) -> io::Result<()> {
    queue!(
        out,
        SetAttribute(Attribute::Reset),
        MoveTo(run.col, run.row)
    )?;
    let mut current = Style::DEFAULT;
    let mut astray = false;
    for (col, cell) in (run.col..u16::MAX).zip(&run.cells) {
        // Neither the server nor `fold` splits a wide character across runs,
        // so skipping the spacer cannot leave the cursor misplaced.
        if cell.width == CellWidth::WideSpacer {
            continue;
        }
        if astray {
            queue!(out, MoveTo(col, run.row))?;
        }
        astray = !width_is_certain(cell);
        let style = Style::of(cell);
        if style != current {
            queue!(out, SetAttribute(Attribute::Reset))?;
            queue_style(out, style)?;
            current = style;
        }
        if needs_wrapping(cell, col, cols) {
            queue!(out, Print(WRAP_ON))?;
            queue_characters(out, cell)?;
            queue!(out, Print(WRAP_OFF))?;
        } else {
            queue_characters(out, cell)?;
        }
    }
    queue!(out, SetAttribute(Attribute::Reset))
}

/// Undoes every level of [`mouse_on`].
const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
/// Focus in and out reporting.
const FOCUS_ON: &str = "\x1b[?1004h";
/// Undoes [`FOCUS_ON`].
const FOCUS_OFF: &str = "\x1b[?1004l";

/// Pushes the host terminal's title on the terminal's own stack of titles.
const SAVE_TITLE: &str = "\x1b[22;0t";
/// Pops the title [`SAVE_TITLE`] pushed and sets it again.
const RESTORE_TITLE: &str = "\x1b[23;0t";

/// Makes the cursor blink in the shape it has.
const BLINK_ON: &str = "\x1b[?12h";
/// Undoes [`BLINK_ON`].
const BLINK_OFF: &str = "\x1b[?12l";
/// The terminal's own shape, blinking.
const BLINKING_DEFAULT: CursorStyle = CursorStyle::DefaultShape { blinking: true };

/// Starts a synchronized update: the host holds its display until [`END_SYNC`].
const BEGIN_SYNC: &str = "\x1b[?2026h";
/// Ends a synchronized update. Hosts without the mode ignore both sequences.
const END_SYNC: &str = "\x1b[?2026l";

/// Has the host terminal remember whether it wraps lines.
const SAVE_WRAP: &str = "\x1b[?7s";
/// Keeps the host terminal from wrapping lines. A host that draws a character
/// wider than the server counts it would otherwise wrap at the right edge,
/// and scroll the screen on the last row.
const WRAP_OFF: &str = "\x1b[?7l";
/// Undoes [`WRAP_OFF`].
const WRAP_ON: &str = "\x1b[?7h";
/// Gives the host terminal back the setting [`SAVE_WRAP`] saved. Written at
/// most once for each save, and only when the save is known to have reached the
/// terminal: VTE forgets a saved mode when it restores it, and a restore with
/// nothing saved turns the mode off.
const RESTORE_WRAP: &str = "\x1b[?7r";

/// The sequences that have a terminal whose mouse modes are all off report
/// `mouse`, with SGR coordinates.
fn mouse_on(mouse: MouseReport) -> &'static str {
    match mouse {
        MouseReport::Off => "",
        MouseReport::Click => "\x1b[?1000h\x1b[?1006h",
        MouseReport::Drag => "\x1b[?1000h\x1b[?1002h\x1b[?1006h",
        MouseReport::Motion => "\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?1003h",
    }
}

/// Queues the sequence for one mode, `on` or off.
fn queue_mode<W: Write>(out: &mut W, on: bool, enable: &str, disable: &str) -> io::Result<()> {
    queue!(out, Print(if on { enable } else { disable }))
}

/// Queues what takes the host terminal's cursor from the style `from` to
/// `to`. No DECSCUSR number says whether the terminal's own shape blinks, so
/// mode 12 does; number 0 asks for the terminal's own cursor.
fn queue_cursor_style<W: Write>(out: &mut W, from: CursorStyle, to: CursorStyle) -> io::Result<()> {
    let blink = match to {
        CursorStyle::DefaultShape { blinking } => Some(blinking),
        CursorStyle::Default | CursorStyle::Shaped { .. } => None,
    };
    if from == BLINKING_DEFAULT && blink.is_none() {
        queue!(out, Print(BLINK_OFF))?;
    }
    if matches!(from, CursorStyle::Shaped { .. }) || blink.is_none() {
        write!(out, "\x1b[{} q", to.decscusr())?;
    }
    if let Some(on) = blink {
        queue_mode(out, on, BLINK_ON, BLINK_OFF)?;
    }
    Ok(())
}

/// What became of the host terminal's own title.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum HostTitle {
    /// None was set: the terminal's own is showing.
    #[default]
    Untouched,
    /// The terminal's own was saved before the first was set, and is to be
    /// restored.
    Saved,
}

/// What became of the host terminal's own line wrapping.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum HostWrap {
    /// It is as the last teardown left it, or was never touched.
    #[default]
    Untouched,
    /// Its save was queued with the first cells, which may not have reached the
    /// terminal.
    Saving,
    /// Its save reached the terminal, and is to be restored.
    Saved,
}

/// Paints frames and remembers which terminal modes are currently on, so each
/// mode is only toggled when the server's state changes.
#[derive(Debug, Default)]
pub(crate) struct Painter {
    modes: TermModes,
    /// How much of the mouse the host terminal is reporting.
    mouse: MouseReport,
    /// Whether the host terminal is reporting its focus.
    focus_events: bool,
    /// What became of the host terminal's own line wrapping.
    wrap: HostWrap,
    /// What became of the host terminal's own title.
    title: HostTitle,
    /// The cursor style last written; `None` while none was and the host
    /// terminal's own is untouched.
    cursor_style: Option<CursorStyle>,
}

impl Painter {
    /// A painter that assumes the host terminal has every mode off.
    pub(crate) fn new() -> Painter {
        Painter::default()
    }

    /// Draws `frame` into `out` as one synchronized update and flushes once.
    pub(crate) fn paint<W: Write>(&mut self, out: &mut W, frame: &FrameUpdate) -> io::Result<()> {
        queue!(out, Print(BEGIN_SYNC))?;
        let drawn = self.queue_frame(out, frame);
        // Queued even when drawing failed: an unterminated update freezes the
        // host terminal's view.
        queue!(out, Print(END_SYNC))?;
        drawn?;
        out.flush()
    }

    fn queue_frame<W: Write>(&mut self, out: &mut W, frame: &FrameUpdate) -> io::Result<()> {
        // Hidden while drawing so the cursor does not flicker across the
        // screen.
        queue!(out, Hide)?;
        if frame.full {
            queue!(out, Clear(ClearType::All))?;
        }
        self.queue_runs(out, &frame.runs, frame.size.cols)?;
        self.queue_modes(out, frame.modes)?;
        queue!(out, MoveTo(frame.cursor.col, frame.cursor.row))?;
        self.set_cursor_style(out, frame.cursor.style)?;
        if frame.cursor.visible {
            queue!(out, Show)?;
        }
        Ok(())
    }

    /// Draws `runs` on a screen of `cols` columns with the host terminal's line
    /// wrapping off, except where [`needs_wrapping`] says otherwise, saving its
    /// own setting first if these are the first cells drawn.
    fn queue_runs<W: Write>(&mut self, out: &mut W, runs: &[CellRun], cols: u16) -> io::Result<()> {
        if runs.is_empty() {
            return Ok(());
        }
        let first = self.wrap == HostWrap::Untouched;
        if first {
            queue!(out, Print(SAVE_WRAP))?;
        }
        queue!(out, Print(WRAP_OFF))?;
        for run in runs {
            queue_run(out, run, cols)?;
        }
        queue!(out, Print(WRAP_ON))?;
        // Set last: when drawing the first cells panics, none of it is
        // written, and there is nothing to restore.
        if first {
            self.wrap = HostWrap::Saving;
        }
        Ok(())
    }

    /// Records that every paint so far reached the terminal, so the setting the
    /// first of them saved is there to be restored.
    pub(crate) fn paint_written(&mut self) {
        if self.wrap == HostWrap::Saving {
            self.wrap = HostWrap::Saved;
        }
    }

    /// Gives the host terminal's cursor the style `new`, unless it is the one
    /// last written.
    fn set_cursor_style<W: Write>(&mut self, out: &mut W, new: CursorStyle) -> io::Result<()> {
        let old = self.cursor_style.unwrap_or_default();
        if new != old {
            self.cursor_style = Some(new);
            queue_cursor_style(out, old, new)?;
        }
        Ok(())
    }

    /// Turns every mirrored mode off, ends any synchronized update a paint
    /// cut short left open, turns line wrapping on if a paint turned it off,
    /// and restores the host terminal's own line wrapping if it was saved, and
    /// its cursor style and title, each if one was set; used when the client
    /// exits.
    ///
    /// A second reset leaves line wrapping alone, even if the first is not
    /// known to have reached the terminal: a second restore could turn it off.
    pub(crate) fn reset_modes<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        // Unconditional: on exit the terminal must be clean even if our
        // mirror of its state has drifted.
        self.modes = TermModes::default();
        queue!(out, Print(END_SYNC))?;
        let wrap = std::mem::take(&mut self.wrap);
        if wrap != HostWrap::Untouched {
            queue!(out, Print(WRAP_ON))?;
        }
        if wrap == HostWrap::Saved {
            queue!(out, Print(RESTORE_WRAP))?;
        }
        queue_mode(out, false, "\x1b[?1h", "\x1b[?1l")?;
        queue_mode(out, false, "\x1b=", "\x1b>")?;
        queue_mode(out, false, "\x1b[?2004h", "\x1b[?2004l")?;
        self.mouse = MouseReport::Off;
        queue!(out, Print(MOUSE_OFF))?;
        self.focus_events = false;
        queue_mode(out, false, FOCUS_ON, FOCUS_OFF)?;
        if let Some(style) = self.cursor_style {
            queue_cursor_style(out, style, CursorStyle::Default)?;
        }
        if self.title == HostTitle::Saved {
            queue!(out, Print(RESTORE_TITLE))?;
        }
        out.flush()
    }

    /// Records that what [`Painter::reset_modes`] queued reached the
    /// terminal, so the host's title is no longer saved and its cursor has its
    /// own style. Until then every reset restores both, so a teardown whose
    /// write failed and the one tried after it both do.
    pub(crate) fn reset_written(&mut self) {
        self.title = HostTitle::Untouched;
        self.cursor_style = None;
    }

    /// Sets the host terminal's title to `title`, less every control
    /// character, saving the terminal's own title first if this is the first.
    pub(crate) fn set_title<W: Write>(&mut self, out: &mut W, title: &str) -> io::Result<()> {
        if self.title == HostTitle::Untouched {
            self.title = HostTitle::Saved;
            queue!(out, Print(SAVE_TITLE))?;
        }
        let text: String = title.chars().filter(|ch| !ch.is_control()).collect();
        write!(out, "\x1b]0;{text}\x07")?;
        out.flush()
    }

    /// Applies the modes the server wants the host terminal to report,
    /// toggling only what changed. A mouse level that changes has every mouse
    /// mode turned off before its own are turned on: resetting one mode of a
    /// higher level can end tracking altogether on xterm-like hosts.
    pub(crate) fn set_host_modes<W: Write>(
        &mut self,
        out: &mut W,
        mouse: MouseReport,
        focus_events: bool,
    ) -> io::Result<()> {
        if mouse != self.mouse {
            if self.mouse != MouseReport::Off {
                queue!(out, Print(MOUSE_OFF))?;
            }
            queue!(out, Print(mouse_on(mouse)))?;
            self.mouse = mouse;
        }
        if focus_events != self.focus_events {
            self.focus_events = focus_events;
            queue_mode(out, focus_events, FOCUS_ON, FOCUS_OFF)?;
        }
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
    use flummux_protocol::{Cursor, CursorShape, Size};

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

    /// The cells of one character: the first char of `cluster` with the others
    /// as its marks, `wide` or not.
    fn one_character(cluster: &str, wide: bool) -> Vec<Cell> {
        let mut chars = cluster.chars();
        let mut first = cell(chars.next().expect("a character has a first char"));
        first.zerowidth = chars.collect::<Vec<_>>().into();
        if !wide {
            return vec![first];
        }
        first.width = CellWidth::Wide;
        let spacer = Cell {
            width: CellWidth::WideSpacer,
            ..cell(' ')
        };
        vec![first, spacer]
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
                style: CursorStyle::default(),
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

    /// What painting `chars` in one run, all of them red, writes.
    fn render_red(chars: &str) -> String {
        let red = |ch| styled(ch, Color::Indexed(1), Attrs::EMPTY);
        render(&frame(
            false,
            vec![(0, 0, chars.chars().map(red).collect())],
        ))
    }

    /// What painting one run of unstyled cells writes, less the resets around it.
    fn row_bytes(row: u16, col: u16, cells: Vec<Cell>) -> String {
        let out = render(&frame(false, vec![(row, col, cells)]));
        let (_, rest) = out.split_once("\x1b[?7l\x1b[0m").expect("the run starts");
        let (run, _) = rest.split_once("\x1b[0m").expect("the run ends");
        run.to_owned()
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
        let out = render_red("abc");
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
            "\x1b[?2026l\x1b[?1l\x1b>\x1b[?2004l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1004l"
        );
    }

    #[test]
    fn each_level_of_mouse_reports_turns_on_its_own_modes_from_none() {
        let mut painter = Painter::new();
        let mut written = |mouse| {
            let mut out = Vec::new();
            painter
                .set_host_modes(&mut out, mouse, false)
                .expect("vec write");
            String::from_utf8(out).unwrap()
        };
        let click = "\x1b[?1000h\x1b[?1006h";
        let drag = "\x1b[?1000h\x1b[?1002h\x1b[?1006h";
        let motion = "\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?1003h";
        assert_eq!(written(MouseReport::Off), "", "nothing was on");
        assert_eq!(written(MouseReport::Click), click);
        assert_eq!(
            written(MouseReport::Click),
            "",
            "written only when it changes"
        );
        assert_eq!(written(MouseReport::Motion), format!("{MOUSE_OFF}{motion}"));
        assert_eq!(written(MouseReport::Drag), format!("{MOUSE_OFF}{drag}"));
        assert_eq!(written(MouseReport::Off), MOUSE_OFF);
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
    fn a_tab_cell_mid_run_is_painted_as_a_space() {
        let out = render(&frame(false, vec![(0, 0, text("a\t  b"))]));
        assert!(out.contains("a   b"), "{out:?}");
        assert!(!out.contains('\t'), "{out:?}");
        let escape = render(&frame(false, vec![(0, 0, text("a\x1bb"))]));
        assert!(escape.contains("a b"), "{escape:?}");
    }

    #[test]
    fn wide_spacer_is_not_printed() {
        let cells = [one_character("界", true), text("x")].concat();
        let out = render(&frame(false, vec![(0, 0, cells)]));
        assert!(out.contains("界\x1b[1;3Hx"), "{out:?}");
    }

    #[test]
    fn a_flag_is_printed_in_one_piece_and_lone_indicators_apart() {
        assert_eq!(
            row_bytes(1, 4, [one_character("🇩🇪", true), text("🇫🇷x")].concat()),
            "\x1b[2;5H🇩🇪\x1b[2;7H🇫\x1b[2;8H🇷\x1b[2;9Hx"
        );
    }

    #[test]
    fn ascii_is_printed_without_moving_the_cursor() {
        assert_eq!(row_bytes(2, 5, text("a\tb ~")), "\x1b[3;6Ha b ~");
    }

    #[test]
    fn cells_past_the_last_column_there_can_be_are_not_drawn() {
        assert_eq!(row_bytes(0, u16::MAX - 1, text("éé")), "\x1b[1;65535Hé");
    }

    #[test]
    fn moving_the_cursor_keeps_the_style() {
        let out = render_red("é│x");
        assert!(
            out.contains("\x1b[38;5;1mé\x1b[1;2H│\x1b[1;3Hx\x1b[0m"),
            "{out:?}"
        );
    }

    #[test]
    fn zerowidth_chars_follow_the_base() {
        let cells = one_character("e\u{301}", false);
        assert!(render(&frame(false, vec![(0, 0, cells)])).contains("e\u{301}"));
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
            style: CursorStyle::default(),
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

    /// What `write` puts in a new buffer, as text.
    fn written(write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> String {
        let mut out = Vec::new();
        write(&mut out).expect("vec write cannot fail");
        String::from_utf8(out).expect("painter emits utf-8")
    }

    #[test]
    fn the_first_title_saves_the_hosts_and_teardown_restores_it() {
        let mut p = Painter::new();
        let set = written(|out| {
            p.set_title(out, "a:0:vim")?;
            p.set_title(out, "b")
        });
        assert_eq!(set, "\x1b[22;0t\x1b]0;a:0:vim\x07\x1b]0;b\x07");
        assert!(written(|out| p.reset_modes(out)).ends_with("\x1b[23;0t"));
        assert!(
            written(|out| p.reset_modes(out)).ends_with("\x1b[23;0t"),
            "a reset not known to be written restores again"
        );
        p.reset_written();
        assert!(!written(|out| p.reset_modes(out)).contains("\x1b[23;0t"));
    }

    const STEADY_BAR: CursorStyle = CursorStyle::Shaped {
        shape: CursorShape::Bar,
        blinking: false,
    };

    /// A frame that draws nothing and shows the cursor at row 4, column 9.
    fn styled_frame(style: CursorStyle) -> FrameUpdate {
        FrameUpdate {
            cursor: Cursor {
                row: 4,
                col: 9,
                visible: true,
                style,
            },
            ..frame(false, vec![])
        }
    }

    #[test]
    fn a_cursor_style_is_written_once_before_the_cursor_shows() {
        let mut painter = Painter::new();
        let bar = styled_frame(STEADY_BAR);
        let out = paint_all(&mut painter, &bar);
        assert!(
            out.ends_with("\x1b[5;10H\x1b[6 q\x1b[?25h\x1b[?2026l"),
            "{out:?}"
        );
        assert!(!paint_all(&mut painter, &bar).contains(" q"));
    }

    #[test]
    fn each_change_of_cursor_style_writes_what_it_needs() {
        let mut painter = Painter::new();
        let shaped = |shape, blinking| CursorStyle::Shaped { shape, blinking };
        let default_shape = |blinking| CursorStyle::DefaultShape { blinking };
        let steps = [
            (shaped(CursorShape::Bar, true), "\x1b[5 q"),
            (shaped(CursorShape::Bar, false), "\x1b[6 q"),
            (shaped(CursorShape::Underline, false), "\x1b[4 q"),
            (CursorStyle::Default, "\x1b[0 q"),
            (default_shape(true), "\x1b[?12h"),
            (default_shape(false), "\x1b[?12l"),
            (default_shape(true), "\x1b[?12h"),
            (CursorStyle::Default, "\x1b[?12l\x1b[0 q"),
            (default_shape(false), "\x1b[?12l"),
            (CursorStyle::Default, "\x1b[0 q"),
            (default_shape(true), "\x1b[?12h"),
            (shaped(CursorShape::Block, false), "\x1b[?12l\x1b[2 q"),
            (default_shape(true), "\x1b[0 q\x1b[?12h"),
            (shaped(CursorShape::Block, true), "\x1b[?12l\x1b[1 q"),
            (default_shape(false), "\x1b[0 q\x1b[?12l"),
        ];
        for (style, expected) in steps {
            let out = paint_all(&mut painter, &styled_frame(style));
            let shown = format!("\x1b[5;10H{expected}\x1b[?25h");
            assert!(out.contains(&shown), "{style:?}: {out:?}");
        }
    }

    #[test]
    fn the_default_cursor_style_writes_nothing() {
        let mut painter = Painter::new();
        let out = paint_all(&mut painter, &styled_frame(CursorStyle::Default));
        let reset = written(|out| painter.reset_modes(out));
        for text in [out, reset] {
            assert!(
                !text.contains(" q") && !text.contains("\x1b[?12"),
                "{text:?}"
            );
        }
    }

    #[test]
    fn teardown_restores_the_cursor_until_it_is_known_written() {
        let mut painter = Painter::new();
        paint_all(&mut painter, &styled_frame(STEADY_BAR));
        paint_all(&mut painter, &styled_frame(CursorStyle::Default));
        for _ in 0..2 {
            assert!(written(|out| painter.reset_modes(out)).ends_with("\x1b[0 q"));
        }
        painter.reset_written();
        assert!(!written(|out| painter.reset_modes(out)).contains(" q"));

        paint_all(&mut painter, &styled_frame(BLINKING_DEFAULT));
        assert!(written(|out| painter.reset_modes(out)).ends_with("\x1b[?12l\x1b[0 q"));
    }

    #[test]
    fn the_host_wraps_nothing_while_the_cells_are_painted() {
        let full = frame(true, vec![(0, 0, text("ab")), (1, 0, text("cd"))]);
        let mut painter = Painter::new();
        for off in ["\x1b[?7s\x1b[?7l", "\x1b[?7l", "\x1b[?7l"] {
            let out = paint_all(&mut painter, &full);
            let (before, rest) = out.split_once(off).expect("wrapping goes off");
            let (cells, after) = rest.split_once("\x1b[?7h").expect("and on again");
            assert!(cells.contains("ab") && cells.contains("cd"), "{out:?}");
            for around in [before, after] {
                assert!(!around.contains("\x1b[?7"), "{out:?}");
            }
        }
        let still = paint_all(&mut painter, &frame(false, vec![]));
        assert!(!still.contains("\x1b[?7"), "no cells: {still:?}");
    }

    #[test]
    fn plain_marks_that_end_a_row_are_printed_while_the_host_wraps() {
        // The marks, whether the character is wide, and whether the host
        // wraps while they are printed at the end of a row.
        let cases = [
            ("e\u{301}", false, true),
            ("\u{e01}\u{e34}", false, true),
            ("\u{304b}\u{3099}", true, true),
            ("\u{1112}\u{1161}\u{11ab}", true, true),
            ("\u{647}\u{200d}", false, true),
            ("\u{647}\u{200d}\u{647}", false, false),
            ("👨\u{200d}👩", true, false),
            ("👍🏽", true, false),
            ("🇩🇪", true, false),
            ("\u{26a0}\u{fe0f}", true, false),
            ("c\u{ad}", false, false),
            ("e\u{301}\u{ad}", false, false),
            ("\u{d15}\u{d4e}", false, false),
            ("\u{995}\u{9be}", false, false),
            ("e", false, false),
            ("中", true, false),
        ];
        for (cluster, wide, wraps) in cases {
            let cells = one_character(cluster, wide);
            let last = if wide { 78 } else { 79 };
            let expected = if wraps {
                format!("\x1b[1;{}H\x1b[?7h{cluster}\x1b[?7l", last + 1)
            } else {
                format!("\x1b[1;{}H{cluster}", last + 1)
            };
            assert_eq!(row_bytes(0, last, cells.clone()), expected);
            let before = row_bytes(0, last - 1, cells);
            assert_eq!(before, format!("\x1b[1;{last}H{cluster}"));
        }
    }

    /// What a host does with a mode it is asked to save and restore.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Saved {
        /// Keeps it for every restore, as xterm.
        Kept,
        /// Gives it back once, and "off" from then on, as VTE.
        Spent,
        /// Ignores both sequences, as Alacritty and tmux.
        Ignored,
    }

    /// Whether `host`, which wrapped if `on` before, wraps after `output`.
    fn wraps_after(host: Saved, mut on: bool, output: &str) -> bool {
        let mut slot = false;
        for rest in output.split("\x1b[?7").skip(1) {
            match rest.chars().next() {
                Some('h') => on = true,
                Some('l') => on = false,
                Some('s' | 'r') if host == Saved::Ignored => {}
                Some('s') => slot = on,
                Some('r') => {
                    on = slot;
                    slot = slot && host == Saved::Kept;
                }
                // Cut short, and dropped by the escape that follows.
                None | Some('\x1b') => {}
                other => panic!("mode 7 with {other:?} in {output:?}"),
            }
        }
        on
    }

    #[test]
    fn the_host_wraps_on_exit_as_it_did_before() {
        let cells = frame(true, vec![(0, 0, text("ab"))]);
        for host in [Saved::Kept, Saved::Spent, Saved::Ignored] {
            for on in [true, false] {
                let mut painter = Painter::new();
                let mut out = String::new();
                for _ in 0..3 {
                    out += &paint_all(&mut painter, &cells);
                    painter.paint_written();
                }
                assert!(wraps_after(host, on, &out), "{host:?}: between paints");
                out += &written(|out| painter.reset_modes(out));
                let expected = on || host == Saved::Ignored;
                assert_eq!(wraps_after(host, on, &out), expected, "{host:?}, {on}");
            }
        }
    }

    /// A painter that has drawn its first cells, and what that wrote.
    fn after_first_cells() -> (Painter, String) {
        let mut painter = Painter::new();
        let out = paint_all(&mut painter, &frame(true, vec![(0, 0, text("ab"))]));
        (painter, out)
    }

    /// Checks that a host that wrapped before still does after `whole`, then
    /// `failed` cut short anywhere, then `retry`.
    fn assert_wraps_wherever_cut(whole: &str, failed: &str, retry: &str) {
        for host in [Saved::Kept, Saved::Spent, Saved::Ignored] {
            for cut in 0..=failed.len() {
                let out = [whole, &failed[..cut], retry].concat();
                assert!(wraps_after(host, true, &out), "{host:?}: {out:?}");
            }
        }
    }

    #[test]
    fn a_teardown_cut_anywhere_and_tried_again_leaves_the_host_wrapping() {
        let (mut painter, cells) = after_first_cells();
        painter.paint_written();
        let failed = written(|out| painter.reset_modes(out));
        let retry = written(|out| painter.reset_modes(out));
        assert_wraps_wherever_cut(&cells, &failed, &retry);
    }

    #[test]
    fn a_first_paint_cut_anywhere_leaves_the_host_wrapping() {
        let (mut painter, cells) = after_first_cells();
        let reset = written(|out| painter.reset_modes(out));
        assert_wraps_wherever_cut("", &cells, &reset);
    }

    #[test]
    fn a_title_never_writes_a_control_character() {
        let out = written(|out| Painter::new().set_title(out, "a\x07b\x1b]c\u{9b}d"));
        assert_eq!(out, "\x1b[22;0t\x1b]0;ab]cd\x07");
    }

    #[test]
    fn no_title_means_no_restore() {
        let out = written(|out| Painter::new().reset_modes(out));
        assert!(!out.contains("\x1b[23;0t"));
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
