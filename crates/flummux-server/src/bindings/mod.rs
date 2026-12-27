//! The key table (which command each key typed after the prefix runs), and
//! the command lines it is built from: the parser of a command line, the
//! `-t` and `-s` targets in it, and the commands a binding stands for once
//! it is aimed at where a client is looking.

mod arrange;
mod buffers;
#[cfg(test)]
mod compat_tests;
mod copy;
#[cfg(test)]
mod environment_tests;
mod help;
mod highlight;
mod lex;
mod option;
mod parse;
mod pattern;
mod scan;
mod tables;
mod target;
mod template;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

#[cfg(test)]
use flummux_config::Config;
use flummux_config::{BindingSpec, Options};
use flummux_protocol::TermModes;

use crate::command::{
    Axis, CaptureRange, Command, Direction, DisplayText, MessageOverrides, PaneFields, PaneScope,
    PaneTarget, Requester, TreeOptions, WindowScope, WindowTarget,
};
use crate::floating::{Renaming, Searching};
use crate::format::{Format, Reading};
use crate::keys::{Key, KeyNameError, encode_key};
use crate::model::{ClientId, Focus, PaneId};
use crate::settings::SettingsError;
pub(crate) use arrange::{Arrange, SwapSource};
pub(crate) use buffers::BufferBinding;
pub(crate) use copy::{CopyBinding, SearchBinding};
pub use help::{CommandGroup, CommandHelp, HelpText, asks_for_help, command_help, command_helps};
pub(crate) use highlight::HighlightBinding;
pub(crate) use option::SetOptionBinding;
#[cfg(test)]
pub(crate) use parse::parse_command;
pub(crate) use parse::{CommandLineError, parse_args};
pub(crate) use pattern::PanePattern;
pub(crate) use tables::TableId;
pub use target::TargetError;
pub(crate) use target::{BindingTarget, PaneRef, SessionRef, WindowRef, decimal};
pub(crate) use template::Template;

