//! The parser: format text into a tree of [`Node`]s.

pub(super) mod parens;

use super::environment::{Environment, Piece, dollar, pieces};
use super::fit::Fit;
use super::user::is_user_option_name;
use super::{Conversion, FormatError, MAX_NESTING, Scope, Variable};
use crate::render::{StyleWord, parse_style_words};

/// One piece of a parsed format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Node {
    /// Text written as it is.
    Literal(String),
    /// A variable, replaced by its value.
    Variable(Variable),
    /// `#{?C1,A1,C2,A2,…,D}`: the value of the first arm whose condition is
    /// true, else `otherwise`.
    Choose {
        /// Each condition and the value it chooses.
        arms: Vec<(Condition, Vec<Node>)>,
        /// The value when no condition is true; empty when none was given.
        otherwise: Vec<Node>,
    },
    /// `#{==:A,B}` and the other comparisons: `1` or `0`.
    Compare {
        /// How the operands are compared.
        op: Comparison,
        /// The left operand.
        left: Vec<Node>,
        /// The right operand.
        right: Vec<Node>,
    },
    /// `#{||:…}`, `#{&&:…}`, `#{!:A}` and `#{!!:A}`: `1` or `0`.
    Logic {
        /// What the operands are combined with.
        op: Logic,
        /// The operands, in the order they are evaluated.
        operands: Vec<Vec<Node>>,
    },
    /// `#[STYLE]`: the style of what follows.
    Style(StyleRun),
    /// `#{@name}`: the value of the user option `name`, inserted as a value.
    User(String),
    /// The value of an environment variable that the configuration's text
    /// names, inserted as a value; empty when the variable is not set.
    Environment(String),
    /// `#{E:@name}`: the value of the user option `name`, expanded as a
    /// format when it is the configuration's, which the user wrote. A
    /// session's own value, which a command set and may come from an agent,
    /// is inserted as a value.
    Expand(String),
    /// `#(command)` of a status format: the last line of the command's
    /// latest run, inserted as a value.
    Job(String),
    /// A `%` conversion of a status format: the local time, written as it
    /// says.
    Time(Conversion),
    /// `#{=N:…}` and `#{pN:…}`: the value of `inner` cut or padded.
    Fit {
        /// How the value is fitted.
        fit: Fit,
        /// The variable or user option whose value is fitted.
        inner: Box<Node>,
    },
}

/// The style of a `#[STYLE]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StyleRun {
    /// A style that is only the format's own text, checked when the format
    /// was parsed.
    Fixed {
        /// Its words.
        words: Vec<StyleWord>,
        /// Its text, as written between `#[` and `]`.
        source: String,
    },
    /// A style that holds a sequence to expand or an environment variable,
    /// expanded and then checked.
    Dynamic(Vec<Node>),
}

/// What a conditional tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Condition {
    /// A variable, true when it has a value that is true.
    Variable(Variable),
    /// A user option, true when it is set to a value that is true.
    User(String),
    /// A format, true when its expansion is.
    Format(Vec<Node>),
}

/// How a comparison compares its operands' text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Comparison {
    /// `==`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`.
    Lt,
    /// `>`.
    Gt,
    /// `<=`.
    Le,
    /// `>=`.
    Ge,
}

/// How a logical operator combines its operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Logic {
    /// `||`: any operand is true.
    Any,
    /// `&&`: every operand is true.
    All,
    /// `!`: the operand is false.
    Not,
    /// `!!`: the operand is true.
    Truth,
}

/// An operator of a `#{OP:…}`.
#[derive(Debug, Clone, Copy)]
enum Operator {
    /// A comparison of two operands.
    Compare(Comparison),
    /// A logical operator.
    Logic(Logic),
}

/// Each operator, as it starts the body of its `#{…}`.
const OPERATORS: [(&str, Operator); 10] = [
    ("==:", Operator::Compare(Comparison::Eq)),
    ("!=:", Operator::Compare(Comparison::Ne)),
    ("<:", Operator::Compare(Comparison::Lt)),
    (">:", Operator::Compare(Comparison::Gt)),
    ("<=:", Operator::Compare(Comparison::Le)),
    (">=:", Operator::Compare(Comparison::Ge)),
    ("||:", Operator::Logic(Logic::Any)),
    ("&&:", Operator::Logic(Logic::All)),
    ("!:", Operator::Logic(Logic::Not)),
    ("!!:", Operator::Logic(Logic::Truth)),
];

