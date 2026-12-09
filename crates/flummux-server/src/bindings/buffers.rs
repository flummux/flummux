//! The paste buffer bindings, and the commands they stand for.

use super::PaneRef;
use crate::buffers::PASTE_SEPARATOR;
use crate::command::{Command, Requester};
use crate::model::PaneId;

/// What a paste buffer command line does, before it is aimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BufferBinding {
    /// Write a paste buffer: `set-buffer` with `DATA`.
    Set {
        /// The buffer (`-b`); a new automatic one, or with `append` the
        /// newest automatic one, when `None`.
        name: Option<String>,
        /// The text written.
        text: String,
        /// Whether the text is appended rather than replacing (`-a`).
        append: bool,
        /// Whether the text also goes to a client's host clipboard (`-w`).
        clipboard: bool,
    },
    /// Rename a paste buffer: `set-buffer -n`.
    Rename {
        /// The buffer (`-b`); the newest automatic one when `None`.
        name: Option<String>,
        /// Its new name.
        new_name: String,
    },
    /// Delete the paste buffer `-b` names, or the newest automatic one.
    Delete(Option<String>),
    /// List every paste buffer.
    List,
    /// Type a paste buffer into the pane a `-t` target names, or the active
    /// pane.
    Paste {
        /// The buffer (`-b`); the newest automatic one when `None`.
        name: Option<String>,
        /// Whether the buffer is deleted once pasted (`-d`).
        delete: bool,
        /// Whether the paste is bracketed when the pane's program asks
        /// (`-p`).
        bracket: bool,
        /// What each linefeed is typed as (`-s`, or a linefeed for `-r`); a
        /// carriage return when `None`.
        separator: Option<String>,
        /// The pane; the current one when `None`.
        target: Option<PaneRef>,
    },
}

impl BufferBinding {
    /// The command this stands for when `requester` runs it, a paste typing
    /// into `pane`; `None` for a paste with no pane. `set-buffer -w` sets the
    /// host clipboard of an attached requester, and of no client for a
    /// command line, which picks the client to send it to as its requester.
    pub(crate) fn command(&self, requester: Requester, pane: Option<PaneId>) -> Option<Command> {
        let command = match self {
            BufferBinding::Set {
                name,
                text,
                append,
                clipboard,
            } => Command::SetBuffer {
                name: name.clone(),
                text: text.clone(),
                append: *append,
                clipboard: match requester {
                    Requester::Attached(client) if *clipboard => Some(client),
                    _ => None,
                },
                shown: None,
                pin: None,
            },
            BufferBinding::Rename { name, new_name } => Command::RenameBuffer {
                name: name.clone(),
                new_name: new_name.clone(),
                pin: None,
            },
            BufferBinding::Delete(name) => Command::DeleteBuffer {
                name: name.clone(),
                pin: None,
            },
            BufferBinding::List => Command::ListBuffers,
            BufferBinding::Paste {
                name,
                delete,
                bracket,
                separator,
                ..
            } => Command::PasteBuffer {
                pane: pane?,
                name: name.clone(),
                delete: *delete,
                bracket: *bracket,
                separator: separator.as_deref().unwrap_or(PASTE_SEPARATOR).to_owned(),
                shown: None,
                pin: None,
            },
        };
        Some(command)
    }

    /// Whether this runs with no focus, from a command line: every one but
    /// a paste, which needs a pane, and a `set-buffer -w`, whose clipboard
    /// is a client of a session.
    pub(crate) fn is_unaimed(&self) -> bool {
        !matches!(
            self,
            BufferBinding::Paste { .. }
                | BufferBinding::Set {
                    clipboard: true,
                    ..
                }
        )
    }
}
