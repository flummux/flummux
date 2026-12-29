//! The format engine: tmux's `#{…}` format language, for listings,
//! `display-message`, `choose-tree`, the status bar and the directory a
//! command starts a program in.
//!
//! # The language
//!
//! A format is plain text with variables written `#{name}`, where `name` is
//! one of [`Variable::ALL`], or with tmux's one-letter aliases such as `#S`
//! for `#{session_name}`. `##`, `#,` and `#}` are a literal `#`, `,` and `}`.
//! `#{?C,A,B}` chooses between values, `#{==:A,B}` and the other
//! comparisons compare text, and `#{||:…}`, `#{&&:…}`, `#{!:A}` and
//! `#{!!:A}` combine truths, each giving `1` or `0`; a value is true unless
//! it is empty or `0`. `#[STYLE]` sets the style of what follows. `#{@name}`
//! is the value of a user option ([`UserValues`]) and `#{E:@name}` the
//! configuration's value expanded as a format, at most [`MAX_E_DEPTH`] deep
//! (a session's own value is inserted as text). `#{=N:name}`
//! is the first `N` cells of a variable's or user option's value and
//! `#{=-N:name}` its last; `#{pN:name}` pads it with spaces on the right to
//! `N` cells and `#{p-N:name}` on the left. `#{s/PATTERN/REPLACEMENT/:name}`
//! replaces each match of a regular expression in the value, ignoring case
//! with an `i` after the last delimiter, and inserts the groups of the match
//! for `\0` to `\9`; both texts are fixed, so the pattern is compiled when the
//! format is parsed. `#{t/r:name}` is how long ago the time in the value, in
//! seconds since the Unix epoch, was, in its two largest units (`2m23s`), and
//! nothing for a value that is no time in the past. A `;` chains modifiers
//! (`#{=9;s/a/b/:name}`): the `t/r` runs first, then the substitutions, in
//! order, then the last cut, then the last padding. In a status format
//! ([`Format::parse_status`]), `%` starts a strftime time conversion of the
//! row's [`Fields::local_time`] and `%%` is a `%`; `#(command)` inserts
//! the row's [`Fields::job_output`] for the command, which is the text up to
//! the matching `)`, run as written, so it cannot hold a `#`. Everything else
//! is literal and written as it is. Other modifiers, `#(command)` outside
//! a status format and other
//! `#` sequences are errors that name what is not supported, never silently
//! empty.
//!
//! # Environment variables
//!
//! In a format of the configuration, `$NAME` and `${NAME}` in its text are
//! the values of environment variables, and `$$` is a `$`. Only
//! [`Format::parse_in`] with an [`Environment`], and
//! [`Format::parse_status`], which only the options of the configuration
//! use, read them; for any other format `$` is a character like the rest. A
//! variable's value is a value like any other: it is never read as a format,
//! and it is escaped as below. In the pattern of an `s` it matches as literal
//! text.
//!
//! # Using it
//!
//! Parse once, expand many times:
//!
//! - [`Format::parse`] checks a format for rows of a [`Scope`] (a variable
//!   of a narrower row is an error that names the command) and builds a
//!   tree. Do it when the format is read (a command line, a binding, an
//!   option), so a bad one is refused there and expansion never parses.
//! - [`Format::expand_text`] appends the expansion to a string, with values
//!   escaped (below) and a style run written back as `#[STYLE]`: for text
//!   that goes to a terminal or a script. It takes its steps out of a
//!   [`Budget`], which the expansions of many rows (a listing) share so that
//!   they are bounded together, not only one by one.
//! - [`Format::expand_styled`] gives [`Span`]s, runs of text each in its
//!   own style, starting from a base style that `#[default]` returns to,
//!   with values as they are: for cells, which show control characters as
//!   spaces. [`render::styled_cells`](crate::render::styled_cells) lays them
//!   out on a row.
//! - [`Format::expand_plain`] gives the expansion as one string, with values
//!   as they are: for a path, which no terminal reads.
//!
//! All three expand against a [`Context`]: a row that answers variables (any
//! [`Fields`]; a new consumer implements it for its own row, and answers
//! `None` for what it cannot give), the user options and the current time.
//! [`Format::uses`] tells whether a format may show a variable, so a costly
//! value is looked up only then. [`Format::reaches`] tells precisely whether it names one,
//! following each `E:` into the user option it expands: the title check
//! uses it, and so does the status bar for `pane_current_path`.
//!
//! An expansion is bounded, so a hostile format cannot hold the state task:
//! it takes at most [`MAX_STEPS`] steps (each piece of the format it visits,
//! each condition it tests and each operand it judges is one) and writes at
//! most [`MAX_EXPANDED_BYTES`] bytes, operands included, or fails whole with
//! an [`ExpandError`] and writes nothing. A substitution takes a step, one
//! for each piece of the replacement at each match, and, before each search,
//! those of the longest that search could be: for each byte left and one
//! more, a step for each 256 bytes of the compiled pattern, and as many again
//! for each 16 groups it has. The bytes it writes count too, its pattern is
//! at most 8,192 bytes compiled, and the value it searches at most
//! [`MAX_VALUE_BYTES`]. A format is at most [`MAX_FORMAT_BYTES`] long and
//! nests at most [`MAX_NESTING`] deep.
//!
//! A value is only ever text: it is never read as a format or a style, so a
//! program that sets its pane's title cannot restyle or rewrite what shows
//! it. A `#[STYLE]` that holds a sequence to expand or an environment
//! variable is expanded and then read as a style, so a [`Variable`] whose
//! value is text is an error inside one ([`ExpandError::TextInStyle`]);
//! numbers, user options and environment variables, which only the
//! configuration's formats read, are not. Only `E:` reads text as a format,
//! and only a user option's from the configuration, which the user wrote. A
//! session's own value, which a command set and may come from an agent, is
//! inserted as text there too.
//!
//! # Escaping
//!
//! These are the rules of [`Format::expand_text`].
//!
//! In text, each control character in a value (`char::is_control`: C0, DEL
//! and C1) is written as `\ooo`, the octal of each of its UTF-8 bytes, and a
//! backslash is written as `\134`, so that a script can tell an escape from
//! a value that holds backslash and digits. Nothing else is changed, and the
//! format's own text is never escaped (the user wrote it). The text of a
//! style, which may hold values, is written back in format syntax instead:
//! each `#` doubled and each whitespace character written as a space, so it
//! reads back as the same style (a valid style holds no backslash and no
//! other control character). A
//! listing goes to a terminal, where a control character
//! would act as an escape sequence, or to a script, where a newline would
//! split one row in two. Session names cannot hold control characters and
//! window names are already cut to visible characters, but a pane's
//! foreground command is the kernel's copy of a name any program can set,
//! its directory can have any name a program gave one, and renames and pane
//! titles add more outside text. Escaping in the engine
//! covers them all. Values with no outside text (numbers, ids) are written
//! as they are. Neither styled spans nor a plain expansion are escaped:
//! comparisons and conditions see raw values too.

