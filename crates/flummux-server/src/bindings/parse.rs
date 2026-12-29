//! Parses command lines, in the grammar of `docs/configuration.md`, into
//! bindings.

use std::fmt::Display;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::str::FromStr;

mod buffers;
mod copy;

use super::help::{self, HelpText};
use super::scan::Scanned;
use super::target::{TargetError, decimal};
use super::{
    Arrange, Binding, BufferBinding, PanePattern, ReadBinding, SendKey, ServerBinding, Template,
    lex,
};
use crate::command::{
    Axis, CaptureRange, Direction, LineBound, PaneTarget, TreeOptions, WindowTarget,
};
use crate::floating::tree::Collapsed;
use crate::floating::tree::preview::Preview;
use crate::format::{Environment, Format, FormatError, Scope};
use crate::keys::Key;
use crate::model::AgentId;
use crate::session_options::OptionError;

mod arrange;
mod highlight;
mod launch;
mod message;
mod option;

/// The four direction flags, shared by `select-pane` and `resize-pane`.
const DIRECTIONS: [(&str, Direction); 4] = [
    ("-U", Direction::Up),
    ("-D", Direction::Down),
    ("-L", Direction::Left),
    ("-R", Direction::Right),
];

/// Why a command line was not understood.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CommandLineError {
    /// The line holds no command.
    #[error("empty command")]
    Empty,
    /// A quote was opened and never closed.
    #[error("unterminated quote")]
    UnterminatedQuote,
    /// A backslash escape names no character.
    #[error("invalid escape {0}")]
    BadEscape(String),
    /// An unquoted `;`, which is reserved for command sequences.
    #[error("command sequences (;) are not supported yet; write \\; for a semicolon")]
    Sequence,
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
    /// A flag is given more than once.
    #[error("flag {flag} given twice for {command}")]
    RepeatedFlag {
        /// The command that was given the flag.
        command: &'static str,
        /// The flag repeated.
        flag: &'static str,
    },
    /// Two flags the command takes only one of are both given.
    #[error("{flag} cannot be combined with {with} for {command}")]
    ConflictingFlags {
        /// The command that was given the flags.
        command: &'static str,
        /// The later of the two flags.
        flag: &'static str,
        /// The earlier of the two flags.
        with: &'static str,
    },
    /// An argument is malformed, out of range or one more than the command
    /// takes.
    #[error("invalid argument {argument:?} for {command}")]
    BadArgument {
        /// The command that was given the argument.
        command: &'static str,
        /// The argument as written.
        argument: String,
    },
    /// A flag or a named argument is given a value it does not take.
    #[error("invalid argument {argument:?} for {command} {flag}: expected {expected}")]
    BadValue {
        /// The command that was given the value.
        command: &'static str,
        /// The flag, or the argument's name in the command's usage.
        flag: &'static str,
        /// The value as written, but for the blanks before a `resize-pane`
        /// count.
        argument: String,
        /// The values it takes, in words.
        expected: String,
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
    /// A `-t` or `-s` value is not a well-formed target. Whether it names anything
    /// is only known when it is resolved, against the state.
    #[error(transparent)]
    Target(#[from] TargetError),
    /// A flag that needs a value, or a command that needs a flag, has none.
    #[error("{command} needs {flag}")]
    MissingArgument {
        /// The command that lacks the argument.
        command: &'static str,
        /// The flag that is missing or has no value.
        flag: &'static str,
    },

    /// An option's name or value is one a session cannot be given.
    #[error(transparent)]
    Option(#[from] OptionError),
    /// A `-F` or `-c` value, or the text of `display-message`, does not parse
    /// as a format, or names a variable the command's rows cannot answer.
    #[error(transparent)]
    Format(#[from] FormatError),
    /// A `choose-tree` template is not a command line once an id is put in
    /// it.
    #[error("invalid template {template:?} for choose-tree: {reason}")]
    BadTemplate {
        /// The template as written.
        template: String,
        /// Why it was refused.
        reason: Box<CommandLineError>,
    },
    /// A `choose-tree` template runs a command that prints to the command
    /// line, which a chosen line has no command line to print to.
    #[error("invalid template {template:?} for choose-tree: {command} prints to the command line")]
    TemplatePrints {
        /// The template as written.
        template: String,
        /// The command that prints.
        command: &'static str,
    },
    /// A `choose-tree` template opens `choose-tree` with a template of its
    /// own, which would make checking it grow threefold with each level.
    #[error(
        "invalid template {template:?} for choose-tree: a template cannot open choose-tree with a template of its own"
    )]
    NestedTemplate {
        /// The template as written.
        template: String,
    },
    /// `capture-pane` without `-p`, which would capture into a paste buffer,
    /// which flummux does not do.
    #[error(
        "capture-pane needs -p: flummux does not capture into a paste buffer, so it can only print"
    )]
    CaptureNeedsPrint,
}

/// What a command accepts and how its arguments become a binding.
pub(super) struct Spec {
    /// The command word.
    pub(super) name: &'static str,
    /// The short word tmux also accepts for it.
    pub(super) alias: Option<&'static str>,
    /// Flags that stand alone.
    pub(super) switches: &'static [&'static str],
    /// Flags followed by a value.
    pub(super) valued: &'static [&'static str],
    /// The switches that may be given more than once.
    pub(super) repeats: &'static [&'static str],
    /// Flags followed by a value that may be left out.
    pub(super) optional: &'static [&'static str],
    /// How many non-flag arguments follow.
    pub(super) positionals: usize,
    /// What it does and how it is used, for a person.
    pub(super) help: &'static HelpText,
    /// Builds the binding from the scanned arguments.
    pub(super) build: Build,
}

/// How a command's arguments become a binding.
pub(super) enum Build {
    /// Every scanned argument list is valid.
    Infallible(fn(&Scanned) -> Binding),
    /// The arguments may be malformed or combine flags that conflict.
    Fallible(fn(&Spec, &Scanned) -> Result<Binding, CommandLineError>),
}

impl Spec {
    /// The canonical spelling of `arg` if this command takes it as a flag.
    pub(super) fn flag_name(&self, arg: &str) -> Option<&'static str> {
        self.switches
            .iter()
            .chain(self.valued)
            .chain(self.optional)
            .copied()
            .find(|flag| *flag == arg)
    }

    /// A bad-argument error for `argument` of this command.
    pub(super) fn bad(&self, argument: &str) -> CommandLineError {
        CommandLineError::BadArgument {
            command: self.name,
            argument: argument.to_owned(),
        }
    }

    /// The error for the value `argument` of `flag`, which takes `expected`.
    pub(super) fn bad_value(
        &self,
        flag: &'static str,
        argument: &str,
        expected: String,
    ) -> CommandLineError {
        CommandLineError::BadValue {
            command: self.name,
            flag,
            argument: argument.to_owned(),
            expected,
        }
    }

    /// The number `text` gives `flag`, which takes `what` within `range`.
    ///
    /// # Errors
    ///
    /// [`CommandLineError::BadValue`], naming `range`, for any other `text`.
    pub(super) fn number_in<T>(
        &self,
        flag: &'static str,
        text: &str,
        what: &str,
        range: &RangeInclusive<T>,
    ) -> Result<T, CommandLineError>
    where
        T: FromStr + PartialOrd + Display,
    {
        text.parse()
            .ok()
            .filter(|number| range.contains(number))
            .ok_or_else(|| {
                let expected = format!("{what} from {} to {}", range.start(), range.end());
                self.bad_value(flag, text, expected)
            })
    }

    /// The error for a command that lacks `flag`, or for a flag that lacks
    /// its value.
    pub(super) fn needs(&self, flag: &'static str) -> CommandLineError {
        CommandLineError::MissingArgument {
            command: self.name,
            flag,
        }
    }
}

