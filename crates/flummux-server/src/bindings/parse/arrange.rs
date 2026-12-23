//! The command lines that arrange the panes of a window: `select-layout`,
//! `next-layout`, `previous-layout`, `swap-pane` and `rotate-window`.

use super::{Build, CommandLineError, Spec, aliased, optional_target, plain};
use crate::bindings::help;
use crate::bindings::scan::Scanned;
use crate::bindings::{Arrange, Binding, PaneRef, SwapSource, WindowRef};
use crate::command::{LayoutChoice, Preset};

/// The commands that arrange panes.
pub(super) const SPECS: [Spec; 5] = [
    aliased(
        "selectl",
        Spec {
            switches: &["-n", "-p"],
            valued: &["-t"],
            positionals: 1,
            ..plain(
                "select-layout",
                &help::windows::SELECT_LAYOUT,
                Build::Fallible(build_select_layout),
            )
        },
    ),
    aliased(
        "nextl",
        Spec {
            valued: &["-t"],
            ..plain(
                "next-layout",
                &help::windows::NEXT_LAYOUT,
                Build::Fallible(|_, scanned| stepped(scanned, LayoutChoice::Next)),
            )
        },
    ),
    aliased(
        "prevl",
        Spec {
            valued: &["-t"],
            ..plain(
                "previous-layout",
                &help::windows::PREVIOUS_LAYOUT,
                Build::Fallible(|_, scanned| stepped(scanned, LayoutChoice::Previous)),
            )
        },
    ),
    aliased(
        "swapp",
        Spec {
            switches: &["-d", "-U", "-D"],
            valued: &["-s", "-t"],
            ..plain(
                "swap-pane",
                &help::panes::SWAP_PANE,
                Build::Fallible(build_swap),
            )
        },
    ),
    aliased(
        "rotatew",
        Spec {
            switches: &["-U", "-D"],
            valued: &["-t"],
            ..plain(
                "rotate-window",
                &help::windows::ROTATE_WINDOW,
                Build::Fallible(build_rotate),
            )
        },
    ),
];

/// `select-layout [-n|-p] [-t PANE] [LAYOUT]`.
fn build_select_layout(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let choice = match (
        scanned.one_of(spec.name, &["-n", "-p"])?,
        scanned.positional.first(),
    ) {
        (Some(with), Some(_)) => {
            return Err(CommandLineError::ConflictingFlags {
                command: spec.name,
                flag: "LAYOUT",
                with,
            });
        }
        (Some("-n"), None) => LayoutChoice::Next,
        (Some(_), None) => LayoutChoice::Previous,
        (None, Some(name)) => {
            LayoutChoice::Preset(Preset::from_name(name).ok_or_else(|| spec.bad(name))?)
        }
        (None, None) => LayoutChoice::Reapply,
    };
    Ok(Binding::Arrange(Arrange::Layout {
        target: optional_target(scanned)?,
        choice,
    }))
}

/// `next-layout` and `previous-layout`, `[-t WINDOW]`.
fn stepped(scanned: &Scanned, choice: LayoutChoice) -> Result<Binding, CommandLineError> {
    let window: Option<WindowRef> = optional_target(scanned)?;
    Ok(Binding::Arrange(Arrange::Layout {
        target: window.map(PaneRef::Window),
        choice,
    }))
}

/// `swap-pane [-d] [-D|-U] [-s PANE] [-t PANE]`.
fn build_swap(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let source = match scanned.one_of(spec.name, &["-s", "-U", "-D"])? {
        Some("-s") => {
            let text = scanned.value("-s").ok_or_else(|| spec.needs("-s"))?;
            SwapSource::Pane(text.parse()?)
        }
        Some("-U") => SwapSource::Previous,
        Some(_) => SwapSource::Next,
        None => SwapSource::Current,
    };
    Ok(Binding::Arrange(Arrange::Swap {
        target: optional_target(scanned)?,
        source,
        focus: !scanned.has("-d"),
    }))
}