/// What a format may name: the variables of rows of `scope`, for the error
/// that names `command` when it names a narrower one.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rules<'e> {
    /// The rows the format describes.
    pub(super) scope: Scope,
    /// The command whose rows they are.
    pub(super) command: &'static str,
    /// Whether the format is a status format, whose `%` starts a time
    /// conversion.
    pub(super) status: bool,
    /// The environment the format's text reads `$NAME` and `${NAME}` from,
    /// for a format of the configuration; `None` leaves every `$` as text.
    pub(super) environment: Option<&'e Environment>,
}

/// Parses `text`, which sits `depth` constructs deep in its format.
pub(super) fn parse_nodes(
    text: &str,
    rules: Rules<'_>,
    depth: usize,
) -> Result<Vec<Node>, FormatError> {
    if depth > MAX_NESTING {
        return Err(FormatError::Nested);
    }
    let mut nodes = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('#') {
        push_text(&mut nodes, &rest[..at], Some('#'), rules)?;
        rest = parse_hash(&rest[at + 1..], rules, depth, &mut nodes)?;
    }
    push_text(&mut nodes, rest, None, rules)?;
    Ok(nodes)
}

/// Appends the format's own `text`, which `next` follows (`None` at the
/// end), to `nodes`. With an environment, each reference to a variable
/// becomes its value and `$$` a `$` that starts nothing.
fn push_text(
    nodes: &mut Vec<Node>,
    text: &str,
    next: Option<char>,
    rules: Rules<'_>,
) -> Result<(), FormatError> {
    let Some(environment) = rules.environment else {
        return push_own_text(nodes, text, next, rules);
    };
    let mut pieces = pieces(text)?.into_iter().peekable();
    while let Some(piece) = pieces.next() {
        match piece {
            Piece::Variable(name) => {
                let value = environment.get(name).unwrap_or_default();
                nodes.push(Node::Environment(value.to_owned()));
            }
            Piece::Text(text) => {
                let next = pieces.peek().map_or(next, |_| Some('$'));
                push_own_text(nodes, text, next, rules)?;
            }
        }
    }
    Ok(())
}

/// Appends `text`, which holds no reference and which `next` follows
/// (`None` at the end), to `nodes`: as a literal, except that in a status
/// format each `%` starts a time conversion and `%%` is a `%`.
fn push_own_text(
    nodes: &mut Vec<Node>,
    text: &str,
    next: Option<char>,
    rules: Rules<'_>,
) -> Result<(), FormatError> {
    if !rules.status {
        push_literal(nodes, text);
        return Ok(());
    }
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        push_literal(nodes, &rest[..at]);
        let mut chars = rest[at + 1..].chars();
        match chars.next().or(next) {
            None => return Err(FormatError::LonePercent),
            Some('%') => push_literal(nodes, "%"),
            Some(letter) => {
                let conversion =
                    Conversion::from_char(letter).ok_or(FormatError::UnknownTime(letter))?;
                nodes.push(Node::Time(conversion));
            }
        }
        rest = chars.as_str();
    }
    push_literal(nodes, rest);
    Ok(())
}

/// Parses what follows one `#` in `after` onto `nodes`, and gives the text
/// after it.
fn parse_hash<'t>(
    after: &'t str,
    rules: Rules<'_>,
    depth: usize,
    nodes: &mut Vec<Node>,
) -> Result<&'t str, FormatError> {
    let mut chars = after.chars();
    let next = chars.next().ok_or(FormatError::LoneHash)?;
    let rest = chars.as_str();
    match next {
        '#' | ',' | '}' => push_literal(nodes, next.encode_utf8(&mut [0; 4])),
        '{' => {
            let end = closing(rest, b'}', rules).ok_or(FormatError::Unclosed)?;
            nodes.push(parse_braced(&rest[..end], rules, depth)?);
            return Ok(&rest[end + 1..]);
        }
        '[' => {
            let end = closing(rest, b']', rules).ok_or(FormatError::UnclosedStyle)?;
            nodes.push(parse_style_run(&rest[..end], rules, depth)?);
            return Ok(&rest[end + 1..]);
        }
        '(' if rules.status => {
            let end = closing_paren(rest.as_bytes()).ok_or(FormatError::UnclosedJob)?;
            nodes.push(parse_job(&rest[..end])?);
            return Ok(&rest[end + 1..]);
        }
        '(' => return Err(FormatError::Unsupported("#(".into())),
        alias => {
            let variable =
                Variable::from_alias(alias).ok_or(FormatError::UnknownSequence(alias))?;
            nodes.push(Node::Variable(in_scope(variable, rules)?));
        }
    }
    Ok(rest)
}