/// A binding that takes no arguments.
const fn plain(name: &'static str, help: &'static HelpText, build: Build) -> Spec {
    Spec {
        name,
        alias: None,
        switches: &[],
        valued: &[],
        repeats: &[],
        optional: &[],
        positionals: 0,
        help,
        build,
    }
}

/// A command that takes no arguments and always means `binding`.
const fn fixed(
    name: &'static str,
    help: &'static HelpText,
    binding: fn(&Scanned) -> Binding,
) -> Spec {
    plain(name, help, Build::Infallible(binding))
}

/// A command that is also known by the tmux word `alias`.
const fn aliased(alias: &'static str, spec: Spec) -> Spec {
    Spec {
        alias: Some(alias),
        ..spec
    }
}

/// A command that moves a pane beside another, which tmux names `join-pane`
/// and `move-pane` for one and the same command.
const fn joining(name: &'static str, alias: &'static str) -> Spec {
    aliased(
        alias,
        Spec {
            switches: &["-d", "-h", "-v"],
            valued: &["-s", "-t"],
            ..plain(name, &help::panes::JOIN_PANE, Build::Fallible(build_join))
        },
    )
}

/// A rename command known by the tmux word `alias`: a `-t` target and an
/// optional `NAME`, which only a key can ask the person for.
const fn renaming(
    alias: &'static str,
    name: &'static str,
    help: &'static HelpText,
    build: fn(&Spec, &Scanned) -> Result<Binding, CommandLineError>,
) -> Spec {
    aliased(
        alias,
        Spec {
            valued: &["-t"],
            positionals: 1,
            ..plain(name, help, Build::Fallible(build))
        },
    )
}

/// Every command a binding may name.
const SPECS: [Spec; 37] = [
    aliased(
        "detach",
        Spec {
            valued: &["-s"],
            ..plain(
                "detach-client",
                &help::sessions::DETACH_CLIENT,
                Build::Fallible(|_, scanned| Ok(Binding::Detach(source(scanned)?))),
            )
        },
    ),
    Spec {
        switches: &["-2"],
        ..fixed("send-prefix", &help::panes::SEND_PREFIX, build_send_prefix)
    },
    aliased(
        "next",
        fixed("next-window", &help::windows::NEXT_WINDOW, |_| {
            Binding::SelectWindow(WindowTarget::Next)
        }),
    ),
    aliased(
        "prev",
        fixed("previous-window", &help::windows::PREVIOUS_WINDOW, |_| {
            Binding::SelectWindow(WindowTarget::Previous)
        }),
    ),
    aliased(
        "last",
        fixed("last-window", &help::windows::LAST_WINDOW, |_| {
            Binding::SelectWindow(WindowTarget::Last)
        }),
    ),
    aliased(
        "lastp",
        fixed("last-pane", &help::panes::LAST_PANE, |_| {
            Binding::SelectPane {
                target: None,
                step: Some(PaneTarget::Last),
            }
        }),
    ),
    aliased(
        "selectw",
        Spec {
            valued: &["-t"],
            ..plain(
                "select-window",
                &help::windows::SELECT_WINDOW,
                Build::Fallible(build_select_window),
            )
        },
    ),
    aliased(
        "selectp",
        Spec {
            switches: &["-l", "-U", "-D", "-L", "-R"],
            valued: &["-t"],
            ..plain(
                "select-pane",
                &help::panes::SELECT_PANE,
                Build::Fallible(build_select_pane),
            )
        },
    ),
    aliased(
        "resizep",
        Spec {
            switches: &["-Z"],
            valued: &["-t"],
            optional: &["-U", "-D", "-L", "-R"],
            positionals: 1,
            ..plain(
                "resize-pane",
                &help::panes::RESIZE_PANE,
                Build::Fallible(build_resize),
            )
        },
    ),
    aliased(
        "killp",
        Spec {
            valued: &["-t"],
            ..plain(
                "kill-pane",
                &help::panes::KILL_PANE,
                Build::Fallible(|_, s| Ok(Binding::KillPane(target(s)?))),
            )
        },
    ),
    Spec {
        valued: &["-t"],
        ..plain(
            "kill-session",
            &help::sessions::KILL_SESSION,
            Build::Fallible(|_, s| Ok(Binding::KillSession(target(s)?))),
        )
    },
    aliased(
        "killw",
        Spec {
            valued: &["-t"],
            ..plain(
                "kill-window",
                &help::windows::KILL_WINDOW,
                Build::Fallible(|_, s| Ok(Binding::KillWindow(target(s)?))),
            )
        },
    ),
    renaming(
        "rename",
        "rename-session",
        &help::sessions::RENAME_SESSION,
        |_, s| {
            let (target, name) = rename_arguments(s)?;
            Ok(Binding::RenameSession { target, name })
        },
    ),
    renaming(
        "renamew",
        "rename-window",
        &help::windows::RENAME_WINDOW,
        |_, s| {
            let (target, name) = rename_arguments(s)?;
            Ok(Binding::RenameWindow { target, name })
        },
    ),
    fixed("kill-server", &help::server::KILL_SERVER, |_| {
        Binding::Server(ServerBinding::KillServer)
    }),
    Spec {
        switches: &["-d"],
        valued: &["-a"],
        ..plain(
            "list-agent-activity",
            &help::server::LIST_AGENT_ACTIVITY,
            Build::Fallible(build_list_agent_activity),
        )
    },
    aliased(
        "breakp",
        Spec {
            switches: &["-d"],
            valued: &["-s"],
            ..plain(
                "break-pane",
                &help::panes::BREAK_PANE,
                Build::Fallible(build_break),
            )
        },
    ),
    joining("join-pane", "joinp"),
    joining("move-pane", "movep"),
    aliased(
        "send",
        Spec {
            switches: &["-l", "-X"],
            valued: &["-N", "-t"],
            positionals: usize::MAX,
            ..plain(
                "send-keys",
                &help::panes::SEND_KEYS,
                Build::Fallible(build_send_keys),
            )
        },
    ),
    aliased(
        "display",
        Spec {
            switches: &["-p"],
            valued: &["-t", "-T", "-P", "-d"],
            positionals: usize::MAX,
            ..plain(
                "display-message",
                &help::sessions::DISPLAY_MESSAGE,
                Build::Fallible(message::build_display),
            )
        },
    ),
    Spec {
        positionals: 3,
        ..plain(
            "if-pane-command",
            &help::panes::IF_PANE_COMMAND,
            Build::Fallible(build_if_pane_command),
        )
    },
    aliased(
        "source",
        Spec {
            positionals: 1,
            ..fixed("source-file", &help::server::SOURCE_FILE, build_source)
        },
    ),
    aliased(
        "ls",
        Spec {
            valued: &["-F"],
            ..plain(
                "list-sessions",
                &help::sessions::LIST_SESSIONS,
                Build::Fallible(build_list_sessions),
            )
        },
    ),
    aliased(
        "lsw",
        Spec {
            switches: &["-a"],
            valued: &["-F", "-t"],
            ..plain(
                "list-windows",
                &help::windows::LIST_WINDOWS,
                Build::Fallible(build_list_windows),
            )
        },
    ),
    aliased(
        "lsp",
        Spec {
            switches: &["-a", "-s"],
            valued: &["-F", "-t"],
            ..plain(
                "list-panes",
                &help::panes::LIST_PANES,
                Build::Fallible(build_list_panes),
            )
        },
    ),
    aliased(
        "has",
        Spec {
            valued: &["-t"],
            ..plain(
                "has-session",
                &help::sessions::HAS_SESSION,
                Build::Fallible(build_has_session),
            )
        },
    ),
    aliased(
        "capturep",
        Spec {
            switches: &["-p", "-e"],
            valued: &["-S", "-E", "-t"],
            ..plain(
                "capture-pane",
                &help::panes::CAPTURE_PANE,
                Build::Fallible(build_capture_pane),
            )
        },
    ),
    aliased(
        "switchc",
        Spec {
            valued: &["-t", "-T"],
            ..plain(
                "switch-client",
                &help::sessions::SWITCH_CLIENT,
                Build::Fallible(build_switch_client),
            )
        },
    ),
    aliased(
        "setb",
        Spec {
            switches: &["-a", "-w"],
            valued: &["-b", "-n"],
            positionals: 1,
            ..plain(
                "set-buffer",
                &help::buffers::SET_BUFFER,
                Build::Fallible(buffers::build_set_buffer),
            )
        },
    ),
    aliased(
        "deleteb",
        Spec {
            valued: &["-b"],
            ..fixed(
                "delete-buffer",
                &help::buffers::DELETE_BUFFER,
                buffers::build_delete_buffer,
            )
        },
    ),
    aliased(
        "lsb",
        fixed("list-buffers", &help::buffers::LIST_BUFFERS, |_| {
            Binding::Buffer(BufferBinding::List)
        }),
    ),
    aliased(
        "pasteb",
        Spec {
            switches: &["-d", "-p", "-r", "-S"],
            valued: &["-b", "-s", "-t"],
            ..plain(
                "paste-buffer",
                &help::buffers::PASTE_BUFFER,
                Build::Fallible(buffers::build_paste_buffer),
            )
        },
    ),
    aliased(
        "displayp",
        fixed("display-panes", &help::panes::DISPLAY_PANES, |_| {
            Binding::DisplayPanes
        }),
    ),
    fixed("next-agent", &help::panes::NEXT_AGENT, |_| {
        Binding::NextAgent
    }),
    Spec {
        switches: &["-s", "-w", "-A", "-Z", "-N"],
        valued: &["-F"],
        repeats: &["-N"],
        positionals: 1,
        ..plain(
            "choose-tree",
            &help::sessions::CHOOSE_TREE,
            Build::Fallible(build_choose_tree),
        )
    },
    Spec {
        switches: &["-e", "-u"],
        valued: &["-t"],
        ..plain(
            "copy-mode",
            &help::panes::COPY_MODE,
            Build::Fallible(copy::build_copy_mode),
        )
    },
];

