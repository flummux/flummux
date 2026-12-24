//! The `s/PATTERN/REPLACEMENT/` modifier: every match of a regular
//! expression in a value replaced, within the [`Limits`] of an expansion.

use std::ops::Range;

use regex_lite::{Captures, Regex, RegexBuilder};

use super::expand::Limits;
use super::merge;
use super::{ExpandError, FormatError};

/// The bytes of a compiled pattern that a step pays for, for each byte
/// searched.
const STEP_BYTES: usize = 256;

/// The most a compiled pattern takes, in units of [`STEP_BYTES`].
const MAX_SIZE: usize = 32;

/// The groups that cost a search as much again as the size of the pattern:
/// for each state it is in, `regex-lite` copies where every group starts and
/// ends, whether the group can match or not.
const SIZE_GROUPS: usize = 16;

/// The longest value searched, in bytes: Linux's longest path.
pub(super) const MAX_VALUE_BYTES: usize = 4096;

/// Part of a pattern or a replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Part {
    /// Text of the format itself.
    Own(String),
    /// The value of an environment variable.
    Value(String),
}

/// A pattern or a replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Argument<'t> {
    /// The text as the format writes it, which errors show.
    pub(super) written: &'t str,
    /// What the text is made of, its escapes read.
    pub(super) parts: Vec<Part>,
}

impl Argument<'_> {
    /// The text of the parts together, with what `stand_in` gives for the
    /// index and the text of each value in its place.
    fn source(&self, stand_in: impl Fn(usize, &str) -> String) -> String {
        self.parts
            .iter()
            .enumerate()
            .map(|(at, part)| match part {
                Part::Own(text) => text.clone(),
                Part::Value(value) => stand_in(at, value),
            })
            .collect()
    }

    /// The indices of the values among the parts.
    fn values(&self) -> impl Iterator<Item = usize> {
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, part)| matches!(part, Part::Value(_)))
            .map(|(at, _)| at)
    }

    /// Whether the text of every part is empty.
    fn is_empty(&self) -> bool {
        self.source(|_, value| value.to_owned()).is_empty()
    }
}

/// A compiled pattern and what replaces each of its matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Substitution {
    /// What is searched for.
    pattern: Pattern,
    /// What is written for a match, in order.
    replacement: Vec<Insert>,
}

/// What a substitution searches for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pattern {
    /// Nothing: an empty pattern changes no value, as in tmux.
    Empty,
    /// The matches of a regular expression.
    Compiled(Compiled),
    /// Nothing can be: the values of environment variables make the pattern
    /// too large. The format still loads, since whether it does never
    /// depends on a value.
    TooLarge,
}

impl Pattern {
    /// Compiles `written`, each environment variable's value in it as
    /// literal text, and gives how many groups it has, the whole match
    /// included.
    ///
    /// # Errors
    ///
    /// [`FormatError::Pattern`] if it does not compile or is too large as
    /// the format writes it, and those of [`groups_around_values`].
    fn new(written: &Argument<'_>, ignore_case: bool) -> Result<(Pattern, usize), FormatError> {
        let groups = match written.values().next() {
            Some(_) => Some(groups_around_values(written, ignore_case)?),
            None => None,
        };
        if written.is_empty() {
            return Ok((Pattern::Empty, groups.unwrap_or(1)));
        }
        let source = written.source(|_, value| literal(value));
        match (Compiled::new(&source, ignore_case), groups) {
            (Ok(compiled), groups) => {
                let groups = groups.unwrap_or_else(|| compiled.regex.captures_len());
                Ok((Pattern::Compiled(compiled), groups))
            }
            (Err(_), Some(groups)) => Ok((Pattern::TooLarge, groups)),
            (Err(error), None) => Err(invalid(written, &error)),
        }
    }
}

/// The error for the pattern `written`, which `regex-lite` refuses with
/// `error`.
fn invalid(written: &Argument<'_>, error: &regex_lite::Error) -> FormatError {
    FormatError::Pattern {
        pattern: written.written.to_owned(),
        reason: error.to_string(),
    }
}