use std::borrow::Cow;
use std::collections::HashSet;

use flummux_protocol::Style;

mod age;
mod environment;
mod expand;
mod fields;
mod fit;
mod merge;
mod parse;
mod substitute;
mod time;
mod user;
mod variables;

pub use environment::Environment;
pub(crate) use environment::Reading;
pub(crate) use expand::{Context, Span, push_escaped};
use expand::{Limits, StyledSink, TextSink};
use parse::{Node, Rules};
use substitute::MAX_VALUE_BYTES;
use time::Conversion;
pub(crate) use time::LocalTime;
#[cfg(test)]
pub(crate) use time::sample_time;
pub(crate) use user::{
    MAX_USER_OPTION_NAME, MAX_USER_OPTIONS, UserOptions, UserValues, is_user_option_name,
};
pub(crate) use variables::{Scope, Variable};

/// The longest format, in bytes.
pub(crate) const MAX_FORMAT_BYTES: usize = 1024;

/// The deepest a construct may sit inside others.
const MAX_NESTING: usize = 16;

/// The most steps one expansion takes: each piece of the format it visits,
/// each condition it tests and each operand it judges is one, and a
/// substitution takes more for what it searches.
pub(crate) const MAX_STEPS: usize = 16_384;

/// The most bytes one expansion writes, those its substitutions write
/// included.
pub(crate) const MAX_EXPANDED_BYTES: usize = 65_536;

