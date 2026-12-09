//! The copy-mode commands: `copy-mode` and `send-keys -X`.

use super::super::copy::MAX_COUNT;
use super::super::scan::Scanned;
use super::super::{Binding, CopyBinding};
use super::{CommandLineError, Spec, optional_target};
use crate::copy::CopyAction;

/// `copy-mode [-eu] [-t PANE]`.
pub(super) fn build_copy_mode(_: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Copy(CopyBinding::Enter {
        target: optional_target(scanned)?,
        page_up: scanned.has("-u"),
        exit_at_bottom: scanned.has("-e"),
    }))
}

/// `send-keys -X NAME [-N COUNT]`, which `send-keys` is when given `-X`:
/// `NAME` is a copy-mode command and takes no argument of its own.
pub(super) fn build_copy_command(
    spec: &Spec,
    scanned: &Scanned,
) -> Result<Binding, CommandLineError> {
    scanned.one_of(spec.name, &["-l", "-X"])?;
    let (name, rest) = scanned
        .positional
        .split_first()
        .ok_or_else(|| spec.needs("NAME"))?;
    let action = CopyAction::from_name(name).ok_or_else(|| spec.bad(name))?;
    if let Some(extra) = rest.first() {
        return Err(spec.bad(extra));
    }
    let count = match scanned.value("-N") {
        None => 1,
        Some(text) => text
            .parse()
            .ok()
            .filter(|count| (1..=MAX_COUNT).contains(count))
            .ok_or_else(|| spec.bad(text))?,
    };
    Ok(Binding::Copy(CopyBinding::Action { action, count }))
}

#[cfg(test)]
mod tests {
    use super::super::{CommandLineError, parse_command};
    use crate::bindings::{Binding, CopyBinding, SendKey};
    use crate::copy::CopyAction;
    use crate::keys::Key;

    fn action(name: &str, count: u32) -> Binding {
        Binding::Copy(CopyBinding::Action {
            action: CopyAction::from_name(name).unwrap(),
            count,
        })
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
    fn send_keys_x_rejects_unknown_names_commands_and_bad_counts() {
        for (line, argument) in [
            ("send-keys -X nope", "nope"),
            ("send-keys -X copy-pipe-and-cancel pbcopy", "pbcopy"),
            ("send-keys -X -N 0 cursor-up", "0"),
            ("send-keys -X -N 65536 cursor-up", "65536"),
            ("send-keys -X -N x cursor-up", "x"),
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
    fn send_keys_without_x_is_unchanged() {
        assert_eq!(
            parse_command("send-keys a Enter"),
            Ok(Binding::SendKeys(vec![
                SendKey::Key("a".parse::<Key>().unwrap()),
                SendKey::Key("Enter".parse::<Key>().unwrap()),
            ]))
        );
    }

    #[test]
    fn copy_bindings_change_the_key_table() {
        assert!(parse_command("copy-mode").unwrap().changes_key_table());
        assert!(
            parse_command("send-keys -X cancel")
                .unwrap()
                .changes_key_table()
        );
    }
}