/// What a bound key does, before it is aimed at where a client is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Binding {
    /// Detach the client.
    Detach,
    /// Split the pane a `-t` target names, or the active pane.
    SplitPane {
        /// The pane; the active one when `None`.
        target: Option<PaneRef>,
        /// Whether the new pane goes right of or below it.
        axis: Axis,
        /// Whether the new pane becomes its window's active pane.
        focus: bool,
        /// Where the new pane starts (`-c`), a format of the pane split; the
        /// session's directory when `None` or when it expands to nothing.
        cwd: Option<Format>,
        /// The command's words: none for the default command, one for a shell
        /// command line, more for a program and its arguments.
        words: Vec<String>,
    },
    /// Open a window in the client's session.
    NewWindow {
        /// Where its pane starts (`-c`), a format of the active pane; the
        /// session's directory when `None` or when it expands to nothing.
        cwd: Option<Format>,
    },
    /// Select a window of the client's session: the next, previous or last.
    SelectWindow(WindowTarget),
    /// Select the window a `-t` target names.
    SelectWindowAt(WindowRef),
    /// Select a pane of the client's active window.
    SelectPane(PaneTarget),
    /// Move the active pane's border by this many cells.
    ResizePane(Direction, u16),
    /// Toggle zoom on the active window.
    ZoomPane,
    /// Arrange the panes of a window: a layout, a swap or a rotation.
    Arrange(Arrange),
    /// Close the pane a `-t` target names, or the active pane.
    KillPane(Option<PaneRef>),
    /// Pulse the border of the pane a `-t` target names, or of the active
    /// pane.
    HighlightPane(HighlightBinding),
    /// Set or unset a user option of the session a `-t` target names, or of
    /// the current session.
    SetOption(SetOptionBinding),
    /// Start a new process in the pane a `-t` target names, or the active
    /// pane.
    RespawnPane {
        /// The pane; the active one when `None`.
        target: Option<PaneRef>,
        /// Whether a process still running there is hung up first (`-k`).
        kill: bool,
        /// Where the process starts (`-c`), a format of the pane; the pane's
        /// last directory when `None` or when it expands to nothing.
        cwd: Option<Format>,
        /// The command's words: none for the pane's last command, one for a
        /// shell command line, more for a program and its arguments.
        words: Vec<String>,
    },
    /// Close the session a `-t` target names, or the client's.
    KillSession(Option<SessionRef>),
    /// Close the window a `-t` target names, or the client's active one.
    KillWindow(Option<WindowRef>),
    /// Rename the session a `-t` target names, or the client's.
    RenameSession {
        /// The session; the client's when `None`.
        target: Option<SessionRef>,
        /// Its new name; `None`: ask the client for it, which only a key
        /// can do.
        name: Option<String>,
    },
    /// Rename the window a `-t` target names, or the client's active one.
    RenameWindow {
        /// The window; the client's active one when `None`.
        target: Option<WindowRef>,
        /// Its new name; `None`: ask the client for it, which only a key can
        /// do.
        name: Option<String>,
    },
    /// Stop the server.
    KillServer,
    /// Move the active pane into a window of its own, selecting it unless
    /// `focus` is false.
    BreakPane {
        /// Whether the new window becomes the active one.
        focus: bool,
    },
    /// Move the pane `-s` names, or the active pane, beside the pane `-t`
    /// names, or the active pane.
    JoinPane {
        /// The pane that moves; the active pane when `None`.
        source: Option<PaneRef>,
        /// The pane it is put beside; the active pane when `None`.
        target: Option<PaneRef>,
        /// How the two are arranged: the moved pane goes right of or below.
        axis: Axis,
        /// Whether the moved pane becomes its window's active pane and that
        /// window the current one.
        focus: bool,
    },
    /// Send the prefix key (or, with `second`, `prefix2`) through to the pane.
    SendPrefix {
        /// Whether to send `prefix2` instead of `prefix`.
        second: bool,
    },
    /// Show the client a message, in a box over its panes or on a line; or,
    /// with `print`, print it to the command line.
    DisplayMessage {
        /// The pane the message describes; the focused pane when `None`.
        target: Option<PaneRef>,
        /// The message, a format of the pane it describes.
        message: Format,
        /// Whether it is printed to the command line (`-p`), as a one-pane
        /// `list-panes` with the message as its format.
        print: bool,
        /// How it is shown, where that is not as configured; printing
        /// ignores it.
        overrides: MessageOverrides,
    },
    /// Show each pane's number over it on the client's screen.
    DisplayPanes,
    /// Reload the configuration, from this file or the default one.
    SourceFile(Option<PathBuf>),
    /// Type these keys and text into the active pane.
    SendKeys(Vec<SendKey>),
    /// Run `then` when the active pane's foreground process matches
    /// `pattern`, else `otherwise`, if there is one.
    IfPaneCommand {
        /// What the process's name must match.
        pattern: PanePattern,
        /// What to do on a match.
        then: Box<Binding>,
        /// What to do otherwise.
        otherwise: Option<Box<Binding>>,
    },
    /// Look up the client's next key in this key table.
    SwitchClient(String),
    /// Show this session on the client instead of the one it shows.
    SwitchSession(SessionRef),
    /// Open `choose-tree`'s tree on the client.
    ChooseTree(TreeOptions),

    /// List every session, each with this `-F` format or the default line.
    ListSessions(Option<Format>),
    /// List the windows of the session a `-t` target names, or of every
    /// session.
    ListWindows {
        /// Whether every session's windows are listed (`-a`).
        all: bool,
        /// The session; the current one when `None`.
        target: Option<SessionRef>,
        /// The `-F` format.
        format: Option<Format>,
    },
    /// List the panes of the window a `-t` target names, of its session, or
    /// of every session.
    ListPanes {
        /// Whether every pane is listed (`-a`).
        all: bool,
        /// Whether every pane of the window's session is listed (`-s`).
        session: bool,
        /// The window; the current one when `None`.
        target: Option<WindowRef>,
        /// The `-F` format.
        format: Option<Format>,
    },
    /// Check that the session a `-t` target names exists.
    HasSession(Option<SessionRef>),
    /// Print the text of a range of the lines of the pane a `-t` target
    /// names.
    CapturePane {
        /// The pane; the current one when `None`.
        target: Option<PaneRef>,
        /// Which lines.
        range: CaptureRange,
        /// Whether colours and attributes are written as escape sequences
        /// (`-e`).
        escapes: bool,
    },

    /// A paste buffer command.
    Buffer(BufferBinding),

    /// A copy-mode command: entering copy mode, or `send-keys -X`.
    Copy(CopyBinding),
}

