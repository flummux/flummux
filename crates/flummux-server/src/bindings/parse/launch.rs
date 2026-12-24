//! The command lines that start a program in a pane: `new-window` and
//! `respawn-pane`.

use std::path::Path;

use super::{Build, CommandLineError, Spec, aliased, format_at, optional_target, plain};
use crate::bindings::Binding;
use crate::bindings::help;
use crate::bindings::scan::Scanned;
use crate::format::{Format, Scope};

/// The commands that start a program in a pane.
pub(super) const SPECS: [Spec; 2] = [
    aliased(
        "neww",
        Spec {
            valued: &["-c"],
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

/// `new-window [-c DIR]`.
fn build_new_window(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let cwd = start_directory(spec, scanned)?;
    Ok(Binding::NewWindow { cwd })
}

/// `respawn-pane [-k] [-c DIR] [-t PANE] [COMMAND...]`.
fn build_respawn(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::RespawnPane {
        target: optional_target(scanned)?,
        kill: scanned.has("-k"),
        cwd: start_directory(spec, scanned)?,
        words: scanned.positional.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::super::target::PaneRef;
    use super::super::{CommandLineError, parse_args, parse_command, words};
    use crate::bindings::Binding;
    use crate::format::{Format, Scope};
    use crate::model::PaneId;

    /// The commands whose `-c` names a start directory.
    const COMMANDS: [&str; 2] = ["new-window", "respawn-pane"];

    #[test]
    fn new_window_takes_a_directory() {
        let new_window = |cwd| Ok(Binding::NewWindow { cwd });
        for plain in ["new-window", "neww"] {
            assert_eq!(parse_command(plain), new_window(None));
        }
        let srv = Format::parse("/srv", Scope::Pane, "new-window").unwrap();
        assert_eq!(parse_command("neww -c /srv"), new_window(Some(srv)));
        assert_eq!(
            parse_command("new-window x"),
            Err(CommandLineError::BadArgument {
                command: "new-window",
                argument: "x".to_owned(),
            })
        );
        assert_eq!(
            parse_command("new-window -d").unwrap_err().to_string(),
            "unknown flag -d for new-window"
        );
    }

    #[test]
    fn respawn_pane_takes_a_command_and_where_to_run_it() {
        assert_eq!(
            parse_command("respawn-pane"),
            Ok(Binding::RespawnPane {
                target: None,
                kill: false,
                cwd: None,
                words: Vec::new(),
            })
        );
        assert_eq!(
            parse_command("respawnp -k -c /srv -t %2 make test"),
            Ok(Binding::RespawnPane {
                target: Some(PaneRef::Id(PaneId(2))),
                kill: true,
                cwd: Some(Format::parse("/srv", Scope::Pane, "respawn-pane").unwrap()),
                words: words(&["make", "test"]),
            })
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
