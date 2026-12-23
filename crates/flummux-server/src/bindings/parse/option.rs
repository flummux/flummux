//! The command line that sets an option of a session: `set-option`.

use super::{Build, CommandLineError, Spec, optional_target};
use crate::bindings::help;
use crate::bindings::scan::Scanned;
use crate::bindings::{Binding, SetOptionBinding};
use crate::session_options::check_option;

/// The commands that set options.
pub(super) const SPECS: [Spec; 1] = [Spec {
    alias: Some("set"),
    switches: &["-u"],
    valued: &["-t"],
    positionals: 2,
    ..super::plain(
        "set-option",
        &help::server::SET_OPTION,
        Build::Fallible(build_set_option),
    )
}];

/// `set-option [-u] [-t SESSION] NAME [VALUE]`: `-u` takes no `VALUE`, and
/// any other use needs one, which may be empty or look like a flag.
fn build_set_option(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let name = scanned
        .positional
        .first()
        .ok_or_else(|| spec.needs("NAME"))?;
    let given = scanned.positional.get(1);
    check_option(name, given.map(String::as_str))?;
    let value = if scanned.has("-u") {
        if given.is_some() {
            return Err(CommandLineError::ConflictingFlags {
                command: spec.name,
                flag: "VALUE",
                with: "-u",
            });
        }
        None
    } else {
        Some(given.ok_or_else(|| spec.needs("VALUE"))?.clone())
    };
    Ok(Binding::SetOption(SetOptionBinding {
        target: optional_target(scanned)?,
        name: name.clone(),
        value,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::{parse_args, words};
    use crate::bindings::{Binding, SessionRef, SetOptionBinding};
    use crate::model::SessionId;

    fn option(target: Option<SessionRef>, name: &str, value: Option<&str>) -> Binding {
        Binding::SetOption(SetOptionBinding {
            target,
            name: name.to_owned(),
            value: value.map(str::to_owned),
        })
    }

    #[test]
    fn set_option_parses_its_target_name_and_value() {
        let third = Some(SessionRef::Id(SessionId(3)));
        let cases: [(&[&str], Binding); 10] = [
            (
                &["set-option", "-t", "$3", "@x", "1"],
                option(third.clone(), "@x", Some("1")),
            ),
            (&["set", "@x", "a b"], option(None, "@x", Some("a b"))),
            (&["set", "@x", ""], option(None, "@x", Some(""))),
            (&["set", "@x", "-1"], option(None, "@x", Some("-1"))),
            (&["set", "@x", "--"], option(None, "@x", Some("--"))),
            (&["set", "--", "@x", "1"], option(None, "@x", Some("1"))),
            (&["set", "-u", "@x"], option(None, "@x", None)),
            (&["set", "-ut", "$3", "@x"], option(third, "@x", None)),
            (
                &["set", "destroy-unattached", "on"],
                option(None, "destroy-unattached", Some("on")),
            ),
            (
                &["set", "-u", "destroy-unattached"],
                option(None, "destroy-unattached", None),
            ),
        ];
        for (line, binding) in cases {
            assert_eq!(parse_args(&words(line)), Ok(binding), "{line:?}");
        }
    }

    #[test]
    fn set_option_refuses_what_it_cannot_set() {
        let long = "v".repeat(1025);
        let hint = "(a user option is written @name)";
        let cases: [(&[&str], String); 11] = [
            (&["set-option"], "set-option needs NAME".into()),
            (&["set-option", "@x"], "set-option needs VALUE".into()),
            (
                &["set", "-u", "@x", "1"],
                "VALUE cannot be combined with -u for set-option".into(),
            ),
            (
                &["set", "@x", "a", "b"],
                "invalid argument \"b\" for set-option".into(),
            ),
            (
                &["set", "@x", "--", "-1"],
                "invalid argument \"-1\" for set-option".into(),
            ),
            (
                &["set", "-g", "@x", "1"],
                "unknown flag -g for set-option".into(),
            ),
            (
                &["set", "status"],
                format!("set-option cannot set \"status\" {hint}"),
            ),
            (
                &["set", "-u", "picker"],
                format!("set-option cannot set \"picker\" {hint}"),
            ),
            (
                &["set", "@x", long.as_str()],
                "the value of @x is longer than 1024 bytes".into(),
            ),
            (
                &["set", "destroy-unattached"],
                "set-option needs VALUE".into(),
            ),
            (
                &["set", "destroy-unattached", "yes"],
                "destroy-unattached must be on or off, not \"yes\"".into(),
            ),
        ];
        for (line, message) in cases {
            let error = parse_args(&words(line)).map_err(|error| error.to_string());
            assert_eq!(error, Err(message), "{line:?}");
        }
    }
}