impl Binding {
    /// The format a read's output is written with: a listing's `-F`, if one
    /// was given, or the message of `display-message -p`.
    pub(crate) fn format(&self) -> Option<&Format> {
        match self {
            Binding::ListSessions(format)
            | Binding::ListWindows { format, .. }
            | Binding::ListPanes { format, .. } => format.as_ref(),
            Binding::DisplayMessage {
                message,
                print: true,
                ..
            } => Some(message),
            _ => None,
        }
    }

    /// The format the binding shows, prints or finds its directory with, if
    /// it has one.
    pub(super) fn own_format(&self) -> Option<&Format> {
        match self {
            Binding::DisplayMessage { message, .. } => Some(message),
            Binding::ChooseTree(options) => Some(&options.format),
            Binding::NewWindow { cwd }
            | Binding::RespawnPane { cwd, .. }
            | Binding::SplitPane { cwd, .. } => cwd.as_ref(),
            _ => self.format(),
        }
    }

    /// The `-t` target the binding names, if it names one.
    pub(crate) fn target(&self) -> Option<BindingTarget<'_>> {
        match self {
            Binding::KillPane(pane) => pane.as_ref().map(BindingTarget::Pane),
            Binding::CapturePane { target, .. }
            | Binding::JoinPane { target, .. }
            | Binding::RespawnPane { target, .. }
            | Binding::SplitPane { target, .. }
            | Binding::HighlightPane(HighlightBinding { target, .. })
            | Binding::DisplayMessage { target, .. }
            | Binding::Buffer(BufferBinding::Paste { target, .. })
            | Binding::Copy(CopyBinding::Enter { target, .. }) => {
                target.as_ref().map(BindingTarget::Pane)
            }
            Binding::SelectWindowAt(window) => Some(BindingTarget::Window(window)),
            Binding::KillWindow(window) => window.as_ref().map(BindingTarget::Window),
            Binding::RenameWindow { target, .. } | Binding::ListPanes { target, .. } => {
                target.as_ref().map(BindingTarget::Window)
            }
            Binding::KillSession(session) | Binding::HasSession(session) => {
                session.as_ref().map(BindingTarget::Session)
            }
            Binding::RenameSession { target, .. }
            | Binding::ListWindows { target, .. }
            | Binding::SetOption(SetOptionBinding { target, .. }) => {
                target.as_ref().map(BindingTarget::Session)
            }
            Binding::SwitchSession(session) => Some(BindingTarget::Session(session)),
            _ => None,
        }
    }

    /// The command name of a binding that prints to the command line: a
    /// read, whose result only a command line can show.
    pub(crate) fn prints(&self) -> Option<&'static str> {
        match self {
            Binding::ListSessions(_) => Some("list-sessions"),
            Binding::ListWindows { .. } => Some("list-windows"),
            Binding::ListPanes { .. } => Some("list-panes"),
            Binding::HasSession(_) => Some("has-session"),
            Binding::CapturePane { .. } => Some("capture-pane"),
            Binding::DisplayMessage { print: true, .. } => Some("display-message -p"),
            Binding::Buffer(BufferBinding::List) => Some("list-buffers"),
            _ => None,
        }
    }

    /// An error when it is a rename with no `NAME` or a search with no
    /// `PATTERN`: only a key can ask the person for one.
    ///
    /// # Errors
    ///
    /// [`CommandLineError::MissingArgument`] for `rename-session` or
    /// `rename-window` without `NAME`, and for `send-keys -X
    /// search-forward` or `search-backward` without `PATTERN`.
    pub(crate) fn needs_an_argument(&self) -> Result<(), CommandLineError> {
        let (command, flag) = match self {
            Binding::RenameSession { name: None, .. } => ("rename-session", "NAME"),
            Binding::RenameWindow { name: None, .. } => ("rename-window", "NAME"),
            Binding::Copy(CopyBinding::Search {
                search: SearchBinding::New { text: None, .. },
                ..
            }) => ("send-keys", "PATTERN"),
            _ => return Ok(()),
        };
        Err(CommandLineError::MissingArgument { command, flag })
    }

    /// Whether it is a `choose-tree` that runs a template on its choice.
    pub(crate) fn opens_a_tree_with_a_template(&self) -> bool {
        matches!(self, Binding::ChooseTree(options) if options.template.is_some())
    }

    /// Every binding that can run: this one, or the branches of an
    /// `if-pane-command`, however deeply nested.
    fn leaves(&self) -> Vec<&Binding> {
        match self {
            Binding::IfPaneCommand {
                then, otherwise, ..
            } => then
                .leaves()
                .into_iter()
                .chain(otherwise.iter().flat_map(|branch| branch.leaves()))
                .collect(),
            leaf => vec![leaf],
        }
    }
}