/// The deepest an `E:` may sit inside the expansions of others.
pub(crate) const MAX_E_DEPTH: usize = 8;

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

    /// The latest reading of the local time, which a status format's `%`
    /// conversions write; `None`, the default, writes nothing. Only the
    /// status bar's rows answer it.
    fn local_time(&self) -> Option<&LocalTime> {
        None
    }

    /// The last line of the latest run of the status format command
    /// `command`, which a `#(command)` inserts; `None`, the default, inserts
    /// nothing. Only the status bar's rows answer it.
    fn job_output(&self, _command: &str) -> Option<&str> {
        None
    }

    /// The name of the host the row's server runs on, which `#H` and `#h`
    /// show. Rows leave it to the default, the server's own; tests give a
    /// fixed one.
    fn host_name(&self) -> Cow<'_, str> {
        Cow::Owned(crate::host::host_name())
    }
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
    /// A `#[` has no closing `]`.
    #[error("unclosed #[ in format")]
    UnclosedStyle,
    /// A `#(` in a status format has no closing `)`.
    #[error("unclosed #( in format")]
    UnclosedJob,
    /// A `#[STYLE]` that is only the format's own text does not parse; the
    /// reason why.
    #[error("invalid style in format: {0}")]
    Style(String),
    /// A `#{name}` names no variable.
    #[error("unknown format variable: {0}")]
    Unknown(String),
    /// A construct of tmux's formats that this engine does not have.
    #[error("not supported in a format: {0}")]
    Unsupported(String),
    /// A `#` followed by a character that starts nothing.
    #[error("unknown format sequence #{0}: write ## for a #")]
    UnknownSequence(char),
    /// A construct sits more than [`MAX_NESTING`] deep inside others.
    #[error("format nested more than {MAX_NESTING} deep")]
    Nested,
    /// A conditional whose condition is empty.
    #[error("a conditional #{{?...}} needs a condition")]
    EmptyCondition,
    /// A construct given the wrong number of arguments.
    #[error("#{{{construct}}} takes {takes}, given {given}")]
    Arity {
        /// What starts the construct after its `#{`, such as `==:`.
        construct: &'static str,
        /// What it takes, such as `2 values`.
        takes: &'static str,
        /// How many arguments it was given.
        given: usize,
    },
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
    /// A `#{@name}` whose name cannot name a user option.
    #[error("invalid user option name: @{0}")]
    BadUserName(String),
    /// An `E:` on something other than a user option; what it was on.
    #[error("E: expands only user options, such as #{{E:@name}}: #{{E:{0}}}")]
    NotUserOption(String),
    /// A `=N:` or `pN:` whose width is not 1 to 65535; the whole `#{…}`.
    #[error("a width is 1 to 65535: {0}")]
    Width(String),
    /// A `%` in a status format followed by a letter that converts nothing.
    #[error("unknown time conversion %{0}: write %% for a %")]
    UnknownTime(char),
    /// A status format ends with a single `%`.
    #[error("format ends with a lone %; write %% for a %")]
    LonePercent,
    /// A `#(command)` holding a `#`, which it would run as written; the
    /// command.
    #[error("a #(command) is run as written and cannot hold a #: #({0})")]
    JobHash(String),
    /// A `#()` with no command.
    #[error("a #() needs a command")]
    EmptyJob,
    /// A `#(command)` inside a `#[STYLE]`, which its output, text from
    /// outside flummux, could never go into; the command. Refused when the
    /// format is parsed, so the command is never run.
    #[error("#(…) output is text, which a style cannot hold: #({0})")]
    JobInStyle(String),
    /// A `${` in a format of the configuration that is not a whole
    /// `${NAME}`; the text from the `$` to the next `}`.
    #[error("invalid environment variable {0}: write ${{NAME}}, or $$ for a $")]
    BadReference(String),
    /// The pattern or the replacement of an `s` holds something to expand;
    /// its text.
    #[error("an s takes fixed text only, with ## for a # and, in a status format, %% for a %: {0}")]
    NotFixed(String),
    /// The pattern of an `s` does not compile, or is too large.
    #[error("invalid pattern in format: {pattern}: {reason}")]
    Pattern {
        /// The pattern as the format writes it.
        pattern: String,
        /// Why it was refused.
        reason: String,
    },
    /// The replacement of an `s` names a group that its pattern does not
    /// have; the group's number.
    #[error("the replacement names \\{0}, a group the pattern does not have")]
    NoGroup(usize),
    /// An environment variable stands in the pattern or the replacement of
    /// an `s` where its value could not be literal text; the pattern or the
    /// replacement as written.
    #[error("in an s, an environment variable cannot follow a \\ or stand in [...]: {0}")]
    Reference(String),
}

