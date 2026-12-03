//! Parses tmux command lines such as `split-window -h` into bindings.

use std::path::PathBuf;

use super::{Binding, PanePattern, SendKey};
use crate::command::{Axis, Direction, PaneTarget, WindowTarget};
use crate::keys::Key;

/// The four direction flags, shared by `select-pane` and `resize-pane`.
const DIRECTIONS: [(&str, Direction); 4] = [
    ("-U", Direction::Up),
    ("-D", Direction::Down),
    ("-L", Direction::Left),
    ("-R", Direction::Right),
];

/// The most cells one `resize-pane` may move a border by.
const MAX_RESIZE: u16 = 1000;

/// Why a command line was not understood.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CommandLineError {
    /// The line holds no command.
    #[error("empty command")]
    Empty,
    /// A quote was opened and never closed.
    #[error("unterminated quote")]
    UnterminatedQuote,
    /// The command word names no known command.
    #[error("unknown command: {0}")]
    UnknownCommand(String),
    /// The command does not take this flag.
    #[error("unknown flag {flag} for {command}")]
    UnknownFlag {
        /// The command that was given the flag.
        command: &'static str,
        /// The flag as written, dash included.
        flag: String,
    },
    /// An argument is malformed, out of range, repeated or conflicts with
    /// another.
    #[error("invalid argument {argument:?} for {command}")]
    BadArgument {
        /// The command that was given the argument.
        command: &'static str,
        /// The argument as written.
        argument: String,
    },
    /// The pattern of an `if-pane-command` is not a regular expression.
    #[error("invalid pattern {pattern:?} for if-pane-command: {reason}")]
    BadPattern {
        /// The pattern as written.
        pattern: String,
        /// Why it was refused.
        reason: String,
    },
    /// A branch of an `if-pane-command` is not a command line.
    #[error("invalid branch {branch:?} for if-pane-command: {reason}")]
    BadBranch {
        /// The branch as written.
        branch: String,
        /// Why it was refused.
        reason: Box<CommandLineError>,
    },
    /// A flag that needs a value, or a command that needs a flag, has none.
    #[error("{command} needs {flag}")]
    MissingArgument {
        /// The command that lacks the argument.
        command: &'static str,
        /// The flag that is missing or has no value.
        flag: &'static str,
    },
}

/// What a command accepts and how its arguments become a binding.
struct Spec {
    /// The command word.
    name: &'static str,
    /// The short word tmux also accepts for it.
    alias: Option<&'static str>,
    /// Flags that stand alone.
    switches: &'static [&'static str],
    /// Flags followed by a value.
    valued: &'static [&'static str],
    /// Whether the four direction flags are accepted.
    directions: bool,
    /// How many non-flag arguments follow.
    positionals: usize,
    /// Builds the binding from the scanned arguments.
    build: Build,
}

/// How a command's arguments become a binding.
enum Build {
    /// Every scanned argument list is valid.
    Infallible(fn(&Scanned) -> Binding),
    /// The arguments may be malformed.
    Fallible(fn(&Spec, &Scanned) -> Result<Binding, CommandLineError>),
}

/// The arguments of one command line: at most one flag, plus positionals.
struct Scanned {
    /// The flag given and its value, if it takes one.
    flag: Option<(&'static str, Option<String>)>,
    /// The non-flag arguments, in order.
    positional: Vec<String>,
}

impl Scanned {
    /// The flag given, with its value borrowed.
    fn flag(&self) -> Option<(&'static str, Option<&str>)> {
        let (flag, value) = self.flag.as_ref()?;
        Some((flag, value.as_deref()))
    }
}

impl Spec {
    /// The canonical spelling of `arg` if this command takes it as a flag.
    fn flag_name(&self, arg: &str) -> Option<&'static str> {
        let direction = DIRECTIONS.iter().map(|(flag, _)| *flag);
        let directions = direction.filter(|_| self.directions);
        self.switches
            .iter()
            .chain(self.valued)
            .copied()
            .chain(directions)
            .find(|flag| *flag == arg)
    }

    /// A bad-argument error for `argument` of this command.
    fn bad(&self, argument: &str) -> CommandLineError {
        CommandLineError::BadArgument {
            command: self.name,
            argument: argument.to_owned(),
        }
    }

    /// Splits `args` into the one flag and the positionals this command takes.
    fn scan(&self, args: &[String]) -> Result<Scanned, CommandLineError> {
        let mut scanned = Scanned {
            flag: None,
            positional: Vec::new(),
        };
        let mut rest = args.iter();
        let mut options = true;
        while let Some(arg) = rest.next() {
            if options && arg == "--" {
                options = false;
                continue;
            }
            if !(options && arg.starts_with('-') && arg.len() > 1) {
                if scanned.positional.len() == self.positionals {
                    return Err(self.bad(arg));
                }
                scanned.positional.push(arg.clone());
                continue;
            }
            let Some(name) = self.flag_name(arg) else {
                return Err(CommandLineError::UnknownFlag {
                    command: self.name,
                    flag: arg.clone(),
                });
            };
            let value = if self.valued.contains(&name) {
                let missing = CommandLineError::MissingArgument {
                    command: self.name,
                    flag: name,
                };
                Some(rest.next().ok_or(missing)?.clone())
            } else {
                None
            };
            if scanned.flag.replace((name, value)).is_some() {
                return Err(self.bad(arg));
            }
        }
        Ok(scanned)
    }

