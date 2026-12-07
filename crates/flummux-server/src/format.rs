//! The `-F` format engine: text with `#{name}` variables, for listings.
//!
//! A format is plain text with variables written `#{name}`, where `name` is
//! one of [`Variable::ALL`], and `##` for a literal `#`. Everything else is
//! literal and written as it is. Conditionals, modifiers, `#(command)` and
//! tmux's one-letter shortcuts are errors that name what is not supported,
//! never silently empty.
//!
//! # Escaping
//!
//! In an expanded value, each control character (`char::is_control`: C0, DEL
//! and C1) is written as `\ooo`, the octal of each of its UTF-8 bytes, and a
//! backslash is written as `\134`, so that a script can tell an escape from
//! a value that holds backslash and digits. Nothing else is changed, and the
//! format's own text is never escaped (the user wrote it). A listing goes to a terminal, where a control character
//! would act as an escape sequence, or to a script, where a newline would
//! split one row in two. Session names cannot hold control characters and
//! window names are already cut to visible characters, but a pane's
//! foreground command is the kernel's copy of a name any program can set,
//! and renames and pane titles add more outside text. Escaping in the engine
//! covers them all. Values with no outside text (numbers, ids) are written
//! as they are.

use std::borrow::Cow;

mod fields;

/// The longest format, in bytes.
pub(crate) const MAX_FORMAT_BYTES: usize = 1024;

/// What one row of a listing describes, from the widest object to the
/// narrowest. A variable's scope is the object it describes, and a row
/// answers the variables of its own scope and of every wider one: a session
/// variable is answered by every row, a window variable by window and pane
/// rows, a pane variable by pane rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    /// A session.
    Session,
    /// A window.
    Window,
    /// A pane.
    Pane,
}

/// Declares [`Variable`] with its names and scopes in one table.
macro_rules! variables {
    ($($variant:ident => $name:literal, $scope:ident;)*) => {
        /// A variable a format can name.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Variable {
            $(#[doc = concat!("`", $name, "`.")] $variant,)*
        }

        impl Variable {
            /// Every variable.
            pub(crate) const ALL: [Variable; [$(Variable::$variant),*].len()] =
                [$(Variable::$variant),*];

            /// The name written between `#{` and `}`.
            pub(crate) fn name(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }

            /// The object a variable describes.
            pub(crate) fn scope(self) -> Scope {
                match self { $(Self::$variant => Scope::$scope,)* }
            }
        }
    };
}

variables! {
    SessionName => "session_name", Session;
    SessionId => "session_id", Session;
    SessionWindows => "session_windows", Session;
    SessionAttached => "session_attached", Session;
    WindowIndex => "window_index", Window;
    WindowId => "window_id", Window;
    WindowName => "window_name", Window;
    WindowActive => "window_active", Window;
    WindowFlags => "window_flags", Window;
    WindowPanes => "window_panes", Window;
    WindowWidth => "window_width", Window;
    WindowHeight => "window_height", Window;
    WindowZoomedFlag => "window_zoomed_flag", Window;
    PaneId => "pane_id", Pane;
    PaneIndex => "pane_index", Pane;
    PaneActive => "pane_active", Pane;
    PaneWidth => "pane_width", Pane;
    PaneHeight => "pane_height", Pane;
    PaneCurrentCommand => "pane_current_command", Pane;
    PanePid => "pane_pid", Pane;
    PaneTitle => "pane_title", Pane;
    HistorySize => "history_size", Pane;
}

impl Variable {
    /// The variable called `name`, if there is one.
    pub(crate) fn from_name(name: &str) -> Option<Variable> {
        Self::ALL
            .into_iter()
            .find(|variable| variable.name() == name)
    }
}

/// A variable's value for one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value<'a> {
    /// Text, which may hold outside characters and is escaped.
    Text(Cow<'a, str>),
    /// A number, written in decimal.
    Number(u64),
}

