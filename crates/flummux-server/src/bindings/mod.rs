//! The key table: which command each key typed after the prefix runs.

mod parse;
mod pattern;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use flummux_config::{BindingSpec, Origin, Table};
use flummux_protocol::TermModes;

use crate::command::{Axis, Command, CommandError, Direction, PaneTarget, Requester, WindowTarget};
use crate::keys::{Key, KeyNameError, encode_key};
use crate::model::{Focus, PaneId};
use crate::settings::SettingsError;
pub(crate) use parse::{CommandLineError, parse_args};
pub(crate) use pattern::PanePattern;

/// What a bound key does, before it is aimed at where a client is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Binding {
    /// Detach the client.
    Detach,
    /// Split the active pane along an axis.
    SplitPane(Axis),
    /// Open a window in the client's session.
    NewWindow,
    /// Select a window of the client's session.
    SelectWindow(WindowTarget),
    /// Select a pane of the client's active window.
    SelectPane(PaneTarget),
    /// Move the active pane's border by this many cells.
    ResizePane(Direction, u16),
    /// Toggle zoom on the active window.
    ZoomPane,
    /// Close the active pane.
    KillPane,
    /// Move the active pane into a window of its own, selecting it unless
    /// `focus` is false.
    BreakPane {
        /// Whether the new window becomes the active one.
        focus: bool,
    },
    /// Send the prefix key (or, with `second`, `prefix2`) through to the pane.
    SendPrefix {
        /// Whether to send `prefix2` instead of `prefix`.
        second: bool,
    },
    /// Show this text on the client's bottom row.
    DisplayMessage(String),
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
}

impl Binding {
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
    /// The prefix keys as bytes. The first is the one `send-prefix` sends.
    prefixes: Vec<u8>,
    /// What each key typed after the prefix is bound to.
    bound: HashMap<Key, Bound>,
    /// What each key typed without the prefix is bound to.
    root: HashMap<Key, Bound>,
    /// How long after a repeatable key the next one needs no prefix.
    repeat_time: Duration,
    /// How long a lone Escape is held to tell it from the start of a sequence.
    escape_time: Duration,
    /// Whether mouse reports are decoded and acted on.
    mouse: bool,
    /// Whether the host's focus reports are decoded and passed on.
    focus_events: bool,
    /// What the user should be told about the table.
    warnings: Vec<String>,
}

/// The prefix key named by `text`, or `None` for `none` where `optional`.
fn parse_prefix(text: &str, option: &str, optional: bool) -> Result<Option<u8>, SettingsError> {
    let at = format!("[options] {option}");
    if text == "none" {
        return if optional {
            Ok(None)
        } else {
            Err(SettingsError {
                at,
                message: "a prefix key is required".into(),
            })
        };
    }
    let key: Key = text.parse().map_err(|e: KeyNameError| SettingsError {
        at: at.clone(),
        message: e.to_string(),
    })?;
    key.single_byte().map(Some).ok_or(SettingsError {
        at,
        message: format!("{text:?} is not a key that sends one byte"),
    })
}

/// The key and binding `spec` stands for, or `None` for an unbind.
fn resolve(spec: &BindingSpec) -> Result<(Key, Option<Binding>), SettingsError> {
    let at = || spec.origin.to_string();
    let key = spec.key.parse::<Key>().map_err(|e| SettingsError {
        at: at(),
        message: e.to_string(),
    })?;
    let binding = spec
        .command
        .as_deref()
        .map(parse::parse_command)
        .transpose()
        .map_err(|e| SettingsError {
            at: at(),
            message: e.to_string(),
        })?;
    for leaf in binding.iter().flat_map(Binding::leaves) {
        if let Binding::SourceFile(Some(path)) = leaf
            && !path.is_absolute()
            && !path.starts_with("~")
        {
            return Err(SettingsError {
                at: at(),
                message: CommandError::RelativeConfigPath(path.clone()).to_string(),
            });
        }
    }
    Ok((key, binding))
}

/// Binds `key` in `table`, or unbinds it when `binding` is `None`.
fn bind(table: &mut HashMap<Key, Bound>, key: Key, binding: Option<Binding>, repeat: bool) {
    match binding {
        Some(binding) => table.insert(key, Bound { binding, repeat }),
        None => table.remove(&key),
    };
}