/// Every command, in no particular order.
pub(super) fn specs() -> impl Iterator<Item = &'static Spec> {
    SPECS
        .iter()
        .chain(&arrange::SPECS)
        .chain(&highlight::SPECS)
        .chain(&launch::SPECS)
        .chain(&option::SPECS)
}

/// The command `word` names, by its full name or its alias.
pub(super) fn spec_named(word: &str) -> Option<&'static Spec> {
    specs().find(|spec| spec.name == word || spec.alias == Some(word))
}

/// The direction `flag` stands for.
fn direction_of(flag: &str) -> Option<Direction> {
    DIRECTIONS
        .iter()
        .find_map(|(name, direction)| (*name == flag).then_some(*direction))
}

/// `send-prefix [-2]`.
fn build_send_prefix(scanned: &Scanned) -> Binding {
    Binding::SendPrefix {
        second: scanned.has("-2"),
    }
}

/// The axis the `-h` or `-v` flag names, which is `-v`'s when neither is
/// given.
fn axis_of(spec: &Spec, scanned: &Scanned) -> Result<Axis, CommandLineError> {
    Ok(match scanned.one_of(spec.name, &["-h", "-v"])? {
        Some("-h") => Axis::LeftRight,
        _ => Axis::TopBottom,
    })
}

/// `join-pane` or `move-pane [-d] [-h|-v] [-s PANE] [-t PANE]`.
fn build_join(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Arrange(Arrange::Join {
        source: source(scanned)?,
        target: target(scanned)?,
        axis: axis_of(spec, scanned)?,
        focus: !scanned.has("-d"),
    }))
}

/// `break-pane [-d] [-s PANE]`.
fn build_break(_: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Arrange(Arrange::Break {
        source: source(scanned)?,
        focus: !scanned.has("-d"),
    }))
}

/// `select-window -t WINDOW`.
fn build_select_window(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let target = scanned.value("-t").ok_or_else(|| spec.needs("-t"))?;
    Ok(Binding::SelectWindowAt(target.parse()?))
}

/// The `-t` target and the `NAME`, each if given, of a rename command.
fn rename_arguments<T: FromStr<Err = TargetError>>(
    scanned: &Scanned,
) -> Result<(Option<T>, Option<String>), CommandLineError> {
    Ok((target(scanned)?, scanned.positional.first().cloned()))
}

/// `select-pane [-t PANE] -U|-D|-L|-R|-l`, `select-pane -t PANE` or
/// `select-pane -t :.+|:.-`.
fn build_select_pane(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let flag = scanned.one_of(spec.name, &["-U", "-D", "-L", "-R", "-l"])?;
    let (named, step) = match (flag, scanned.value("-t")) {
        (None, None) => return Err(spec.needs("-U|-D|-L|-R|-l|-t")),
        (None, Some(":.+")) => (None, Some(PaneTarget::Next)),
        (None, Some(":.-")) => (None, Some(PaneTarget::Previous)),
        (None, Some(_)) => (target(scanned)?, None),
        (Some("-l"), _) => (target(scanned)?, Some(PaneTarget::Last)),
        (Some(flag), _) => {
            let direction = direction_of(flag).ok_or_else(|| spec.bad(flag))?;
            (target(scanned)?, Some(PaneTarget::Towards(direction)))
        }
    };
    Ok(Binding::SelectPane {
        target: named,
        step,
    })
}

/// `resize-pane [-t PANE] -U|-D|-L|-R [N]` or `resize-pane [-t PANE] -Z`. The
/// count is the direction flag's value or, when it has none, the argument.
fn build_resize(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let Some(flag) = scanned.one_of(spec.name, &["-U", "-D", "-L", "-R", "-Z"])? else {
        return Err(spec.needs("-U|-D|-L|-R|-Z"));
    };
    let count = scanned
        .value(flag)
        .or(scanned.positional.first().map(String::as_str));
    let Some(direction) = direction_of(flag) else {
        return match count {
            Some(count) => Err(spec.bad(count)),
            None => Ok(Binding::ZoomPane(target(scanned)?)),
        };
    };
    let (direction, cells) = resize_by(spec, direction, count)?;
    Ok(Binding::ResizePane {
        target: target(scanned)?,
        direction,
        cells,
    })
}

