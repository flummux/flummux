//! The copy-mode commands: `copy-mode` and `send-keys -X`.

use super::super::copy::MAX_COUNT;
use super::super::scan::Scanned;
use super::super::{Binding, CopyBinding, SearchBinding};
use super::{CommandLineError, Spec, target};
use crate::copy::{CopyAction, SearchDirection, SearchText};

/// `copy-mode [-eu] [-t PANE]`.
pub(super) fn build_copy_mode(_: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Copy(CopyBinding::Enter {
        target: target(scanned)?,
        page_up: scanned.has("-u"),
        exit_at_bottom: scanned.has("-e"),
    }))
}

/// `send-keys -X [-N COUNT] [-t PANE] NAME [PATTERN]`, which `send-keys` is when
/// given `-X`: `NAME` is a copy-mode command, and only a new search takes an
/// argument, its pattern.
pub(super) fn build_copy_command(
    spec: &Spec,
    scanned: &Scanned,
) -> Result<Binding, CommandLineError> {
    scanned.one_of(spec.name, &["-l", "-X"])?;
    let (name, rest) = scanned
        .positional
        .split_first()
        .ok_or_else(|| spec.needs("NAME"))?;
    let count = scanned.value("-N").map_or(Ok(1), |text| {
        spec.number_in("-N", text, "a number", &(1..=MAX_COUNT))
    })?;
    let target = target(scanned)?;
    if let Some(search) = search_named(spec, name, rest)? {
        return Ok(Binding::Copy(CopyBinding::Search {
            target,
            search,
            count,
        }));
    }
    let action = CopyAction::from_name(name).ok_or_else(|| spec.bad(name))?;
    if let Some(extra) = rest.first() {
        return Err(spec.bad(extra));
    }
    Ok(Binding::Copy(CopyBinding::Action {
        target,
        action,
        count,
    }))
}

/// The search `name` names with the arguments `rest` after it, or `None`
/// when `name` is not a search's name.
///
/// # Errors
///
/// [`CommandLineError::BadArgument`] for an argument a search does not take
/// and for a pattern that is not a [`SearchText`].
fn search_named(
    spec: &Spec,
    name: &str,
    rest: &[String],
) -> Result<Option<SearchBinding>, CommandLineError> {
    let direction = match name {
        "search-forward" | "search-forward-text" => SearchDirection::Down,
        "search-backward" | "search-backward-text" => SearchDirection::Up,
        "search-again" | "search-reverse" => {
            if let Some(extra) = rest.first() {
                return Err(spec.bad(extra));
            }
            return Ok(Some(if name == "search-again" {
                SearchBinding::Again
            } else {
                SearchBinding::Reverse
            }));
        }
        _ => return Ok(None),
    };
    let (pattern, extra) = match rest {
        [] => (None, None),
        [pattern, extra @ ..] => (Some(pattern), extra.first()),
    };
    if let Some(extra) = extra {
        return Err(spec.bad(extra));
    }
    let text = pattern
        .map(|pattern| SearchText::new(pattern).ok_or_else(|| spec.bad(pattern)))
        .transpose()?;
    Ok(Some(SearchBinding::New { text, direction }))
}

#[cfg(test)]
mod tests {
    use super::super::{CommandLineError, parse_command};
    use crate::bindings::{Binding, CopyBinding, SearchBinding, SendKey};
    use crate::copy::{CopyAction, SearchDirection, SearchText};
    use crate::keys::Key;

    fn action(name: &str, count: u32) -> Binding {
        Binding::Copy(CopyBinding::Action {
            target: None,
            action: CopyAction::from_name(name).unwrap(),
            count,
        })
    }

    fn searching(search: SearchBinding, count: u32) -> Binding {
        Binding::Copy(CopyBinding::Search {
            target: None,
            search,
            count,
        })
    }

    fn new(text: Option<&str>, direction: SearchDirection) -> SearchBinding {
        SearchBinding::New {
            text: text.map(|t| SearchText::new(t).unwrap()),
            direction,
        }
    }

