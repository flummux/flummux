//! The paste buffer commands: `set-buffer`, `delete-buffer` and
//! `paste-buffer`.

use super::super::scan::Scanned;
use super::super::{Binding, BufferBinding, PasteBinding};
use super::{CommandLineError, Spec, target};

/// The buffer `-b` names, if it is given.
fn buffer_name(scanned: &Scanned) -> Option<String> {
    scanned.value("-b").map(str::to_owned)
}

/// `set-buffer [-aw] [-b NAME] DATA`, or `set-buffer -n NEW [-b NAME]`,
/// which renames and so takes neither `DATA`, `-a` nor `-w`.
pub(super) fn build_set_buffer(
    spec: &Spec,
    scanned: &Scanned,
) -> Result<Binding, CommandLineError> {
    let name = buffer_name(scanned);
    let data = scanned.positional.first();
    let Some(new_name) = scanned.value("-n") else {
        return Ok(Binding::Buffer(BufferBinding::Set {
            name,
            text: data.ok_or_else(|| spec.needs("DATA"))?.clone(),
            append: scanned.has("-a"),
            clipboard: scanned.has("-w"),
        }));
    };
    scanned.one_of(spec.name, &["-n", "-a"])?;
    scanned.one_of(spec.name, &["-n", "-w"])?;
    if data.is_some() {
        return Err(CommandLineError::ConflictingFlags {
            command: spec.name,
            flag: "DATA",
            with: "-n",
        });
    }
    Ok(Binding::Buffer(BufferBinding::Rename {
        name,
        new_name: new_name.to_owned(),
    }))
}

/// `delete-buffer [-b NAME]`.
pub(super) fn build_delete_buffer(scanned: &Scanned) -> Binding {
    Binding::Buffer(BufferBinding::Delete(buffer_name(scanned)))
}

/// `paste-buffer [-dprS] [-b NAME] [-s SEP] [-t PANE]`: `-r` types each
/// linefeed as itself, `-s` as `SEP`, and `-S` types control characters as
/// they are.
pub(super) fn build_paste_buffer(
    spec: &Spec,
    scanned: &Scanned,
) -> Result<Binding, CommandLineError> {
    let separator = match scanned.one_of(spec.name, &["-r", "-s"])? {
        Some("-r") => Some("\n".to_owned()),
        _ => scanned.value("-s").map(str::to_owned),
    };
    Ok(Binding::Paste(PasteBinding {
        name: buffer_name(scanned),
        delete: scanned.has("-d"),
        bracket: scanned.has("-p"),
        separator,
        raw: scanned.has("-S"),
        target: target(scanned)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::parse_command;
    use crate::bindings::{Binding, BufferBinding, PaneRef, PasteBinding};
    use crate::model::PaneId;

    fn set(name: Option<&str>, text: &str, append: bool, clipboard: bool) -> Binding {
        Binding::Buffer(BufferBinding::Set {
            name: name.map(str::to_owned),
            text: text.to_owned(),
            append,
            clipboard,
        })
    }

    fn rename(name: Option<&str>, new_name: &str) -> Binding {
        Binding::Buffer(BufferBinding::Rename {
            name: name.map(str::to_owned),
            new_name: new_name.to_owned(),
        })
    }

    /// `paste-buffer` of `name` into the pane `target` names, each linefeed
    /// typed as `separator`, deleting, bracketing and keeping control
    /// characters as `-d`, `-p` and `-S` say.
    fn paste(
        name: Option<&str>,
        delete: bool,
        bracket: bool,
        separator: Option<&str>,
        target: Option<u32>,
        raw: bool,
    ) -> Binding {
        Binding::Paste(PasteBinding {
            name: name.map(str::to_owned),
            delete,
            bracket,
            separator: separator.map(str::to_owned),
            raw,
            target: target.map(|pane| PaneRef::Id(PaneId(pane))),
        })
    }

    #[test]
    fn buffer_command_lines_parse() {
        let cases = [
            (
                "set-buffer -a -b n text",
                set(Some("n"), "text", true, false),
            ),
            ("setb -w x", set(None, "x", false, true)),
            ("set-buffer ''", set(None, "", false, false)),
            ("set-buffer -- -x", set(None, "-x", false, false)),
            ("set-buffer -n new -b old", rename(Some("old"), "new")),
            ("setb -n new", rename(None, "new")),
            (
                "delete-buffer",
                Binding::Buffer(BufferBinding::Delete(None)),
            ),
            (
                "deleteb -b n",
                Binding::Buffer(BufferBinding::Delete(Some("n".into()))),
            ),
            ("list-buffers", Binding::Buffer(BufferBinding::List)),
            ("lsb", Binding::Buffer(BufferBinding::List)),
            ("paste-buffer", paste(None, false, false, None, None, false)),
            (
                "pasteb -dpr -b n -t %2",
                paste(Some("n"), true, true, Some("\n"), Some(2), false),
            ),
            (
                "paste-buffer -S",
                paste(None, false, false, None, None, true),
            ),
            (
                "pasteb -dprS -b n -t %2",
                paste(Some("n"), true, true, Some("\n"), Some(2), true),
            ),
            (
                "paste-buffer -s ', '",
                paste(None, false, false, Some(", "), None, false),
            ),
        ];
        for (line, binding) in cases {
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
    }

    #[test]
    fn conflicting_buffer_flags_are_errors() {
        let cases = [
            (
                "set-buffer -n a text",
                "DATA cannot be combined with -n for set-buffer",
            ),
            (
                "set-buffer -n a -a",
                "-a cannot be combined with -n for set-buffer",
            ),
            (
                "set-buffer -w -n a",
                "-n cannot be combined with -w for set-buffer",
            ),
            (
                "paste-buffer -r -s x",
                "-s cannot be combined with -r for paste-buffer",
            ),
            ("set-buffer", "set-buffer needs DATA"),
            ("set-buffer -a", "set-buffer needs DATA"),
            ("set-buffer -w -b n", "set-buffer needs DATA"),
            ("set-buffer a b", "invalid argument \"b\" for set-buffer"),
            ("list-buffers -F x", "unknown flag -F for list-buffers"),
            (
                "delete-buffer x",
                "invalid argument \"x\" for delete-buffer",
            ),
        ];
        for (line, message) in cases {
            let error = parse_command(line).map_err(|e| e.to_string());
            assert_eq!(error, Err(message.to_owned()), "{line:?}");
        }
    }
}
