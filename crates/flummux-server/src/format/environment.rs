//! Environment variables in the formats of the configuration: the variables
//! a format may name, and the one reader of `$NAME`, `${NAME}` and `$$`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::sync::Arc;

use super::FormatError;
use super::parse::parens;

/// The environment variables that the formats of a configuration may name.
/// It can hold secrets, so its `Debug` prints only how many it holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Environment(Arc<BTreeMap<String, String>>);

impl Environment {
    /// The value of the variable `name`, if it is set.
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// `text` with each reference replaced by its variable's value, by
    /// nothing when that is not set, and each `$$` by a `$`.
    ///
    /// # Errors
    ///
    /// As [`pieces`].
    pub(super) fn substitute(&self, text: &str) -> Result<String, FormatError> {
        let value = |piece| match piece {
            Piece::Text(text) => text,
            Piece::Variable(name) => self.get(name).unwrap_or_default(),
        };
        Ok(pieces(text)?.into_iter().map(value).collect())
    }
}

impl<K: Into<OsString>, V: Into<OsString>> FromIterator<(K, V)> for Environment {
    /// The environment that holds `variables`, except those whose name or
    /// value is not UTF-8, which count as unset.
    fn from_iter<I: IntoIterator<Item = (K, V)>>(variables: I) -> Environment {
        let text = |text: OsString| text.into_string().ok();
        Environment(Arc::new(
            variables
                .into_iter()
                .filter_map(|(name, value)| Some((text(name.into())?, text(value.into())?)))
                .collect(),
        ))
    }
}

impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Environment({} variables)", self.0.len())
    }
}

/// The environment a configuration is read in, and what its formats warn
/// about.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    /// The variables the formats may name.
    environment: Environment,
    /// A warning for each variable that is not set, in the order they are
    /// met.
    warnings: Vec<String>,
}

impl Reading {
    /// The reading of a configuration in `environment`, with no warning yet.
    pub(crate) fn new(environment: &Environment) -> Reading {
        Reading {
            environment: environment.clone(),
            warnings: Vec::new(),
        }
    }

    /// The variables the formats may name.
    pub(crate) fn environment(&self) -> &Environment {
        &self.environment
    }

