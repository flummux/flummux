//! From a binding that starts a program in a pane to its command: the
//! directory its `-c` names and what its words run.

use std::path::PathBuf;

use super::State;
use crate::bindings::LaunchBinding;
use crate::command::{Command, CommandError, PaneFields};
use crate::format::{Context, Format};
use crate::model::{Focus, PaneId};

impl State {
    /// The command `launch` stands for when it is aimed at `focus`, or, for a
    /// `new-window`, when it runs there: the place its target names is
    /// resolved here.
    ///
    /// # Errors
    ///
    /// Those of a `-c` directory ([`State::start_directory`]) and of the
    /// target of a `new-window` ([`WindowRef::place`](crate::bindings::WindowRef::place)).
    pub(crate) fn launch_command(
        &self,
        launch: &LaunchBinding,
        focus: Focus,
    ) -> Result<Command, CommandError> {
        let directory = |cwd: &Option<Format>| self.start_directory(cwd.as_ref(), focus.pane);
        Ok(match launch {
            LaunchBinding::NewWindow {
                target,
                focus: select,
                cwd,
                words,
            } => {
                let (at, index) = match target {
                    Some(target) => target.place(&self.sessions, focus.session)?,
                    None => (focus, None),
                };
                Command::NewWindow {
                    session: at.session,
                    index,
                    command: self.program(words),
                    cwd: self.start_directory(cwd.as_ref(), at.pane)?,
                    focus: *select,
                }
            }
            LaunchBinding::RespawnPane {
                kill, cwd, words, ..
            } => Command::RespawnPane {
                pane: focus.pane,
                kill: *kill,
                command: self.program(words),
                cwd: directory(cwd)?,
            },
            LaunchBinding::SplitPane {
                axis,
                focus: select,
                cwd,
                words,
                ..
            } => Command::SplitPane {
                pane: focus.pane,
                axis: *axis,
                command: self.program(words),
                cwd: directory(cwd)?,
                focus: *select,
            },
        })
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

    use super::super::harness::{CWD, Harness, INPUT_BACKLOG, P0, P1, P2, dead_split, human};
    use crate::bindings::{Binding, LaunchBinding, parse_command};
    use crate::command::{Axis, Command, CommandError, Outcome, Requester};
    use crate::format::{Format, Scope};
    use crate::model::{ClientId, PaneId};
    use crate::outbox::OutboxReceiver;
    use crate::start_dir::StartDir;
    use crate::testing::config_from;

    /// The command `line` stands for when it is run at `pane`.
    fn launched(h: &Harness, line: &str, pane: PaneId) -> Result<Command, CommandError> {
        let Binding::Launch(launch) = parse_command(line).unwrap() else {
            panic!("{line} starts a program");
        };
        let focus = h.state.focus_of_pane(pane).unwrap();
        h.state.launch_command(&launch, focus)
    }

    /// What `line`, run at `pane`, starts a process in, or the error it
    /// gives.
    fn directory(h: &Harness, line: &str, pane: PaneId) -> Result<Option<PathBuf>, String> {
        match launched(h, line, pane) {
            Ok(
                Command::RespawnPane { cwd, .. }
                | Command::SplitPane { cwd, .. }
                | Command::NewWindow { cwd, .. },
            ) => Ok(cwd),
            Ok(other) => panic!("{line}: {other:?}"),
            Err(err) => Err(err.to_string()),
        }
    }

    /// Runs `line` as client 1's human, where that client is looking.
    fn run(h: &mut Harness, line: &str) -> Result<Outcome, CommandError> {
        let focus = h.state.focus(ClientId(1)).unwrap();
        let binding = parse_command(line).unwrap();
        let requester = Requester::Attached(ClientId(1));
        let action = h.state.action_for(&binding, requester, focus)?;
        let command = action.without_asking()?;
        h.run(human(1), command.expect("a command to run"))
    }

    /// What the last process started runs, and where.
    fn started(h: &Harness) -> (Vec<String>, StartDir) {
        let (_, spec, _) = h.last_spawn();
        (spec.argv, spec.cwd)
    }

    #[test]
    fn respawn_words_follow_tmux() {
        let (h, _rx) = dead_split("on");
        let focus = h.state.focus_of_pane(P1).unwrap();
        let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
        let run = |given: &[&str]| {
            let launch = LaunchBinding::RespawnPane {
                target: None,
                kill: true,
                cwd: Some(Format::parse("/srv", Scope::Pane, "respawn-pane").unwrap()),
                words: words(given),
            };
            h.state.launch_command(&launch, focus).unwrap()
        };
        let respawn = |command: Option<&[&str]>| Command::RespawnPane {
            pane: P1,
            kill: true,
            command: command.map(words),
            cwd: Some(PathBuf::from("/srv")),
        };
        assert_eq!(run(&[]), respawn(None), "the pane's last command");
        let one = run(&["make test"]);
        assert_eq!(one, respawn(Some(&["/bin/sh", "-c", "make test"])));
        assert_eq!(run(&["make", "test"]), respawn(Some(&["make", "test"])));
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
    fn a_plain_split_names_only_its_pane() {
        let (h, _rx) = Harness::viewing_pair();
        for (line, axis) in [
            ("split-window", Axis::TopBottom),
            ("split-window -h", Axis::LeftRight),
        ] {
            assert_eq!(
                launched(&h, line, P1).ok(),
                Some(Command::SplitPane {
                    pane: P1,
                    axis,
                    command: None,
                    cwd: None,
                    focus: true,
                }),
                "{line}"
            );
        }
    }

    #[test]
    fn a_split_names_its_pane_directory_and_command() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        assert_eq!(h.new_window(0, false).1, P1);
        let split = run(&mut h, "split-window -t %1 -c '/srv/#{pane_id}' htop");
        assert_eq!(split.ok(), Some(Outcome::PaneCreated { pane: P2 }));
        assert_eq!(h.last_spawn().0, P2);
        let argv = ["/bin/sh", "-c", "htop"].map(str::to_owned).to_vec();
        assert_eq!(started(&h), (argv, StartDir::Named("/srv/%1".into())));
        assert_eq!(h.focus_of(1).0, P2, "active in the window it is in");
        let focus = h.state.focus(ClientId(1)).unwrap();
        assert_eq!(focus.pane, P0, "the window shown stays");
    }

    #[test]
    fn a_split_with_d_leaves_the_focus() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        assert!(run(&mut h, "split-window -d htop -t x").is_ok());
        assert_eq!(started(&h).0, ["htop", "-t", "x"]);
        assert_eq!(h.focus_of(0).0, P0);
        assert!(run(&mut h, "split-window htop").is_ok());
        assert_eq!(h.focus_of(0).0, P2);
    }