/// One argument of `send-keys`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SendKey {
    /// A key, sent as the bytes a terminal sends for it.
    Key(Key),
    /// Literal text.
    Text(String),
}

/// A bound key: what it does and whether it repeats without the prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bound {
    /// What the key does.
    pub(crate) binding: Binding,
    /// Whether further keys may follow without the prefix.
    pub(crate) repeat: bool,
}

/// The prefix keys and what each key typed after them does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyTable {
    /// The prefix key as a byte: the one `send-prefix` sends.
    prefix: u8,
    /// The second prefix key as a byte, if `prefix2` is set.
    prefix2: Option<u8>,
    /// What each key is bound to, one map per key table, by
    /// [`TableId::index`]: the prefix table, the root table, then the rest.
    tables: Vec<HashMap<Key, Bound>>,
    /// The tables declared under `[key-tables]`, by name.
    names: HashMap<String, TableId>,
    /// How long after a repeatable key the next one needs no prefix.
    repeat_time: Duration,
    /// How long a lone Escape is held to tell it from the start of a sequence.
    escape_time: Duration,
    /// Whether flummux acts on the mouse itself. Mouse reports are decoded
    /// while it does, and otherwise only by a decoder that expects them.
    mouse: bool,
    /// Whether the host's focus reports are decoded and passed on.
    focus_events: bool,
    /// What the user should be told about the table.
    warnings: Vec<String>,
}

/// The prefix key named by `text`, which must be one byte.
fn parse_prefix(text: &str, option: &str) -> Result<u8, SettingsError> {
    let at = format!("[options] {option}");
    if text == "none" {
        return Err(SettingsError {
            at,
            message: "a prefix key is required".into(),
        });
    }
    let key: Key = text.parse().map_err(|e: KeyNameError| SettingsError {
        at: at.clone(),
        message: e.to_string(),
    })?;
    key.single_byte().ok_or(SettingsError {
        at,
        message: format!("{text:?} is not a key that sends one byte"),
    })
}

impl KeyTable {
    /// The built-in configuration's key table.
    #[cfg(test)]
    pub(crate) fn defaults() -> KeyTable {
        KeyTable::of(&Config::default())
            .expect("the built-in defaults are valid: pinned by defaults_match_m2")
    }

    /// The key table of `config`, whose bindings flatten, in an empty
    /// environment.
    #[cfg(test)]
    pub(crate) fn of(config: &Config) -> Result<KeyTable, SettingsError> {
        KeyTable::from_specs(
            &config.options,
            &config.key_tables().expect("valid table names"),
            &config.bindings().expect("the bindings flatten"),
            &mut Reading::default(),
        )
    }