    /// Warns, once each, of the variables that the format `text`, set at
    /// `at`, names and the environment does not hold.
    pub(crate) fn note_unset(&mut self, at: &str, text: &str) {
        for piece in pieces(text).unwrap_or_default() {
            let Piece::Variable(name) = piece else {
                continue;
            };
            if self.environment.get(name).is_some() {
                continue;
            }
            let warning = format!("{at}: environment variable {name} is not set");
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
    }

    /// The warnings, one for each variable and place.
    pub(crate) fn into_warnings(self) -> Vec<String> {
        self.warnings
    }
}

/// One piece of a text that may hold references.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Piece<'t> {
    /// Text of the format itself.
    Text(&'t str),
    /// A reference to the variable of this name.
    Variable(&'t str),
}

/// The pieces of `text`, in order; each complete `#(…)` is text. Every piece
/// after the first starts at a `$` or follows a piece that did.
///
/// # Errors
///
/// [`FormatError::BadReference`] at the first `${` outside a `#(…)` that is
/// not a whole `${NAME}`.
pub(super) fn pieces(text: &str) -> Result<Vec<Piece<'_>>, FormatError> {
    let bytes = text.as_bytes();
    let mut ends = None;
    let mut pieces = Vec::new();
    let (mut start, mut at) = (0, 0);
    while let Some(offset) = text[at..].find(['#', '$']) {
        at += offset;
        if bytes[at] == b'#' {
            at = match bytes.get(at + 1) {
                Some(b'#') => at + 2,
                Some(b'(') => ends.get_or_insert_with(|| parens::ends(bytes))[at + 1]
                    .map_or(at + 1, |close| close + 1),
                _ => at + 1,
            };
            continue;
        }
        if start < at {
            pieces.push(Piece::Text(&text[start..at]));
        }
        let (piece, length) = dollar(&text[at..])?;
        pieces.push(piece);
        at += length;
        start = at;
    }
    if start < text.len() {
        pieces.push(Piece::Text(&text[start..]));
    }
    Ok(pieces)
}

/// What the `$` that starts `text` begins, and how many bytes it takes: a
/// reference, the escape `$$`, or nothing, when the `$` is plain text.
///
/// # Errors
///
/// [`FormatError::BadReference`] for a `${` that is not a whole `${NAME}`.
pub(super) fn dollar(text: &str) -> Result<(Piece<'_>, usize), FormatError> {
    let after = &text[1..];
    if after.starts_with('$') {
        return Ok((Piece::Text(&text[..1]), 2));
    }
    if let Some(braced) = after.strip_prefix('{') {
        let name = &braced[..name_length(braced)];
        if !name.is_empty() && braced[name.len()..].starts_with('}') {
            return Ok((Piece::Variable(name), name.len() + "${}".len()));
        }
        let end = text.find('}').map_or(text.len(), |close| close + 1);
        return Err(FormatError::BadReference(text[..end].to_owned()));
    }
    Ok(match name_length(after) {
        0 => (Piece::Text(&text[..1]), 1),
        length => (Piece::Variable(&after[..length]), 1 + length),
    })
}

/// The length of the variable name that starts `text`: a letter or `_`, then
/// letters, digits and `_`, all ASCII. It is 0 when no name does.
fn name_length(text: &str) -> usize {
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        return 0;
    }
    text.bytes()
        .take_while(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
        .count()
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    #[test]
    fn a_dollar_starts_a_reference_an_escape_or_nothing() {
        use Piece::{Text, Variable};
        let cases = [
            ("$HOME/x", (Variable("HOME"), 5)),
            ("$_a1-b", (Variable("_a1"), 4)),
            ("${HOME}x", (Variable("HOME"), 7)),
            ("$$HOME", (Text("$"), 2)),
            ("$", (Text("$"), 1)),
            ("$1", (Text("$"), 1)),
            ("$)", (Text("$"), 1)),
            ("$é", (Text("$"), 1)),
        ];
        for (text, expected) in cases {
            assert_eq!(dollar(text), Ok(expected), "{text}");
        }
    }

    #[test]
    fn a_brace_that_holds_no_name_is_an_error_naming_it() {
        for (text, named) in [
            ("a${NAME:-x}b", "${NAME:-x}"),
            ("${}", "${}"),
            ("${1}", "${1}"),
            ("a${NAME", "${NAME"),
        ] {
            assert_eq!(
                pieces(text),
                Err(FormatError::BadReference(named.into())),
                "{text}"
            );
        }
        assert_eq!(
            FormatError::BadReference("${}".into()).to_string(),
            "invalid environment variable ${}: write ${NAME}, or $$ for a $"
        );
    }

    /// The variables `text` names.
    fn named(text: &str) -> Vec<&str> {
        let pieces = pieces(text).unwrap();
        pieces
            .into_iter()
            .filter_map(|piece| match piece {
                Piece::Variable(name) => Some(name),
                Piece::Text(_) => None,
            })
            .collect()
    }

    #[test]
    fn a_command_holds_no_reference() {
        assert_eq!(named("$A#(echo $B ${C:-x} (a) $$)$D"), ["A", "D"]);
        assert_eq!(named("##(echo $B)"), ["B"]);
        assert_eq!(named("#(echo $B"), ["B"]);
    }

    #[test]
    fn an_environment_shows_no_name_or_value_and_drops_what_is_not_utf_8() {
        let bad = OsString::from_vec(vec![0xff]);
        let environment: Environment = [("TOKEN", OsString::from("secret")), ("BAD", bad)]
            .into_iter()
            .collect();
        assert_eq!(environment.get("TOKEN"), Some("secret"));
        assert_eq!(environment.get("BAD"), None);
        assert_eq!(format!("{environment:?}"), "Environment(1 variables)");
    }
}