/// Why a parsed format could not be expanded. Nothing of the expansion is
/// kept then: an output cut short would look whole.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExpandError {
    /// The expansion would take more than its bound of steps.
    #[error("format takes more than {MAX_STEPS} steps to expand")]
    TooManySteps,
    /// The expansion would write more than its bound of bytes.
    #[error("format expands to more than {MAX_EXPANDED_BYTES} bytes")]
    TooLarge,
    /// A `#[STYLE]` that holds a sequence to expand or an environment
    /// variable expanded to a style that does not parse. Control characters
    /// and backslashes in both texts are written as the octal of their bytes.
    #[error("invalid style #[{style}]: {reason}")]
    Style {
        /// The style it expanded to.
        style: String,
        /// Why that does not parse.
        reason: String,
    },
    /// A `#{name}` variable whose value is text, which may come from outside
    /// flummux, would be written into a `#[STYLE]`; its name.
    #[error("#{{{0}}} is text, which a style cannot hold")]
    TextInStyle(&'static str),
    /// An `E:` sits deeper than its bound in the expansions of others, as
    /// one in a user option that expands itself does.
    #[error("E: expansions nested more than {MAX_E_DEPTH} deep")]
    TooDeep,
    /// An `E:` names a user option whose value is not a format.
    #[error("user option @{name} is not a format: {reason}")]
    NotAFormat {
        /// The option's name.
        name: String,
        /// Why its value does not parse.
        reason: String,
    },
    /// The expansions that share a budget of steps would take more steps
    /// together than it holds, though this one is within its own bound.
    #[error("format expansions take more steps together than their budget")]
    BudgetSpent,
    /// The expansions that share a budget's bytes would write more together
    /// than it holds, though this one is within its own bound.
    #[error("format expansions write more bytes together than their budget")]
    BytesSpent,
    /// A `#(command)`'s output, which comes from outside flummux, would be
    /// written into a `#[STYLE]`.
    #[error("#(…) output is text, which a style cannot hold")]
    JobInStyle,
    /// The value an `s` would search is longer than it may be.
    #[error("a value of more than {MAX_VALUE_BYTES} bytes is too long for an s")]
    ValueTooLong,
    /// The values of environment variables make the pattern of an `s` too
    /// large.
    #[error("the pattern of an s is too large with its environment variables")]
    PatternTooLarge,
}

/// Steps, and bytes if a consumer bounds them, that several expansions
/// share, so that a consumer expanding a format for many rows (a listing)
/// or many parts (a status line) bounds them together: each expansion takes
/// its steps and bytes out of the budget, and still spends at most
/// [`MAX_STEPS`] and writes at most [`MAX_EXPANDED_BYTES`]. An expansion
/// that runs out of steps or of bytes leaves the budget none of them: the
/// bytes a failed charge counts have already been written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    /// The steps the expansions may still take.
    steps: usize,
    /// The bytes the expansions may still write, if they share a bound.
    bytes: Option<usize>,
}

impl Budget {
    /// A budget of `steps` steps, with no shared bound on bytes.
    pub(crate) const fn new(steps: usize) -> Budget {
        Budget { steps, bytes: None }
    }

    /// This budget, with the expansions that share it writing at most
    /// `bytes` bytes together.
    pub(crate) const fn with_bytes(self, bytes: usize) -> Budget {
        Budget {
            bytes: Some(bytes),
            ..self
        }
    }

