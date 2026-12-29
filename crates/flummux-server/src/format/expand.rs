//! The evaluator: a parsed format's [`Node`]s, expanded against a
//! [`Context`] into a [`Sink`], within [`Limits`].

use flummux_protocol::Style;

use super::age;
use super::fit;
use super::parse::modifiers::Modifiers;
use super::parse::{Comparison, Condition, Logic, Node, StyleRun};
use super::user::Expansion;
use super::{
    Conversion, ExpandError, Fields, MAX_E_DEPTH, MAX_EXPANDED_BYTES, MAX_STEPS, UserValues, Value,
    Variable,
};
use crate::host;
use crate::render::{StyleWord, apply_style, parse_style_words};

/// What a format is expanded against.
pub(crate) struct Context<'a> {
    /// The row that answers the format's variables.
    pub(crate) row: &'a dyn Fields,
    /// The user options `#{@name}` and `#{E:@name}` read.
    pub(crate) user: UserValues<'a>,
    /// The current time, in whole seconds since the Unix epoch.
    pub(crate) now: u64,
}

/// Text of one style, from a styled expansion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Span {
    /// The colours and attributes of the text.
    pub(crate) style: Style,
    /// The text, with values as they are.
    pub(crate) text: String,
}

/// What an expansion may still spend.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    /// Steps: each node visited, each condition tested, each operand judged
    /// and each substitution is one, and a substitution takes more for its
    /// searches and for the pieces it writes.
    pub(super) steps: usize,
    /// Bytes written to a sink, and those a substitution writes to the text
    /// it gives.
    pub(super) bytes: usize,
}

impl Limits {
    /// The bounds of every expansion: [`MAX_STEPS`] and
    /// [`MAX_EXPANDED_BYTES`].
    pub(super) const DEFAULT: Limits = Limits {
        steps: MAX_STEPS,
        bytes: MAX_EXPANDED_BYTES,
    };

    /// Takes `steps` steps, or fails and leaves none.
    pub(super) fn take_steps(&mut self, steps: usize) -> Result<(), ExpandError> {
        charge(&mut self.steps, steps, ExpandError::TooManySteps)
    }

    /// Takes `bytes` bytes, or fails and leaves none.
    pub(super) fn take_bytes(&mut self, bytes: usize) -> Result<(), ExpandError> {
        charge(&mut self.bytes, bytes, ExpandError::TooLarge)
    }
}

/// Where an expansion writes. Each method gives the number of bytes it
/// wrote, which the expansion counts against its bound.
pub(super) trait Sink {
    /// Writes text of the format itself.
    fn literal(&mut self, text: &str) -> usize;
    /// Writes a variable's value.
    fn value(&mut self, text: &str) -> usize;
    /// Sets the style of what follows to `words`, whose text is `source`.
    fn style(&mut self, words: &[StyleWord], source: &str) -> usize;
}

/// A sink that appends to a string, with values escaped when `escape` is
/// set (see the module docs of [`super`]).
pub(super) struct TextSink<'o> {
    /// The string written to.
    pub(super) out: &'o mut String,
    /// Whether values are escaped.
    pub(super) escape: bool,
}

impl Sink for TextSink<'_> {
    fn literal(&mut self, text: &str) -> usize {
        self.out.push_str(text);
        text.len()
    }

    fn value(&mut self, text: &str) -> usize {
        if !self.escape {
            return self.literal(text);
        }
        let start = self.out.len();
        push_escaped(self.out, text);
        self.out.len() - start
    }

    /// Writes the style back in format syntax, as `#[source]` with each `#`
    /// doubled and each whitespace character a space, so the text it prints
    /// reads back as the same style. A valid style holds no backslash, and
    /// its only control characters are whitespace, so this holds whether
    /// values are escaped or not.
    fn style(&mut self, _words: &[StyleWord], source: &str) -> usize {
        let start = self.out.len();
        self.out.push_str("#[");
        for c in source.chars() {
            match c {
                '#' => self.out.push_str("##"),
                c if c.is_whitespace() => self.out.push(' '),
                c => self.out.push(c),
            }
        }
        self.out.push(']');
        self.out.len() - start
    }
}

/// A sink that gathers text into [`Span`]s by style, values unescaped.
pub(super) struct StyledSink {
    /// The style `#[default]` returns to.
    base: Style,
    /// The style of the text written next.
    current: Style,
    /// The text so far; neighbours differ in style and none is empty.
    spans: Vec<Span>,
}

impl StyledSink {
    /// A sink whose text starts in `base`.
    pub(super) fn new(base: Style) -> StyledSink {
        StyledSink {
            base,
            current: base,
            spans: Vec::new(),
        }
    }