    /// Builds the table from the prefix, timing, mouse and focus `options`
    /// and `specs`, applied in order so that later ones replace earlier ones
    /// on the same key. `tables` names the tables declared under
    /// `[key-tables]`; the specs may bind keys in those and the built-in
    /// tables only. The formats of the bindings read the environment of
    /// `reading`, which gathers a warning for each variable that is not set.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] naming the option or binding that is invalid, a
    /// binding of a table that is not declared, or the second of two user
    /// bindings on one key.
    pub(crate) fn from_specs(
        options: &Options,
        tables: &[String],
        specs: &[BindingSpec],
        reading: &mut Reading,
    ) -> Result<KeyTable, SettingsError> {
        let prefix = parse_prefix(&options.prefix, "prefix")?;
        let prefix2 = if options.prefix2 == "none" {
            None
        } else {
            Some(parse_prefix(&options.prefix2, "prefix2")?)
        };
        let names = tables::named_ids(tables);
        let mut builder = tables::Builder::new(&names, reading);
        for spec in specs {
            builder.add(spec, prefix2)?;
        }
        let (tables, warnings) = builder.finish();
        Ok(KeyTable {
            prefix,
            prefix2,
            tables,
            names,
            repeat_time: Duration::from_millis(options.repeat_time.into()),
            escape_time: Duration::from_millis(options.escape_time.into()),
            mouse: options.mouse,
            focus_events: options.focus_events,
            warnings,
        })
    }

    /// The table with the mouse option on or off.
    #[cfg(test)]
    pub(crate) fn with_mouse(mut self, mouse: bool) -> KeyTable {
        self.mouse = mouse;
        self
    }

    /// The table with focus events on or off.
    #[cfg(test)]
    pub(crate) fn with_focus_events(mut self, focus_events: bool) -> KeyTable {
        self.focus_events = focus_events;
        self
    }

    /// Whether focus events are on.
    pub(crate) fn focus_events(&self) -> bool {
        self.focus_events
    }

    /// Whether the mouse option is on: flummux acts on the mouse itself.
    pub(crate) fn mouse(&self) -> bool {
        self.mouse
    }

    /// What `key` does in `table`, if it is bound there.
    pub(crate) fn get(&self, table: TableId, key: &Key) -> Option<&Bound> {
        self.tables.get(table.index())?.get(key)
    }

    /// The table named `name`: `prefix`, `root` or one declared under
    /// `[key-tables]`.
    pub(crate) fn table_named(&self, name: &str) -> Option<TableId> {
        tables::find(&self.names, name)
    }

    /// Whether every input byte must be decoded into keys, rather than only
    /// the prefix bytes looked for: true while the root table has a binding or
    /// the mouse or focus events are on. A decoder that expects mouse
    /// reports decodes every byte whatever this says.
    pub(crate) fn decodes_all(&self) -> bool {
        self.mouse
            || self.focus_events
            || self
                .tables
                .get(TableId::ROOT.index())
                .is_some_and(|root| !root.is_empty())
    }

    /// Whether `byte` is one of the prefix keys.
    pub(crate) fn is_prefix(&self, byte: u8) -> bool {
        byte == self.prefix || self.prefix2 == Some(byte)
    }

    /// The byte `send-prefix` sends.
    pub(crate) fn prefix(&self) -> u8 {
        self.prefix
    }

    /// The byte `send-prefix -2` sends, if `prefix2` is set.
    pub(crate) fn prefix2(&self) -> Option<u8> {
        self.prefix2
    }

    /// What the user should be told about the table: default keys that the
    /// prefix took.
    pub(crate) fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// How long after a repeatable key the next one needs no prefix.
    pub(crate) fn repeat_time(&self) -> Duration {
        self.repeat_time
    }

    /// How long a lone Escape is held before it is a key of its own, as
    /// configured. The decoder holds it at least 1 ms.
    pub(crate) fn escape_time(&self) -> Duration {
        self.escape_time
    }

    /// Whether `key` is bound in `table` to a binding that repeats without
    /// the prefix.
    pub(crate) fn repeats(&self, table: TableId, key: &Key) -> bool {
        !self.repeat_time.is_zero() && self.get(table, key).is_some_and(|bound| bound.repeat)
    }

    /// How many keys the prefix table binds.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.table(TableId::PREFIX).len()
    }

    /// Every key bound in `table`.
    #[cfg(test)]
    fn table(&self, table: TableId) -> &HashMap<Key, Bound> {
        self.tables
            .get(table.index())
            .expect("a table id of this key table")
    }
}