/// The byte index in `text` of the `)` that closes a `#(` whose command
/// starts at `text`, counting nested parentheses.
fn closing_paren(text: &[u8]) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, &byte) in text.iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(at),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Parses the `command` of a `#(command)`, which is run as written.
fn parse_job(command: &str) -> Result<Node, FormatError> {
    if command.is_empty() {
        return Err(FormatError::EmptyJob);
    }
    if command.contains('#') {
        return Err(FormatError::JobHash(command.into()));
    }
    Ok(Node::Job(command.to_owned()))
}

/// Parses the `body` of a `#{body}`.
fn parse_braced(body: &str, rules: Rules<'_>, depth: usize) -> Result<Node, FormatError> {
    if let Some(arms) = body.strip_prefix('?') {
        return parse_conditional(arms, rules, depth);
    }
    if let Some(name) = body.strip_prefix('@') {
        return user_option_named(name).map(Node::User);
    }
    if let Some(target) = body.strip_prefix("E:") {
        return parse_expand(target);
    }
    let operator = OPERATORS
        .into_iter()
        .find_map(|(prefix, operator)| Some((operator, body.strip_prefix(prefix)?)));
    if let Some((operator, operands)) = operator {
        return parse_operator(operator, operands, rules, depth);
    }
    if let Some(fitted) = parse_fit(body, rules) {
        return fitted;
    }
    variable_named(body, rules).map(Node::Variable)
}

/// Parses a `#{=N:NAME}`, `#{=-N:NAME}`, `#{pN:NAME}` or `#{p-N:NAME}`
/// whose `body` is the text between the braces, or gives `None` when the
/// body starts no modifier.
fn parse_fit(body: &str, rules: Rules<'_>) -> Option<Result<Node, FormatError>> {
    if let Some(spec) = body.strip_prefix('=') {
        return Some(fitted(body, false, spec, rules));
    }
    let spec = body.strip_prefix('p')?;
    spec.starts_with(|c: char| c == '-' || c.is_ascii_digit())
        .then(|| fitted(body, true, spec, rules))
}

/// The modifier of the `#{body}` whose text after its `=` or `p` is `spec`:
/// padding when `pad`, else a cut.
fn fitted(body: &str, pad: bool, spec: &str, rules: Rules<'_>) -> Result<Node, FormatError> {
    let unsupported = || FormatError::Unsupported(format!("#{{{body}}}"));
    let (from_end, spec) = spec.strip_prefix('-').map_or((false, spec), |s| (true, s));
    let digits = spec.bytes().take_while(u8::is_ascii_digit).count();
    let name = spec[digits..]
        .strip_prefix(':')
        .filter(|_| digits > 0)
        .ok_or_else(unsupported)?;
    let width = spec[..digits]
        .parse::<u16>()
        .ok()
        .filter(|&width| width > 0)
        .ok_or_else(|| FormatError::Width(format!("#{{{body}}}")))?;
    let inner = match name.strip_prefix('@') {
        Some(user) => Node::User(user_option_named(user)?),
        None => Node::Variable(variable_named(name, rules).map_err(|error| match error {
            FormatError::Unsupported(_) => unsupported(),
            other => other,
        })?),
    };
    let fit = match (pad, from_end) {
        (false, false) => Fit::First(width),
        (false, true) => Fit::Last(width),
        (true, false) => Fit::PadRight(width),
        (true, true) => Fit::PadLeft(width),
    };
    Ok(Node::Fit {
        fit,
        inner: Box::new(inner),
    })
}