/// The way and the cells a `resize-pane` towards `direction` moves a border
/// with the count `text`, or by 1 when it is not given. A negative count moves
/// it the other way. No window is wider than [`u16::MAX`], so that is as far
/// as any count goes. Blanks before the count are not part of it, nor of the
/// error that names it.
///
/// # Errors
///
/// [`CommandLineError::BadValue`] for a `text` that is not an [`i32`].
fn resize_by(
    spec: &Spec,
    direction: Direction,
    text: Option<&str>,
) -> Result<(Direction, u16), CommandLineError> {
    let Some(text) = text else {
        return Ok((direction, 1));
    };
    let count = spec.number_in(
        "N",
        text.trim_ascii_start(),
        "a number",
        &(i32::MIN..=i32::MAX),
    )?;
    let way = if count < 0 {
        direction.opposite()
    } else {
        direction
    };
    Ok((way, u16::try_from(count.unsigned_abs()).unwrap_or(u16::MAX)))
}

/// `send-keys [-l] [-t PANE] KEY...`: arguments that name keys are keys unless
/// `-l`. With `-X`, it is `send-keys -X [-N COUNT] [-t PANE] NAME`, a copy-mode
/// command.
fn build_send_keys(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    if scanned.has("-X") {
        return copy::build_copy_command(spec, scanned);
    }
    if scanned.has("-N") {
        return Err(spec.needs("-X"));
    }
    if scanned.positional.is_empty() {
        return Err(spec.needs("KEY"));
    }
    let literal = scanned.has("-l");
    let keys = scanned
        .positional
        .iter()
        .map(|arg| match arg.parse::<Key>() {
            Ok(key) if !literal => SendKey::Key(key),
            _ => SendKey::Text(arg.clone()),
        })
        .collect();
    Ok(Binding::SendKeys {
        target: target(scanned)?,
        keys,
    })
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
        parse_line(line, scanned.environment.as_ref())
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

/// `switch-client -t SESSION` or `switch-client -T TABLE`.
fn build_switch_client(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    scanned.one_of(spec.name, &["-t", "-T"])?;
    if let Some(session) = target(scanned)? {
        return Ok(Binding::SwitchSession(session));
    }
    let table = scanned.value("-T").ok_or_else(|| spec.needs("-t|-T"))?;
    Ok(Binding::SwitchClient(table.to_owned()))
}

/// The line format of `choose-tree` without `-F`: a session's window count,
/// a window's name and flags, a pane's command, `*` if active, and title.
pub(super) const DEFAULT_TREE_FORMAT: &str = "#{?pane_format,#{pane_current_command}#{?pane_active,*,}#{?pane_title, \"#{pane_title}\",},#{?window_format,#{window_name}#{window_flags},#{session_windows} windows#{?session_attached, (attached),}}}";

/// The line format of `choose-tree -A` without `-F`: the state of the pane's
/// agent, how long it has lasted, the agent's name and where the pane is.
pub(super) const DEFAULT_AGENTS_FORMAT: &str = "#{p8:pane_agent_state} #{p-6;t/r:pane_agent_since}  #{p12:pane_agent}  #{session_name}:#{window_index}.#{pane_index}";

/// `choose-tree [-s|-w|-A] [-Z] [-N] [-F FORMAT] [TEMPLATE]`: `-A`
/// lists only the panes with an agent; `-Z` is accepted and changes nothing;
/// `-N` starts without the preview, and given twice or more with the big one.
fn build_choose_tree(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let listing = scanned.one_of(spec.name, &["-s", "-w", "-A"])?;
    let collapsed = match listing {
        Some("-s") => Collapsed::Sessions,
        Some("-w") => Collapsed::Windows,
        _ => Collapsed::Nothing,
    };
    let agents = listing == Some("-A");
    let default = if agents {
        DEFAULT_AGENTS_FORMAT
    } else {
        DEFAULT_TREE_FORMAT
    };
    let text = scanned.value("-F").unwrap_or(default);
    let environment = scanned.environment.as_ref();
    let format = Format::parse_in(text, Scope::Pane, spec.name, environment)?;
    let template = scanned
        .positional
        .first()
        .map(|text| Template::parse(text, environment))
        .transpose()?;
    let preview = match scanned.count("-N") {
        0 => Preview::Normal,
        1 => Preview::Off,
        _ => Preview::Big,
    };
    Ok(Binding::ChooseTree(TreeOptions {
        collapsed,
        agents,
        format,
        template,
        preview,
    }))
}

/// `source-file [PATH]`.
fn build_source(scanned: &Scanned) -> Binding {
    let path = scanned.positional.first().map(PathBuf::from);
    Binding::Server(ServerBinding::SourceFile(path))
}

/// The `-F` format given to `spec`'s command, parsed for rows of `scope`.
fn format_of(spec: &Spec, scanned: &Scanned, scope: Scope) -> Result<Option<Format>, FormatError> {
    format_at(spec, scanned, "-F", scope)
}

/// The format given to `spec`'s command as the value of `flag`, parsed for
/// rows of `scope`.
fn format_at(
    spec: &Spec,
    scanned: &Scanned,
    flag: &str,
    scope: Scope,
) -> Result<Option<Format>, FormatError> {
    scanned
        .value(flag)
        .map(|text| Format::parse_in(text, scope, spec.name, scanned.environment.as_ref()))
        .transpose()
}

/// The `-s` value given to a command, parsed as the target `T`.
fn source<T: FromStr<Err = TargetError>>(scanned: &Scanned) -> Result<Option<T>, TargetError> {
    scanned.value("-s").map(str::parse).transpose()
}

/// The `-t` value given to a command, parsed as the target `T`.
fn target<T: FromStr<Err = TargetError>>(scanned: &Scanned) -> Result<Option<T>, TargetError> {
    scanned.value("-t").map(str::parse).transpose()
}

/// `list-sessions [-F FORMAT]`.
fn build_list_sessions(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let format = format_of(spec, scanned, Scope::Session)?;
    Ok(Binding::Server(ServerBinding::ListSessions(format)))
}

/// The binding of `spec`'s listing of rows of `scope`, which takes `-a` or
/// `-t` but not both: with `-a`, what `all` makes of the `-F` format, else
/// what `aimed` makes of the `-t` target and that format.
fn build_listing<T: FromStr<Err = TargetError>>(
    spec: &Spec,
    scanned: &Scanned,
    scope: Scope,
    all: impl FnOnce(Option<Format>) -> ServerBinding,
    aimed: impl FnOnce(Option<T>, Option<Format>) -> ReadBinding,
) -> Result<Binding, CommandLineError> {
    scanned.one_of(spec.name, &["-a", "-t"])?;
    let target = target(scanned)?;
    let format = format_of(spec, scanned, scope)?;
    Ok(if scanned.has("-a") {
        Binding::Server(all(format))
    } else {
        Binding::Read(aimed(target, format))
    })
}

/// `list-windows [-a] [-F FORMAT] [-t SESSION]`.
fn build_list_windows(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let aimed = |target, format| ReadBinding::ListWindows { target, format };
    build_listing(
        spec,
        scanned,
        Scope::Window,
        ServerBinding::ListWindows,
        aimed,
    )
}

/// `list-panes [-a] [-s] [-F FORMAT] [-t WINDOW]`.
fn build_list_panes(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    scanned.one_of(spec.name, &["-a", "-s"])?;
    let aimed = |target, format| ReadBinding::ListPanes {
        session: scanned.has("-s"),
        target,
        format,
    };
    build_listing(spec, scanned, Scope::Pane, ServerBinding::ListPanes, aimed)
}

/// `has-session [-t SESSION]`.
fn build_has_session(_: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    Ok(Binding::Read(ReadBinding::HasSession(target(scanned)?)))
}

/// `capture-pane -p [-e] [-S START] [-E END] [-t PANE]`.
fn build_capture_pane(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    if !scanned.has("-p") {
        return Err(CommandLineError::CaptureNeedsPrint);
    }
    let bound = |flag, default| {
        scanned
            .value(flag)
            .map_or(Ok(default), |text| line_bound(spec, flag, text))
    };
    let defaults = CaptureRange::default();
    Ok(Binding::Read(ReadBinding::CapturePane {
        target: target(scanned)?,
        range: CaptureRange {
            start: bound("-S", defaults.start)?,
            end: bound("-E", defaults.end)?,
        },
        escapes: scanned.has("-e"),
    }))
}

/// `list-agent-activity [-d] [-a AGENT]`.
fn build_list_agent_activity(spec: &Spec, scanned: &Scanned) -> Result<Binding, CommandLineError> {
    let agent = scanned
        .value("-a")
        .map(|id| {
            decimal(id)
                .ok_or_else(|| spec.bad_value("-a", id, "an agent's id, such as 3".to_owned()))
        })
        .transpose()?;
    Ok(Binding::Server(ServerBinding::ListAgentActivity {
        agent: agent.map(|id| AgentId(id.into())),
        refused: scanned.has("-d"),
    }))
}

/// The line the value `text` of `flag`, `-S` or `-E`, names: `-` for the
/// edge, or a decimal number with an optional leading `-`.
fn line_bound(spec: &Spec, flag: &'static str, text: &str) -> Result<LineBound, CommandLineError> {
    let bad = || spec.bad_value(flag, text, "a line number or -".to_owned());
    if text == "-" {
        return Ok(LineBound::Edge);
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(bad());
    }
    text.parse().map(LineBound::At).map_err(|_| bad())
}

/// The binding a command line stands for. Its formats read `environment`,
/// which only a line of the configuration is given.
pub(super) fn parse_line(
    line: &str,
    environment: Option<&Environment>,
) -> Result<Binding, CommandLineError> {
    parse_args_unchecked(&lex::words(line)?, environment)
}

/// The binding a command line that is not from the configuration stands
/// for.
#[cfg(test)]
pub(crate) fn parse_command(line: &str) -> Result<Binding, CommandLineError> {
    parse_line(line, None)
}

/// The binding a command word followed by its arguments stands for, as a
/// shell passed them: each argument is one word as is; a trailing `;` is
/// reserved. Its formats never read the environment.
pub(crate) fn parse_args(args: &[String]) -> Result<Binding, CommandLineError> {
    parse_args_unchecked(&lex::argv_words(args)?, None)
}

/// The binding a command word followed by its arguments stands for, the
/// words already lexed. Its formats read `environment`, if there is one.
fn parse_args_unchecked(
    tokens: &[String],
    environment: Option<&Environment>,
) -> Result<Binding, CommandLineError> {
    let (name, args) = tokens.split_first().ok_or(CommandLineError::Empty)?;
    let spec = spec_named(name).ok_or_else(|| CommandLineError::UnknownCommand(name.clone()))?;
    let mut scanned = spec.scan(args)?;
    scanned.environment = environment.cloned();
    match spec.build {
        Build::Infallible(build) => Ok(build(&scanned)),
        Build::Fallible(build) => build(spec, &scanned),
    }
}

/// The words of a command line given as separate arguments, as `parse_args`
/// takes them.
#[cfg(test)]
pub(super) fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| (*word).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::super::target::{PaneRef, SessionRef, WindowRef};
    use super::super::{CopyBinding, SearchBinding, display};
    use super::*;
    use crate::copy::{CopyAction, SearchDirection, SearchText};
    use crate::model::{PaneId, SessionId, WindowId};

    /// `source-file`, with `path` when there is one.
    fn source(path: Option<&str>) -> Binding {
        Binding::Server(ServerBinding::SourceFile(path.map(PathBuf::from)))
    }

    /// The window target `:N`: index `n` of the current session.
    fn current_index(n: u32) -> WindowRef {
        WindowRef::In {
            session: None,
            index: Some(n),
        }
    }

    /// The window target `3` or `=3`: index 3 of the current session, else
    /// the session named `3`.
    fn bare_three() -> WindowRef {
        WindowRef::Bare {
            index: Some(3),
            session: SessionRef::Name("3".to_owned()),
        }
    }

    #[test]
    fn parses_every_form() {
        use Binding::{Detach, SelectWindow, SelectWindowAt};
        let table = [
            ("split-window", Binding::split(Axis::TopBottom)),
            ("split-window -v", Binding::split(Axis::TopBottom)),
            ("split-window -h", Binding::split(Axis::LeftRight)),
            ("select-window -t :=3", SelectWindowAt(current_index(3))),
            ("select-window -t :3", SelectWindowAt(current_index(3))),
            ("select-window -t 3", SelectWindowAt(bare_three())),
            ("select-window -t =3", SelectWindowAt(bare_three())),
            ("next-window", SelectWindow(WindowTarget::Next)),
            ("previous-window", SelectWindow(WindowTarget::Previous)),
            ("last-window", SelectWindow(WindowTarget::Last)),
            ("last-pane", Binding::stepping(PaneTarget::Last)),
            ("select-pane -t :.+", Binding::stepping(PaneTarget::Next)),
            (
                "select-pane -t :.-",
                Binding::stepping(PaneTarget::Previous),
            ),
            ("select-pane -l", Binding::stepping(PaneTarget::Last)),
            (
                "select-pane -U",
                Binding::stepping(PaneTarget::Towards(Direction::Up)),
            ),
            (
                "select-pane -R",
                Binding::stepping(PaneTarget::Towards(Direction::Right)),
            ),
            ("resize-pane -L", Binding::resizing(Direction::Left, 1)),
            ("resize-pane -U 5", Binding::resizing(Direction::Up, 5)),
            (
                "resize-pane -D 1000",
                Binding::resizing(Direction::Down, 1000),
            ),
            ("resize-pane -Z", Binding::ZoomPane(None)),
            ("new-window", Binding::opening_a_window()),
            ("kill-pane", Binding::KillPane(None)),
            (
                "kill-pane -t %3",
                Binding::KillPane(Some(PaneRef::Id(PaneId(3)))),
            ),
            ("send-prefix", Binding::SendPrefix { second: false }),
            ("send-prefix -2", Binding::SendPrefix { second: true }),
            ("source-file", source(None)),
            (
                "display-message hello 'big world'",
                display("hello big world"),
            ),
            ("source-file '/a b.toml'", source(Some("/a b.toml"))),
            ("source-file \"/c d.toml\"", source(Some("/c d.toml"))),
            ("  detach-client  ", Detach(None)),
            (
                "detach-client -s work",
                Detach(Some(SessionRef::Name("work".into()))),
            ),
            ("kill-server", Binding::Server(ServerBinding::KillServer)),
            ("display-panes", Binding::DisplayPanes),
            ("list-agent-activity", activity(None, false)),
            (
                "list-agent-activity -d -a 3",
                activity(Some(AgentId(3)), true),
            ),
            ("next-agent", Binding::NextAgent),
        ];
        for (line, binding) in table {
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
    }

    /// The binding of a `list-agent-activity`.
    fn activity(agent: Option<AgentId>, refused: bool) -> Binding {
        Binding::Server(ServerBinding::ListAgentActivity { agent, refused })
    }

    #[test]
    fn an_agent_is_named_by_its_id_alone() {
        for value in ["x", "+3", "-1", "", "agent 3", "4294967296"] {
            let line = words(&["list-agent-activity", "-a", value]);
            assert_eq!(
                parse_args(&line).unwrap_err().to_string(),
                format!(
                    "invalid argument {value:?} for list-agent-activity -a: expected an agent's id, such as 3"
                )
            );
        }
    }

    /// The pane target `%id`.
    fn by_id(id: u32) -> PaneRef {
        PaneRef::Id(PaneId(id))
    }

    #[test]
    fn parses_select_pane_targets() {
        let table = [
            ("select-pane -t %3", Some(by_id(3)), None),
            (
                "select-pane -t %3 -L",
                Some(by_id(3)),
                Some(PaneTarget::Towards(Direction::Left)),
            ),
            (
                "select-pane -l -t :2",
                Some(PaneRef::Window(current_index(2))),
                Some(PaneTarget::Last),
            ),
        ];
        for (line, target, step) in table {
            let binding = Binding::SelectPane { target, step };
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
    }

    #[test]
    fn parses_resize_pane_targets() {
        let resize = |direction, cells| Binding::ResizePane {
            target: Some(by_id(3)),
            direction,
            cells,
        };
        let table = [
            ("resize-pane -t %3 -R 5", resize(Direction::Right, 5)),
            ("resize-pane -U -t %3", resize(Direction::Up, 1)),
            ("resize-pane -Z -t %3", Binding::ZoomPane(Some(by_id(3)))),
            ("resize-pane -R 5 -t %3", resize(Direction::Right, 5)),
            ("resize-pane -U 5 -t %3", resize(Direction::Up, 5)),
            ("resize-pane -D 5 -t %3", resize(Direction::Down, 5)),
            ("resizep -L5 -t%3", resize(Direction::Left, 5)),
            ("resize-pane -R -t %3", resize(Direction::Right, 1)),
            ("resize-pane -R -t %3 5", resize(Direction::Right, 5)),
            ("resize-pane -t %3 -R -- 5", resize(Direction::Right, 5)),
            ("resize-pane -t %3 -R 5 3", resize(Direction::Right, 5)),
        ];
        for (line, binding) in table {
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
    }

    #[test]
    fn a_word_attached_to_a_resize_direction_is_its_count() {
        let error = parse_command("resize-pane -Rt %3").unwrap_err().to_string();
        assert!(
            error.starts_with("invalid argument \"t\" for resize-pane N: expected a number"),
            "{error}"
        );
    }

    #[test]
    fn other_commands_take_no_flag_after_an_argument() {
        for (line, argument) in [
            ("rename-window w -t @2", "-t"),
            ("select-layout tiled -t %1", "-t"),
            ("set-buffer data -b n", "-b"),
            ("resize-pane -t %3 5 -R", "-R"),
        ] {
            let error = parse_command(line).unwrap_err().to_string();
            assert!(
                error.starts_with(&format!("invalid argument {argument:?} for")),
                "{error}"
            );
        }
    }

    #[test]
    fn parses_break_pane() {
        let table = [
            ("break-pane", None, true),
            ("break-pane -d", None, false),
            ("breakp -d -s %3", Some(by_id(3)), false),
        ];
        for (line, source, focus) in table {
            let binding = Binding::Arrange(Arrange::Break { source, focus });
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
        let missing = parse_command("break-pane -s").unwrap_err();
        assert_eq!(missing.to_string(), "break-pane needs -s");
    }

    #[test]
    fn parses_session_and_window_commands() {
        let table = [
            ("kill-session", Binding::KillSession(None)),
            (
                "kill-session -t =a",
                Binding::KillSession(Some(SessionRef::Name("a".into()))),
            ),
            ("kill-window", Binding::KillWindow(None)),
            (
                "kill-window -t :3",
                Binding::KillWindow(Some(current_index(3))),
            ),
            (
                "rename-session x",
                Binding::RenameSession {
                    target: None,
                    name: Some("x".into()),
                },
            ),
            (
                "rename-session -t $1 'a b'",
                Binding::RenameSession {
                    target: Some(SessionRef::Id(SessionId(1))),
                    name: Some("a b".into()),
                },
            ),
            (
                "rename-window -t @2 -- -n",
                Binding::RenameWindow {
                    target: Some(WindowRef::Id(WindowId(2))),
                    name: Some("-n".into()),
                },
            ),
        ];
        for (line, binding) in table {
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
    }

    #[test]
    fn parses_join_and_move_pane() {
        let join = |source, target, axis, focus| {
            Binding::Arrange(Arrange::Join {
                source,
                target,
                axis,
                focus,
            })
        };
        let table = [
            ("join-pane", join(None, None, Axis::TopBottom, true)),
            (
                "joinp -dh -s :2 -t %1",
                join(
                    Some(PaneRef::Window(current_index(2))),
                    Some(by_id(1)),
                    Axis::LeftRight,
                    false,
                ),
            ),
            (
                "move-pane -v -s %3",
                join(Some(by_id(3)), None, Axis::TopBottom, true),
            ),
            (
                "movep -s %3",
                join(Some(by_id(3)), None, Axis::TopBottom, true),
            ),
        ];
        for (line, binding) in table {
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
    }

    #[test]
    fn join_and_move_pane_refuse_what_they_do_not_take() {
        let message = |line: &str| parse_command(line).unwrap_err().to_string();
        let cases = [
            (
                "join-pane -h -v",
                "-v cannot be combined with -h for join-pane",
            ),
            ("join-pane -b", "unknown flag -b for join-pane"),
            ("join-pane -f", "unknown flag -f for join-pane"),
            ("move-pane -l 10", "unknown flag -l for move-pane"),
            ("movep -p 50", "unknown flag -p for move-pane"),
            ("join-pane x", "invalid argument \"x\" for join-pane"),
            ("join-pane -s %x", "invalid id in target \"%x\""),
            ("join-pane -t %x", "invalid id in target \"%x\""),
            ("join-pane -s", "join-pane needs -s"),
        ];
        for (line, expected) in cases {
            assert_eq!(message(line), expected, "{line:?}");
        }
    }

    #[test]
    fn a_rename_without_a_name_parses_and_asks_for_one() {
        assert_eq!(
            parse_command("rename-session"),
            Ok(Binding::RenameSession {
                target: None,
                name: None
            })
        );
        assert!(matches!(
            parse_command("renamew -t @2"),
            Ok(Binding::RenameWindow {
                target: Some(_),
                name: None
            })
        ));
    }

    #[test]
    fn errors_read_like_tmux() {
        let message = |line: &str| parse_command(line).unwrap_err().to_string();
        assert_eq!(message("split-windw"), "unknown command: split-windw");
        assert_eq!(
            message("split-window -x"),
            "unknown flag -x for split-window"
        );
        let bad = |command, argument: &str| CommandLineError::BadArgument {
            command,
            argument: argument.to_owned(),
        };
        assert_eq!(
            parse_command("select-window -t"),
            Err(CommandLineError::MissingArgument {
                command: "select-window",
                flag: "-t"
            })
        );
        assert_eq!(
            parse_command("select-window -t :x"),
            Err(CommandLineError::Target(TargetError::BadIndex(":x".into())))
        );
        assert_eq!(
            parse_command("kill-pane -t %x"),
            Err(CommandLineError::Target(TargetError::BadId("%x".into())))
        );
        assert_eq!(message("kill-pane -t %x"), "invalid id in target \"%x\"");
        assert_eq!(
            message("select-pane -t :.x"),
            "invalid window index in target \":.x\""
        );
        assert_eq!(
            parse_command("rename-window a b"),
            Err(bad("rename-window", "b"))
        );
        assert_eq!(message("kill-session -t $x"), "invalid id in target \"$x\"");
        assert_eq!(message("kill-window -a"), "unknown flag -a for kill-window");
        assert_eq!(
            message("display-panes -d 5"),
            "unknown flag -d for display-panes"
        );
        assert_eq!(
            parse_command("source-file 'a"),
            Err(CommandLineError::UnterminatedQuote)
        );
        assert_eq!(parse_command(""), Err(CommandLineError::Empty));
        assert_eq!(parse_command("   "), Err(CommandLineError::Empty));
        assert!(matches!(
            parse_command("split-window -h -v"),
            Err(CommandLineError::ConflictingFlags {
                command: "split-window",
                ..
            })
        ));
        assert!(matches!(
            parse_command("resize-pane -U -D"),
            Err(CommandLineError::ConflictingFlags { .. })
        ));
        assert!(matches!(
            parse_command("next-window extra"),
            Err(CommandLineError::BadArgument { .. })
        ));
        assert_eq!(
            parse_command("kill-server now"),
            Err(bad("kill-server", "now"))
        );
    }

    #[test]
    fn a_resize_takes_the_counts_tmux_takes() {
        use Direction::{Down, Left, Right, Up};
        for (count, direction, cells) in [
            ("0", Up, 0),
            ("1001", Up, 1001),
            ("65535", Up, u16::MAX),
            ("65536", Up, u16::MAX),
            ("2147483647", Up, u16::MAX),
            ("-5", Down, 5),
            ("-0", Up, 0),
            ("-2147483648", Down, u16::MAX),
            ("+5", Up, 5),
            ("05", Up, 5),
            ("'      5'", Up, 5),
        ] {
            let line = format!("resize-pane -U {count}");
            assert_eq!(
                parse_command(&line),
                Ok(Binding::resizing(direction, cells)),
                "{line}"
            );
        }
        for (flag, direction) in [("-D", Up), ("-L", Right), ("-R", Left)] {
            let line = format!("resize-pane {flag} -2");
            assert_eq!(
                parse_command(&line),
                Ok(Binding::resizing(direction, 2)),
                "{line}"
            );
        }
    }

    #[test]
    fn a_bad_resize_count_is_refused_with_the_range() {
        let message = |line: &str| parse_command(line).unwrap_err().to_string();
        for bad in ["x", "", "5.5", "10%", "5 ", "2147483648", "-2147483649"] {
            assert_eq!(
                message(&format!("resize-pane -U '{bad}'")),
                format!(
                    "invalid argument {bad:?} for resize-pane N: expected a number from \
                     -2147483648 to 2147483647"
                )
            );
        }
        assert_eq!(
            message("resize-pane -Z 5"),
            "invalid argument \"5\" for resize-pane"
        );
    }

    #[test]
    fn tokenizer_groups_quoted_words() {
        assert_eq!(
            lex::words("a  'b c' \"d e\" f'g h'i"),
            Ok(vec!["a".into(), "b c".into(), "d e".into(), "fg hi".into()])
        );
        assert_eq!(lex::words("'' x"), Ok(vec![String::new(), "x".into()]));
    }

    /// Checks that each `(alias, full)` line parses, and that the alias
    /// parses as the full line does.
    fn assert_aliases(pairs: &[(&str, &str)]) {
        for (alias, full) in pairs {
            assert!(parse_command(full).is_ok(), "{full:?}");
            assert_eq!(parse_command(alias), parse_command(full), "{alias:?}");
        }
    }

    #[test]
    fn aliases_parse_as_their_command() {
        let pairs = [
            ("splitw", "split-window"),
            ("splitw -h", "split-window -h"),
            ("neww", "new-window"),
            ("selectw -t 3", "select-window -t 3"),
            ("selectp -U", "select-pane -U"),
            ("resizep -D 5", "resize-pane -D 5"),
            ("source /a.toml", "source-file /a.toml"),
            ("display hello", "display-message hello"),
            ("killp", "kill-pane"),
            ("killp -t %1", "kill-pane -t %1"),
            ("killw -t :1", "kill-window -t :1"),
            ("rename x", "rename-session x"),
            ("renamew x", "rename-window x"),
            ("breakp", "break-pane"),
            ("breakp -d", "break-pane -d"),
            ("joinp -d -s %1", "join-pane -d -s %1"),
            ("movep -h -t %2", "move-pane -h -t %2"),
            ("last", "last-window"),
            ("lastp", "last-pane"),
            ("next", "next-window"),
            ("prev", "previous-window"),
            ("detach", "detach-client"),
            ("displayp", "display-panes"),
        ];
        assert_aliases(&pairs);
    }

    /// The key `name` as an argument of `send-keys`.
    fn key(name: &str) -> SendKey {
        SendKey::Key(name.parse().expect("a valid key name"))
    }

    /// `text` as an argument of `send-keys` that names no key.
    fn text(text: &str) -> SendKey {
        SendKey::Text(text.to_owned())
    }

    #[test]
    fn send_keys_parses_names_and_text() {
        let table = [
            ("send-keys C-w s", vec![key("C-w"), key("s")]),
            ("send C-w", vec![key("C-w")]),
            ("send-keys -l C-h", vec![text("C-h")]),
            ("send-keys hello", vec![text("hello")]),
            (
                "send-keys Up 'two words'",
                vec![key("Up"), text("two words")],
            ),
        ];
        for (line, keys) in table {
            assert_eq!(parse_command(line), Ok(Binding::typing(keys)), "{line:?}");
        }
        assert_eq!(
            parse_command("display-message"),
            Err(CommandLineError::MissingArgument {
                command: "display-message",
                flag: "TEXT"
            })
        );
        assert_eq!(
            parse_command("send-keys"),
            Err(CommandLineError::MissingArgument {
                command: "send-keys",
                flag: "KEY"
            })
        );
    }

    #[test]
    fn parses_send_keys_targets() {
        let typing = |keys| Binding::SendKeys {
            target: Some(by_id(3)),
            keys,
        };
        let table = [
            ("send-keys -t %3 C-w", typing(vec![key("C-w")])),
            ("send -l -t %3 C-h", typing(vec![text("C-h")])),
            (
                "send-keys x -t %3",
                Binding::typing(vec![key("x"), text("-t"), text("%3")]),
            ),
            (
                "send-keys -X -N 5 -t %3 scroll-up",
                Binding::Copy(CopyBinding::Action {
                    target: Some(by_id(3)),
                    action: CopyAction::from_name("scroll-up").unwrap(),
                    count: 5,
                }),
            ),
            (
                "send-keys -t %3 -X search-forward foo",
                Binding::Copy(CopyBinding::Search {
                    target: Some(by_id(3)),
                    search: SearchBinding::New {
                        text: SearchText::new("foo"),
                        direction: SearchDirection::Down,
                    },
                    count: 1,
                }),
            ),
        ];
        for (line, binding) in table {
            assert_eq!(parse_command(line), Ok(binding), "{line:?}");
        }
        let missing = parse_command("send-keys -t %3").unwrap_err();
        assert_eq!(missing.to_string(), "send-keys needs KEY");
    }

    #[test]
    fn display_message_takes_a_pane_and_a_format() {
        let Ok(Binding::DisplayMessage {
            target, message, ..
        }) = parse_command("display-message -t %1 'a #S'")
        else {
            panic!("display-message parses");
        };
        assert_eq!(target, Some(PaneRef::Id(PaneId(1))));
        assert_eq!(message.source(), "a #S");
        assert_eq!(
            parse_command("display-message 'PR #29'")
                .unwrap_err()
                .to_string(),
            "unknown format sequence #2: write ## for a #"
        );
        assert_eq!(
            parse_command("display-message '#{pane_titl}'")
                .unwrap_err()
                .to_string(),
            "unknown format variable: pane_titl"
        );
    }

    #[test]
    fn double_dash_ends_the_flags() {
        assert_eq!(
            parse_command("send-keys -l -- -n"),
            Ok(Binding::typing(vec![text("-n")]))
        );
        assert_eq!(
            parse_command("send-keys -- -- Up"),
            Ok(Binding::typing(vec![text("--"), key("Up")]))
        );
        assert_eq!(parse_command("display-message -- -n"), Ok(display("-n")));
        assert_eq!(
            parse_command("send-keys -n"),
            Err(CommandLineError::UnknownFlag {
                command: "send-keys",
                flag: "-n".to_owned()
            })
        );
    }

    fn pattern(source: &str) -> PanePattern {
        PanePattern::new(source).expect("a valid pattern")
    }

    #[test]
    fn if_pane_command_parses_nested_branches() {
        let line = r#"if-pane-command '^vim$' 'send-keys C-h' 'if-pane-command fzf "select-pane -L" "select-pane -R"'"#;
        let left = Binding::stepping(PaneTarget::Towards(Direction::Left));
        let right = Binding::stepping(PaneTarget::Towards(Direction::Right));
        assert_eq!(
            parse_command(line),
            Ok(Binding::IfPaneCommand {
                pattern: pattern("^vim$"),
                then: Box::new(Binding::typing(vec![key("C-h")])),
                otherwise: Some(Box::new(Binding::IfPaneCommand {
                    pattern: pattern("fzf"),
                    then: Box::new(left.clone()),
                    otherwise: Some(Box::new(right)),
                })),
            })
        );
        assert_eq!(
            parse_command("if-pane-command vim 'select-pane -L'"),
            Ok(Binding::IfPaneCommand {
                pattern: pattern("vim"),
                then: Box::new(left),
                otherwise: None,
            })
        );
    }

    #[test]
    fn if_pane_command_bad_regex_is_error_naming_it() {
        let err = parse_command("if-pane-command '(vim' 'select-pane -L'").unwrap_err();
        assert!(
            matches!(&err, CommandLineError::BadPattern { pattern, .. } if pattern == "(vim"),
            "{err:?}"
        );
        assert!(err.to_string().contains("\"(vim\""), "{err}");
    }

    #[test]
    fn if_pane_command_bad_branch_is_error() {
        let err =
            parse_command("if-pane-command vim 'select-pane -L' 'no-such-command'").unwrap_err();
        assert_eq!(
            err,
            CommandLineError::BadBranch {
                branch: "no-such-command".into(),
                reason: Box::new(CommandLineError::UnknownCommand("no-such-command".into())),
            }
        );
        assert!(err.to_string().contains("unknown command: no-such-command"));
        assert_eq!(
            parse_command("if-pane-command vim"),
            Err(CommandLineError::MissingArgument {
                command: "if-pane-command",
                flag: "THEN"
            })
        );
    }

    /// A window target with no `:`: window `index` of the current session,
    /// else the active window of the session `session`.
    fn bare(index: Option<u32>, session: &str) -> WindowRef {
        WindowRef::Bare {
            index,
            session: SessionRef::Name(session.to_owned()),
        }
    }

    #[test]
    fn the_read_commands_parse() {
        let parsed = |line: &str| parse_command(line).unwrap();
        let named = |name: &str| Some(SessionRef::Name(name.to_owned()));
        assert_eq!(
            parsed("ls"),
            Binding::Server(ServerBinding::ListSessions(None))
        );
        assert!(matches!(
            parsed("list-sessions -F '#{session_name}'"),
            Binding::Server(ServerBinding::ListSessions(Some(_)))
        ));
        let all_windows = Binding::Server(ServerBinding::ListWindows(None));
        assert_eq!(parsed("lsw -a"), all_windows);
        let all_panes = Binding::Server(ServerBinding::ListPanes(None));
        assert_eq!(parsed("lsp -a"), all_panes);
        assert_eq!(
            parsed("list-windows -t work"),
            Binding::Read(ReadBinding::ListWindows {
                target: named("work"),
                format: None,
            })
        );
        assert_eq!(
            parsed("lsp -s -t work"),
            Binding::Read(ReadBinding::ListPanes {
                session: true,
                target: Some(bare(None, "work")),
                format: None,
            })
        );
        let has = |target| Binding::Read(ReadBinding::HasSession(target));
        assert_eq!(parsed("has -t =x"), has(named("x")));
        assert_eq!(parsed("has-session"), has(None));
        assert_eq!(
            parsed("capturep -p"),
            Binding::Read(ReadBinding::CapturePane {
                target: None,
                range: CaptureRange::default(),
                escapes: false,
            })
        );
        assert_eq!(
            parsed("capture-pane -pe -S - -E -1 -t %3"),
            Binding::Read(ReadBinding::CapturePane {
                target: Some(PaneRef::Id(PaneId(3))),
                range: CaptureRange {
                    start: LineBound::Edge,
                    end: LineBound::At(-1),
                },
                escapes: true,
            })
        );
        assert!(matches!(
            parsed("capture-pane -p -S-10"),
            Binding::Read(ReadBinding::CapturePane {
                range: CaptureRange {
                    start: LineBound::At(-10),
                    end: LineBound::Edge,
                },
                ..
            })
        ));
    }

    #[test]
    fn read_command_errors_are_named() {
        let error = |line: &str| parse_command(line).unwrap_err().to_string();
        assert_eq!(
            error("capture-pane"),
            "capture-pane needs -p: flummux does not capture into a paste buffer, so it can only print"
        );
        for flag in ["-S", "-E"] {
            for bound in ["x", "+5", "--1", "1.5", "", "2147483648"] {
                assert_eq!(
                    error(&format!("capture-pane -p {flag} '{bound}'")),
                    format!(
                        "invalid argument {bound:?} for capture-pane {flag}: \
                         expected a line number or -"
                    )
                );
            }
        }
        assert_eq!(
            error("list-windows -a -t w"),
            "-t cannot be combined with -a for list-windows"
        );
        assert_eq!(
            error("list-panes -a -s"),
            "-s cannot be combined with -a for list-panes"
        );
        assert_eq!(
            error("list-panes -a -t :1"),
            "-t cannot be combined with -a for list-panes"
        );
        assert_eq!(
            error("list-sessions -F '#{pane_id}'"),
            "format variable pane_id is not available in list-sessions"
        );
        assert_eq!(
            error("list-windows -F '#{pane_id}'"),
            "format variable pane_id is not available in list-windows"
        );
        assert_eq!(
            error("list-panes -F '#{nope}'"),
            "unknown format variable: nope"
        );
        assert_eq!(error("has-session -F x"), "unknown flag -F for has-session");
        assert_eq!(
            error("capture-pane -p -J"),
            "unknown flag -J for capture-pane"
        );
        assert_eq!(
            error("list-panes -t :x"),
            "invalid window index in target \":x\""
        );
    }

    #[test]
    fn read_aliases_parse_as_their_command() {
        let pairs = [
            ("ls -F x", "list-sessions -F x"),
            ("lsw -a", "list-windows -a"),
            ("lsp -s", "list-panes -s"),
            ("has -t a", "has-session -t a"),
            ("capturep -p -t %1", "capture-pane -p -t %1"),
        ];
        assert_aliases(&pairs);
    }
}