/// The command that types `keys` into `pane` when its screen is in `modes`,
/// or `None` when there is nothing to type.
pub(crate) fn send_keys_command(
    pane: PaneId,
    keys: &[SendKey],
    modes: TermModes,
) -> Option<Command> {
    let bytes = typed_bytes(keys, modes);
    (!bytes.is_empty()).then_some(Command::SendInput {
        pane,
        bytes,
        typed: true,
    })
}

/// The bytes `keys` type into a pane whose screen is in `modes`: each key
/// encoded as a terminal sends it, each text as it is, never wrapped in
/// paste brackets.
pub(crate) fn typed_bytes(keys: &[SendKey], modes: TermModes) -> Vec<u8> {
    keys.iter()
        .flat_map(|key| match key {
            SendKey::Key(key) => encode_key(*key, modes),
            SendKey::Text(text) => text.as_bytes().to_vec(),
        })
        .collect()
}

/// What a rename `binding` that has no name asks the client for, when it is
/// aimed at `focus` (`State::aim`); `None` for any other binding.
pub(crate) fn rename_prompt(binding: &Binding, focus: Focus) -> Option<Renaming> {
    match binding {
        Binding::RenameSession { name: None, .. } => Some(Renaming::Session(focus.session)),
        Binding::RenameWindow { name: None, .. } => Some(Renaming::Window(focus.window)),
        _ => None,
    }
}

/// What a search `binding` that has no pattern asks the client for, when it
/// is aimed at `focus` (`State::aim`); `None` for any other binding.
pub(crate) fn search_prompt(binding: &Binding, focus: Focus) -> Option<Searching> {
    match binding {
        Binding::Copy(copy) => copy.prompt(focus.pane),
        _ => None,
    }
}

/// The command of `binding` that changes what `client` shows or how it
/// takes its keys, when it is looking at `focus`; `None` for any other
/// binding.
fn client_command(binding: &Binding, client: ClientId, focus: Focus) -> Option<Command> {
    Some(match binding {
        Binding::DisplayMessage {
            message,
            print: false,
            overrides,
            ..
        } => Command::DisplayMessage {
            client,
            text: DisplayText::format(message.clone(), focus.pane),
            overrides: *overrides,
        },
        Binding::DisplayPanes => Command::DisplayPanes { client },
        Binding::SwitchClient(table) => Command::SwitchClient {
            client,
            table: table.clone(),
        },
        Binding::ChooseTree(options) => Command::ChooseTree {
            client,
            options: options.clone(),
        },
        _ => return None,
    })
}

/// The command `binding` stands for when `requester` is looking at `focus`,
/// or `None` for bindings that need the state's settings or what the client
/// shows to become a command, and those the key handler deals with itself. A
/// binding with a `-t` target acts on `focus`, so it must already be aimed at
/// the focus its target names (`State::aim`).
pub(crate) fn command_for(
    binding: &Binding,
    requester: Requester,
    focus: Focus,
) -> Option<Command> {
    let client = requester.client();
    let command = match *binding {
        Binding::Detach => Command::DetachClient { client, from: None },
        Binding::SelectWindow(target) => Command::SelectWindow {
            session: focus.session,
            target,
        },
        Binding::SelectWindowAt(_) => Command::SelectWindow {
            session: focus.session,
            target: WindowTarget::Id(focus.window),
        },
        Binding::SelectPane(target) => Command::SelectPane {
            window: focus.window,
            origin: Some(focus.pane),
            target,
        },
        Binding::ResizePane(direction, cells) => Command::ResizePane {
            pane: focus.pane,
            direction,
            cells,
        },
        Binding::ZoomPane => Command::ZoomPane {
            window: focus.window,
        },
        Binding::KillPane(_)
        | Binding::KillSession(_)
        | Binding::KillWindow(_)
        | Binding::RenameSession { .. }
        | Binding::RenameWindow { .. } => return kill_or_rename_command(binding, focus),
        Binding::HighlightPane(ref highlight) => return Some(highlight.command(focus.pane)),
        Binding::SetOption(ref option) => return Some(option.command(focus.session)),
        Binding::KillServer => Command::KillServer,
        Binding::BreakPane { focus: select } => Command::BreakPane {
            pane: focus.pane,
            focus: select,
        },
        Binding::DisplayMessage { print: false, .. }
        | Binding::DisplayPanes
        | Binding::SwitchClient(_)
        | Binding::ChooseTree(_) => return client_command(binding, client, focus),
        Binding::SourceFile(ref path) => Command::SourceFile {
            path: path.clone(),
            requester: Some(requester),
        },
        Binding::SendPrefix { .. }
        | Binding::SendKeys(_)
        | Binding::IfPaneCommand { .. }
        | Binding::JoinPane { .. }
        | Binding::Arrange(_)
        | Binding::SwitchSession(_)
        | Binding::NewWindow { .. }
        | Binding::RespawnPane { .. }
        | Binding::SplitPane { .. } => return None,
        Binding::ListSessions(_)
        | Binding::ListWindows { .. }
        | Binding::ListPanes { .. }
        | Binding::HasSession(_)
        | Binding::CapturePane { .. }
        | Binding::DisplayMessage { print: true, .. } => return read_command(binding, focus),
        Binding::Buffer(ref buffer) => return buffer.command(requester, Some(focus.pane)),
        Binding::Copy(ref copy) => return copy.command(requester, focus.pane),
    };
    Some(command)
}

