//! What a command prints on the command line's stdout.

use super::listing::{Listed, print};
use crate::command::{BufferRow, CommandError, Outcome};
use crate::format::{Format, UserValues, push_escaped};
use crate::model::SessionId;

/// How to make a listing of paste buffers shorter.
const FEWER_BUFFERS: &str = "delete buffers with delete-buffer";

/// The text `outcome` sends to the stdout of the command line that ran it.
/// A listing writes each row with `format`, or with its default line when
/// `format` is `None`, and with the user options `user` gives for the row's
/// session. A capture writes each line followed by a newline.
///
/// There is no wildcard arm: a new [`Outcome`] does not compile until it says
/// what it prints.
///
/// # Errors
///
/// [`CommandError::ListingTooLarge`] if a listing's text would pass `limit`
/// bytes, [`CommandError::ListingTooCostly`] if its rows would take too
/// many steps to expand together, and [`CommandError::Format`] if a row's
/// expansion fails.
pub(super) fn output<'u>(
    outcome: &Outcome,
    format: Option<&Format>,
    user: &dyn Fn(SessionId) -> UserValues<'u>,
    limit: usize,
) -> Result<String, CommandError> {
    match outcome {
        Outcome::SessionCreated { .. }
        | Outcome::Attached { .. }
        | Outcome::Detached
        | Outcome::Resized
        | Outcome::InputSent { .. }
        | Outcome::PaneCreated { .. }
        | Outcome::WindowCreated { .. }
        | Outcome::WindowSelected { .. }
        | Outcome::PaneSelected { .. }
        | Outcome::PaneResized
        | Outcome::ZoomToggled { .. }
        | Outcome::PaneKilled
        | Outcome::PaneBroken { .. }
        | Outcome::PaneJoined
        | Outcome::PaneRespawned { .. }
        | Outcome::PaneHighlighted
        | Outcome::PaneScrolled
        | Outcome::MessageShown
        | Outcome::TreeShown
        | Outcome::ReloadQueued
        | Outcome::SessionKilled
        | Outcome::WindowKilled
        | Outcome::SessionRenamed
        | Outcome::WindowRenamed
        | Outcome::OptionSet
        | Outcome::ServerKilled
        | Outcome::KeyTableSwitched
        | Outcome::SessionFound { .. }
        | Outcome::PanesArranged
        | Outcome::WaitStarted { .. }
        | Outcome::QuestionAllowed(_)
        | Outcome::WaitEnded { .. }
        | Outcome::BufferSet { .. }
        | Outcome::BufferRenamed
        | Outcome::BufferDeleted
        | Outcome::Pasted { .. }
        | Outcome::CopyModeEntered
        | Outcome::CopyModeActed { .. } => Ok(String::new()),

        Outcome::SessionsListed { rows } => print(rows, Listed::Sessions, format, user, limit),
        Outcome::WindowsListed { scope, rows } => {
            print(rows, Listed::Windows(*scope), format, user, limit)
        }
        Outcome::PanesListed { scope, rows } => {
            print(rows, Listed::Panes(*scope), format, user, limit)
        }

        Outcome::BuffersListed { rows } => buffer_listing(rows, limit),
        Outcome::PaneCaptured { lines } => Ok(lines.iter().flat_map(|line| [line, "\n"]).collect()),
    }
}

/// The line `list-buffers` prints for `row`, tmux's default:
/// `NAME: SIZE bytes: "SAMPLE"`, the sample written as a listing writes a
/// variable, each control character and backslash as backslash-octal.
fn buffer_line(row: &BufferRow) -> String {
    let mut line = format!("{}: {} bytes: \"", row.name, row.bytes);
    push_escaped(&mut line, &row.sample);
    line.push('"');
    line
}