    /// The text written, by style.
    pub(super) fn into_spans(self) -> Vec<Span> {
        self.spans
    }
}

impl Sink for StyledSink {
    fn literal(&mut self, text: &str) -> usize {
        match self.spans.last_mut() {
            _ if text.is_empty() => {}
            Some(last) if last.style == self.current => last.text.push_str(text),
            _ => self.spans.push(Span {
                style: self.current,
                text: text.to_owned(),
            }),
        }
        text.len()
    }

    fn value(&mut self, text: &str) -> usize {
        self.literal(text)
    }

    /// Applies the style to the text that follows; it writes nothing.
    fn style(&mut self, words: &[StyleWord], _source: &str) -> usize {
        self.current = apply_style(self.current, words, self.base);
        0
    }
}

/// Expands `nodes` against `ctx` into `sink`, within `limits`, and leaves in
/// `limits` what the expansion did not spend.
///
/// # Errors
///
/// [`ExpandError`] once the expansion passes a bound. What the sink was
/// given before then is part of an expansion that failed.
pub(super) fn expand(
    nodes: &[Node],
    ctx: &Context<'_>,
    limits: &mut Limits,
    sink: &mut dyn Sink,
) -> Result<(), ExpandError> {
    let mut evaluator = Evaluator {
        ctx,
        left: *limits,
        depth: 0,
        in_style: false,
    };
    let expanded = evaluator.run(nodes, sink);
    *limits = evaluator.left;
    expanded
}

/// One expansion in progress.
struct Evaluator<'c> {
    /// What the format is expanded against.
    ctx: &'c Context<'c>,
    /// What the expansion may still spend.
    left: Limits,
    /// How many `E:` expansions the nodes being expanded sit inside.
    depth: usize,
    /// Whether what is written goes into the text of a style run, which a
    /// variable's text and a command's output must not reach. A user option
    /// and an environment variable may.
    in_style: bool,
}

