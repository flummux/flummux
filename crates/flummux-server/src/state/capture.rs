//! `capture-pane`: the text of a range of a pane's lines, bounded in the
//! work it takes and the text it makes.

use std::ops::RangeInclusive;

use super::State;
use crate::command::{CaptureRange, Command, CommandError, LineBound, Outcome};
use crate::model::PaneId;
use crate::screen::OverLimit;

/// The most cells, lines times columns, one capture may read: 2^21. It
/// admits the whole default history of the widest pane, and bounds how long
/// a capture holds the state task.
pub(crate) const CAPTURE_CELLS: usize = 2_097_152;

/// How to read less, in the command line's flags.
const FEWER_LINES: &str = "choose fewer lines with -S and -E";

impl State {
    /// Runs a command that reads `pane`, `capture-pane` or a wait on its
    /// output, which [`Self::execute`] sends here. Any other command reads
    /// no pane and fails as [`CommandError::PaneNotFound`].
    pub(super) fn read_pane(
        &mut self,
        pane: PaneId,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        match cmd {
            Command::CapturePane { range, escapes, .. } => self.capture_pane(pane, range, escapes),
            Command::WaitPane { until, .. } => self.wait_pane(pane, until),
            _ => Err(CommandError::PaneNotFound(pane)),
        }
    }

    /// The text of `range` of `pane`'s lines, with escapes if `escapes`.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] if the pane does not exist,
    /// [`CommandError::CaptureTooLarge`] if the range holds more cells than a
    /// capture may read, checked before any text is made, and
    /// [`CommandError::CaptureTextTooLarge`] if its text would be longer
    /// than a read may print.
    pub(super) fn capture_pane(
        &self,
        pane: PaneId,
        range: CaptureRange,
        escapes: bool,
    ) -> Result<Outcome, CommandError> {
        let screen = &self
            .pane(pane)
            .ok_or(CommandError::PaneNotFound(pane))?
            .screen;
        let size = screen.size();
        let lines = capture_lines(range, screen.scroll_position().1, size.rows);
        let count = lines.end() - lines.start() + 1;
        if count.saturating_mul(usize::from(size.cols)) > self.limits.capture_cells {
            return Err(CommandError::CaptureTooLarge {
                lines: count,
                cols: size.cols,
                limit: self.limits.capture_cells,
                narrow: FEWER_LINES,
            });
        }
        let lines = *lines.start()..*lines.end() + 1;
        let lines = screen
            .capture(lines, escapes, self.limits.output_bytes)
            .map_err(|OverLimit| CommandError::CaptureTextTooLarge {
                limit: self.limits.output_bytes,
                narrow: FEWER_LINES,
            })?;
        Ok(Outcome::PaneCaptured { lines })
    }
}

/// The lines `range` names, numbered from the oldest line of history, given
/// `history` lines of history above `rows` rows. As in tmux's
/// `capture-pane`, `At(n)` is line `history + n` kept within the history and
/// the screen, and the ends swap if the end is above the start.
fn capture_lines(range: CaptureRange, history: usize, rows: u16) -> RangeInclusive<usize> {
    let last = (history + usize::from(rows)).saturating_sub(1);
    let line = |bound, edge| match bound {
        LineBound::At(n) => {
            let offset = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX);
            let line = if n < 0 {
                history.saturating_sub(offset)
            } else {
                history.saturating_add(offset)
            };
            line.min(last)
        }
        LineBound::Edge => edge,
    };
    let (start, end) = (line(range.start, 0), line(range.end, last));
    start.min(end)..=start.max(end)
}

#[cfg(test)]
mod tests {
    use flummux_config::InputMode;

    use super::super::harness::{
        Command, Harness, INPUT_BACKLOG, P0, P1, PaneId, Policy, agent, denied_kind, human,
    };
    use super::*;
    use crate::command::{Actor, Axis, CommandError, CommandKind, MAX_OUTPUT_BYTES, Outcome};
    use crate::model::PaneExit;
    use crate::state::Limits;

    fn capture(pane: PaneId, range: CaptureRange, escapes: bool) -> Command {
        Command::CapturePane {
            pane,
            range,
            escapes,
        }
    }

