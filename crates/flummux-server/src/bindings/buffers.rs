//! The paste buffer bindings, and the commands they stand for.

use super::{BindingTarget, PaneRef};
use crate::buffers::PASTE_SEPARATOR;
use crate::command::{Command, Requester};
use crate::model::PaneId;

/// What a paste buffer command line other than `paste-buffer` does.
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
}

impl BufferBinding {
    /// The command this stands for when `requester` runs it. `set-buffer -w`
    /// sets the host clipboard of an attached requester, and of no client for
    /// a command line, which picks the client to send it to as its requester.
    pub(crate) fn command(&self, requester: Requester) -> Command {
        match self {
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
        }
    }

    /// The `-t` target it names: none has one. Every variant and field is
    /// named, so that a new one does not compile until someone decides its
    /// target.
    pub(super) fn target(&self) -> Option<BindingTarget<'_>> {
        match self {
            BufferBinding::Set {
                name: _,
                text: _,
                append: _,
                clipboard: _,
            }
            | BufferBinding::Rename {
                name: _,
                new_name: _,
            }
            | BufferBinding::Delete(_)
            | BufferBinding::List => None,
        }
    }

    /// Whether this runs with no focus, from a command line: every one but
    /// a `set-buffer -w`, whose clipboard is a client of a session.
    pub(crate) fn is_unaimed(&self) -> bool {
        !matches!(
            self,
            BufferBinding::Set {
                clipboard: true,
                ..
            }
        )
    }
}

/// What `paste-buffer` types into a pane, before it is aimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PasteBinding {
    /// The buffer (`-b`); the newest automatic one when `None`.
    pub(crate) name: Option<String>,
    /// Whether the buffer is deleted once pasted (`-d`).
    pub(crate) delete: bool,
    /// Whether the paste is bracketed when the pane's program asks (`-p`).
    pub(crate) bracket: bool,
    /// What each linefeed is typed as (`-s`, or a linefeed for `-r`); a
    /// carriage return when `None`.
    pub(crate) separator: Option<String>,
    /// Whether the text's control characters are typed as they are (`-S`),
    /// rather than made visible.
    pub(crate) raw: bool,
    /// The pane; the current one when `None`.
    pub(crate) target: Option<PaneRef>,
}

impl PasteBinding {
    /// The command that types the buffer into `pane` as the binding asks.
    pub(crate) fn command(&self, pane: PaneId) -> Command {
        Command::PasteBuffer {
            pane,
            name: self.name.clone(),
            delete: self.delete,
            bracket: self.bracket,
            separator: self
                .separator
                .as_deref()
                .unwrap_or(PASTE_SEPARATOR)
                .to_owned(),
            raw: self.raw,
            shown: None,
            pin: None,
        }
    }
}