/// The warning for a default `send-prefix` on `key` that took that key from
/// the default binding `taken`, or `None` when `taken` is not a default.
fn clash_warning(key: &str, taken: &Origin) -> Option<String> {
    let Origin::Default { action, variant } = taken else {
        return None;
    };
    let lost = Origin::Action {
        action: action.clone(),
        variant: variant.clone(),
    };
    Some(format!(
        "prefix {key:?} is also the default key of {lost}, so pressing it twice sends the prefix; set {lost} to keep it"
    ))
}

impl KeyTable {
    /// The built-in configuration's key table.
    #[cfg(test)]
    pub(crate) fn defaults() -> KeyTable {
        let config = flummux_config::Config::default();
        let specs = config
            .bindings()
            .expect("the built-in defaults are valid: pinned by defaults_match_m2");
        KeyTable::from_specs(
            &config.options.prefix,
            &config.options.prefix2,
            config.options.repeat_time,
            config.options.escape_time,
            &specs,
        )
        .expect("the built-in defaults are valid: pinned by defaults_match_m2")
    }

    /// Builds the table from the prefix options and `specs`, applied in order
    /// so that later ones replace earlier ones on the same key.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] naming the option or binding that is invalid, or the
    /// second of two user bindings on one key.
    pub(crate) fn from_specs(
        prefix: &str,
        prefix2: &str,
        repeat_time_ms: u32,
        escape_time_ms: u32,
        specs: &[BindingSpec],
    ) -> Result<KeyTable, SettingsError> {
        let mut prefixes = Vec::from_iter(parse_prefix(prefix, "prefix", false)?);
        let prefix2 = parse_prefix(prefix2, "prefix2", true)?;
        prefixes.extend(prefix2);
        let mut bound = HashMap::new();
        let mut root = HashMap::new();
        let mut set_by: HashMap<Key, &Origin> = HashMap::new();
        let mut written_by: HashMap<(Table, Key), &Origin> = HashMap::new();
        let mut clashes: Vec<(Key, String)> = Vec::new();
        for spec in specs {
            let (key, binding) = resolve(spec)?;
            if spec.origin.is_user()
                && let Some(first) = written_by.insert((spec.table, key), &spec.origin)
            {
                return Err(SettingsError {
                    at: spec.origin.to_string(),
                    message: format!("key {:?} is already bound by {first}", spec.key),
                });
            }
            let sends_prefix2 = binding
                .iter()
                .flat_map(Binding::leaves)
                .any(|leaf| *leaf == Binding::SendPrefix { second: true });
            if sends_prefix2 && prefix2.is_none() {
                return Err(SettingsError {
                    at: spec.origin.to_string(),
                    message: "send-prefix -2 needs prefix2".into(),
                });
            }
            if spec.table == Table::Root {
                bind(&mut root, key, binding, spec.repeat);
                continue;
            }
            clashes.retain(|(clashed, ..)| *clashed != key);
            if let Some(Binding::SendPrefix { .. }) = binding
                && !spec.origin.is_user()
                && let Some(warning) = set_by.get(&key).and_then(|t| clash_warning(&spec.key, t))
            {
                clashes.push((key, warning));
            }
            if binding.is_some() {
                set_by.insert(key, &spec.origin);
            } else {
                set_by.remove(&key);
            }
            bind(&mut bound, key, binding, spec.repeat);
        }
        let warnings = clashes.into_iter().map(|(_, warning)| warning).collect();
        Ok(KeyTable {
            prefixes,
            bound,
            root,
            repeat_time: Duration::from_millis(u64::from(repeat_time_ms)),
            escape_time: Duration::from_millis(u64::from(escape_time_ms)),
            mouse: false,
            focus_events: false,
            warnings,
        })
    }

    /// The table with mouse decoding on or off.
    pub(crate) fn with_mouse(mut self, mouse: bool) -> KeyTable {
        self.mouse = mouse;
        self
    }

    /// The table with focus events on or off.
    pub(crate) fn with_focus_events(mut self, focus_events: bool) -> KeyTable {
        self.focus_events = focus_events;
        self
    }

    /// Whether focus events are on.
    pub(crate) fn focus_events(&self) -> bool {
        self.focus_events
    }

    /// Whether the mouse is on.
    pub(crate) fn mouse(&self) -> bool {
        self.mouse
    }

