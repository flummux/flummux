//! From a binding that starts a program in a pane to its command: the
//! directory its `-c` names and what its words run.

use std::path::PathBuf;

use super::State;
use crate::bindings::Binding;
use crate::command::{Command, CommandError, PaneFields};
use crate::format::{Context, Format};
use crate::model::{Focus, PaneId};

impl State {
    /// The command a binding that starts a program in a pane stands for when
    /// aimed at `focus`, or `None` for any other binding.
    ///
    /// # Errors
    ///
    /// Those of a `-c` directory: see [`State::start_directory`].
    pub(crate) fn launch_command(
        &self,
        binding: &Binding,
        focus: Focus,
    ) -> Result<Option<Command>, CommandError> {
        Ok(Some(match binding {
            Binding::NewWindow { cwd } => Command::NewWindow {
                session: focus.session,
                command: None,
                cwd: self.start_directory(cwd.as_ref(), focus.pane)?,
                focus: true,
            },
            Binding::RespawnPane {
                kill, cwd, words, ..
            } => Command::RespawnPane {
                pane: focus.pane,
                kill: *kill,
                command: self.program(words),
                cwd: self.start_directory(cwd.as_ref(), focus.pane)?,
            },
            _ => return Ok(None),
        }))
    }

    /// The directory the `-c` format `dir` names when it is expanded against
    /// `pane`, or `None` when there is no `dir` or it expands to nothing. The
    /// directory the pane is in is read only if `dir` may show it.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] if the pane does not exist,
    /// [`CommandError::Format`] if the expansion passes a bound, and
    /// [`CommandError::RelativeDirectory`] if it is not an absolute path.
    fn start_directory(
        &self,
        dir: Option<&Format>,
        pane: PaneId,
    ) -> Result<Option<PathBuf>, CommandError> {
        let Some(format) = dir else {
            return Ok(None);
        };
        let row = self.pane_row(pane, PaneFields::written_by(Some(format)))?;
        let expanded = format.expand_plain(&Context {
            row: &row,
            user: self.user_values(row.window.session.id),
        })?;
        if expanded.is_empty() {
            return Ok(None);
        }
        let dir = PathBuf::from(expanded);
        if dir.is_absolute() {
            Ok(Some(dir))
        } else {
            Err(CommandError::RelativeDirectory(dir))
        }
    }