impl Evaluator<'_> {
    /// Expands `nodes` into `sink`.
    fn run(&mut self, nodes: &[Node], sink: &mut dyn Sink) -> Result<(), ExpandError> {
        for node in nodes {
            self.step()?;
            match node {
                Node::Literal(text) => {
                    let written = sink.literal(text);
                    self.spend(written)?;
                }
                Node::Variable(variable) => self.variable(*variable, sink)?,
                Node::Choose { arms, otherwise } => self.choose(arms, otherwise, sink)?,
                Node::Compare { op, left, right } => self.compare(*op, left, right, sink)?,
                Node::Logic { op, operands } => self.logic(*op, operands, sink)?,
                Node::Style(run) => self.style(run, sink)?,
                Node::User(name) => {
                    let written = self.ctx.user.text(name).map_or(0, |text| sink.value(text));
                    self.spend(written)?;
                }
                Node::Environment(text) => {
                    let written = sink.value(text);
                    self.spend(written)?;
                }
                Node::Expand(name) => self.expand_option(name, sink)?,
                Node::Time(conversion) => self.time(*conversion, sink)?,
                Node::Job(command) => self.job(command, sink)?,
                Node::Modified { modifiers, inner } => self.modified(modifiers, inner, sink)?,
            }
        }
        Ok(())
    }

    /// Writes the value of `inner` with each of `modifiers` applied, one
    /// step for each substitution besides what its searches cost. In a style
    /// run the value is one that may stand there, or an error.
    fn modified(
        &mut self,
        modifiers: &Modifiers,
        inner: &Node,
        sink: &mut dyn Sink,
    ) -> Result<(), ExpandError> {
        let mut text = self.raw_as(std::slice::from_ref(inner), self.in_style)?;
        if modifiers.age {
            text = age::relative(&text, self.ctx.now);
        }
        for substitution in &modifiers.substitutions {
            self.step()?;
            text = substitution.apply(&text, &mut self.left)?;
        }
        for fit in [modifiers.cut, modifiers.pad].into_iter().flatten() {
            text = fit::fit(&text, fit);
        }
        let written = sink.value(&text);
        self.spend(written)
    }

    /// Expands the configuration's value of the user option `name` as a
    /// format, one `E:` deeper. A session's own value is inserted as text,
    /// and nothing is written if the option is not set.
    fn expand_option(&mut self, name: &str, sink: &mut dyn Sink) -> Result<(), ExpandError> {
        let format = match self.ctx.user.expansion(name) {
            None => return Ok(()),
            Some(Expansion::Text(text)) => {
                let written = sink.value(text);
                return self.spend(written);
            }
            Some(Expansion::Format(format)) => format,
        };
        let format = format.as_ref().map_err(|reason| ExpandError::NotAFormat {
            name: name.to_owned(),
            reason: reason.to_string(),
        })?;
        if self.depth == MAX_E_DEPTH {
            return Err(ExpandError::TooDeep);
        }
        self.depth += 1;
        let expanded = self.run(&format.nodes, sink);
        self.depth -= 1;
        expanded
    }

    /// Sets the style of what follows. One that is not only the format's own
    /// text is expanded and checked first; a variable whose value is text is
    /// an error in it, a user option or an environment variable is not.
    fn style(&mut self, run: &StyleRun, sink: &mut dyn Sink) -> Result<(), ExpandError> {
        let written = match run {
            StyleRun::Fixed { words, source } => sink.style(words, source),
            StyleRun::Dynamic(nodes) => {
                let text = self.raw_as(nodes, true)?;
                let words = parse_style_words(&text).map_err(|reason| ExpandError::Style {
                    style: escaped(&text),
                    reason: escaped(&reason),
                })?;
                sink.style(&words, &text)
            }
        };
        self.spend(written)
    }

    /// Expands the value of the first arm whose condition is true, else
    /// `otherwise`. No other value is expanded.
    fn choose(
        &mut self,
        arms: &[(Condition, Vec<Node>)],
        otherwise: &[Node],
        sink: &mut dyn Sink,
    ) -> Result<(), ExpandError> {
        for (condition, value) in arms {
            self.step()?;
            if self.holds(condition)? {
                return self.run(value, sink);
            }
        }
        self.run(otherwise, sink)
    }

    /// Whether `condition` is true.
    fn holds(&mut self, condition: &Condition) -> Result<bool, ExpandError> {
        Ok(match condition {
            Condition::Variable(variable) => match self.value(*variable) {
                Some(Value::Text(text)) => is_true(&text),
                Some(Value::Number(number)) => number != 0,
                None => false,
            },
            Condition::User(name) => self.ctx.user.text(name).is_some_and(is_true),
            Condition::Format(nodes) => self.truth(nodes)?,
        })
    }

    /// Writes `1` if the operands' text compares as `op` says, else `0`.
    fn compare(
        &mut self,
        op: Comparison,
        left: &[Node],
        right: &[Node],
        sink: &mut dyn Sink,
    ) -> Result<(), ExpandError> {
        let (left, right) = (self.raw(left)?, self.raw(right)?);
        let holds = match op {
            Comparison::Eq => left == right,
            Comparison::Ne => left != right,
            Comparison::Lt => left < right,
            Comparison::Gt => left > right,
            Comparison::Le => left <= right,
            Comparison::Ge => left >= right,
        };
        self.boolean(holds, sink)
    }

    /// Writes `1` if the operands combine to true under `op`, else `0`.
    fn logic(
        &mut self,
        op: Logic,
        operands: &[Vec<Node>],
        sink: &mut dyn Sink,
    ) -> Result<(), ExpandError> {
        let holds = match op {
            Logic::Any | Logic::Truth => self.first(operands, true)?,
            Logic::All => self.first(operands, false)?,
            Logic::Not => !self.first(operands, true)?,
        };
        self.boolean(holds, sink)
    }

    /// `wanted` if an operand's truth is `wanted`, else its opposite. The
    /// operands are expanded in order, up to the first that decides.
    fn first(&mut self, operands: &[Vec<Node>], wanted: bool) -> Result<bool, ExpandError> {
        for operand in operands {
            self.step()?;
            if self.truth(operand)? == wanted {
                return Ok(wanted);
            }
        }
        Ok(!wanted)
    }

    /// Whether the expansion of `nodes` is true.
    fn truth(&mut self, nodes: &[Node]) -> Result<bool, ExpandError> {
        Ok(is_true(&self.raw(nodes)?))
    }

    /// The expansion of `nodes` as unescaped text, under the same bounds,
    /// for an operand: what it gives is judged, never written.
    fn raw(&mut self, nodes: &[Node]) -> Result<String, ExpandError> {
        self.raw_as(nodes, false)
    }

    /// The expansion of `nodes` as unescaped text, under the same bounds,
    /// with `in_style` telling whether it is the text of a style run.
    fn raw_as(&mut self, nodes: &[Node], in_style: bool) -> Result<String, ExpandError> {
        let mut out = String::new();
        let mut sink = TextSink {
            out: &mut out,
            escape: false,
        };
        let outer = std::mem::replace(&mut self.in_style, in_style);
        let expanded = self.run(nodes, &mut sink);
        self.in_style = outer;
        expanded.map(|()| out)
    }

    /// Writes `1` for true and `0` for false.
    fn boolean(&mut self, holds: bool, sink: &mut dyn Sink) -> Result<(), ExpandError> {
        let written = sink.literal(if holds { "1" } else { "0" });
        self.spend(written)
    }

    /// The value of `variable`: the row's host name, whole or up to its
    /// first `.`, or what the row answers.
    fn value(&self, variable: Variable) -> Option<Value<'_>> {
        match variable {
            Variable::Host => Some(Value::Text(self.ctx.row.host_name())),
            Variable::HostShort => Some(Value::Text(
                host::short(&self.ctx.row.host_name()).to_owned().into(),
            )),
            _ => self.ctx.row.value(variable),
        }
    }

    /// Writes the value of `variable`, if the row has one. A text value
    /// may hold outside text, so it is never written into a style run.
    fn variable(&mut self, variable: Variable, sink: &mut dyn Sink) -> Result<(), ExpandError> {
        let written = match self.value(variable) {
            Some(Value::Text(_)) if self.in_style => {
                return Err(ExpandError::TextInStyle(variable.name()));
            }
            Some(Value::Text(text)) => sink.value(&text),
            Some(Value::Number(number)) => sink.value(&number.to_string()),
            None => 0,
        };
        self.spend(written)
    }

    /// Writes `conversion` of the row's reading of the local time, if it
    /// has one.
    fn time(&mut self, conversion: Conversion, sink: &mut dyn Sink) -> Result<(), ExpandError> {
        let Some(time) = self.ctx.row.local_time() else {
            return Ok(());
        };
        let mut text = String::new();
        conversion.write(time, &mut text);
        let written = sink.literal(&text);
        self.spend(written)
    }

    /// Writes the output of the `#(command)` `command`, if it has one. The
    /// output comes from outside, so it is never written into a style run.
    fn job(&mut self, command: &str, sink: &mut dyn Sink) -> Result<(), ExpandError> {
        if self.in_style {
            return Err(ExpandError::JobInStyle);
        }
        let written = self
            .ctx
            .row
            .job_output(command)
            .map_or(0, |text| sink.value(text));
        self.spend(written)
    }

    /// Counts one step against the bound.
    fn step(&mut self) -> Result<(), ExpandError> {
        self.left.take_steps(1)
    }

    /// Counts `bytes` written against the bound.
    fn spend(&mut self, bytes: usize) -> Result<(), ExpandError> {
        self.left.take_bytes(bytes)
    }
}

