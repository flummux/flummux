//! The variables a format can name, and the scope of each.

/// What one row of a listing describes, from the widest object to the
/// narrowest. A variable's scope is the object it describes, and a row
/// answers the variables of its own scope and of every wider one: a session
/// variable is answered by every row, a window variable by window and pane
/// rows, a pane variable by pane rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    /// A session.
    Session,
    /// A window.
    Window,
    /// A pane.
    Pane,
}

/// Declares [`Variable`] with its names and scopes in one table.
macro_rules! variables {
    ($($variant:ident => $name:literal, $scope:ident;)*) => {
        /// A variable a format can name.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Variable {
            $(#[doc = concat!("`", $name, "`.")] $variant,)*
        }

        impl Variable {
            /// Every variable.
            pub(crate) const ALL: [Variable; [$(Variable::$variant),*].len()] =
                [$(Variable::$variant),*];

            /// The name written between `#{` and `}`.
            pub(crate) fn name(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }

            /// The object a variable describes.
            pub(crate) fn scope(self) -> Scope {
                match self { $(Self::$variant => Scope::$scope,)* }
            }
        }
    };
}

variables! {
    SessionName => "session_name", Session;
    SessionId => "session_id", Session;
    SessionWindows => "session_windows", Session;
    SessionAttached => "session_attached", Session;
    SessionActivity => "session_activity", Session;
    SessionFormat => "session_format", Session;
    WindowFormat => "window_format", Session;
    PaneFormat => "pane_format", Session;
    WindowIndex => "window_index", Window;
    WindowId => "window_id", Window;
    WindowName => "window_name", Window;
    WindowActive => "window_active", Window;
    WindowFlags => "window_flags", Window;
    WindowPanes => "window_panes", Window;
    WindowWidth => "window_width", Window;
    WindowHeight => "window_height", Window;
    WindowZoomedFlag => "window_zoomed_flag", Window;
    WindowHighlightFlag => "window_highlight_flag", Window;
    WindowAgentState => "window_agent_state", Window;
    PaneId => "pane_id", Pane;
    PaneIndex => "pane_index", Pane;
    PaneActive => "pane_active", Pane;
    PaneWidth => "pane_width", Pane;
    PaneHeight => "pane_height", Pane;
    PaneCurrentCommand => "pane_current_command", Pane;
    PaneCurrentPath => "pane_current_path", Pane;
    PanePid => "pane_pid", Pane;
    PaneTitle => "pane_title", Pane;
    HistorySize => "history_size", Pane;
    PaneDead => "pane_dead", Pane;
    PaneDeadStatus => "pane_dead_status", Pane;
    PaneDeadSignal => "pane_dead_signal", Pane;
    PaneAgent => "pane_agent", Pane;
    PaneAgentState => "pane_agent_state", Pane;
    PaneAgentSince => "pane_agent_since", Pane;
    Host => "host", Session;
    HostShort => "host_short", Session;
}

impl Variable {
    /// Those that describe the agent in a pane or the agents in a window.
    pub(crate) const OF_AN_AGENT: [Variable; 4] = [
        Variable::WindowAgentState,
        Variable::PaneAgent,
        Variable::PaneAgentState,
        Variable::PaneAgentSince,
    ];

    /// The variable called `name`, if there is one.
    pub(crate) fn from_name(name: &str) -> Option<Variable> {
        Self::ALL
            .into_iter()
            .find(|variable| variable.name() == name)
    }

    /// The variable a one-letter alias such as `S` in `#S` stands for, if
    /// it stands for one.
    pub(crate) fn from_alias(alias: char) -> Option<Variable> {
        Some(match alias {
            'D' => Variable::PaneId,
            'F' => Variable::WindowFlags,
            'H' => Variable::Host,
            'h' => Variable::HostShort,
            'I' => Variable::WindowIndex,
            'P' => Variable::PaneIndex,
            'S' => Variable::SessionName,
            'T' => Variable::PaneTitle,
            'W' => Variable::WindowName,
            _ => return None,
        })
    }
}