/// [`buffer_line`] of each of `rows`, each followed by a newline.
///
/// # Errors
///
/// [`CommandError::ListingTooLarge`] if the text would pass `limit` bytes.
fn buffer_listing(rows: &[BufferRow], limit: usize) -> Result<String, CommandError> {
    let mut text = String::new();
    for row in rows {
        text.push_str(&buffer_line(row));
        text.push('\n');
        if text.len() > limit {
            return Err(CommandError::ListingTooLarge {
                limit,
                narrow: FEWER_BUFFERS,
            });
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{BufferRow, MAX_OUTPUT_BYTES};
    use crate::format::UserOptions;
    use crate::model::{PaneId, SessionId, WindowId};

    /// What `outcome` prints with its default line, no user options and a
    /// bound of `limit` bytes.
    fn print_default(outcome: &Outcome, limit: usize) -> Result<String, CommandError> {
        let config = UserOptions::default();
        output(outcome, None, &|_| UserValues::new(&config, None), limit)
    }

    #[test]
    fn outcomes_that_are_not_listings_print_nothing() {
        let (session, window, pane) = (SessionId(0), WindowId(0), PaneId(0));
        let outcomes = [
            Outcome::SessionCreated {
                session,
                name: "0".into(),
                pane,
            },
            Outcome::Attached {
                session,
                name: "0".into(),
            },
            Outcome::Detached,
            Outcome::Resized,
            Outcome::InputSent { output_at: Some(0) },
            Outcome::PaneCreated { pane },
            Outcome::WindowCreated { window, pane },
            Outcome::WindowSelected { window },
            Outcome::PaneSelected { pane },
            Outcome::PaneResized,
            Outcome::ZoomToggled { zoomed: true },
            Outcome::PaneKilled,
            Outcome::PaneBroken { window },
            Outcome::PaneJoined,
            Outcome::PaneRespawned { pane },
            Outcome::PaneScrolled,
            Outcome::MessageShown,
            Outcome::TreeShown,
            Outcome::ReloadQueued,
            Outcome::SessionKilled,
            Outcome::WindowKilled,
            Outcome::SessionRenamed,
            Outcome::WindowRenamed,
            Outcome::OptionSet,
            Outcome::ServerKilled,
            Outcome::KeyTableSwitched,
            Outcome::SessionFound { session },
            Outcome::BufferSet {
                name: Some("buffer0".into()),
                clipboard: true,
            },
            Outcome::BufferRenamed,
            Outcome::BufferDeleted,
            Outcome::PanesArranged,
            Outcome::CopyModeEntered,
            Outcome::CopyModeActed {
                buffer: Some("buffer0".into()),
                clipboard: false,
                left: true,
            },
        ];
        for outcome in outcomes {
            let printed = print_default(&outcome, MAX_OUTPUT_BYTES);
            assert_eq!(printed.ok().as_deref(), Some(""), "{outcome:?}");
        }
    }

    fn row(name: &str, bytes: usize, sample: &str) -> BufferRow {
        BufferRow {
            name: name.into(),
            bytes,
            automatic: true,
            writer: None,
            sample: sample.into(),
        }
    }

    #[test]
    fn buffer_line_escapes_the_sample() {
        let line = buffer_line(&row("buffer0", 7, "a\tb\\c\n"));
        assert_eq!(line, r#"buffer0: 7 bytes: "a\011b\134c\012""#);
        let next_line = buffer_line(&row("n", 4, "é\u{85}"));
        assert_eq!(next_line, r#"n: 4 bytes: "é\302\205""#);
    }

    #[test]
    fn a_buffer_listing_prints_a_line_per_buffer_within_its_bound() {
        let listed = Outcome::BuffersListed {
            rows: vec![row("n", 1, "x"), row("buffer0", 2, "yz")],
        };
        let printed = print_default(&listed, MAX_OUTPUT_BYTES);
        let text = "n: 1 bytes: \"x\"\nbuffer0: 2 bytes: \"yz\"\n";
        assert_eq!(printed.ok().as_deref(), Some(text));
        let none = Outcome::BuffersListed { rows: Vec::new() };
        assert_eq!(
            print_default(&none, MAX_OUTPUT_BYTES).ok().as_deref(),
            Some("")
        );
        let too_large = print_default(&listed, 20).unwrap_err().to_string();
        assert_eq!(
            too_large,
            "listing too large: more than 20 bytes of text; delete buffers with delete-buffer"
        );
    }

    #[test]
    fn a_capture_prints_each_line_and_its_newline() {
        let captured = Outcome::PaneCaptured {
            lines: vec!["a".into(), String::new(), "\x1b[0;1mb\x1b[0m".into()],
        };
        let printed = print_default(&captured, MAX_OUTPUT_BYTES).unwrap();
        assert_eq!(printed, "a\n\n\x1b[0;1mb\x1b[0m\n");
        let empty = Outcome::PaneCaptured { lines: vec![] };
        assert_eq!(print_default(&empty, MAX_OUTPUT_BYTES).unwrap(), "");
    }
}
