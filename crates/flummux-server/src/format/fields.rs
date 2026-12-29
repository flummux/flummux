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

/// Whether `var` is one of `session_format`, `window_format` and
/// `pane_format`, which each row answers itself rather than passing them to
/// the row it is in.
fn is_row_kind(var: Variable) -> bool {
    matches!(
        var,
        Variable::SessionFormat | Variable::WindowFormat | Variable::PaneFormat
    )
}

impl Fields for SessionRow {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        match var {
            Variable::SessionName => Some(text(&self.name)),
            Variable::SessionId => Some(owned(self.id.to_string())),
            Variable::SessionWindows => Some(number(self.windows)),
            Variable::SessionAttached => Some(number(self.attached)),
            Variable::SessionActivity => Some(number(self.activity)),
            var if is_row_kind(var) => Some(flag(var == Variable::SessionFormat)),
            _ => None,
        }
    }
}

impl Fields for WindowRow {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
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
            Variable::WindowHighlightFlag => Some(flag(self.highlighted)),
            Variable::WindowAgentState => self.agent_state.map(|state| text(state.name())),
            var if is_row_kind(var) => Some(flag(var == Variable::WindowFormat)),
            _ => self.session.value(var),
        }
    }
}

impl WindowRow {
    /// The window's flags: `*` if active, else `-` if the session's last
    /// window, then `^` if flagged for a highlight, then `Z` if zoomed.
    fn flags(&self) -> String {
        let mark = if self.active {
            "*"
        } else if self.last {
            "-"
        } else {
            ""
        };
        let highlight = if self.highlighted { "^" } else { "" };
        let zoom = if self.zoomed { "Z" } else { "" };
        format!("{mark}{highlight}{zoom}")
    }
}

impl Fields for PaneRow {
    fn value(&self, var: Variable) -> Option<Value<'_>> {
        match var {
            Variable::PaneId => Some(owned(self.id.to_string())),
            Variable::PaneIndex => Some(number(self.index)),
            Variable::PaneActive => Some(flag(self.active)),
            Variable::PaneWidth => Some(number(self.size.cols)),
            Variable::PaneHeight => Some(number(self.size.rows)),
            Variable::PaneCurrentCommand => self.command.as_deref().map(text),
            Variable::PaneCurrentPath => self.path.as_deref().map(text),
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
            Variable::PaneAgent => self.agent.as_ref().map(|agent| text(&agent.label)),
            Variable::PaneAgentState => self.agent.as_ref().map(|agent| text(agent.state.name())),
            Variable::PaneAgentSince => self.agent.as_ref().map(|agent| number(agent.since)),
            var if is_row_kind(var) => Some(flag(var == Variable::PaneFormat)),
            _ => self.window.value(var),
        }
    }
}
