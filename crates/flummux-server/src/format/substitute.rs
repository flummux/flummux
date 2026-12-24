//! The `s/PATTERN/REPLACEMENT/` modifier: every match of a regular
//! expression in a value replaced, within the [`Limits`] of an expansion.

use std::ops::Range;

use regex_lite::{Captures, Regex, RegexBuilder};

use super::expand::Limits;
use super::{ExpandError, FormatError};

/// The bytes of a compiled pattern that a step pays for, for each byte
/// searched.
const STEP_BYTES: usize = 256;

/// The most a compiled pattern takes, in units of [`STEP_BYTES`].
const MAX_WEIGHT: usize = 32;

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
    /// The text of the parts together.
    fn text(&self) -> String {
        self.parts
            .iter()
            .map(|part| match part {
                Part::Own(text) | Part::Value(text) => text.as_str(),
            })
            .collect()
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
    /// The bytes it takes, in units of [`STEP_BYTES`] and rounded up: the
    /// steps a search costs for each byte it could read.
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
    /// expression takes, so the weight is the smallest limit it compiles
    /// within, found by bisection.
    fn new(source: &str, ignore_case: bool) -> Result<Compiled, regex_lite::Error> {
        let mut regex = compile(source, ignore_case, MAX_WEIGHT)?;
        let (mut least, mut weight) = (1, MAX_WEIGHT);
        while least < weight {
            let middle = usize::midpoint(least, weight);
            if let Ok(within) = compile(source, ignore_case, middle) {
                regex = within;
                weight = middle;
            } else {
                least = middle + 1;
            }
        }
        Ok(Compiled {
            regex,
            ignore_case,
            weight,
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

/// Compiles `source` if it takes at most `weight` units of [`STEP_BYTES`].
fn compile(source: &str, ignore_case: bool, weight: usize) -> Result<Regex, regex_lite::Error> {
    RegexBuilder::new(source)
        .case_insensitive(ignore_case)
        .dot_matches_new_line(true)
        .size_limit(weight * STEP_BYTES)
        .build()
}

impl Substitution {
    /// The substitution of `replacement` for each match of `pattern`,
    /// ignoring case when `ignore_case` is set.
    ///
    /// # Errors
    ///
    /// [`FormatError::Pattern`] for a pattern that does not compile or is
    /// too large, and [`FormatError::NoGroup`] for a replacement that names
    /// a group the pattern does not have.
    pub(super) fn new(
        pattern: &Argument<'_>,
        replacement: &Argument<'_>,
        ignore_case: bool,
    ) -> Result<Substitution, FormatError> {
        let source = pattern.text();
        let (pattern, groups) = if source.is_empty() {
            (Pattern::Empty, 1)
        } else {
            let compiled =
                Compiled::new(&source, ignore_case).map_err(|error| FormatError::Pattern {
                    pattern: pattern.written.to_owned(),
                    reason: error.to_string(),
                })?;
            let groups = compiled.regex.captures_len();
            (Pattern::Compiled(compiled), groups)
        };
        Ok(Substitution {
            pattern,
            replacement: inserts(&replacement.text(), groups)?,
        })
    }

    /// `text` with each match replaced. Each search is paid for out of
    /// `limits` before it runs, as if it read all the text that is left, and
    /// each piece written before it is written.
    ///
    /// # Errors
    ///
    /// [`ExpandError::ValueTooLong`] for a text of more than
    /// [`MAX_VALUE_BYTES`], else the error of the limit that runs out.
    pub(super) fn apply(&self, text: &str, limits: &mut Limits) -> Result<String, ExpandError> {
        let compiled = match &self.pattern {
            _ if text.is_empty() => return Ok(String::new()),
            Pattern::Empty => return Ok(text.to_owned()),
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

/// What the replacement `text` writes for a match of a pattern with `groups`
/// groups, the whole match included: `\0` to `\9` are groups, a `\` before
/// any other character is that character, and one at the end is itself.
fn inserts(text: &str, groups: usize) -> Result<Vec<Insert>, FormatError> {
    let mut inserts = Vec::new();
    let mut chars = text.chars();
    while let Some(first) = chars.next() {
        let escaped = if first == '\\' { chars.next() } else { None };
        match escaped.and_then(|c| c.to_digit(10)) {
            Some(digit) => {
                let group = digit as usize;
                if group >= groups {
                    return Err(FormatError::NoGroup(group));
                }
                inserts.push(Insert::Group(group));
            }
            None => push_char(&mut inserts, escaped.unwrap_or(first)),
        }
    }
    Ok(inserts)
}

/// Appends `c` to the text that ends `inserts`, or as a new one.
fn push_char(inserts: &mut Vec<Insert>, c: char) {
    if let Some(Insert::Text(last)) = inserts.last_mut() {
        last.push(c);
    } else {
        inserts.push(Insert::Text(c.into()));
    }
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

    #[test]
    fn work_is_paid_for_in_steps() {
        let within = |pattern, replacement, text: &str, steps| {
            let mut limits = Limits {
                steps,
                ..Limits::DEFAULT
            };
            Substitution::new(&own(pattern), &own(replacement), false)
                .unwrap()
                .apply(text, &mut limits)
                .map(|text| (text, limits.steps))
        };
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
