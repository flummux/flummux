//! The command lines that start a program in a pane: `new-window`,
//! `respawn-pane` and `split-window`.

use std::path::Path;

use super::{Build, CommandLineError, Spec, aliased, axis_of, format_at, plain, target};
use crate::bindings::help;
use crate::bindings::scan::Scanned;
use crate::bindings::{Binding, LaunchBinding};
use crate::format::{Format, Scope};

/// The commands that start a program in a pane.
pub(super) const SPECS: [Spec; 3] = [
    aliased(
        "neww",
        Spec {
            switches: &["-d"],
            valued: &["-c", "-t"],
            positionals: usize::MAX,
            ..plain(
                "new-window",
                &help::windows::NEW_WINDOW,
                Build::Fallible(build_new_window),
            )
        },
    ),
    aliased(
        "respawnp",
        Spec {
            switches: &["-k"],
            valued: &["-c", "-t"],
            positionals: usize::MAX,
            ..plain(
                "respawn-pane",
                &help::panes::RESPAWN_PANE,
                Build::Fallible(build_respawn),
            )
        },
    ),
    aliased(
        "splitw",
        Spec {
            switches: &["-d", "-h", "-v"],
            valued: &["-c", "-t"],
            positionals: usize::MAX,
            ..plain(
                "split-window",
                &help::panes::SPLIT_WINDOW,
                Build::Fallible(build_split),
            )
        },
    ),
];

/// The `-c DIR` given to `spec`'s command, a format of the pane it is
/// expanded against. Fixed text must be empty or an absolute path, as the
/// server has no directory of the caller's to resolve it against; anything
/// else is judged once it is expanded.
fn start_directory(spec: &Spec, scanned: &Scanned) -> Result<Option<Format>, CommandLineError> {
    let format = format_at(spec, scanned, "-c", Scope::Pane)?;
    let relative = format
        .as_ref()
        .filter(|format| {
            format
                .fixed_text()
                .is_some_and(|dir| !dir.is_empty() && !Path::new(dir).is_absolute())
        })
        .map(|format| spec.bad(format.source()));
    relative.map_or(Ok(format), Err)
}

/// The words `spec`'s command runs in the pane it makes. One empty word, which
/// in tmux asks for a pane with no process, is refused: every pane here has
/// one.
fn new_pane_words(spec: &Spec, scanned: &Scanned) -> Result<Vec<String>, CommandLineError> {
    match scanned.positional.as_slice() {
        [word] if word.is_empty() => Err(spec.bad(word)),
        words => Ok(words.to_vec()),
    }
}

/// `new-window [-d] [-c DIR] [-t WINDOW] [COMMAND...]`.
fn build_new_window(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Launch(LaunchBinding::NewWindow {
        words: new_pane_words(spec, scanned)?,
        target: target(scanned)?,
        focus: !scanned.has("-d"),
        cwd: start_directory(spec, scanned)?,
    }))
}

/// `respawn-pane [-k] [-c DIR] [-t PANE] [COMMAND...]`.
fn build_respawn(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Launch(LaunchBinding::RespawnPane {
        target: target(scanned)?,
        kill: scanned.has("-k"),
        cwd: start_directory(spec, scanned)?,
        words: scanned.positional.clone(),
    }))
}