/// A row that can answer variables.
pub(crate) trait Fields {
    /// The value of `var`, or `None` when the row cannot give one (a pane
    /// whose command or process id is unknown, or a variable of a narrower
    /// row than this one). An absent value expands to nothing.
    fn value(&self, var: Variable) -> Option<Value<'_>>;
}

/// Why a format was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum FormatError {
    /// The format is longer than [`MAX_FORMAT_BYTES`]; it is this many bytes.
    #[error("format too long: {0} bytes, at most {MAX_FORMAT_BYTES}")]
    TooLong(usize),
    /// A `#{` has no closing `}`.
    #[error("unclosed #{{ in format")]
    Unclosed,
    /// A `#{name}` names no variable.
    #[error("unknown format variable: {0}")]
    Unknown(String),
    /// A construct of tmux's formats that this engine does not have.
    #[error("not supported in a format: {0}")]
    Unsupported(String),
    /// The format ends with a single `#`.
    #[error("format ends with a lone #; write ## for a #")]
    LoneHash,
    /// A variable of a narrower object than the command's rows.
    #[error("format variable {name} is not available in {command}")]
    OutOfScope {
        /// The variable's name.
        name: &'static str,
        /// The command whose rows cannot answer it.
        command: &'static str,
    },
}

/// One piece of a parsed format.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// Text written as it is.
    Literal(String),
    /// A variable, replaced by its escaped value.
    Variable(Variable),
}

/// A parsed format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Format {
    parts: Vec<Part>,
}

impl Format {
    /// Parses `text` for a command that lists rows of `scope`. `command` is
    /// named in the error for a variable its rows cannot answer.
    pub(crate) fn parse(
        text: &str,
        scope: Scope,
        command: &'static str,
    ) -> Result<Format, FormatError> {
        if text.len() > MAX_FORMAT_BYTES {
            return Err(FormatError::TooLong(text.len()));
        }
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('#') {
            literal.push_str(&rest[..at]);
            let mut chars = rest[at + 1..].chars();
            match chars.next() {
                None => return Err(FormatError::LoneHash),
                Some('#') => {
                    literal.push('#');
                    rest = chars.as_str();
                }
                Some('{') => {
                    let body = chars.as_str();
                    let end = body.find('}').ok_or(FormatError::Unclosed)?;
                    let variable = variable_named(&body[..end], scope, command)?;
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    parts.push(Part::Variable(variable));
                    rest = &body[end + 1..];
                }
                Some('(') => return Err(FormatError::Unsupported("#(".into())),
                Some(other) => return Err(FormatError::Unsupported(format!("#{other}"))),
            }
        }
        literal.push_str(rest);
        if !literal.is_empty() {
            parts.push(Part::Literal(literal));
        }
        Ok(Format { parts })
    }

    /// Whether the format names `variable`.
    pub(crate) fn uses(&self, variable: Variable) -> bool {
        self.parts.contains(&Part::Variable(variable))
    }

    /// Writes the format for `row` to `out`.
    pub(crate) fn expand(&self, row: &impl Fields, out: &mut String) {
        for part in &self.parts {
            match part {
                Part::Literal(text) => out.push_str(text),
                Part::Variable(variable) => match row.value(*variable) {
                    Some(Value::Text(text)) => push_escaped(out, &text),
                    Some(Value::Number(number)) => out.push_str(&number.to_string()),
                    None => {}
                },
            }
        }
    }
}

/// The variable a `#{...}` holds, whose `body` is the text between the braces.
fn variable_named(
    body: &str,
    scope: Scope,
    command: &'static str,
) -> Result<Variable, FormatError> {
    let is_name = !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !is_name {
        return Err(FormatError::Unsupported(format!("#{{{body}}}")));
    }
    let variable = Variable::from_name(body).ok_or_else(|| FormatError::Unknown(body.into()))?;
    if variable.scope() > scope {
        return Err(FormatError::OutOfScope {
            name: variable.name(),
            command,
        });
    }
    Ok(variable)
}