    /// What `key` does, if it is bound.
    pub(crate) fn get(&self, key: &Key) -> Option<&Bound> {
        self.bound.get(key)
    }

    /// What `key`, typed without the prefix, is bound to.
    pub(crate) fn root(&self, key: &Key) -> Option<&Bound> {
        self.root.get(key)
    }

    /// Whether every input byte must be decoded into keys, rather than only
    /// the prefix bytes looked for: true while the root table has a binding or
    /// the mouse or focus events are on.
    pub(crate) fn decodes_all(&self) -> bool {
        self.mouse || self.focus_events || !self.root.is_empty()
    }

    /// Whether a root key may arrive as a sequence that starts with Escape,
    /// so that a lone Escape must be held for `escape-time` to tell them
    /// apart. Mouse and focus reports start with Escape.
    pub(crate) fn escape_starts_binding(&self) -> bool {
        self.mouse || self.focus_events || self.root.keys().any(|key| key.starts_with_escape())
    }

    /// Whether `byte` is one of the prefix keys.
    pub(crate) fn is_prefix(&self, byte: u8) -> bool {
        self.prefixes.contains(&byte)
    }

    /// The byte `send-prefix` sends: the first prefix key.
    pub(crate) fn prefix(&self) -> u8 {
        self.prefixes.first().copied().unwrap_or_default()
    }

    /// The byte `send-prefix -2` sends, if `prefix2` is set.
    pub(crate) fn prefix2(&self) -> Option<u8> {
        self.prefixes.get(1).copied()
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

    /// How long a lone Escape is held before it is a key of its own. With
    /// the mouse or focus events on it is at least 1 ms, so that a report
    /// split across reads is not cut in two.
    pub(crate) fn escape_time(&self) -> Duration {
        if self.mouse || self.focus_events {
            self.escape_time.max(Duration::from_millis(1))
        } else {
            self.escape_time
        }
    }

    /// Whether `key` is bound to a binding that repeats without the prefix.
    pub(crate) fn repeats(&self, key: &Key) -> bool {
        !self.repeat_time.is_zero() && self.get(key).is_some_and(|bound| bound.repeat)
    }

    /// How many keys are bound.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.bound.len()
    }
}

/// The command that types `keys` into `pane` when its screen is in `modes`,
/// or `None` when there is nothing to type.
pub(crate) fn send_keys_command(
    pane: PaneId,
    keys: &[SendKey],
    modes: TermModes,
) -> Option<Command> {
    let bytes: Vec<u8> = keys
        .iter()
        .flat_map(|key| match key {
            SendKey::Key(key) => encode_key(*key, modes),
            SendKey::Text(text) => text.as_bytes().to_vec(),
        })
        .collect();
    (!bytes.is_empty()).then_some(Command::SendInput {
        pane,
        bytes,
        typed: true,
    })
}

/// The command `binding` stands for when `requester` is looking at `focus`,
/// or `None` for bindings the key handler deals with itself.
pub(crate) fn command_for(
    binding: &Binding,
    requester: Requester,
    focus: Focus,
) -> Option<Command> {
    let client = requester.client();
    let command = match *binding {
        Binding::Detach => Command::DetachClient { client },
        Binding::SplitPane(axis) => Command::SplitPane {
            pane: focus.pane,
            axis,
            command: None,
            cwd: None,
            focus: true,
        },
        Binding::NewWindow => Command::NewWindow {
            session: focus.session,
            command: None,
            cwd: None,
            focus: true,
        },
        Binding::SelectWindow(target) => Command::SelectWindow {
            session: focus.session,
            target,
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
        Binding::KillPane => Command::KillPane { pane: focus.pane },
        Binding::BreakPane { focus: select } => Command::BreakPane {
            pane: focus.pane,
            focus: select,
        },
        Binding::DisplayMessage(ref text) => Command::DisplayMessage {
            client,
            text: text.clone(),
        },
        Binding::SourceFile(ref path) => Command::SourceFile {
            path: path.clone(),
            requester: Some(requester),
        },
        Binding::SendPrefix { .. } | Binding::SendKeys(_) | Binding::IfPaneCommand { .. } => {
            return None;
        }
    };
    Some(command)
}

#[cfg(test)]
mod tests;