    /// What the `words` of a command line run, as in tmux: none leave it to
    /// the command, one is a command line for the shell, and more are a
    /// program and its arguments.
    fn program(&self, words: &[String]) -> Option<Vec<String>> {
        match words {
            [] => None,
            [line] => Some(vec![
                self.config.panes.shell.clone(),
                "-c".to_owned(),
                line.clone(),
            ]),
            _ => Some(words.to_vec()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use flummux_protocol::Size;

    use super::super::harness::{CWD, Harness, INPUT_BACKLOG, P0, P1, dead_split};
    use crate::bindings::{Binding, parse_command};
    use crate::command::Command;
    use crate::format::{Format, Scope};
    use crate::model::PaneId;
    use crate::start_dir::StartDir;
    use crate::testing::config_from;

    /// What `line`, run at `pane`, starts a process in, or the error it
    /// gives.
    fn directory(h: &Harness, line: &str, pane: PaneId) -> Result<Option<PathBuf>, String> {
        let focus = h.state.focus_of_pane(pane).unwrap();
        let binding = parse_command(line).unwrap();
        match h.state.launch_command(&binding, focus) {
            Ok(Some(
                Command::RespawnPane { cwd, .. }
                | Command::SplitPane { cwd, .. }
                | Command::NewWindow { cwd, .. },
            )) => Ok(cwd),
            Ok(other) => panic!("{line}: {other:?}"),
            Err(err) => Err(err.to_string()),
        }
    }

    #[test]
    fn respawn_words_follow_tmux() {
        let (h, _rx) = dead_split("on");
        let focus = h.state.focus_of_pane(P1).unwrap();
        let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
        let run = |given: &[&str]| {
            let binding = Binding::RespawnPane {
                target: None,
                kill: true,
                cwd: Some(Format::parse("/srv", Scope::Pane, "respawn-pane").unwrap()),
                words: words(given),
            };
            h.state.launch_command(&binding, focus).unwrap()
        };
        let respawn = |command: Option<&[&str]>| {
            Some(Command::RespawnPane {
                pane: P1,
                kill: true,
                command: command.map(words),
                cwd: Some(PathBuf::from("/srv")),
            })
        };
        assert_eq!(run(&[]), respawn(None), "the pane's last command");
        let one = run(&["make test"]);
        assert_eq!(one, respawn(Some(&["/bin/sh", "-c", "make test"])));
        assert_eq!(run(&["make", "test"]), respawn(Some(&["make", "test"])));
        let other = h.state.launch_command(&Binding::ZoomPane, focus);
        assert_eq!(other.ok(), Some(None));
    }

    #[test]
    fn a_directory_is_expanded_against_the_pane() {
        let (h, _rx) = Harness::viewing_pair();
        assert_eq!(
            directory(&h, "respawn-pane -c '/srv/#{pane_id}'", P1),
            Ok(Some("/srv/%1".into()))
        );
        assert_eq!(
            directory(&h, "new-window -c '/srv/#{pane_id}'", P0),
            Ok(Some("/srv/%0".into()))
        );
    }

    #[test]
    fn a_plain_new_window_names_nothing() {
        let (h, _rx) = Harness::viewing_pair();
        let focus = h.state.focus_of_pane(P1).unwrap();
        let command = h
            .state
            .launch_command(&Binding::NewWindow { cwd: None }, focus);
        assert_eq!(
            command.ok().flatten(),
            Some(Command::NewWindow {
                session: focus.session,
                command: None,
                cwd: None,
                focus: true,
            })
        );
    }

    #[test]
    fn a_key_opens_a_window_where_the_pane_is() {
        let toml = "[options]\nstatus = \"off\"\n[bindings]\nc = 'new-window -c \"#{pane_current_path}\"'\n";
        let (mut h, _rx) =
            Harness::viewing_configured(config_from(toml), INPUT_BACKLOG, Size::new(80, 24));
        h.input(1, b"\x02c");
        let started = h.last_spawn().1.cwd;
        assert_eq!(started, StartDir::Remembered(Some(CWD.into())), "unread");
        h.foreground.set_directory("/srv/www");
        h.input(1, b"\x02c");
        assert_eq!(h.last_spawn().1.cwd, StartDir::Named("/srv/www".into()));
    }

    #[test]
    fn a_panes_directory_is_used_as_it_is_named() {
        let (h, _rx) = Harness::viewing_pair();
        h.foreground.set_directory("/a b\\c\n#d");
        assert_eq!(
            directory(&h, "respawn-pane -c '#{pane_current_path}'", P0),
            Ok(Some("/a b\\c\n#d".into()))
        );
        assert_eq!(h.foreground.directory_lookups(), 1);
    }

    #[test]
    fn a_directory_that_expands_to_nothing_is_none() {
        let (h, _rx) = Harness::viewing_pair();
        for dir in ["-c '#{pane_current_path}'", "-c ''", ""] {
            assert_eq!(
                directory(&h, &format!("respawn-pane {dir}"), P0),
                Ok(None),
                "{dir}"
            );
        }
    }

    #[test]
    fn a_relative_directory_is_refused() {
        let (h, _rx) = Harness::viewing_pair();
        assert_eq!(
            directory(&h, "respawn-pane -c 'src/#{pane_id}'", P1),
            Err("cannot use the directory \"src/%1\": not an absolute path".into())
        );
    }

    #[test]
    fn a_directory_is_read_only_for_a_format_that_shows_it() {
        let (h, _rx) = Harness::viewing_pair();
        h.foreground.set_directory("/www");
        for dir in ["/srv", "/#{pane_id}"] {
            assert!(directory(&h, &format!("respawn-pane -c '{dir}'"), P0).is_ok());
        }
        assert_eq!(h.foreground.directory_lookups(), 0);
    }
}