/// `split-window [-h|-v] [-d] [-c DIR] [-t PANE] [COMMAND...]`.
fn build_split(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Launch(LaunchBinding::SplitPane {
        words: new_pane_words(spec, scanned)?,
        target: target(scanned)?,
        axis: axis_of(spec, scanned)?,
        focus: !scanned.has("-d"),
        cwd: start_directory(spec, scanned)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::super::target::PaneRef;
    use super::super::{parse_args, parse_command, words};
    use crate::bindings::{Binding, LaunchBinding};
    use crate::command::Axis;
    use crate::format::{Format, Scope};
    use crate::model::PaneId;

    /// The commands whose `-c` names a start directory.
    const COMMANDS: [&str; 3] = ["new-window", "respawn-pane", "split-window"];

    #[test]
    fn new_window_takes_a_place_a_directory_and_a_command() {
        for plain in ["new-window", "neww"] {
            assert_eq!(parse_command(plain), Ok(Binding::opening_a_window()));
        }
        assert_eq!(
            parse_command("neww -d -c /srv -t work:3 less -h"),
            Ok(Binding::Launch(LaunchBinding::NewWindow {
                target: Some("work:3".parse().unwrap()),
                focus: false,
                cwd: Some(Format::parse("/srv", Scope::Pane, "new-window").unwrap()),
                words: words(&["less", "-h"]),
            }))
        );
    }

    #[test]
    fn a_new_pane_always_has_a_command() {
        for command in ["new-window", "split-window"] {
            let empty = parse_args(&words(&[command, ""])).unwrap_err();
            let refused = format!("invalid argument \"\" for {command}");
            assert_eq!(empty.to_string(), refused);
        }
    }

    #[test]
    fn split_window_takes_a_pane_a_directory_and_a_command() {
        assert_eq!(
            parse_command("split-window -h"),
            Ok(Binding::split(Axis::LeftRight))
        );
        assert_eq!(
            parse_command("splitw -dh -c /srv -t %2 less -h"),
            Ok(Binding::Launch(LaunchBinding::SplitPane {
                target: Some(PaneRef::Id(PaneId(2))),
                axis: Axis::LeftRight,
                focus: false,
                cwd: Some(Format::parse("/srv", Scope::Pane, "split-window").unwrap()),
                words: words(&["less", "-h"]),
            }))
        );
    }

    #[test]
    fn respawn_pane_takes_a_command_and_where_to_run_it() {
        assert_eq!(
            parse_command("respawn-pane"),
            Ok(Binding::Launch(LaunchBinding::RespawnPane {
                target: None,
                kill: false,
                cwd: None,
                words: Vec::new(),
            }))
        );
        assert_eq!(
            parse_command("respawnp -k -c /srv -t %2 make test"),
            Ok(Binding::Launch(LaunchBinding::RespawnPane {
                target: Some(PaneRef::Id(PaneId(2))),
                kill: true,
                cwd: Some(Format::parse("/srv", Scope::Pane, "respawn-pane").unwrap()),
                words: words(&["make", "test"]),
            }))
        );
    }

    #[test]
    fn a_flag_after_the_command_is_the_programs() {
        assert_eq!(
            parse_command("split-window less -d"),
            Ok(Binding::Launch(LaunchBinding::SplitPane {
                target: None,
                axis: Axis::TopBottom,
                focus: true,
                cwd: None,
                words: words(&["less", "-d"]),
            }))
        );
        assert_eq!(
            parse_command("new-window less -d"),
            Ok(Binding::Launch(LaunchBinding::NewWindow {
                target: None,
                focus: true,
                cwd: None,
                words: words(&["less", "-d"]),
            }))
        );
        assert_eq!(
            parse_command("respawn-pane less -k"),
            Ok(Binding::Launch(LaunchBinding::RespawnPane {
                target: None,
                kill: false,
                cwd: None,
                words: words(&["less", "-k"]),
            }))
        );
    }

    #[test]
    fn a_start_directory_is_a_format_read_with_the_line() {
        for command in COMMANDS {
            for good in [
                "",
                "/srv",
                "/a##b",
                "#{pane_current_path}",
                "src/#{pane_id}",
                "#{@dir}",
            ] {
                let parsed = parse_args(&words(&[command, "-c", good]));
                assert!(parsed.is_ok(), "{command} -c {good:?}: {parsed:?}");
            }
            let error = |dir: &str| {
                parse_args(&words(&[command, "-c", dir]))
                    .unwrap_err()
                    .to_string()
            };
            for bad in ["src", "~/src", "##x"] {
                assert_eq!(
                    error(bad),
                    format!("invalid argument {bad:?} for {command}")
                );
            }
            assert_eq!(error("#{nope}"), "unknown format variable: nope");
            assert_eq!(
                error("/a#b"),
                "unknown format sequence #b: write ## for a #"
            );
        }
    }
}