    /// Runs `expansion` within [`Limits::DEFAULT`], its steps and bytes cut
    /// to what the budget holds, and takes from the budget the steps it
    /// spent and the bytes it wrote.
    fn run(
        &mut self,
        expansion: impl FnOnce(&mut Limits) -> Result<(), ExpandError>,
    ) -> Result<(), ExpandError> {
        let steps_cut = self.steps < MAX_STEPS;
        let bytes_cut = self.bytes.is_some_and(|bytes| bytes < MAX_EXPANDED_BYTES);
        let bound = Limits::DEFAULT;
        let given = Limits {
            steps: self.steps.min(bound.steps),
            bytes: self
                .bytes
                .map_or(bound.bytes, |bytes| bytes.min(bound.bytes)),
        };
        let mut limits = given;
        let expanded = expansion(&mut limits);
        self.steps -= given.steps - limits.steps;
        if let Some(bytes) = &mut self.bytes {
            *bytes -= given.bytes - limits.bytes;
        }
        match expanded {
            Err(ExpandError::TooManySteps) if steps_cut => Err(ExpandError::BudgetSpent),
            Err(ExpandError::TooLarge) if bytes_cut => Err(ExpandError::BytesSpent),
            other => other,
        }
    }
}

/// A parsed format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Format {
    /// The text it was parsed from.
    source: String,
    /// What it expands.
    nodes: Vec<Node>,
}

impl Format {
    /// Parses `text` for a command that lists rows of `scope`. `command` is
    /// named in the error for a variable its rows cannot answer. Every `$`
    /// is text: a format that is not from the configuration never reads the
    /// environment.
    pub(crate) fn parse(
        text: &str,
        scope: Scope,
        command: &'static str,
    ) -> Result<Format, FormatError> {
        Format::parse_in(text, scope, command, None)
    }

    /// Parses `text` as [`Format::parse`] does, but with the environment
    /// variables it names replaced by their values in `environment`, which
    /// only a format of the configuration is given.
    pub(crate) fn parse_in(
        text: &str,
        scope: Scope,
        command: &'static str,
        environment: Option<&Environment>,
    ) -> Result<Format, FormatError> {
        let rules = Rules {
            scope,
            command,
            status: false,
            environment,
        };
        Format::parse_with(text, rules)
    }

    /// Parses `text` as the status format of the option `option`, set in a
    /// configuration read in `environment`: a format for panes in which `%`
    /// starts a time conversion.
    pub(crate) fn parse_status(
        text: &str,
        option: &'static str,
        environment: &Environment,
    ) -> Result<Format, FormatError> {
        let rules = Rules {
            scope: Scope::Pane,
            command: option,
            status: true,
            environment: Some(environment),
        };
        Format::parse_with(text, rules)
    }

    /// Parses `text` under `rules`.
    fn parse_with(text: &str, rules: Rules<'_>) -> Result<Format, FormatError> {
        if text.len() > MAX_FORMAT_BYTES {
            return Err(FormatError::TooLong(text.len()));
        }
        if rules.environment.is_some() {
            environment::pieces(text)?;
        }
        let nodes = parse::parse_nodes(text, rules, 0)?;
        Ok(Format {
            source: text.to_owned(),
            nodes,
        })
    }

    /// The command of every `#(command)` in the format, in order, repeats
    /// included.
    pub(crate) fn commands(&self) -> Vec<&str> {
        parse::commands(&self.nodes)
    }

    /// The text the format was parsed from.
    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    /// The format's text when all of it is literal text, which every row
    /// expands to; `None` when it holds anything to expand.
    pub(crate) fn fixed_text(&self) -> Option<&str> {
        match self.nodes.as_slice() {
            [] => Some(""),
            [Node::Literal(text)] => Some(text),
            _ => None,
        }
    }

    /// Whether the format names `variable`, in any branch. A format with an
    /// `E:` counts as naming every variable: the user option it expands can
    /// name any, and can change on a reload.
    pub(crate) fn uses(&self, variable: Variable) -> bool {
        parse::uses(&self.nodes, variable, &mut |_| true)
    }

    /// Whether the format names `variable`, in any branch, following each
    /// `E:` into the user option of `user` it expands, each option at most
    /// once so that a cycle ends. An option that is unset or not a format
    /// names nothing. Following the configuration's options is enough: a
    /// session's own value, which a command set and may come from an agent,
    /// is inserted as text under an `E:`, so it names nothing either.
    pub(crate) fn reaches(&self, variable: Variable, user: &UserOptions) -> bool {
        self.reaches_past(variable, user, &mut HashSet::new())
    }