    /// The lines `actor` captures of `pane`.
    fn captured(
        h: &mut Harness,
        actor: Actor,
        pane: PaneId,
        range: CaptureRange,
        escapes: bool,
    ) -> Result<Vec<String>, CommandError> {
        match h.run(actor, capture(pane, range, escapes))? {
            Outcome::PaneCaptured { lines } => Ok(lines),
            other => panic!("not a capture: {other:?}"),
        }
    }

    /// What a person captures of `%0` with `range`, without escapes.
    fn p0(h: &mut Harness, range: CaptureRange) -> Result<Vec<String>, CommandError> {
        captured(h, human(1), P0, range, false)
    }

    fn from(start: LineBound) -> CaptureRange {
        CaptureRange {
            start,
            end: LineBound::Edge,
        }
    }

    /// `%0`'s rows, and how many lines of history it has.
    fn rows_and_history(h: &Harness) -> (usize, usize) {
        let screen = &h.pane(0).screen;
        (usize::from(screen.size().rows), screen.scroll_position().1)
    }

    #[test]
    fn line_numbers_follow_tmux() {
        let (h, r) = (5, 3);
        let at = LineBound::At;
        let cases = [
            (CaptureRange::default(), 5..=7),
            (from(at(-2)), 3..=7),
            (from(LineBound::Edge), 0..=7),
            (from(at(-100)), 0..=7),
            (
                CaptureRange {
                    start: at(0),
                    end: at(-1),
                },
                4..=5,
            ),
            (from(at(10)), 7..=7),
            (
                CaptureRange {
                    start: at(1),
                    end: at(1),
                },
                6..=6,
            ),
        ];
        for (range, expected) in cases {
            assert_eq!(capture_lines(range, h, r), expected, "{range:?}");
        }
        assert_eq!(capture_lines(from(LineBound::Edge), 0, 3), 0..=2);
    }

    #[test]
    fn capture_reads_the_screen_and_its_history() {
        let mut h = Harness::with_session();
        let text: Vec<String> = (0..30).map(|n| format!("l{n}")).collect();
        h.state
            .pane_output(P0, (text.join("\r\n") + "\r\n").as_bytes());
        let (rows, history) = rows_and_history(&h);
        assert_eq!(history, 31 - rows, "30 lines and the cursor's");

        let screen = p0(&mut h, CaptureRange::default()).unwrap();
        assert_eq!(screen.len(), rows);
        assert_eq!(screen[0], format!("l{history}"));
        assert_eq!(screen[rows - 2], "l29");

        let everything = p0(&mut h, from(LineBound::Edge)).unwrap();
        assert_eq!(everything.len(), 31);
        assert_eq!(everything[0], "l0");

        let newest_of_history = CaptureRange {
            start: LineBound::At(-1),
            end: LineBound::At(-1),
        };
        let line = p0(&mut h, newest_of_history).unwrap();
        assert_eq!(line, [format!("l{}", history - 1)]);
    }

    #[test]
    fn a_clear_leaves_the_output_before_it_to_capture() {
        for clear in ["\x1bc", "\x1b[H\x1b[J"] {
            let mut h = Harness::with_session();
            let output = format!("one\r\ntwo\r\nthree{clear}prompt");
            h.state.pane_output(P0, output.as_bytes());
            let screen = p0(&mut h, CaptureRange::default()).unwrap();
            assert_eq!(screen[0], "prompt", "{clear:?}");
            let everything = p0(&mut h, from(LineBound::Edge)).unwrap();
            let kept = ["one", "two", "three", "prompt"];
            assert_eq!(everything[..4], kept, "{clear:?}");
        }
    }

    #[test]
    fn escapes_keep_colours() {
        let mut h = Harness::with_session();
        h.state.pane_output(P0, b"\x1b[31mred\x1b[0m");
        let lines = captured(&mut h, human(1), P0, CaptureRange::default(), true).unwrap();
        assert_eq!(lines[0], "\x1b[0;38;5;1mred\x1b[0m");
        let plain = p0(&mut h, CaptureRange::default()).unwrap();
        assert_eq!(plain[0], "red");
    }