    /// The error for a command that was given no flag.
    fn needs(&self, flag: &'static str) -> CommandLineError {
        CommandLineError::MissingArgument {
            command: self.name,
            flag,
        }
    }
}

/// A binding that takes no arguments.
const fn plain(name: &'static str, build: Build) -> Spec {
    Spec {
        name,
        alias: None,
        switches: &[],
        valued: &[],
        directions: false,
        positionals: 0,
        build,
    }
}

/// A command that takes no arguments and always means `binding`.
const fn fixed(name: &'static str, binding: fn(&Scanned) -> Binding) -> Spec {
    plain(name, Build::Infallible(binding))
}

/// A command that is also known by the tmux word `alias`.
const fn aliased(alias: &'static str, spec: Spec) -> Spec {
    Spec {
        alias: Some(alias),
        ..spec
    }
}

/// Every command a binding may name.
const SPECS: [Spec; 17] = [
    aliased("detach", fixed("detach-client", |_| Binding::Detach)),
    aliased("neww", fixed("new-window", |_| Binding::NewWindow)),
    Spec {
        switches: &["-2"],
        ..fixed("send-prefix", build_send_prefix)
    },
    aliased(
        "next",
        fixed("next-window", |_| Binding::SelectWindow(WindowTarget::Next)),
    ),
    aliased(
        "prev",
        fixed("previous-window", |_| {
            Binding::SelectWindow(WindowTarget::Previous)
        }),
    ),
    aliased(
        "last",
        fixed("last-window", |_| Binding::SelectWindow(WindowTarget::Last)),
    ),
    aliased(
        "lastp",
        fixed("last-pane", |_| Binding::SelectPane(PaneTarget::Last)),
    ),
    aliased(
        "splitw",
        Spec {
            switches: &["-h", "-v"],
            ..fixed("split-window", build_split)
        },
    ),
    aliased(
        "selectw",
        Spec {
            valued: &["-t"],
            ..plain("select-window", Build::Fallible(build_select_window))
        },
    ),
    aliased(
        "selectp",
        Spec {
            switches: &["-l"],
            valued: &["-t"],
            directions: true,
            ..plain("select-pane", Build::Fallible(build_select_pane))
        },
    ),
    aliased(
        "resizep",
        Spec {
            switches: &["-Z"],
            directions: true,
            positionals: 1,
            ..plain("resize-pane", Build::Fallible(build_resize))
        },
    ),
    aliased("killp", fixed("kill-pane", |_| Binding::KillPane)),
    aliased(
        "breakp",
        Spec {
            switches: &["-d"],
            ..fixed("break-pane", build_break)
        },
    ),
    aliased(
        "send",
        Spec {
            switches: &["-l"],
            positionals: usize::MAX,
            ..plain("send-keys", Build::Fallible(build_send_keys))
        },
    ),
    aliased(
        "display",
        Spec {
            positionals: usize::MAX,
            ..plain("display-message", Build::Fallible(build_display))
        },
    ),
    Spec {
        positionals: 3,
        ..plain("if-pane-command", Build::Fallible(build_if_pane_command))
    },
    aliased(
        "source",
        Spec {
            positionals: 1,
            ..fixed("source-file", build_source)
        },
    ),
];

/// The direction `flag` stands for.
fn direction_of(flag: &str) -> Option<Direction> {
    DIRECTIONS
        .iter()
        .find_map(|(name, direction)| (*name == flag).then_some(*direction))
}

/// `send-prefix [-2]`.
fn build_send_prefix(scanned: &Scanned) -> Binding {
    Binding::SendPrefix {
        second: matches!(scanned.flag(), Some(("-2", _))),
    }
}

/// `split-window [-h|-v]`.
fn build_split(scanned: &Scanned) -> Binding {
    let axis = match scanned.flag() {
        Some(("-h", _)) => Axis::LeftRight,
        _ => Axis::TopBottom,
    };
    Binding::SplitPane(axis)
}

/// `break-pane [-d]`.
fn build_break(scanned: &Scanned) -> Binding {
    Binding::BreakPane {
        focus: scanned.flag().is_none(),
    }
}

/// `select-window -t [:][=]N`.
fn build_select_window(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let Some((_, Some(target))) = scanned.flag() else {
        return Err(spec.needs("-t"));
    };
    let digits = target.strip_prefix(':').unwrap_or(target);
    let digits = digits.strip_prefix('=').unwrap_or(digits);
    let index = digits.parse().map_err(|_| spec.bad(target))?;
    Ok(Binding::SelectWindow(WindowTarget::Index(index)))
}