/// Writes `byte` as a backslash and three octal digits.
fn push_octal(out: &mut String, byte: u8) {
    out.push('\\');
    for shift in [6, 3, 0] {
        out.push(char::from(b'0' + (byte >> shift & 0o7)));
    }
}

/// Writes `text` with each control character and backslash as the octal of
/// its bytes.
fn push_escaped(out: &mut String, text: &str) {
    let mut buffer = [0; 4];
    for ch in text.chars() {
        if ch == '\\' || ch.is_control() {
            for byte in ch.encode_utf8(&mut buffer).bytes() {
                push_octal(out, byte);
            }
        } else {
            out.push(ch);
        }
    }
}
#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::*;
    use crate::command::{PaneRow, SessionRow, WindowRow};
    use crate::model::{PaneId, SessionId, WindowId};

    fn sample() -> PaneRow {
        PaneRow {
            window: WindowRow {
                session: SessionRow {
                    id: SessionId(1),
                    name: "work".into(),
                    windows: 2,
                    attached: 1,
                },
                id: WindowId(3),
                index: 2,
                name: "vim".into(),
                active: true,
                last: false,
                zoomed: true,
                panes: 3,
                size: Size { cols: 80, rows: 24 },
            },
            id: PaneId(5),
            index: 1,
            active: true,
            size: Size { cols: 40, rows: 23 },
            command: Some("vim".into()),
            pid: Some(4242),
            history: 7,
            title: "t\x1b".into(),
            owner: None,
        }
    }

    fn expand(text: &str, scope: Scope) -> Result<String, FormatError> {
        let format = Format::parse(text, scope, "list-panes")?;
        let mut out = String::new();
        format.expand(&sample(), &mut out);
        Ok(out)
    }

    #[test]
    fn variables_expand() {
        assert_eq!(
            expand(
                "#{session_name}:#{window_index}.#{pane_index} #{pane_id}",
                Scope::Pane
            ),
            Ok("work:2.1 %5".into())
        );
    }

    #[test]
    fn a_format_uses_only_the_variables_it_names() {
        let format = Format::parse("#{pane_id} pane_pid ##{pane_index}", Scope::Pane, "x");
        let format = format.unwrap();
        assert!(format.uses(Variable::PaneId));
        assert!(
            !format.uses(Variable::PanePid),
            "literal text is no variable"
        );
        assert!(!format.uses(Variable::PaneIndex), "## is a literal #");
    }

    #[test]
    fn every_variable_has_its_value() {
        let expected = [
            ("session_name", "work"),
            ("session_id", "$1"),
            ("session_windows", "2"),
            ("session_attached", "1"),
            ("window_index", "2"),
            ("window_id", "@3"),
            ("window_name", "vim"),
            ("window_active", "1"),
            ("window_flags", "*Z"),
            ("window_panes", "3"),
            ("window_width", "80"),
            ("window_height", "24"),
            ("window_zoomed_flag", "1"),
            ("pane_id", "%5"),
            ("pane_index", "1"),
            ("pane_active", "1"),
            ("pane_width", "40"),
            ("pane_height", "23"),
            ("pane_current_command", "vim"),
            ("pane_pid", "4242"),
            ("pane_title", "t\\033"),
            ("history_size", "7"),
        ];
        assert_eq!(expected.len(), Variable::ALL.len());
        for (name, value) in expected {
            assert_eq!(
                expand(&format!("#{{{name}}}"), Scope::Pane),
                Ok(value.into()),
                "{name}"
            );
        }
    }

    #[test]
    fn a_double_hash_is_one_hash() {
        assert_eq!(
            expand("##{session_name} 100##", Scope::Session),
            Ok("#{session_name} 100#".into())
        );
    }

    #[test]
    fn what_is_not_supported_is_named() {
        let error = |text: &str| expand(text, Scope::Pane).unwrap_err().to_string();
        assert_eq!(error("a#{session_name"), "unclosed #{ in format");
        assert_eq!(error("#{nope}"), "unknown format variable: nope");
        assert_eq!(
            error("#{?pane_active,a,b}"),
            "not supported in a format: #{?pane_active,a,b}"
        );
        assert_eq!(
            error("#{=5:session_name}"),
            "not supported in a format: #{=5:session_name}"
        );
        assert_eq!(error("#{}"), "not supported in a format: #{}");
        assert_eq!(error("#(date)"), "not supported in a format: #(");
        assert_eq!(error("#S"), "not supported in a format: #S");
        assert_eq!(error("50#"), "format ends with a lone #; write ## for a #");
    }

    #[test]
    fn a_variable_the_listing_cannot_answer_is_refused() {
        let parsed = Format::parse("#{pane_id}", Scope::Session, "list-sessions");
        assert_eq!(
            parsed.unwrap_err().to_string(),
            "format variable pane_id is not available in list-sessions"
        );
        assert!(Format::parse("#{session_name}", Scope::Pane, "list-panes").is_ok());
    }

    #[test]
    fn a_window_variable_is_refused_in_list_sessions() {
        let parsed = Format::parse("#{window_name}", Scope::Session, "list-sessions");
        assert_eq!(
            parsed.unwrap_err().to_string(),
            "format variable window_name is not available in list-sessions"
        );
        assert!(Format::parse("#{window_name}", Scope::Window, "list-windows").is_ok());
    }

    #[test]
    fn a_format_is_bounded() {
        let longest = "x".repeat(MAX_FORMAT_BYTES);
        assert!(Format::parse(&longest, Scope::Session, "list-sessions").is_ok());
        let longer = "x".repeat(MAX_FORMAT_BYTES + 1);
        assert_eq!(
            Format::parse(&longer, Scope::Session, "list-sessions")
                .unwrap_err()
                .to_string(),
            "format too long: 1025 bytes, at most 1024"
        );
    }

    #[test]
    fn control_characters_in_values_are_escaped() {
        let mut row = sample();
        row.command = Some("a\x1b[31mb\nc\u{9b}d\\012é".into());
        let mut out = String::new();
        Format::parse("#{pane_current_command}", Scope::Pane, "list-panes")
            .unwrap()
            .expand(&row, &mut out);
        assert_eq!(out, "a\\033[31mb\\012c\\302\\233d\\134012é");
    }

    #[test]
    fn literal_text_is_not_escaped() {
        assert_eq!(expand("a\tb", Scope::Session), Ok("a\tb".into()));
    }

    #[test]
    fn values_a_pane_cannot_give_are_empty() {
        let mut row = sample();
        (row.command, row.pid) = (None, None);
        let mut out = String::new();
        Format::parse(
            "[#{pane_current_command}][#{pane_pid}]",
            Scope::Pane,
            "list-panes",
        )
        .unwrap()
        .expand(&row, &mut out);
        assert_eq!(out, "[][]");
    }

    #[test]
    fn a_window_that_is_last_and_not_active_is_flagged() {
        let mut row = sample();
        (row.window.active, row.window.last, row.window.zoomed) = (false, true, false);
        let mut out = String::new();
        Format::parse("#{window_flags}", Scope::Pane, "list-panes")
            .unwrap()
            .expand(&row, &mut out);
        assert_eq!(out, "-");
    }

    #[test]
    fn no_short_string_panics_the_parser() {
        const ALPHABET: [char; 11] = ['#', '{', '}', '?', '=', '(', ')', ':', ',', 'a', '_'];
        const LONGEST: usize = 5;
        let mut count = 0;
        let mut level = vec![String::new()];
        for length in 0..=LONGEST {
            for text in &level {
                count += 1;
                let _ = Format::parse(text, Scope::Pane, "list-panes");
            }
            if length < LONGEST {
                level = level
                    .iter()
                    .flat_map(|prefix| ALPHABET.iter().map(move |c| format!("{prefix}{c}")))
                    .collect();
            }
        }
        assert_eq!(count, 1 + 11 + 121 + 1331 + 14641 + 161_051);
    }
}
