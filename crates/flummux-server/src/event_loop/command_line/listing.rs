//! The text of a listing: one line per row, from a `-F` format or the
//! listing's default line, within a bound on its size.
//!
//! The default lines are tmux's, less its conditional parts (` (attached)`,
//! ` (active)`): the session line counts attached clients, the window line
//! carries `#{window_flags}`, and the pane line has no active marker, which a
//! `-F` with `#{pane_active}` can add.

use std::borrow::Cow;

use crate::command::{CommandError, InSession, PaneScope, WindowScope};
use crate::format::{Budget, Context, ExpandError, Fields, Format, Scope, UserValues};
use crate::model::SessionId;

/// The most steps the rows of one listing take to expand together: 32 rows
/// at the bound of one expansion, or 128 a row at the bound of rows.
const MAX_LISTING_STEPS: usize = 1 << 19;

/// The default line of `list-sessions`.
const SESSION_LINE: &str =
    "#{session_name}: #{session_windows} windows (#{session_attached} attached)";

/// The default line of `list-windows` in one session.
const WINDOW_LINE: &str = "#{window_index}: #{window_name}#{window_flags} (#{window_panes} panes) [#{window_width}x#{window_height}] #{window_id}";

/// The default line of `list-panes` in one window.
const PANE_LINE: &str =
    "#{pane_index}: [#{pane_width}x#{pane_height}] [history #{history_size}] #{pane_id}";

/// What a listing lists, which picks its default line, the variables a
/// format may name and how to narrow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Listed {
    /// Every session.
    Sessions,
    /// The windows of a scope.
    Windows(WindowScope),
    /// The panes of a scope.
    Panes(PaneScope),
}

impl Listed {
    /// The default line, as a format. A listing that crosses sessions or
    /// windows starts each line with where the row is.
    fn default_text(self) -> String {
        match self {
            Listed::Sessions => SESSION_LINE.to_owned(),
            Listed::Windows(WindowScope::Session(_)) => WINDOW_LINE.to_owned(),
            Listed::Windows(WindowScope::All) => format!("#{{session_name}}:{WINDOW_LINE}"),
            Listed::Panes(PaneScope::Window(_) | PaneScope::Pane(_)) => PANE_LINE.to_owned(),
            Listed::Panes(PaneScope::Session(_)) => format!("#{{window_index}}.{PANE_LINE}"),
            Listed::Panes(PaneScope::All) => {
                format!("#{{session_name}}:#{{window_index}}.{PANE_LINE}")
            }
        }
    }

    /// The rows the listing gives, which bound the variables a format names.
    pub(super) fn scope(self) -> Scope {
        match self {
            Listed::Sessions => Scope::Session,
            Listed::Windows(_) => Scope::Window,
            Listed::Panes(_) => Scope::Pane,
        }
    }

    /// The command that lists them.
    pub(super) fn command(self) -> &'static str {
        match self {
            Listed::Sessions => "list-sessions",
            Listed::Windows(_) => "list-windows",
            Listed::Panes(_) => "list-panes",
        }
    }

    /// How to make the listing shorter, for [`CommandError::ListingTooLarge`].
    fn narrow(self) -> &'static str {
        match self {
            Listed::Sessions => "use a shorter -F",
            Listed::Windows(_) | Listed::Panes(_) => "list less with -t, or use a shorter -F",
        }
    }

    /// The default line, parsed.
    #[expect(
        clippy::expect_used,
        reason = "the default lines parse, which every_default_format_parses_for_its_scope pins"
    )]
    fn default_format(self) -> Format {
        Format::parse(&self.default_text(), self.scope(), self.command())
            .expect("the default lines parse: pinned by every_default_format_parses_for_its_scope")
    }
}

/// The text of `rows`, listed as `listed`: each row's expansion of `format`,
/// or of the default line when there is none, with the user options `user` gives
/// for the row's session.
///
/// # Errors
///
/// The errors of [`listing`].
pub(super) fn print<'u, R: Fields + InSession>(
    rows: &[R],
    listed: Listed,
    format: Option<&Format>,
    user: &dyn Fn(SessionId) -> UserValues<'u>,
    limit: usize,
) -> Result<String, CommandError> {
    let format = format.map_or_else(|| Cow::Owned(listed.default_format()), Cow::Borrowed);
    listing(rows, &format, user, limit, listed.narrow())
}