/// How many groups the pattern `written`, which names environment
/// variables, has, the whole match included. It looks at no variable's
/// value, only at where the values stand, by compiling the pattern with
/// other text in their places:
///
/// - `-` is one plain character everywhere, so what this refuses is wrong
///   whatever the values are.
/// - `(` is a plain character after a `\` that escapes it and inside `[…]`,
///   where a value could not be literal text; anywhere else it opens a group
///   that nothing closes. So a pattern that compiles with it is refused.
/// - `(?:)` is what an empty value gives. This refuses a value inside the
///   flags of a group, `(?i${NAME}s)`, which the other two let through.
///
/// # Errors
///
/// [`FormatError::Pattern`] if the pattern is wrong or too large whatever
/// the values are, and [`FormatError::Reference`] if one of them cannot be
/// literal text.
fn groups_around_values(written: &Argument<'_>, ignore_case: bool) -> Result<usize, FormatError> {
    let compiled = |stand_in: &dyn Fn(usize) -> &'static str| {
        let source = written.source(|at, _| stand_in(at).to_owned());
        compile(&source, ignore_case, MAX_SIZE).map_err(|error| invalid(written, &error))
    };
    compiled(&|_| "-")?;
    for value in written.values() {
        if compiled(&|at| if at == value { "(" } else { "-" }).is_ok() {
            return Err(FormatError::Reference(written.written.to_owned()));
        }
    }
    Ok(compiled(&|_| "(?:)")?.captures_len())
}

/// A pattern that matches the text `value`, as one unit to a quantifier.
/// Each character is written as its number, which no flag of the pattern
/// around it gives another meaning.
fn literal(value: &str) -> String {
    format!("(?:{})", value.escape_unicode())
}

/// One piece of what is written for a match.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Insert {
    /// This text.
    Text(String),
    /// What the group of this number matched; 0 is the whole match.
    Group(usize),
}

/// A compiled regular expression and what a search for it costs.
#[derive(Debug, Clone)]
struct Compiled {
    /// The expression.
    regex: Regex,
    /// Whether it ignores case.
    ignore_case: bool,
    /// The steps a search costs for each byte it could read: the bytes the
    /// expression takes, in units of [`STEP_BYTES`] and rounded up, and in
    /// proportion to its groups as much again for each [`SIZE_GROUPS`].
    weight: usize,
}

impl PartialEq for Compiled {
    fn eq(&self, other: &Self) -> bool {
        self.regex.as_str() == other.regex.as_str() && self.ignore_case == other.ignore_case
    }
}

impl Eq for Compiled {}

impl Compiled {
    /// Compiles `source`. `regex-lite` does not tell how many bytes an
    /// expression takes, so its size is the smallest limit it compiles
    /// within, found by bisection.
    fn new(source: &str, ignore_case: bool) -> Result<Compiled, regex_lite::Error> {
        let mut regex = compile(source, ignore_case, MAX_SIZE)?;
        let (mut least, mut size) = (1, MAX_SIZE);
        while least < size {
            let middle = usize::midpoint(least, size);
            if let Ok(within) = compile(source, ignore_case, middle) {
                regex = within;
                size = middle;
            } else {
                least = middle + 1;
            }
        }
        // The whole match is a group that every pattern has.
        let groups = regex.captures_len() - 1;
        Ok(Compiled {
            regex,
            ignore_case,
            weight: size + size * groups / SIZE_GROUPS,
        })
    }

    /// The groups and the place of the first match in `text` from the byte
    /// `at`, which must be on a character boundary.
    fn search<'t>(&self, text: &'t str, at: usize) -> Option<(Captures<'t>, Range<usize>)> {
        let groups = self.regex.captures_at(text, at)?;
        let found = groups.get(0)?.range();
        Some((groups, found))
    }
}

/// Compiles `source` if it takes at most `size` units of [`STEP_BYTES`].
fn compile(source: &str, ignore_case: bool, size: usize) -> Result<Regex, regex_lite::Error> {
    RegexBuilder::new(source)
        .case_insensitive(ignore_case)
        .dot_matches_new_line(true)
        .size_limit(size * STEP_BYTES)
        .build()
}

impl Substitution {
    /// The substitution of `replacement` for each match of `pattern`,
    /// ignoring case when `ignore_case` is set. The value of an environment
    /// variable is literal text in both.
    ///
    /// # Errors
    ///
    /// [`FormatError::Pattern`] for a pattern that does not compile or is
    /// too large as the format writes it, [`FormatError::Reference`] for an
    /// environment variable where it cannot be literal text, and
    /// [`FormatError::NoGroup`] for a replacement that names a group the
    /// pattern does not have.
    pub(super) fn new(
        pattern: &Argument<'_>,
        replacement: &Argument<'_>,
        ignore_case: bool,
    ) -> Result<Substitution, FormatError> {
        let (pattern, groups) = Pattern::new(pattern, ignore_case)?;
        Ok(Substitution {
            pattern,
            replacement: inserts(replacement, groups)?,
        })
    }