    #[test]
    fn a_pane_on_the_alternate_screen_is_captured_without_history() {
        let mut h = Harness::with_session();
        h.print_lines(0, 40);
        h.state.pane_output(P0, b"\x1b[?1049h\x1b[Halt");
        let (rows, _) = rows_and_history(&h);
        let lines = p0(&mut h, from(LineBound::Edge)).unwrap();
        assert_eq!(lines.len(), rows);
        assert_eq!(lines[0], "alt");
    }

    #[test]
    fn the_cell_bound_is_checked_before_anything_is_read() {
        let mut h = Harness::with_session();
        h.print_lines(0, 40);
        let (rows, _) = rows_and_history(&h);
        let cols = h.pane(0).screen.size().cols;
        let limit = usize::from(cols) * (rows + 1);
        let bounded = |h: Harness, output_bytes| {
            h.with_limits(Limits {
                capture_cells: limit,
                output_bytes,
                ..Limits::default()
            })
        };
        let mut h = bounded(h, MAX_OUTPUT_BYTES);
        let fits = p0(&mut h, from(LineBound::At(-1))).unwrap();
        assert_eq!(fits.len(), rows + 1);
        let expected = format!(
            "capture too large: {} lines of {cols} columns, more than {limit} cells; choose fewer lines with -S and -E",
            rows + 2
        );
        let error = p0(&mut h, from(LineBound::At(-2))).unwrap_err();
        assert_eq!(error.to_string(), expected);

        let mut h = bounded(h, 0);
        let error = p0(&mut h, from(LineBound::At(-2))).unwrap_err();
        assert_eq!(error.to_string(), expected, "no text is made first");
    }

    #[test]
    fn the_byte_bound_is_checked_as_lines_are_made() {
        let mut h = Harness::with_session();
        h.state.pane_output(P0, b"one\r\ntwo\r\nthree");
        let lines = p0(&mut h, CaptureRange::default()).unwrap();
        let n: usize = lines.iter().map(|line| line.len() + 1).sum();
        let with_bytes = |h: Harness, output_bytes| {
            h.with_limits(Limits {
                output_bytes,
                ..Limits::default()
            })
        };
        let mut h = with_bytes(h, n);
        assert_eq!(p0(&mut h, CaptureRange::default()).unwrap(), lines);
        let mut h = with_bytes(h, n - 1);
        let error = p0(&mut h, CaptureRange::default()).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "capture too large: more than {} bytes of text; choose fewer lines with -S and -E",
                n - 1
            )
        );
    }

    #[test]
    fn a_pane_that_exits_before_its_capture_is_not_found() {
        let mut h = Harness::with_session();
        h.split(0, Axis::LeftRight, false);
        let cmd = capture(P1, CaptureRange::default(), false);
        h.state.process_exited(P1, PaneExit::Status(0));
        let error = h.run(human(1), cmd).unwrap_err();
        assert_eq!(error.to_string(), "can't find pane: %1");
    }

    #[test]
    fn agents_read_only_the_panes_they_created() {
        let mut h = Harness::with_session();
        let own = h.agent_split(1, 0);
        let read = |h: &mut Harness, n, pane| {
            h.run(agent(n), capture(pane, CaptureRange::default(), false))
        };
        assert!(read(&mut h, 1, own).is_ok());

        let persons = read(&mut h, 1, P0);
        assert_eq!(denied_kind(&persons), Some(CommandKind::CapturePane));
        let Err(CommandError::Denied(denied)) = persons else {
            panic!("not denied: {persons:?}");
        };
        assert_eq!(
            denied.reason,
            "agents may not read a pane they did not create unless allowed in [agents] allow"
        );
        let others = read(&mut h, 2, own);
        assert_eq!(denied_kind(&others), Some(CommandKind::CapturePane));
        let missing = read(&mut h, 1, PaneId(99));
        assert_eq!(denied_kind(&missing), Some(CommandKind::CapturePane));

        let policy = Policy::with_dangerous([CommandKind::CapturePane], InputMode::OwnPanes);
        let mut allowed = Harness::new(policy, INPUT_BACKLOG);
        allowed.create(None);
        assert!(read(&mut allowed, 1, P0).is_ok());
    }
}
