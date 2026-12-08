//! The parser: format text into a tree of [`Node`]s.

use super::{FormatError, Scope, Variable};

/// One piece of a parsed format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Node {
    /// Text written as it is.
    Literal(String),
    /// A variable, replaced by its value.
    Variable(Variable),
}

/// What a format may name: the variables of rows of `scope`, for the error
/// that names `command` when it names a narrower one.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rules {
    /// The rows the format describes.
    pub(super) scope: Scope,
    /// The command whose rows they are.
    pub(super) command: &'static str,
}

/// Parses `text`, which sits `depth` constructs deep in its format.
pub(super) fn parse_nodes(
    text: &str,
    rules: Rules,
    depth: usize,
) -> Result<Vec<Node>, FormatError> {
    let mut nodes = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('#') {
        push_literal(&mut nodes, &rest[..at]);
        rest = parse_hash(&rest[at + 1..], rules, depth, &mut nodes)?;
    }
    push_literal(&mut nodes, rest);
    Ok(nodes)
}

/// Parses what follows one `#` in `after` onto `nodes`, and gives the text
/// after it.
fn parse_hash<'t>(
    after: &'t str,
    rules: Rules,
    depth: usize,
    nodes: &mut Vec<Node>,
) -> Result<&'t str, FormatError> {
    let mut chars = after.chars();
    let next = chars.next().ok_or(FormatError::LoneHash)?;
    let rest = chars.as_str();
    match next {
        '#' | ',' | '}' => push_literal(nodes, next.encode_utf8(&mut [0; 4])),
        '{' => {
            let end = rest.find('}').ok_or(FormatError::Unclosed)?;
            nodes.push(parse_braced(&rest[..end], rules, depth)?);
            return Ok(&rest[end + 1..]);
        }
        '(' | '[' | 'H' | 'h' => return Err(FormatError::Unsupported(format!("#{next}"))),
        alias => {
            let variable =
                Variable::from_alias(alias).ok_or(FormatError::UnknownSequence(alias))?;
            nodes.push(Node::Variable(in_scope(variable, rules)?));
        }
    }
    Ok(rest)
}

/// Parses the `body` of a `#{body}`.
fn parse_braced(body: &str, rules: Rules, _depth: usize) -> Result<Node, FormatError> {
    variable_named(body, rules).map(Node::Variable)
}

/// The variable a `#{...}` holds, whose `body` is the text between the braces.
fn variable_named(body: &str, rules: Rules) -> Result<Variable, FormatError> {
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
fn in_scope(variable: Variable, rules: Rules) -> Result<Variable, FormatError> {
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

/// Whether `nodes` name `variable` anywhere.
pub(super) fn uses(nodes: &[Node], variable: Variable) -> bool {
    nodes.iter().any(|node| match node {
        Node::Literal(_) => false,
        Node::Variable(named) => *named == variable,
    })
}