    /// [`Format::reaches`], not following again the options in `seen`.
    fn reaches_past(
        &self,
        variable: Variable,
        user: &UserOptions,
        seen: &mut HashSet<String>,
    ) -> bool {
        parse::uses(&self.nodes, variable, &mut |name| {
            seen.insert(name.to_owned())
                && matches!(user.format(name), Some(Ok(format)) if format.reaches_past(variable, user, &mut *seen))
        })
    }

    /// Appends the format's expansion for `ctx` to `out`, as text: values
    /// are escaped (see the module docs). The steps it spends and the bytes it
    /// writes are taken out of `budget`, which other expansions may share.
    ///
    /// # Errors
    ///
    /// [`ExpandError::BudgetSpent`] if the budget's steps run out first,
    /// [`ExpandError::BytesSpent`] if its bytes do, else
    /// [`ExpandError`] if the expansion passes a bound; `out` is then left
    /// as it was, and the steps and bytes spent stay spent.
    pub(crate) fn expand_text(
        &self,
        ctx: &Context<'_>,
        out: &mut String,
        budget: &mut Budget,
    ) -> Result<(), ExpandError> {
        self.append_text(ctx, out, budget, true)
    }

    /// The format's expansion for `ctx` as one string, with values as they
    /// are: for a path, which no terminal reads.
    ///
    /// # Errors
    ///
    /// [`ExpandError`] if the expansion passes a bound.
    pub(crate) fn expand_plain(&self, ctx: &Context<'_>) -> Result<String, ExpandError> {
        let mut text = String::new();
        self.append_text(ctx, &mut text, &mut Budget::new(MAX_STEPS), false)?;
        Ok(text)
    }

    /// Appends the format's expansion for `ctx` to `out`, within `budget`,
    /// with values escaped when `escape` is set. On an error `out` is left
    /// as it was.
    fn append_text(
        &self,
        ctx: &Context<'_>,
        out: &mut String,
        budget: &mut Budget,
        escape: bool,
    ) -> Result<(), ExpandError> {
        let start = out.len();
        let mut sink = TextSink {
            out: &mut *out,
            escape,
        };
        let expanded = budget.run(|limits| expand::expand(&self.nodes, ctx, limits, &mut sink));
        if expanded.is_err() {
            out.truncate(start);
        }
        expanded
    }

    /// The format's expansion for `ctx` as runs of text, each in its own
    /// style: what a `#[STYLE]` sets applies onto the style before it, and
    /// `#[default]` returns to `base`, the style the text starts in. Values
    /// are not escaped: a row of cells shows control characters as spaces.
    ///
    /// # Errors
    ///
    /// [`ExpandError`] if the expansion passes a bound.
    pub(crate) fn expand_styled(
        &self,
        ctx: &Context<'_>,
        base: Style,
    ) -> Result<Vec<Span>, ExpandError> {
        self.expand_styled_within(ctx, base, &mut Budget::new(MAX_STEPS))
    }

    /// [`Format::expand_styled`], with the steps it spends and the bytes
    /// it writes taken out of `budget`, which other expansions may share.
    ///
    /// # Errors
    ///
    /// [`ExpandError::BudgetSpent`] if the budget's steps run out first,
    /// [`ExpandError::BytesSpent`] if its bytes do, else
    /// [`ExpandError`] if the expansion passes a bound; the steps and bytes
    /// spent stay spent.
    pub(crate) fn expand_styled_within(
        &self,
        ctx: &Context<'_>,
        base: Style,
        budget: &mut Budget,
    ) -> Result<Vec<Span>, ExpandError> {
        let mut sink = StyledSink::new(base);
        budget.run(|limits| expand::expand(&self.nodes, ctx, limits, &mut sink))?;
        Ok(sink.into_spans())
    }
}

#[cfg(test)]
mod environment_tests;
#[cfg(test)]
mod modifier_tests;
#[cfg(test)]
mod status_tests;
#[cfg(test)]
pub(crate) mod tests;