/// The command a binding that kills or renames the pane, window or session
/// of `focus` stands for, or `None` for a rename with no name, which asks for
/// one ([`rename_prompt`]), and for any other binding.
fn kill_or_rename_command(binding: &Binding, focus: Focus) -> Option<Command> {
    let command = match *binding {
        Binding::KillPane(_) => Command::KillPane { pane: focus.pane },
        Binding::KillSession(_) => Command::KillSession {
            session: focus.session,
        },
        Binding::KillWindow(_) => Command::KillWindow {
            window: focus.window,
        },
        Binding::RenameSession {
            name: Some(ref name),
            ..
        } => Command::RenameSession {
            session: focus.session,
            name: name.clone(),
        },
        Binding::RenameWindow {
            name: Some(ref name),
            ..
        } => Command::RenameWindow {
            window: focus.window,
            name: name.clone(),
        },
        _ => return None,
    };
    Some(command)
}

/// The command a read binding (a list, `has-session` or `capture-pane`)
/// stands for when it is aimed at `focus`, or `None` for any other binding.
fn read_command(binding: &Binding, focus: Focus) -> Option<Command> {
    let command = match *binding {
        Binding::ListSessions(_) => Command::ListSessions,
        Binding::ListWindows { all, .. } => Command::ListWindows {
            scope: if all {
                WindowScope::All
            } else {
                WindowScope::Session(focus.session)
            },
        },
        Binding::ListPanes {
            all,
            session,
            ref format,
            ..
        } => Command::ListPanes {
            scope: match (all, session) {
                (true, _) => PaneScope::All,
                (false, true) => PaneScope::Session(focus.session),
                (false, false) => PaneScope::Window(focus.window),
            },
            fields: PaneFields::written_by(format.as_ref()),
        },
        Binding::HasSession(_) => Command::HasSession {
            session: focus.session,
        },
        Binding::CapturePane { range, escapes, .. } => Command::CapturePane {
            pane: focus.pane,
            range,
            escapes,
        },
        Binding::DisplayMessage {
            ref message,
            print: true,
            ..
        } => Command::ListPanes {
            scope: PaneScope::Pane(focus.pane),
            fields: PaneFields::written_by(Some(message)),
        },
        _ => return None,
    };
    Some(command)
}

/// The binding `display-message TEXT` parses to, for the tests.
#[cfg(test)]
pub(crate) fn display(text: &str) -> Binding {
    displaying(
        Format::parse(text, crate::format::Scope::Pane, "display-message")
            .expect("a message that parses"),
    )
}

/// The binding of a `display-message` that shows `message`, for the tests.
#[cfg(test)]
fn displaying(message: Format) -> Binding {
    Binding::DisplayMessage {
        target: None,
        message,
        print: false,
        overrides: MessageOverrides::default(),
    }
}

#[cfg(test)]
mod tests;
