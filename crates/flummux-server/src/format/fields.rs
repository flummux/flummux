//! [`Fields`] for the listing rows.

use std::borrow::Cow;

use super::{Fields, Value, Variable};
use crate::command::{PaneRow, SessionRow, WindowRow};
use crate::model::PaneExit;

fn text(text: &str) -> Value<'_> {
    Value::Text(Cow::Borrowed(text))
}

fn owned(text: String) -> Value<'static> {
    Value::Text(Cow::Owned(text))
}

/// A count in decimal. Every count the rows hold fits a `u64` on the
/// platforms flummux supports; if one ever did not, it would print as
/// `u64::MAX`, and no value is ever left out.
fn number(number: impl TryInto<u64>) -> Value<'static> {
    Value::Number(number.try_into().unwrap_or(u64::MAX))
}

fn flag(on: bool) -> Value<'static> {
    number(u8::from(on))
}

/// Whether a row whose kind is `own` is of the kind `var` asks about, if
/// `var` is one of `session_format`, `window_format` and `pane_format`.
fn row_kind(var: Variable, own: Variable) -> Option<Value<'static>> {
    matches!(
        var,
        Variable::SessionFormat | Variable::WindowFormat | Variable::PaneFormat
    )
    .then(|| flag(var == own))
}

impl Fields for SessionRow {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        if let Some(kind) = row_kind(var, Variable::SessionFormat) {
            return Some(kind);
        }
        match var {
            Variable::SessionName => Some(text(&self.name)),
            Variable::SessionId => Some(owned(self.id.to_string())),
            Variable::SessionWindows => Some(number(self.windows)),
            Variable::SessionAttached => Some(number(self.attached)),
            _ => None,
        }
    }
}

impl Fields for WindowRow {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        if let Some(kind) = row_kind(var, Variable::WindowFormat) {
            return Some(kind);
        }
        match var {
            Variable::WindowIndex => Some(number(self.index)),
            Variable::WindowId => Some(owned(self.id.to_string())),
            Variable::WindowName => Some(text(&self.name)),
            Variable::WindowActive => Some(flag(self.active)),
            Variable::WindowFlags => Some(owned(self.flags())),
            Variable::WindowPanes => Some(number(self.panes)),
            Variable::WindowWidth => Some(number(self.size.cols)),
            Variable::WindowHeight => Some(number(self.size.rows)),
            Variable::WindowZoomedFlag => Some(flag(self.zoomed)),
            _ => self.session.value(var),
        }
    }
}

impl WindowRow {
    /// The window's flags: `*` if active, else `-` if the session's last
    /// window, then `Z` if zoomed.
    fn flags(&self) -> String {
        let mark = if self.active {
            "*"
        } else if self.last {
            "-"
        } else {
            ""
        };
        let zoom = if self.zoomed { "Z" } else { "" };
        format!("{mark}{zoom}")
    }
}

impl Fields for PaneRow {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        if let Some(kind) = row_kind(var, Variable::PaneFormat) {
            return Some(kind);
        }
        match var {
            Variable::PaneId => Some(owned(self.id.to_string())),
            Variable::PaneIndex => Some(number(self.index)),
            Variable::PaneActive => Some(flag(self.active)),
            Variable::PaneWidth => Some(number(self.size.cols)),
            Variable::PaneHeight => Some(number(self.size.rows)),
            Variable::PaneCurrentCommand => self.command.as_deref().map(text),
            Variable::PanePid => self.pid.map(number),
            Variable::PaneTitle => Some(text(&self.title)),
            Variable::HistorySize => Some(number(self.history)),
            Variable::PaneDead => Some(flag(self.exit.is_some())),
            Variable::PaneDeadStatus => match self.exit {
                Some(PaneExit::Status(status)) => Some(number(status)),
                _ => None,
            },
            Variable::PaneDeadSignal => match self.exit {
                Some(PaneExit::Signal(signal)) => Some(number(signal)),
                _ => None,
            },
            _ => self.window.value(var),
        }
    }
}