/// Parses the `target` of a `#{E:target}`, which only a user option can be.
fn parse_expand(target: &str) -> Result<Node, FormatError> {
    let name = target
        .strip_prefix('@')
        .ok_or_else(|| FormatError::NotUserOption(target.into()))?;
    user_option_named(name).map(Node::Expand)
}

/// The user option a `@name` names, given the text after its `@`.
fn user_option_named(name: &str) -> Result<String, FormatError> {
    if !is_user_option_name(name) {
        return Err(FormatError::BadUserName(name.into()));
    }
    Ok(name.to_owned())
}

/// Parses the `body` of a `#[body]`, which may not hold a `#(command)`.
fn parse_style_run(body: &str, rules: Rules<'_>, depth: usize) -> Result<Node, FormatError> {
    let nodes = parse_nodes(body, rules, depth + 1)?;
    let source = match nodes.as_slice() {
        [] => "",
        [Node::Literal(text)] => text,
        _ => {
            let mut jobs = Vec::new();
            commands(&nodes, &mut jobs);
            if let Some(command) = jobs.first() {
                return Err(FormatError::JobInStyle((*command).to_owned()));
            }
            return Ok(Node::Style(StyleRun::Dynamic(nodes)));
        }
    };
    Ok(Node::Style(StyleRun::Fixed {
        words: parse_style_words(source).map_err(FormatError::Style)?,
        source: source.to_owned(),
    }))
}

/// Parses the arms of a `#{?arms}`.
fn parse_conditional(text: &str, rules: Rules<'_>, depth: usize) -> Result<Node, FormatError> {
    let arguments = split_arguments(text, rules);
    let mut rest = arguments.as_slice();
    if rest.len() < 2 {
        return Err(arity("#{?}", "a condition and a value", rest.len()));
    }
    let mut arms = Vec::new();
    while let [condition, value, tail @ ..] = rest {
        let condition = parse_condition(condition, rules, depth)?;
        arms.push((condition, parse_nodes(value, rules, depth + 1)?));
        rest = tail;
    }
    let otherwise = match rest {
        [last] => parse_nodes(last, rules, depth + 1)?,
        _ => Vec::new(),
    };
    Ok(Node::Choose { arms, otherwise })
}

/// Parses a conditional's condition: a format if it holds a `#`, else a
/// user option's `@name` or the name of a variable.
fn parse_condition(text: &str, rules: Rules<'_>, depth: usize) -> Result<Condition, FormatError> {
    if text.is_empty() {
        return Err(FormatError::EmptyCondition);
    }
    if text.contains('#') {
        return parse_nodes(text, rules, depth + 1).map(Condition::Format);
    }
    if let Some(name) = text.strip_prefix('@') {
        return user_option_named(name).map(Condition::User);
    }
    let variable = Variable::from_name(text).ok_or_else(|| FormatError::Unknown(text.into()))?;
    in_scope(variable, rules).map(Condition::Variable)
}

/// Parses the operands of a `#{OP:operands}`.
fn parse_operator(
    operator: Operator,
    text: &str,
    rules: Rules<'_>,
    depth: usize,
) -> Result<Node, FormatError> {
    let arguments = split_arguments(text, rules);
    let parse = |text: &str| parse_nodes(text, rules, depth + 1);
    Ok(match (operator, arguments.as_slice()) {
        (Operator::Compare(op), [left, right]) => Node::Compare {
            op,
            left: parse(left)?,
            right: parse(right)?,
        },
        (Operator::Compare(op), _) => {
            return Err(arity(op.construct(), "2 values", arguments.len()));
        }
        (Operator::Logic(op @ (Logic::Not | Logic::Truth)), [operand]) => Node::Logic {
            op,
            operands: vec![parse(operand)?],
        },
        (Operator::Logic(op @ (Logic::Not | Logic::Truth)), _) => {
            return Err(arity(op.construct(), "1 value", arguments.len()));
        }
        (Operator::Logic(op), operands) => Node::Logic {
            op,
            operands: operands
                .iter()
                .map(|operand| parse(operand))
                .collect::<Result<_, _>>()?,
        },
    })
}