/// Takes `cost` from `left`, or fails with `over` and leaves nothing in
/// `left`, so that one rule holds for steps and bytes alike.
fn charge(left: &mut usize, cost: usize, over: ExpandError) -> Result<(), ExpandError> {
    if let Some(rest) = left.checked_sub(cost) {
        *left = rest;
        Ok(())
    } else {
        *left = 0;
        Err(over)
    }
}

/// Whether a value is true: neither empty nor `0`.
fn is_true(text: &str) -> bool {
    !text.is_empty() && text != "0"
}

/// `text` with each control character and backslash as the octal of its
/// bytes.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    push_escaped(&mut out, text);
    out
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
pub(crate) fn push_escaped(out: &mut String, text: &str) {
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
    use super::*;
    use crate::format::parse::{Rules, parse_nodes};
    use crate::format::{Scope, UserOptions, UserValues};

    /// The expansion of `text`, parsed for panes, against the sample row
    /// and no user options, with `steps` steps to spend.
    fn within(text: &str, steps: usize) -> Result<String, ExpandError> {
        let rules = Rules {
            scope: Scope::Pane,
            command: "x",
            status: false,
            environment: None,
        };
        let nodes = parse_nodes(text, rules, 0).unwrap();
        let mut out = String::new();
        let limits = &mut Limits {
            steps,
            bytes: Limits::DEFAULT.bytes,
        };
        let sink = &mut TextSink {
            out: &mut out,
            escape: true,
        };
        let (row, user) = (super::super::tests::sample(), UserOptions::default());
        let ctx = Context {
            row: &row,
            user: UserValues::new(&user, None),
            now: 0,
        };
        expand(&nodes, &ctx, limits, sink)?;
        Ok(out)
    }

    #[test]
    fn every_node_costs_a_step() {
        assert_eq!(within("#S#S#S#S", 3), Err(ExpandError::TooManySteps));
    }

    #[test]
    fn only_the_chosen_branch_costs_steps() {
        assert_eq!(within("#{?pane_active,x,#S#S#S#S#S}", 4), Ok("x".into()));
    }

    #[test]
    fn every_condition_tested_and_operand_judged_costs_a_step() {
        assert_eq!(within("#{||:,,,,}", 6), Ok("0".into()));
        assert_eq!(within("#{||:,,,,}", 5), Err(ExpandError::TooManySteps));
        assert_eq!(within("#{?@x,,@x,,@x,}", 4), Ok(String::new()));
        assert_eq!(within("#{?@x,,@x,,@x,}", 3), Err(ExpandError::TooManySteps));
    }
}
