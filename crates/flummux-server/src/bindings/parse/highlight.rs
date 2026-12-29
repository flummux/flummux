//! The command line that highlights a pane: `highlight-pane`.

use flummux_protocol::HIGHLIGHT_MS_RANGE;

use super::{Build, CommandLineError, Spec, plain, target};
use crate::bindings::help;
use crate::bindings::scan::Scanned;
use crate::bindings::{Binding, HighlightBinding};

/// The commands that highlight panes.
pub(super) const SPECS: [Spec; 1] = [Spec {
    valued: &["-d", "-t"],
    ..plain(
        "highlight-pane",
        &help::panes::HIGHLIGHT_PANE,
        Build::Fallible(build_highlight),
    )
}];

/// `highlight-pane [-d DURATION] [-t PANE]`, `DURATION` in whole
/// milliseconds within [`HIGHLIGHT_MS_RANGE`].
fn build_highlight(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let duration_ms = scanned
        .value("-d")
        .map(|text| spec.number_in("-d", text, "a number of milliseconds", &HIGHLIGHT_MS_RANGE))
        .transpose()?;
    Ok(Binding::HighlightPane(HighlightBinding {
        target: target(scanned)?,
        duration_ms,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::super::target::PaneRef;
    use super::super::{CommandLineError, parse_args, parse_command, words};
    use crate::bindings::help::panes::HIGHLIGHT_PANE;
    use crate::bindings::{Binding, HighlightBinding};
    use crate::model::PaneId;
    use flummux_protocol::{DEFAULT_HIGHLIGHT_MS, HIGHLIGHT_MS_RANGE};

    fn highlight(target: Option<PaneRef>, duration_ms: Option<u32>) -> Binding {
        Binding::HighlightPane(HighlightBinding {
            target,
            duration_ms,
        })
    }

    #[test]
    fn highlight_pane_parses_its_target_and_duration() {
        let pane = Some(PaneRef::Id(PaneId(3)));
        let table = [
            ("highlight-pane", highlight(None, None)),
            ("highlight-pane -t %3 -d 500", highlight(pane, Some(500))),
            ("highlight-pane -d 100", highlight(None, Some(100))),
            ("highlight-pane -d 10000", highlight(None, Some(10_000))),
        ];
        for (line, expected) in table {
            assert_eq!(parse_command(line), Ok(expected), "{line}");
        }
    }

    #[test]
    fn highlight_pane_refuses_bad_durations() {
        for bad in ["99", "10001", "4294967296", "3s", "-1", ""] {
            let error = parse_args(&words(&["highlight-pane", "-d", bad])).expect_err(bad);
            assert_eq!(
                error.to_string(),
                format!(
                    "invalid argument {bad:?} for highlight-pane -d: expected a number of \
                     milliseconds from 100 to 10000"
                )
            );
        }
        assert!(matches!(
            parse_command("highlight-pane -d 5 -d 6"),
            Err(CommandLineError::RepeatedFlag { .. })
        ));
        assert!(matches!(
            parse_command("highlight-pane -x"),
            Err(CommandLineError::UnknownFlag { .. })
        ));
        assert!(matches!(
            parse_command("highlight-pane x"),
            Err(CommandLineError::BadArgument { .. })
        ));
    }

    #[test]
    fn the_help_quotes_the_range_and_the_default() {
        let (low, high) = (HIGHLIGHT_MS_RANGE.start(), HIGHLIGHT_MS_RANGE.end());
        let (flag, says) = HIGHLIGHT_PANE.arguments[0];
        assert_eq!(flag, "-d DURATION");
        let quoted = format!("{low} to {high} (default: {DEFAULT_HIGHLIGHT_MS})");
        assert!(says.ends_with(&quoted), "{says}");
    }

    #[test]
    fn highlight_pane_has_no_alias() {
        assert!(matches!(
            parse_command("highlightp"),
            Err(CommandLineError::UnknownCommand(_))
        ));
    }
}