/// `rotate-window [-D|-U] [-t WINDOW]`.
fn build_rotate(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let down = scanned.one_of(spec.name, &["-U", "-D"])? == Some("-D");
    Ok(Binding::Arrange(Arrange::Rotate {
        target: optional_target(scanned)?,
        down,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::super::target::{PaneRef, WindowRef};
    use super::super::{CommandLineError, parse_command};
    use crate::bindings::{Arrange, Binding, SwapSource};
    use crate::command::{LayoutChoice, Preset};
    use crate::model::{PaneId, WindowId};

    fn pane(id: u32) -> PaneRef {
        PaneRef::Id(PaneId(id))
    }

    fn window(id: u32) -> WindowRef {
        WindowRef::Id(WindowId(id))
    }

    fn layout(target: Option<PaneRef>, choice: LayoutChoice) -> Binding {
        Binding::Arrange(Arrange::Layout { target, choice })
    }

    fn swap(target: Option<PaneRef>, source: SwapSource, focus: bool) -> Binding {
        Binding::Arrange(Arrange::Swap {
            target,
            source,
            focus,
        })
    }

    fn rotate(target: Option<WindowRef>, down: bool) -> Binding {
        Binding::Arrange(Arrange::Rotate { target, down })
    }

    #[test]
    fn arrange_command_lines_parse() {
        let tiled = LayoutChoice::Preset(Preset::Tiled);
        let table = [
            ("select-layout tiled", layout(None, tiled)),
            ("selectl -n", layout(None, LayoutChoice::Next)),
            (
                "select-layout -p -t %2",
                layout(Some(pane(2)), LayoutChoice::Previous),
            ),
            ("select-layout", layout(None, LayoutChoice::Reapply)),
            (
                "select-layout main-vertical-mirrored",
                layout(None, LayoutChoice::Preset(Preset::MainVerticalMirrored)),
            ),
            (
                "nextl -t @1",
                layout(
                    Some(PaneRef::Window(WindowRef::Id(WindowId(1)))),
                    LayoutChoice::Next,
                ),
            ),
            ("next-layout", layout(None, LayoutChoice::Next)),
            ("prevl", layout(None, LayoutChoice::Previous)),
            ("previous-layout", layout(None, LayoutChoice::Previous)),
            (
                "swap-pane -s %1 -t %2",
                swap(Some(pane(2)), SwapSource::Pane(pane(1)), true),
            ),
            ("swapp -dU", swap(None, SwapSource::Previous, false)),
            ("swap-pane -D", swap(None, SwapSource::Next, true)),
            ("swap-pane", swap(None, SwapSource::Current, true)),
            ("rotate-window", rotate(None, false)),
            ("rotate-window -U", rotate(None, false)),
            ("rotatew -D -t @1", rotate(Some(window(1)), true)),
        ];
        for (line, expected) in table {
            assert_eq!(parse_command(line), Ok(expected), "{line}");
        }
    }

    #[test]
    fn arrange_command_lines_are_refused() {
        let table = [
            (
                "select-layout bogus",
                "invalid argument \"bogus\" for select-layout",
            ),
            (
                "select-layout even-h",
                "invalid argument \"even-h\" for select-layout",
            ),
            (
                "select-layout -n -p",
                "-p cannot be combined with -n for select-layout",
            ),
            (
                "select-layout -n tiled",
                "LAYOUT cannot be combined with -n for select-layout",
            ),
            (
                "select-layout -p tiled",
                "LAYOUT cannot be combined with -p for select-layout",
            ),
            ("select-layout -E", "unknown flag -E for select-layout"),
            ("select-layout -o", "unknown flag -o for select-layout"),
            ("select-layout -Z", "unknown flag -Z for select-layout"),
            (
                "select-layout tiled tiled",
                "invalid argument \"tiled\" for select-layout",
            ),
            (
                "next-layout tiled",
                "invalid argument \"tiled\" for next-layout",
            ),
            (
                "swap-pane -U -D",
                "-D cannot be combined with -U for swap-pane",
            ),
            (
                "swap-pane -s %1 -D",
                "-D cannot be combined with -s for swap-pane",
            ),
            ("swap-pane -Z", "unknown flag -Z for swap-pane"),
            (
                "rotate-window -U -D",
                "-D cannot be combined with -U for rotate-window",
            ),
            ("rotate-window -Z", "unknown flag -Z for rotate-window"),
        ];
        for (line, message) in table {
            let error: CommandLineError = parse_command(line).expect_err(line);
            assert_eq!(error.to_string(), message, "{line}");
        }
    }
}
