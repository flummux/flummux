//! `display-message`, and the flags that say how one message is shown.

use super::super::scan::Scanned;
use super::super::{Binding, ReadBinding};
use super::{CommandLineError, Spec, target};
use crate::command::{MessageOverrides, Named};
use crate::format::{Format, Scope};
use crate::settings::lasting;

/// `display-message [-p] [-d MS] [-P POSITION] [-T TYPE] [-t PANE] TEXT...`:
/// the words are joined by single spaces and parsed as a format of the pane.
pub(super) fn build_display(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    if scanned.positional.is_empty() {
        return Err(spec.needs("TEXT"));
    }
    let text = scanned.positional.join(" ");
    let target = target(scanned)?;
    let message = Format::parse_in(&text, Scope::Pane, spec.name, scanned.environment.as_ref())?;
    let overrides = MessageOverrides {
        kind: setting(spec, scanned, "-T")?,
        position: setting(spec, scanned, "-P")?,
        lasts: display_time(spec, scanned)?.map(lasting),
    };
    Ok(if scanned.has("-p") {
        Binding::Read(ReadBinding::Message { target, message })
    } else {
        Binding::DisplayMessage {
            target,
            message,
            overrides,
        }
    })
}

/// The value `flag` names, if it is given.
fn setting<T: Named>(
    spec: &Spec,
    scanned: &Scanned,
    flag: &'static str,
) -> Result<Option<T>, CommandLineError> {
    let read = |text| T::from_name(text).ok_or_else(|| bad_value(spec, flag, text, names::<T>()));
    scanned.value(flag).map(read).transpose()
}

/// The milliseconds `-d` gives, if it is given.
fn display_time(spec: &Spec, scanned: &Scanned) -> Result<Option<u32>, CommandLineError> {
    let read = |text: &str| {
        text.parse().map_err(|_| {
            let expected = format!("a number of milliseconds from 0 to {}", u32::MAX);
            bad_value(spec, "-d", text, expected)
        })
    };
    scanned.value("-d").map(read).transpose()
}

/// The error for the value `argument` of `flag`, which takes `expected`.
fn bad_value(
    spec: &Spec,
    flag: &'static str,
    argument: &str,
    expected: String,
) -> CommandLineError {
    CommandLineError::BadValue {
        command: spec.name,
        flag,
        argument: argument.to_owned(),
        expected,
    }
}

/// The names of every value of `T`, as `a, b or c`.
fn names<T: Named>() -> String {
    let names: Vec<_> = T::ALL.iter().map(|value| value.name()).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flummux_config::{BoxPosition, MessageType};

    use super::super::{CommandLineError, parse_args, parse_command, words};
    use crate::bindings::Binding;
    use crate::command::MessageOverrides;

    /// What the message `line` parses to overrides and says.
    fn message(line: &str) -> (MessageOverrides, String) {
        match parse_command(line) {
            Ok(Binding::DisplayMessage {
                message, overrides, ..
            }) => (overrides, message.source().to_owned()),
            other => panic!("{line}: {other:?}"),
        }
    }

    fn refusal(value: &[&str]) -> String {
        let line = [&["display-message"], value, &["hi"]].concat();
        parse_args(&words(&line)).expect_err("refused").to_string()
    }

    #[test]
    fn each_flag_overrides_one_setting() {
        let none = MessageOverrides::default();
        let line = MessageOverrides {
            kind: Some(MessageType::Line),
            ..none
        };
        let position = MessageOverrides {
            position: Some(BoxPosition::BottomLeft),
            ..none
        };
        let lasting = |lasts| MessageOverrides {
            lasts: Some(lasts),
            ..none
        };
        let longest = Duration::from_millis(u64::from(u32::MAX));
        let table = [
            ("display-message hi", none),
            ("display-message -T line hi", line),
            ("display-message -P bottom-left hi", position),
            ("display-message -d 0 hi", lasting(None)),
            ("display-message -d 4294967295 hi", lasting(Some(longest))),
        ];
        for (line, expected) in table {
            assert_eq!(message(line), (expected, "hi".to_owned()), "{line}");
        }
    }

    #[test]
    fn the_flags_go_together_and_with_the_alias() {
        let all = MessageOverrides {
            kind: Some(MessageType::Box),
            position: Some(BoxPosition::Center),
            lasts: Some(Some(Duration::from_secs(5))),
        };
        let line = "display -T box -P center -d 5000 -t %1 Build done";
        assert_eq!(message(line), (all, "Build done".to_owned()));
    }

    #[test]
    fn words_after_the_flags_are_text() {
        let none = MessageOverrides::default();
        for (line, text) in [
            ("display-message -- -T line", "-T line"),
            ("display-message hi -P top", "hi -P top"),
        ] {
            assert_eq!(message(line), (none, text.to_owned()), "{line}");
        }
    }

    #[test]
    fn a_bad_value_is_refused_with_the_valid_ones() {
        assert_eq!(
            refusal(&["-T", "bar"]),
            "invalid argument \"bar\" for display-message -T: expected box or line"
        );
        assert_eq!(
            refusal(&["-P", "left"]),
            "invalid argument \"left\" for display-message -P: expected top-left, top, \
             top-right, center, bottom-left, bottom or bottom-right"
        );
        for bad in ["-1", "4294967296", "5s", ""] {
            assert_eq!(
                refusal(&["-d", bad]),
                format!(
                    "invalid argument {bad:?} for display-message -d: expected a number of \
                     milliseconds from 0 to 4294967295"
                )
            );
        }
        assert_eq!(refusal(&["-p", "-T", "bar"]), refusal(&["-T", "bar"]));
    }

    #[test]
    fn the_first_of_two_errors_is_reported() {
        let error = |line: &str| parse_command(line).expect_err(line).to_string();
        for (both, first) in [
            ("-t %x -T bar hi", "-t %x hi"),
            ("-T bar '#{nope}'", "'#{nope}'"),
        ] {
            for command in ["display-message", "display-message -p"] {
                let expected = error(&format!("{command} {first}"));
                let reported = error(&format!("{command} {both}"));
                assert_eq!(reported, expected, "{command} {both}");
            }
        }
    }

    #[test]
    fn a_flag_is_given_once_and_with_a_value() {
        assert!(matches!(
            parse_command("display-message -T box -T line hi"),
            Err(CommandLineError::RepeatedFlag { flag: "-T", .. })
        ));
        assert!(matches!(
            parse_command("display-message -P"),
            Err(CommandLineError::MissingArgument { flag: "-P", .. })
        ));
    }
}