/// `select-pane -U|-D|-L|-R|-l` or `select-pane -t :.+|:.-`.
fn build_select_pane(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let target = match scanned.flag() {
        Some(("-l", _)) => PaneTarget::Last,
        Some(("-t", Some(":.+"))) => PaneTarget::Next,
        Some(("-t", Some(":.-"))) => PaneTarget::Previous,
        Some(("-t", Some(other))) => return Err(spec.bad(other)),
        Some((flag, _)) => direction_of(flag).map_or(PaneTarget::Last, PaneTarget::Towards),
        None => return Err(spec.needs("-U|-D|-L|-R|-l|-t")),
    };
    Ok(Binding::SelectPane(target))
}

/// `resize-pane -U|-D|-L|-R [N]` or `resize-pane -Z`.
fn build_resize(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let count = scanned.positional.first();
    let Some((flag, _)) = scanned.flag() else {
        return Err(spec.needs("-U|-D|-L|-R|-Z"));
    };
    let Some(direction) = direction_of(flag) else {
        return count.map_or(Ok(Binding::ZoomPane), |count| Err(spec.bad(count)));
    };
    let cells = match count {
        None => 1,
        Some(count) => count
            .parse()
            .ok()
            .filter(|cells| (1..=MAX_RESIZE).contains(cells))
            .ok_or_else(|| spec.bad(count))?,
    };
    Ok(Binding::ResizePane(direction, cells))
}

/// `send-keys [-l] KEY...`: arguments that name keys are keys unless `-l`.
fn build_send_keys(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    if scanned.positional.is_empty() {
        return Err(spec.needs("KEY"));
    }
    let literal = matches!(scanned.flag(), Some(("-l", _)));
    let keys = scanned
        .positional
        .iter()
        .map(|arg| match arg.parse::<Key>() {
            Ok(key) if !literal => SendKey::Key(key),
            _ => SendKey::Text(arg.clone()),
        })
        .collect();
    Ok(Binding::SendKeys(keys))
}

/// `display-message TEXT...`: the words are joined by single spaces.
fn build_display(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    if scanned.positional.is_empty() {
        return Err(spec.needs("TEXT"));
    }
    Ok(Binding::DisplayMessage(scanned.positional.join(" ")))
}

/// `if-pane-command PATTERN THEN [ELSE]`: the branches are command lines.
fn build_if_pane_command(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let [pattern, then, rest @ ..] = scanned.positional.as_slice() else {
        return Err(spec.needs(if scanned.positional.is_empty() {
            "PATTERN"
        } else {
            "THEN"
        }));
    };
    let pattern = PanePattern::new(pattern).map_err(|reason| CommandLineError::BadPattern {
        pattern: pattern.clone(),
        reason,
    })?;
    let branch = |line: &String| {
        parse_command(line)
            .map(Box::new)
            .map_err(|reason| CommandLineError::BadBranch {
                branch: line.clone(),
                reason: Box::new(reason),
            })
    };
    Ok(Binding::IfPaneCommand {
        pattern,
        then: branch(then)?,
        otherwise: rest.first().map(branch).transpose()?,
    })
}

/// `source-file [PATH]`.
fn build_source(scanned: &Scanned) -> Binding {
    Binding::SourceFile(scanned.positional.first().map(PathBuf::from))
}

/// Splits `line` on whitespace; single or double quotes group words, and
/// there are no escapes.
fn tokenize(line: &str) -> Result<Vec<String>, CommandLineError> {
    let mut tokens = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_with(String::new);
            }
            (None, c) if c.is_whitespace() => tokens.extend(word.take()),
            (_, c) => word.get_or_insert_with(String::new).push(c),
        }
    }
    if quote.is_some() {
        return Err(CommandLineError::UnterminatedQuote);
    }
    tokens.extend(word);
    Ok(tokens)
}

/// The binding a tmux command line stands for.
pub(crate) fn parse_command(line: &str) -> Result<Binding, CommandLineError> {
    parse_args(&tokenize(line)?)
}

/// The binding a command word followed by its arguments stands for, as a
/// shell would pass them.
pub(crate) fn parse_args(tokens: &[String]) -> Result<Binding, CommandLineError> {
    let (name, args) = tokens.split_first().ok_or(CommandLineError::Empty)?;
    let spec = SPECS
        .iter()
        .find(|spec| spec.name == name || spec.alias == Some(name.as_str()))
        .ok_or_else(|| CommandLineError::UnknownCommand(name.clone()))?;
    let scanned = spec.scan(args)?;
    match spec.build {
        Build::Infallible(build) => Ok(build(&scanned)),
        Build::Fallible(build) => build(spec, &scanned),
    }
}

#[cfg(test)]
mod tests;