    /// `text` with each match replaced. Each search is paid for out of
    /// `limits` before it runs, as if it read all the text that is left, and
    /// each piece written before it is written.
    ///
    /// # Errors
    ///
    /// [`ExpandError::PatternTooLarge`] for a pattern that environment
    /// variables make too large, [`ExpandError::ValueTooLong`] for a text of
    /// more than [`MAX_VALUE_BYTES`], else the error of the limit that runs
    /// out.
    pub(super) fn apply(&self, text: &str, limits: &mut Limits) -> Result<String, ExpandError> {
        let compiled = match &self.pattern {
            _ if text.is_empty() => return Ok(String::new()),
            Pattern::Empty => return Ok(text.to_owned()),
            Pattern::TooLarge => return Err(ExpandError::PatternTooLarge),
            Pattern::Compiled(compiled) => compiled,
        };
        if text.len() > MAX_VALUE_BYTES {
            return Err(ExpandError::ValueTooLong);
        }
        let mut out = String::new();
        let (mut at, mut copied, mut ended) = (0, 0, None);
        while at <= text.len() {
            limits.take_steps(compiled.weight * (text.len() - at + 1))?;
            let Some((groups, found)) = compiled.search(text, at) else {
                break;
            };
            if found.is_empty() && ended == Some(found.start) {
                at += text[at..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            write(&mut out, &text[copied..found.start], limits)?;
            self.replace(&groups, &mut out, limits)?;
            (at, copied, ended) = (found.end, found.end, Some(found.end));
        }
        write(&mut out, &text[copied..], limits)?;
        Ok(out)
    }

    /// Appends what replaces the match of `groups` to `out`, at one step for
    /// each piece. A group that matched nothing inserts nothing.
    fn replace(
        &self,
        groups: &Captures<'_>,
        out: &mut String,
        limits: &mut Limits,
    ) -> Result<(), ExpandError> {
        for insert in &self.replacement {
            limits.take_steps(1)?;
            let text = match insert {
                Insert::Text(text) => text,
                Insert::Group(group) => groups.get(*group).map_or("", |found| found.as_str()),
            };
            write(out, text, limits)?;
        }
        Ok(())
    }
}

/// Appends `text` to `out`, its bytes taken out of `limits` first.
fn write(out: &mut String, text: &str, limits: &mut Limits) -> Result<(), ExpandError> {
    limits.take_bytes(text.len())?;
    out.push_str(text);
    Ok(())
}

/// What `replacement` writes for a match of a pattern with `groups` groups,
/// the whole match included: `\0` to `\9` are groups, a `\` before any other
/// character is that character, and one at the end is itself. The value of
/// an environment variable is written as it is.
///
/// # Errors
///
/// [`FormatError::NoGroup`] for a group the pattern does not have, and
/// [`FormatError::Reference`] for a value after a `\` that escapes it.
fn inserts(replacement: &Argument<'_>, groups: usize) -> Result<Vec<Insert>, FormatError> {
    let mut inserts = Vec::new();
    let mut parts = replacement.parts.iter().peekable();
    while let Some(part) = parts.next() {
        let text = match part {
            Part::Own(text) => text,
            Part::Value(value) => {
                push_text(&mut inserts, value);
                continue;
            }
        };
        let mut rest = text.as_str();
        while let Some((before, after)) = rest.split_once('\\') {
            push_text(&mut inserts, before);
            let mut chars = after.chars();
            match chars.next() {
                None if parts.peek().is_some() => {
                    return Err(FormatError::Reference(replacement.written.to_owned()));
                }
                None => push_text(&mut inserts, "\\"),
                Some(escaped) => match escaped.to_digit(10) {
                    Some(digit) if digit as usize >= groups => {
                        return Err(FormatError::NoGroup(digit as usize));
                    }
                    Some(digit) => inserts.push(Insert::Group(digit as usize)),
                    None => push_text(&mut inserts, escaped.encode_utf8(&mut [0; 4])),
                },
            }
            rest = chars.as_str();
        }
        push_text(&mut inserts, rest);
    }
    Ok(inserts)
}

/// Appends `text` to the text that ends `inserts`, or as a new one.
fn push_text(inserts: &mut Vec<Insert>, text: &str) {
    merge::push_text(
        inserts,
        text,
        |insert| match insert {
            Insert::Text(last) => Some(last),
            Insert::Group(_) => None,
        },
        Insert::Text,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` as a pattern or a replacement that names no variable.
    fn own(text: &str) -> Argument<'_> {
        Argument {
            written: text,
            parts: vec![Part::Own(text.to_owned())],
        }
    }

    /// `text` with each match of `pattern` replaced, within the limits of
    /// one expansion.
    fn sub(pattern: &str, replacement: &str, ignore_case: bool, text: &str) -> String {
        Substitution::new(&own(pattern), &own(replacement), ignore_case)
            .unwrap()
            .apply(text, &mut { Limits::DEFAULT })
            .unwrap()
    }

    #[test]
    fn matches_are_replaced() {
        let home = "^/Users/me(/|$)";
        let cases = [
            ("a(.)", r"\1x", true, "abABab", "bxBxbx"),
            ("a(.)", r"\1x", false, "abABab", "bxABbx"),
            (home, r"~\1", false, "/Users/me/src", "~/src"),
            (home, r"~\1", false, "/Users/me", "~"),
            (home, r"~\1", false, "/Users/meow", "/Users/meow"),
            ("(ab|a)(b)?", r"<\1,\2>", false, "abABab", "<ab,>AB<ab,>"),
            ("^\"|\"$", "", false, "\"quoted\" title\"", "quoted\" title"),
            ("(^a)", "X", false, "aab", "Xab"),
            ("x*", "-", false, "aéb", "-a-é-b-"),
            ("b*", "-", false, "abABab", "-a-A-B-a-"),
            ("$", "X", false, "ab", "abX"),
            ("^$", "none", false, "", ""),
            ("", "X", false, "ab", "ab"),
            ("a.b", "X", false, "a\nb", "X"),
            ("a", r"[\0\\\n\]", false, "a", r"[a\n]"),
            ("a", r"x\", false, "a", r"x\"),
        ];
        for (pattern, replacement, ignore_case, text, expected) in cases {
            assert_eq!(
                sub(pattern, replacement, ignore_case, text),
                expected,
                "{pattern} to {replacement} in {text}"
            );
        }
    }

    #[test]
    fn what_does_not_compile_is_refused() {
        let error = |pattern, replacement| {
            Substitution::new(&own(pattern), &own(replacement), false)
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            error("^/Users/me(/", ""),
            "invalid pattern in format: ^/Users/me(/: found open group without closing ')'"
        );
        assert_eq!(
            error("a{400}", ""),
            "invalid pattern in format: a{400}: compiled regex exceeded size limit"
        );
        assert!(Substitution::new(&own("a{250}"), &own(""), false).is_ok());
        assert_eq!(
            error("(a)", r"\2"),
            r"the replacement names \2, a group the pattern does not have"
        );
        assert_eq!(
            Substitution::new(&own(""), &own(r"\1"), false),
            Err(FormatError::NoGroup(1))
        );
    }

    /// [`sub`] with `steps` steps to take, and how many of them are left.
    fn within(
        pattern: &str,
        replacement: &str,
        text: &str,
        steps: usize,
    ) -> Result<(String, usize), ExpandError> {
        let mut limits = Limits {
            steps,
            ..Limits::DEFAULT
        };
        Substitution::new(&own(pattern), &own(replacement), false)
            .unwrap()
            .apply(text, &mut limits)
            .map(|text| (text, limits.steps))
    }

    #[test]
    fn work_is_paid_for_in_steps() {
        assert_eq!(within("k", "x", "work", 7), Ok(("worx".into(), 0)));
        assert_eq!(within("k", "x", "work", 6), Err(ExpandError::TooManySteps));
        let title = "a".repeat(1024);
        let whole = Limits::DEFAULT.steps;
        assert_eq!(
            within("a.*b|a", "x", &title, whole),
            Err(ExpandError::TooManySteps)
        );
        assert_eq!(
            within("^vim: ", "", &title, whole).map(|(text, _)| text),
            Ok(title)
        );
    }

    #[test]
    fn the_groups_of_a_pattern_are_paid_for() {
        let text = "a".repeat(509);
        let whole = Limits::DEFAULT.steps;
        let groups = format!("({}){{0}}()", "()".repeat(255));
        let left = |pattern: &str| within(pattern, "x", &text, whole).map(|(_, steps)| steps);
        assert!(left("a{100}b").is_ok());
        assert_eq!(
            left(&format!("{groups}a{{100}}b")),
            Err(ExpandError::TooManySteps)
        );
        let used = |groups| {
            let (_, left) = within(&format!("{}b", "()".repeat(groups)), "x", "a", whole).unwrap();
            whole - left
        };
        assert_eq!([0, 2, 16, 32].map(used), [2, 4, 32, 90]);
    }

    #[test]
    fn output_is_bounded_as_it_is_written() {
        let error = |length| {
            Substitution::new(&own("a+"), &own(&r"\0".repeat(100)), false)
                .unwrap()
                .apply(&"a".repeat(length), &mut { Limits::DEFAULT })
                .unwrap_err()
        };
        assert_eq!(error(4096), ExpandError::TooLarge);
        assert_eq!(error(4097), ExpandError::ValueTooLong);
        assert_eq!(
            ExpandError::ValueTooLong.to_string(),
            "a value of more than 4096 bytes is too long for an s"
        );
    }
}
