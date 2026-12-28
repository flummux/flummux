//! The bindings that read a session, a window or a pane for the command
//! line, and the commands they stand for.

use super::{BindingTarget, PaneRef, SessionRef, WindowRef};
use crate::command::{CaptureRange, Command, PaneFields, PaneScope, WindowScope};
use crate::format::Format;
use crate::model::Focus;

/// A command that reads a session, a window or a pane for the command line,
/// before it is aimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadBinding {
    /// List the windows of the session a `-t` target names.
    ListWindows {
        /// The session; the current one when `None`.
        target: Option<SessionRef>,
        /// The `-F` format.
        format: Option<Format>,
    },
    /// List the panes of the window a `-t` target names, or of its session.
    ListPanes {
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
    /// Print a message (`display-message -p`), as a one-pane `list-panes`
    /// with the message as its format.
    Message {
        /// The pane the message describes; the current one when `None`.
        target: Option<PaneRef>,
        /// The message, a format of the pane it describes.
        message: Format,
    },
}

impl ReadBinding {
    /// The command this stands for when it is aimed at `focus`.
    pub(crate) fn command(&self, focus: Focus) -> Command {
        match self {
            ReadBinding::ListWindows { .. } => Command::ListWindows {
                scope: WindowScope::Session(focus.session),
            },
            ReadBinding::ListPanes {
                session, format, ..
            } => Command::ListPanes {
                scope: if *session {
                    PaneScope::Session(focus.session)
                } else {
                    PaneScope::Window(focus.window)
                },
                fields: PaneFields::written_by(format.as_ref()),
            },
            ReadBinding::HasSession(_) => Command::HasSession {
                session: focus.session,
            },
            ReadBinding::CapturePane { range, escapes, .. } => Command::CapturePane {
                pane: focus.pane,
                range: *range,
                escapes: *escapes,
            },
            ReadBinding::Message { message, .. } => Command::ListPanes {
                scope: PaneScope::Pane(focus.pane),
                fields: PaneFields::written_by(Some(message)),
            },
        }
    }

    /// The `-t` target it names, if it names one.
    pub(super) fn target(&self) -> Option<BindingTarget<'_>> {
        match self {
            ReadBinding::ListWindows { target, .. } | ReadBinding::HasSession(target) => {
                target.as_ref().map(BindingTarget::Session)
            }
            ReadBinding::ListPanes { target, .. } => target.as_ref().map(BindingTarget::Window),
            ReadBinding::CapturePane { target, .. } | ReadBinding::Message { target, .. } => {
                target.as_ref().map(BindingTarget::Pane)
            }
        }
    }

    /// The format its output is written with: a listing's `-F`, if one was
    /// given, or the message printed.
    pub(super) fn format(&self) -> Option<&Format> {
        match self {
            ReadBinding::ListWindows { format, .. } | ReadBinding::ListPanes { format, .. } => {
                format.as_ref()
            }
            ReadBinding::HasSession(_) | ReadBinding::CapturePane { .. } => None,
            ReadBinding::Message { message, .. } => Some(message),
        }
    }

    /// The command name.
    pub(super) fn name(&self) -> &'static str {
        match self {
            ReadBinding::ListWindows { .. } => "list-windows",
            ReadBinding::ListPanes { .. } => "list-panes",
            ReadBinding::HasSession(_) => "has-session",
            ReadBinding::CapturePane { .. } => "capture-pane",
            ReadBinding::Message { .. } => "display-message -p",
        }
    }
}