/// The error for a construct given `given` arguments where it `takes` others.
fn arity(construct: &'static str, takes: &'static str, given: usize) -> FormatError {
    FormatError::Arity {
        construct,
        takes,
        given,
    }
}

impl Comparison {
    /// The construct as an error names it, such as `#{==:}`.
    fn construct(self) -> &'static str {
        match self {
            Comparison::Eq => "#{==:}",
            Comparison::Ne => "#{!=:}",
            Comparison::Lt => "#{<:}",
            Comparison::Gt => "#{>:}",
            Comparison::Le => "#{<=:}",
            Comparison::Ge => "#{>=:}",
        }
    }
}

impl Logic {
    /// The construct as an error names it, such as `#{!:}`.
    fn construct(self) -> &'static str {
        match self {
            Logic::Any => "#{||:}",
            Logic::All => "#{&&:}",
            Logic::Not => "#{!:}",
            Logic::Truth => "#{!!:}",
        }
    }
}

/// The variable a `#{...}` holds, whose `body` is the text between the braces.
fn variable_named(body: &str, rules: Rules<'_>) -> Result<Variable, FormatError> {
    let is_name = !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !is_name {
        return Err(FormatError::Unsupported(format!("#{{{body}}}")));
    }
    let variable = Variable::from_name(body).ok_or_else(|| FormatError::Unknown(body.into()))?;
    in_scope(variable, rules)
}

/// `variable`, if the rows of `rules` can answer it.
fn in_scope(variable: Variable, rules: Rules<'_>) -> Result<Variable, FormatError> {
    if variable.scope() > rules.scope {
        return Err(FormatError::OutOfScope {
            name: variable.name(),
            command: rules.command,
        });
    }
    Ok(variable)
}

/// Appends `text` to the literal that ends `nodes`, or as a new one.
fn push_literal(nodes: &mut Vec<Node>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Node::Literal(last)) = nodes.last_mut() {
        last.push_str(text);
    } else {
        nodes.push(Node::Literal(text.to_owned()));
    }
}

/// The byte index in `text` of the first `close` that is not escaped and not
/// inside a nested `#{…}`: the end of a construct whose body starts at
/// `text`.
pub(super) fn closing(text: &str, close: u8, rules: Rules<'_>) -> Option<usize> {
    TopLevel::new(text, rules)
        .find(|&(_, byte)| byte == close)
        .map(|(at, _)| at)
}

/// `body` split at each `,` that is not escaped and not inside a nested
/// `#{…}`. There is always at least one argument.
fn split_arguments<'t>(body: &'t str, rules: Rules<'_>) -> Vec<&'t str> {
    let mut arguments = Vec::new();
    let mut start = 0;
    for (at, _) in TopLevel::new(body, rules).filter(|&(_, byte)| byte == b',') {
        arguments.push(&body[start..at]);
        start = at + 1;
    }
    arguments.push(&body[start..]);
    arguments
}

/// The bytes of a text that sit outside every nested `#{…}` and every
/// complete `#(…)`, and are not part of an escape (`##`, `#,`, `#}`), with
/// their byte indices. When the text may name environment variables, those
/// of a reference and of `$$` are left out too.
///
/// Only ASCII bytes are ever looked for, and an ASCII byte is never part of
/// a longer UTF-8 character, so each index is on a character boundary.
struct TopLevel<'t> {
    /// The text.
    text: &'t str,
    /// The text's bytes.
    bytes: &'t [u8],
    /// The index of the next byte to look at.
    at: usize,
    /// How many `#{` are open.
    depth: usize,
    /// Where each `(` closes, found the first time a `#(` is met.
    ends: Option<Vec<Option<usize>>>,
    /// Whether the text may name environment variables.
    references: bool,
}

impl<'t> TopLevel<'t> {
    fn new(text: &'t str, rules: Rules<'_>) -> Self {
        TopLevel {
            text,
            bytes: text.as_bytes(),
            at: 0,
            depth: 0,
            ends: None,
            references: rules.environment.is_some(),
        }
    }
}