    #[test]
    fn a_split_of_a_dead_pane_starts_in_the_sessions_directory() {
        let (mut h, _rx) = dead_split("on");
        h.foreground.set_directory("/srv");
        assert!(run(&mut h, "split-window -t %1 -c '#{pane_current_path}'").is_ok());
        assert_eq!(started(&h).1, StartDir::Remembered(Some(CWD.into())));
    }

    #[test]
    fn a_split_of_no_pane_does_nothing() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.foreground.set_directory("/srv");
        let split = run(&mut h, "split-window -t %9 -c '#{pane_current_path}'");
        assert_eq!(split.unwrap_err().to_string(), "can't find pane: %9");
        assert_eq!(h.foreground.directory_lookups(), 0);
        assert_eq!(h.spawned.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_plain_new_window_names_nothing() {
        let (h, _rx) = Harness::viewing_pair();
        let focus = h.state.focus_of_pane(P1).unwrap();
        assert_eq!(
            launched(&h, "new-window", P1).ok(),
            Some(Command::NewWindow {
                session: focus.session,
                index: None,
                command: None,
                cwd: None,
                focus: true,
            })
        );
    }

    /// Client 1 viewing `%0`, with `c` bound to `command` after the prefix.
    fn binding_c(command: &str) -> (Harness, OutboxReceiver) {
        let toml = format!("[options]\nstatus = \"off\"\n[bindings]\nc = \'\'\'{command}\'\'\'\n");
        Harness::viewing_configured(config_from(&toml), INPUT_BACKLOG, Size::new(80, 24))
    }

    #[test]
    fn a_branch_splits_with_its_directory() {
        let command = r##"if-pane-command vim 'split-window -c "#{pane_current_path}"'"##;
        let (mut h, _rx) = binding_c(command);
        *h.foreground.lock().unwrap() = Some("vim".to_owned());
        h.foreground.set_directory("/srv");
        h.input(1, b"\x02c");
        assert_eq!(h.last_spawn().0, P1);
        assert_eq!(started(&h).1, StartDir::Named("/srv".into()));
    }

    #[test]
    fn a_key_opens_a_window_where_the_pane_is() {
        let (mut h, _rx) = binding_c("new-window -c '#{pane_current_path}'");
        h.input(1, b"\x02c");
        let unread = StartDir::Remembered(Some(CWD.into()));
        assert_eq!(started(&h).1, unread);
        h.foreground.set_directory("/srv/www");
        h.input(1, b"\x02c");
        assert_eq!(started(&h).1, StartDir::Named("/srv/www".into()));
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