/// Each row's expansion of `format` with the user options `user` gives for
/// the row's session, each followed by a newline.
///
/// # Errors
///
/// [`CommandError::ListingTooLarge`], naming `limit` and `narrow`, at the
/// first row that takes the text past `limit` bytes,
/// [`CommandError::ListingTooCostly`] at the first row that takes the rows
/// past [`MAX_LISTING_STEPS`] together, and [`CommandError::Format`] at the
/// first row whose expansion fails. Nothing is printed then: a listing cut
/// short would look whole to a script.
pub(super) fn listing<'u, R: Fields + InSession>(
    rows: &[R],
    format: &Format,
    user: &dyn Fn(SessionId) -> UserValues<'u>,
    limit: usize,
    narrow: &'static str,
) -> Result<String, CommandError> {
    let mut text = String::new();
    let mut budget = Budget::new(MAX_LISTING_STEPS);
    for row in rows {
        let user = user(row.session_id());
        format
            .expand_text(&Context { row, user }, &mut text, &mut budget)
            .map_err(|error| match error {
                ExpandError::BudgetSpent => CommandError::ListingTooCostly {
                    limit: MAX_LISTING_STEPS,
                    narrow,
                },
                error => CommandError::Format(error),
            })?;
        text.push('\n');
        if text.len() > limit {
            return Err(CommandError::ListingTooLarge { limit, narrow });
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use flummux_protocol::Size;

    use super::*;
    use crate::command::{
        MAX_OUTPUT_BYTES, Outcome, PaneFields, PaneRow, PaneScope, SessionRow, WindowRow,
        WindowScope,
    };
    use crate::format::{Format, Scope, UserOptions};
    use crate::model::{PaneId, SessionId, WindowId};

    fn session_row(name: &str) -> SessionRow {
        SessionRow {
            id: SessionId(0),
            name: name.into(),
            windows: 1,
            attached: 1,
            activity: 1_700_000_000,
        }
    }

    fn window_row() -> WindowRow {
        WindowRow {
            session: session_row("w"),
            id: WindowId(0),
            index: 0,
            name: "sh".into(),
            active: true,
            last: false,
            zoomed: false,
            highlighted: false,
            panes: 1,
            size: Size::new(80, 24),
        }
    }

    fn pane_row() -> PaneRow {
        PaneRow {
            window: window_row(),
            id: PaneId(0),
            index: 0,
            active: true,
            size: Size::new(80, 24),
            command: Some("sh".into()),
            path: None,
            pid: Some(7),
            history: 3,
            title: String::new(),
            owner: None,
            exit: None,
        }
    }

    fn windows(scope: WindowScope) -> Outcome {
        Outcome::WindowsListed {
            scope,
            rows: vec![window_row()],
        }
    }

    fn panes(scope: PaneScope) -> Outcome {
        Outcome::PanesListed {
            scope,
            rows: vec![pane_row()],
        }
    }

    /// What `outcome` prints with `format`, or its default line, no user
    /// options and a bound of `limit` bytes.
    fn output(
        outcome: &Outcome,
        format: Option<&Format>,
        limit: usize,
    ) -> Result<String, CommandError> {
        let config = UserOptions::default();
        super::super::output::output(outcome, format, &|_| UserValues::new(&config, None), limit)
    }

    /// What `outcome` prints with its default line and no bound to speak of.
    fn printed(outcome: &Outcome) -> String {
        output(outcome, None, MAX_OUTPUT_BYTES).unwrap()
    }

    #[test]
    fn default_lines_read_like_tmux() {
        let sessions = Outcome::SessionsListed {
            rows: vec![session_row("w")],
        };
        assert_eq!(printed(&sessions), "w: 1 windows (1 attached)\n");
        let one_session = WindowScope::Session(SessionId(0));
        assert_eq!(
            printed(&windows(one_session)),
            "0: sh* (1 panes) [80x24] @0\n"
        );
        assert_eq!(
            printed(&windows(WindowScope::All)),
            "w:0: sh* (1 panes) [80x24] @0\n"
        );
        let pane_line = "0: [80x24] [history 3] %0\n";
        let one_window = PaneScope::Window(WindowId(0));
        assert_eq!(printed(&panes(one_window)), pane_line);
        assert_eq!(printed(&panes(PaneScope::Pane(PaneId(0)))), pane_line);
        let in_session = PaneScope::Session(SessionId(0));
        assert_eq!(printed(&panes(in_session)), format!("0.{pane_line}"));
        assert_eq!(printed(&panes(PaneScope::All)), format!("w:0.{pane_line}"));
    }

    #[test]
    fn every_default_format_parses_for_its_scope() {
        for listed in every_listing() {
            let text = listed.default_text();
            let parsed = Format::parse(&text, listed.scope(), listed.command());
            assert!(parsed.is_ok(), "{text}: {parsed:?}");
        }
    }

    /// `PaneFields::written_by(None)` asks for no costly field on the
    /// promise that no default line shows one.
    #[test]
    fn no_default_line_shows_a_costly_field() {
        for listed in every_listing() {
            let format = listed.default_format();
            assert_eq!(
                PaneFields::written_by(Some(&format)),
                PaneFields::NONE,
                "{listed:?}"
            );
        }
    }

    fn every_listing() -> [Listed; 7] {
        [
            Listed::Sessions,
            Listed::Windows(WindowScope::Session(SessionId(0))),
            Listed::Windows(WindowScope::All),
            Listed::Panes(PaneScope::Window(WindowId(0))),
            Listed::Panes(PaneScope::Session(SessionId(0))),
            Listed::Panes(PaneScope::All),
            Listed::Panes(PaneScope::Pane(PaneId(0))),
        ]
    }

    #[test]
    fn a_given_format_replaces_the_default_line() {
        let format = Format::parse("#{pane_id} #{pane_pid}", Scope::Pane, "list-panes").unwrap();
        let text = output(&panes(PaneScope::All), Some(&format), MAX_OUTPUT_BYTES);
        assert_eq!(text.unwrap(), "%0 7\n");
    }

    #[test]
    fn each_row_reads_the_options_of_its_own_session() {
        let config = UserOptions::default();
        let own = [("x".to_owned(), "1".to_owned())].into();
        let user = |session| {
            let own = (session == SessionId(1)).then_some(&own);
            UserValues::new(&config, own)
        };
        let mut other = pane_row();
        other.window.session.id = SessionId(1);
        let format = Format::parse("[#{@x}]", Scope::Pane, "list-panes").unwrap();
        let listed = Listed::Panes(PaneScope::All);
        let text = print(
            &[pane_row(), other],
            listed,
            Some(&format),
            &user,
            MAX_OUTPUT_BYTES,
        );
        assert_eq!(text.unwrap(), "[]\n[1]\n");
    }

    #[test]
    fn a_listing_stops_at_its_limit() {
        let sessions = Outcome::SessionsListed {
            rows: vec![session_row("a"), session_row("bb"), session_row("ccc")],
        };
        let whole = printed(&sessions);
        let n = whole.len();
        assert_eq!(whole.lines().count(), 3);
        assert_eq!(output(&sessions, None, n).unwrap(), whole);
        let error = output(&sessions, None, n - 1).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "listing too large: more than {} bytes of text; use a shorter -F",
                n - 1
            )
        );
        for outcome in [panes(PaneScope::All), windows(WindowScope::All)] {
            let error = output(&outcome, None, 1).unwrap_err().to_string();
            assert!(
                error.ends_with("; list less with -t, or use a shorter -F"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_listing_whose_row_expands_too_large_prints_nothing() {
        let mut row = pane_row();
        row.title = "x".repeat(1024);
        let outcome = Outcome::PanesListed {
            scope: PaneScope::All,
            rows: vec![row],
        };
        let format = Format::parse(&"#T".repeat(512), Scope::Pane, "list-panes").unwrap();
        let error = output(&outcome, Some(&format), MAX_OUTPUT_BYTES).unwrap_err();
        assert_eq!(error.to_string(), "format expands to more than 65536 bytes");
    }

    #[test]
    fn a_listing_whose_rows_together_take_too_many_steps_prints_nothing() {
        let outcome = Outcome::PanesListed {
            scope: PaneScope::All,
            rows: vec![pane_row(); 4096],
        };
        let judged = |operands: usize| {
            let text = format!("#{{||:{}}}", ",".repeat(operands - 1));
            Format::parse(&text, Scope::Pane, "list-panes").unwrap()
        };
        let within = output(&outcome, Some(&judged(127)), MAX_OUTPUT_BYTES);
        assert_eq!(within.unwrap().len(), 2 * 4096);
        let error = output(&outcome, Some(&judged(128)), MAX_OUTPUT_BYTES).unwrap_err();
        assert_eq!(
            error.to_string(),
            "listing too costly: its rows take more than 524288 steps to expand; \
             list less with -t, or use a shorter -F"
        );
    }

    #[test]
    fn has_session_prints_nothing() {
        let found = Outcome::SessionFound {
            session: SessionId(0),
        };
        assert_eq!(output(&found, None, MAX_OUTPUT_BYTES).unwrap(), "");
    }
}