impl TopLevel<'_> {
    /// Steps over the reference or the `$$` that the `$` at `at` starts, and
    /// tells whether it starts one.
    fn skip_dollar(&mut self, at: usize) -> bool {
        match dollar(&self.text[at..]) {
            Ok((_, length)) if length > 1 => {
                self.at = at + length;
                true
            }
            _ => false,
        }
    }
}

impl Iterator for TopLevel<'_> {
    type Item = (usize, u8);

    fn next(&mut self) -> Option<(usize, u8)> {
        while let Some(&byte) = self.bytes.get(self.at) {
            let at = self.at;
            self.at += 1;
            match (byte, self.bytes.get(self.at)) {
                (b'#', Some(b'#' | b',' | b'}')) => self.at += 1,
                (b'#', Some(b'{')) => {
                    self.depth += 1;
                    self.at += 1;
                }
                (b'#', Some(b'(')) => {
                    let ends = self.ends.get_or_insert_with(|| parens::ends(self.bytes));
                    if let Some(close) = ends[self.at] {
                        self.at = close + 1;
                    }
                }
                (b'$', _) if self.references && self.skip_dollar(at) => {}
                (b'}', _) if self.depth > 0 => self.depth -= 1,
                _ if self.depth == 0 => return Some((at, byte)),
                _ => {}
            }
        }
        None
    }
}

/// Whether `nodes` name `variable` anywhere, in every branch. An `E:`
/// names it when `expand` says the option it expands does.
pub(super) fn uses(
    nodes: &[Node],
    variable: Variable,
    expand: &mut dyn FnMut(&str) -> bool,
) -> bool {
    nodes.iter().any(|node| node.uses(variable, expand))
}

impl Node {
    /// Whether the node names `variable` anywhere. An `E:` names it when
    /// `expand` says the option it expands does.
    fn uses(&self, variable: Variable, expand: &mut dyn FnMut(&str) -> bool) -> bool {
        match self {
            Node::Literal(_)
            | Node::Job(_)
            | Node::Time(_)
            | Node::Style(StyleRun::Fixed { .. })
            | Node::User(_)
            | Node::Environment(_) => false,
            Node::Expand(name) => expand(name),
            Node::Variable(named) => *named == variable,
            Node::Choose { arms, otherwise } => {
                arms.iter().any(|(condition, value)| {
                    condition.uses(variable, expand) || uses(value, variable, expand)
                }) || uses(otherwise, variable, expand)
            }
            Node::Compare { left, right, .. } => {
                uses(left, variable, expand) || uses(right, variable, expand)
            }
            Node::Logic { operands, .. } => operands
                .iter()
                .any(|operand| uses(operand, variable, expand)),
            Node::Style(StyleRun::Dynamic(nodes)) => uses(nodes, variable, expand),
            Node::Fit { inner, .. } => inner.uses(variable, expand),
        }
    }
}

/// Appends the command of every `#(command)` in `nodes` to `out`, in order.
pub(super) fn commands<'n>(nodes: &'n [Node], out: &mut Vec<&'n str>) {
    for node in nodes {
        match node {
            Node::Job(command) => out.push(command),
            Node::Choose { arms, otherwise } => {
                for (condition, value) in arms {
                    if let Condition::Format(nodes) = condition {
                        commands(nodes, out);
                    }
                    commands(value, out);
                }
                commands(otherwise, out);
            }
            Node::Compare { left, right, .. } => {
                commands(left, out);
                commands(right, out);
            }
            Node::Logic { operands, .. } => operands.iter().for_each(|nodes| commands(nodes, out)),
            Node::Style(StyleRun::Dynamic(nodes)) => commands(nodes, out),
            Node::Literal(_)
            | Node::Variable(_)
            | Node::Style(StyleRun::Fixed { .. })
            | Node::User(_)
            | Node::Environment(_)
            | Node::Expand(_)
            | Node::Time(_)
            | Node::Fit { .. } => {}
        }
    }
}

impl Condition {
    /// Whether the condition names `variable` anywhere. An `E:` names it
    /// when `expand` says the option it expands does.
    fn uses(&self, variable: Variable, expand: &mut dyn FnMut(&str) -> bool) -> bool {
        match self {
            Condition::Variable(named) => *named == variable,
            Condition::User(_) => false,
            Condition::Format(nodes) => uses(nodes, variable, expand),
        }
    }
}
