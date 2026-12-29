//! The modifiers of a `#{…:NAME}`: `s/PATTERN/REPLACEMENT/FLAGS`, `=N`,
//! `=-N`, `pN`, `p-N` and `t/r`, alone or in a chain joined by `;`.

use super::super::FormatError;
use super::super::fit::Fit;
use super::super::substitute::{Argument, Part, Substitution};
use super::{
    Node, Rules, TopLevel, closing, push_literal, push_text, user_option_named, variable_named,
};

/// What the modifiers of one `#{…}` do to its value: the age first, then the
/// substitutions, then the cut, then the padding, whatever the order they are
/// written in, as in tmux.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::format) struct Modifiers {
    /// Whether the value, a time, becomes how long ago it was, before all
    /// else.
    pub(in crate::format) age: bool,
    /// Each `s`, in the order they run.
    pub(in crate::format) substitutions: Vec<Substitution>,
    /// The last `=N` or `=-N`.
    pub(in crate::format) cut: Option<Fit>,
    /// The last `pN` or `p-N`.
    pub(in crate::format) pad: Option<Fit>,
}

/// How a modifier starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// `=`.
    Cut,
    /// `p`, before a digit or a `-`.
    Pad,
    /// `s` and this delimiter.
    Substitute(u8),
    /// `t/r`, before a `:` or a `;`.
    Age,
}

impl Start {
    /// How `text` starts a modifier, and the text after that; `None` when it
    /// starts none.
    fn of<'t>(text: &'t str, rules: Rules<'_>) -> Option<(Start, &'t str)> {
        match text.as_bytes() {
            [b'=', ..] => Some((Start::Cut, &text[1..])),
            [b'p', b'-' | b'0'..=b'9', ..] => Some((Start::Pad, &text[1..])),
            &[b's', delimiter, ..] if is_delimiter(delimiter, rules) => {
                Some((Start::Substitute(delimiter), &text[2..]))
            }
            [b't', b'/', b'r', b':' | b';', ..] => Some((Start::Age, &text[3..])),
            _ => None,
        }
    }
}

/// Whether `byte` can follow an `s` as its delimiter: ASCII punctuation that
/// the format does not read as something else before the `s` does.
fn is_delimiter(byte: u8, rules: Rules<'_>) -> bool {
    byte.is_ascii_punctuation()
        && match byte {
            b'-' | b':' | b';' | b'#' => false,
            b'$' => rules.environment.is_none(),
            b'%' => !rules.status,
            _ => true,
        }
}

/// Parses the `body` of a `#{body}` that starts with a modifier, or gives
/// `None` when it starts with none.
pub(super) fn parse(body: &str, rules: Rules<'_>) -> Option<Result<Node, FormatError>> {
    let rest = body.strip_prefix(';').unwrap_or(body);
    Start::of(rest, rules)?;
    let chain = Chain {
        body,
        rest,
        rules,
        modifiers: Modifiers::default(),
    };
    Some(chain.parse())
}

/// A chain of modifiers, as it is read.
struct Chain<'t, 'e> {
    /// The text between the braces, which errors show.
    body: &'t str,
    /// The part of it that is not read yet.
    rest: &'t str,
    /// What the format may hold.
    rules: Rules<'e>,
    /// The modifiers read.
    modifiers: Modifiers,
}

impl Chain<'_, '_> {
    /// Reads each modifier and the name after the last.
    fn parse(mut self) -> Result<Node, FormatError> {
        loop {
            let (start, rest) =
                Start::of(self.rest, self.rules).ok_or_else(|| self.unsupported())?;
            self.rest = rest;
            match start {
                Start::Cut => {
                    self.modifiers.cut = Some(self.fitted(Fit::First, Fit::Last)?);
                }
                Start::Pad => {
                    self.modifiers.pad = Some(self.fitted(Fit::PadRight, Fit::PadLeft)?);
                }
                Start::Substitute(delimiter) => {
                    let substitution = self.substitution(delimiter)?;
                    self.modifiers.substitutions.push(substitution);
                }
                Start::Age => self.modifiers.age = true,
            }
            let next = self.rest.strip_prefix(';');
            if let Some(name) = next.unwrap_or(self.rest).strip_prefix(':') {
                let inner = Box::new(self.named(name)?);
                return Ok(Node::Modified {
                    modifiers: self.modifiers,
                    inner,
                });
            }
            self.rest = next.ok_or_else(|| self.unsupported())?;
        }
    }

    /// The whole `#{…}`.
    fn whole(&self) -> String {
        format!("#{{{}}}", self.body)
    }