    #[test]
    fn send_keys_x_parses_the_search_commands() {
        assert_eq!(
            parse_command("send-keys -X search-forward foo"),
            Ok(searching(new(Some("foo"), SearchDirection::Down), 1))
        );
        assert_eq!(
            parse_command("send -X search-backward-text 'a b'"),
            Ok(searching(new(Some("a b"), SearchDirection::Up), 1))
        );
        assert_eq!(
            parse_command("send-keys -X search-forward-text x"),
            Ok(searching(new(Some("x"), SearchDirection::Down), 1))
        );
        assert_eq!(
            parse_command("send-keys -X search-backward"),
            Ok(searching(new(None, SearchDirection::Up), 1))
        );
        assert_eq!(
            parse_command("send-keys -X search-forward"),
            Ok(searching(new(None, SearchDirection::Down), 1))
        );
        assert_eq!(
            parse_command("send-keys -X -N 3 search-again"),
            Ok(searching(SearchBinding::Again, 3))
        );
        assert_eq!(
            parse_command("send-keys -X search-reverse"),
            Ok(searching(SearchBinding::Reverse, 1))
        );
    }

    #[test]
    fn send_keys_x_refuses_bad_search_arguments() {
        let long = "x".repeat(257);
        for (line, argument) in [
            (format!("send-keys -X search-forward {long}"), long.clone()),
            ("send-keys -X search-forward ''".to_owned(), String::new()),
            ("send-keys -X search-forward a b".to_owned(), "b".to_owned()),
            ("send-keys -X search-again x".to_owned(), "x".to_owned()),
            (
                "send-keys -X search-forward-incremental x".to_owned(),
                "search-forward-incremental".to_owned(),
            ),
            (
                "send-keys -X search-forward \"a\\tb\"".to_owned(),
                "a\tb".to_owned(),
            ),
        ] {
            assert_eq!(
                parse_command(&line),
                Err(CommandLineError::BadArgument {
                    command: "send-keys",
                    argument
                }),
                "{line}"
            );
        }
    }

    #[test]
    fn copy_mode_takes_e_u_and_a_target() {
        assert_eq!(
            parse_command("copy-mode"),
            Ok(Binding::Copy(CopyBinding::Enter {
                target: None,
                page_up: false,
                exit_at_bottom: false,
            }))
        );
        let Ok(Binding::Copy(CopyBinding::Enter {
            target: Some(_),
            page_up: true,
            exit_at_bottom: true,
        })) = parse_command("copy-mode -eu -t %3")
        else {
            panic!("{:?}", parse_command("copy-mode -eu -t %3"));
        };
    }

    #[test]
    fn send_keys_x_names_a_copy_command_with_a_count() {
        assert_eq!(
            parse_command("send-keys -X cursor-up"),
            Ok(action("cursor-up", 1))
        );
        assert_eq!(
            parse_command("send -X -N 5 cursor-down"),
            Ok(action("cursor-down", 5))
        );
        assert_eq!(
            parse_command("send-keys -X -N 65535 cursor-down"),
            Ok(action("cursor-down", 65_535))
        );
        assert_eq!(
            parse_command("send-keys -X copy-pipe-and-cancel"),
            Ok(action("copy-selection-and-cancel", 1))
        );
    }

    #[test]
    fn send_keys_x_rejects_unknown_names_and_commands() {
        for (line, argument) in [
            ("send-keys -X nope", "nope"),
            ("send-keys -X copy-pipe-and-cancel pbcopy", "pbcopy"),
        ] {
            assert_eq!(
                parse_command(line),
                Err(CommandLineError::BadArgument {
                    command: "send-keys",
                    argument: argument.into(),
                }),
                "{line}"
            );
        }
        assert_eq!(
            parse_command("send-keys -X"),
            Err(CommandLineError::MissingArgument {
                command: "send-keys",
                flag: "NAME",
            })
        );
        assert_eq!(
            parse_command("send-keys -N 2 a"),
            Err(CommandLineError::MissingArgument {
                command: "send-keys",
                flag: "-X",
            })
        );
        assert!(matches!(
            parse_command("send-keys -l -X cancel"),
            Err(CommandLineError::ConflictingFlags { .. })
        ));
    }

    #[test]
    fn a_bad_copy_command_count_is_refused_with_the_range() {
        for bad in ["0", "65536", "x"] {
            let error = parse_command(&format!("send-keys -X -N {bad} cursor-up")).expect_err(bad);
            assert_eq!(
                error.to_string(),
                format!(
                    "invalid argument {bad:?} for send-keys -N: expected a number from 1 to 65535"
                )
            );
        }
    }

    #[test]
    fn send_keys_without_x_is_unchanged() {
        assert_eq!(
            parse_command("send-keys a Enter"),
            Ok(Binding::typing(vec![
                SendKey::Key("a".parse::<Key>().unwrap()),
                SendKey::Key("Enter".parse::<Key>().unwrap()),
            ]))
        );
    }
}