    /// The error for a chain that is not one this engine has.
    fn unsupported(&self) -> FormatError {
        FormatError::Unsupported(self.whole())
    }

    /// The variable or the user option `name`, whose value is modified.
    fn named(&self, name: &str) -> Result<Node, FormatError> {
        if let Some(user) = name.strip_prefix('@') {
            return user_option_named(user).map(Node::User);
        }
        variable_named(name, self.rules)
            .map(Node::Variable)
            .map_err(|error| match error {
                FormatError::Unsupported(_) => self.unsupported(),
                other => other,
            })
    }

    /// Reads the width of a cut or a padding: `plain` for an `N`,
    /// `negative` for a `-N`.
    fn fitted(
        &mut self,
        plain: fn(u16) -> Fit,
        negative: fn(u16) -> Fit,
    ) -> Result<Fit, FormatError> {
        let (fit, rest) = self
            .rest
            .strip_prefix('-')
            .map_or((plain, self.rest), |rest| (negative, rest));
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (digits, rest) = rest.split_at(digits);
        if digits.is_empty() || !rest.starts_with([':', ';']) {
            return Err(self.unsupported());
        }
        self.rest = rest;
        match digits.parse() {
            Ok(width) if width > 0 => Ok(fit(width)),
            _ => Err(FormatError::Width(self.whole())),
        }
    }

    /// Reads the `PATTERN/REPLACEMENT/FLAGS` of an `s` with this
    /// `delimiter`. An error in the two texts comes before one in the flags,
    /// since a delimiter that the pattern holds too leaves odd flags.
    fn substitution(&mut self, delimiter: u8) -> Result<Substitution, FormatError> {
        let end = closing(self.rest, delimiter, self.rules).ok_or_else(|| self.unsupported())?;
        let pattern = argument(&self.rest[..end], delimiter, self.rules)?;
        let rest = &self.rest[end + 1..];
        let (end, last) =
            replacement_end(rest, delimiter, self.rules).ok_or_else(|| self.unsupported())?;
        let replacement = argument(&rest[..end], last, self.rules)?;
        if last != delimiter {
            if end == 0 {
                return Err(self.unsupported());
            }
            self.rest = &rest[end..];
            return Substitution::new(&pattern, &replacement, false);
        }
        let rest = &rest[end + 1..];
        let (flags, rest) = rest.split_at(rest.find([':', ';']).unwrap_or(rest.len()));
        let (ignore_case, flags) = flags
            .strip_prefix('i')
            .map_or((false, flags), |flags| (true, flags));
        let substitution = Substitution::new(&pattern, &replacement, ignore_case)?;
        if !flags
            .strip_prefix(char::from(delimiter))
            .unwrap_or(flags)
            .is_empty()
        {
            return Err(self.unsupported());
        }
        self.rest = rest;
        Ok(substitution)
    }
}

/// Where the replacement that starts `text` ends and the character that ends
/// it: the first `delimiter`, `:` or `;`, but not the `:` of a `#:`, which
/// only here is an escape.
fn replacement_end(text: &str, delimiter: u8, rules: Rules<'_>) -> Option<(usize, u8)> {
    let mut escaped = None;
    TopLevel::new(text, rules).find(|&(at, byte)| {
        let ends = byte == delimiter || byte == b';' || (byte == b':' && escaped != Some(at));
        escaped = (byte == b'#').then_some(at + 1);
        ends
    })
}

/// The pattern or the replacement `written`, which the ASCII
/// character `next` ends.
///
/// # Errors
///
/// [`FormatError::NotFixed`] if it holds anything but text, escapes and
/// environment variables.
fn argument<'t>(written: &'t str, next: u8, rules: Rules<'_>) -> Result<Argument<'t>, FormatError> {
    let not_fixed = || FormatError::NotFixed(written.to_owned());
    let mut nodes = Vec::new();
    let mut rest = written;
    while let Some((text, after)) = rest.split_once('#') {
        push_text(&mut nodes, text, Some('#'), rules)?;
        if !after.starts_with(['#', ',', '}', ':']) {
            return Err(not_fixed());
        }
        let (escaped, after) = after.split_at(1);
        push_literal(&mut nodes, escaped);
        rest = after;
    }
    push_text(&mut nodes, rest, Some(char::from(next)), rules)?;
    let parts = nodes
        .into_iter()
        .map(|node| match node {
            Node::Literal(text) => Ok(Part::Own(text)),
            Node::Environment(value) => Ok(Part::Value(value)),
            _ => Err(not_fixed()),
        })
        .collect::<Result<_, _>>()?;
    Ok(Argument { written, parts })
}
