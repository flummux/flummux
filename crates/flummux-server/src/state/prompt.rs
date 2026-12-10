//! The prompt that asks a client for the new name of a window or a session:
//! a floating box that takes a line of text, opened by a key that names no
//! name and answered by Enter.

use super::State;
use super::sessions::MAX_NAME_BYTES;
use crate::command::{Actor, Command, CommandError};
use crate::floating::{Float, LineEntry, Opener, Renaming};
use crate::model::ClientId;

/// The text on the bottom edge of the prompt.
const FOOTER: &str = "Enter renames, Escape cancels";
/// The rename prompt, as a message about it names it.
pub(in crate::state) const RENAME_PROMPT: &str = "the rename prompt";

impl State {
    /// Opens on `client` the prompt for a new name for what `renaming`
    /// names, which starts as its whole current name, even one a program set
    /// longer than a name may be typed. Opening a prompt is not a
    /// command: only a person's key does it, and the rename it leads to runs
    /// as the person ([`State::rename_entered`]).
    ///
    /// # Errors
    ///
    /// The [`CommandError`] of a window or session that does not exist.
    pub(crate) fn open_rename_prompt(
        &mut self,
        client: ClientId,
        renaming: Renaming,
    ) -> Result<(), CommandError> {
        let (title, current) = match renaming {
            Renaming::Window(window) => {
                let (_, found) = self
                    .window_in_session(window)
                    .ok_or(CommandError::WindowNotFound(window))?;
                ("Rename window", found.name.clone())
            }
            Renaming::Session(session) => ("Rename session", self.session(session)?.name.clone()),
        };
        let entry = LineEntry::new(&current, MAX_NAME_BYTES.max(current.len()));
        let float = Float::taking_line(title, Some(FOOTER), entry, Opener::Rename(renaming));
        self.open_float(client, float);
        Ok(())
    }

    /// Renames what `renaming` names to `text`, as the person at `client`
    /// who typed it. Empty text renames nothing. A refusal is shown on the
    /// client's screen, as a failed key is.
    pub(in crate::state) fn rename_entered(
        &mut self,
        client: ClientId,
        renaming: Renaming,
        text: &str,
    ) {
        if text.is_empty() {
            return;
        }
        let name = text.to_owned();
        let command = match renaming {
            Renaming::Window(window) => Command::RenameWindow { window, name },
            Renaming::Session(session) => Command::RenameSession { session, name },
        };
        self.run_typed(client, command);
    }

    /// Runs `command`, which a prompt's answer stands for, as the person at
    /// `client` who typed it, and shows a refusal on the client's screen, as
    /// a failed key is.
    pub(in crate::state) fn run_typed(&mut self, client: ClientId, command: Command) {
        if let Err(err) = self.dispatch(&Actor::Human { client }, command) {
            self.show_failed_key(client, &err);
        }
    }
}

#[cfg(test)]
pub(in crate::state) mod tests {
    use std::time::Duration;

    use flummux_protocol::Size;

    use crate::floating::Renaming;
    use crate::floating::tests::{Y, float};
    use crate::model::{ClientId, WindowId};
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, P0, human, row_message};
    use crate::testing::config_from;

    /// Longer than any `escape-time` a test sets.
    const ESCAPE_HELD: Duration = Duration::from_secs(1);

    /// What no box on client 1's screen is.
    pub(in crate::state) const NO_TITLES: [&str; 0] = [];

    /// The titles of client 1's boxes, the one on screen first.
    pub(in crate::state) fn titles(h: &Harness) -> Vec<&str> {
        let floats = h.state.floats_on(ClientId(1));
        floats.iter().map(|f| f.content.title.as_str()).collect()
    }

    fn press(h: &mut Harness, bytes: &[u8]) {
        let actions = h.state.feed_keys(ClientId(1), bytes);
        let _ = h.state.act_on(ClientId(1), actions);
        h.state.start_queued_panes();
    }

    #[test]
    fn prefix_comma_asks_for_a_window_name_and_enter_renames() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        press(&mut h, b"\x02,");
        let shown = h.state.floats_on(ClientId(1));
        assert_eq!(shown[0].content.title, "Rename window");
        assert_eq!(shown[0].content.body, "sh");
        assert_eq!(
            shown[0].content.footer.as_deref(),
            Some("Enter renames, Escape cancels")
        );
        press(&mut h, b"\x15");
        press(&mut h, b"logs\r");
        assert_eq!(h.window_of(0).name, "logs");
        assert!(!h.window_of(0).automatic);
        assert_eq!(titles(&h), NO_TITLES);
        assert!(h.typed(0).is_empty(), "nothing reached the pane");
    }

    #[test]
    fn prefix_dollar_renames_the_session_and_shows_a_refusal() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        press(&mut h, b"\x02$");
        assert_eq!(h.state.floats_on(ClientId(1))[0].content.body, "a");
        press(&mut h, b"\x15work\r");
        assert_eq!(h.session(0).name, "work");
        press(&mut h, b"\x02$\x15a:b\r");
        assert_eq!(h.session(0).name, "work");
        assert_eq!(
            row_message(&h).as_deref(),
            Some(r#"invalid session name: "a:b""#)
        );
    }

    #[test]
    fn escape_or_an_empty_answer_renames_nothing() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        press(&mut h, b"\x02,x");
        assert_eq!(h.state.floats_on(ClientId(1))[0].content.body, "shx");
        press(&mut h, b"\x1b");
        h.clock.advance(ESCAPE_HELD);
        for (client, actions) in h.state.expire_keys() {
            let _ = h.state.act_on(client, actions);
        }
        assert_eq!(titles(&h), NO_TITLES, "Escape closed it");
        assert_eq!(h.window_of(0).name, "sh");
        press(&mut h, b"\x02,\x15\r");
        assert_eq!(titles(&h), NO_TITLES, "Enter closed it");
        assert_eq!(h.window_of(0).name, "sh");
        assert!(h.window_of(0).automatic, "nothing was renamed");
        assert_eq!(row_message(&h), None);
        press(&mut h, b"\x02,\x02d");
        assert_eq!(titles(&h), ["Rename window"], "still asking");
        assert!(
            h.state.clients[&ClientId(1)].attached.is_some(),
            "the prefix chord was swallowed"
        );
    }

    #[test]
    fn a_rename_whose_window_has_gone_shows_why() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, _) = h.new_window(0, false);
        h.state
            .open_rename_prompt(ClientId(1), Renaming::Window(window))
            .unwrap();
        h.run(human(1), Command::KillWindow { window }).unwrap();
        press(&mut h, b"x\r");
        assert_eq!(
            row_message(&h),
            Some(format!("can't find window: {window}"))
        );
    }

    #[test]
    fn a_bound_target_is_renamed_whatever_is_current() {
        let config = config_from("[bindings]\n\"W\" = \"rename-window -t :1\"");
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        let (_, pane) = h.new_window(0, false);
        press(&mut h, b"\x02W\x15one\r");
        assert_eq!(h.window_of(pane.0).name, "one");
        assert_eq!(h.window_of(0).name, "sh");
    }

    #[test]
    fn root_bindings_and_branches_ask_too() {
        let config = config_from(
            "[root-bindings]\n\"F5\" = \"rename-session\"\n[bindings]\n\"B\" = \
             \"if-pane-command '^nomatch$' 'rename-session' 'rename-window'\"",
        );
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        press(&mut h, b"\x1b[15~");
        assert_eq!(titles(&h), ["Rename session"]);
        press(&mut h, b"\x15\r");
        press(&mut h, b"\x02B");
        assert_eq!(titles(&h), ["Rename window"]);
    }

    fn windows(h: &Harness) -> usize {
        h.session(0).windows.len()
    }

    /// Opens the window's rename prompt on client 1 and presses `read` as one
    /// read. Asserts that the read closed the prompt, and that the keys after
    /// the one that closed it opened no window and typed nothing into `%0`.
    fn assert_closed_by_a_read_whose_rest_is_swallowed(h: &mut Harness, read: &[u8]) {
        press(h, b"\x02,");
        press(h, read);
        assert_eq!(titles(h), NO_TITLES, "{read:?} closed the prompt");
        assert_eq!(windows(h), 1, "{read:?} ran no binding");
        assert!(
            h.typed(0).is_empty(),
            "{read:?} typed nothing into the pane"
        );
    }

    #[test]
    fn keys_after_enter_in_the_same_read_are_swallowed_but_reports_pass() {
        let config = config_from("[options]\nfocus-events = true");
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        assert_closed_by_a_read_whose_rest_is_swallowed(&mut h, b"\x15x\r\x02cls\r\x1b[O");
        assert_eq!(h.window_of(0).name, "x");
        assert!(
            !h.state.clients[&ClientId(1)].host_focused,
            "a focus report still passes"
        );
        press(&mut h, b"\x02c");
        assert_eq!(windows(&h), 2, "a chord in the next read runs");
    }

    #[test]
    fn keys_after_enter_stay_swallowed_past_a_key_that_switches_the_table() {
        let config = config_from(
            "[bindings]\nr = \"switch-client -T t\"\n[key-tables.t]\nc = \"new-window\"",
        );
        let (mut h, _rx) = Harness::viewing_configured(config, INPUT_BACKLOG, Size::new(80, 24));
        press(&mut h, b"\x02,");
        h.state.client_input(ClientId(1), b"\x15x\r\x02rcls\r");
        h.state.start_queued_panes();
        assert_eq!(h.window_of(0).name, "x");
        assert_eq!(windows(&h), 1, "no binding ran");
        assert!(h.typed(0).is_empty(), "nothing reached the pane");
    }

    #[test]
    fn keys_after_a_cancel_in_the_same_read_are_swallowed() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        for read in [&b"\x03\x02c"[..], b"\x07\x02cls\r"] {
            assert_closed_by_a_read_whose_rest_is_swallowed(&mut h, read);
        }
        assert_eq!(h.window_of(0).name, "sh", "a cancel renames nothing");
    }

    #[test]
    fn a_prefix_after_enter_in_the_same_read_is_forgotten() {
        for read in [&b"x\r\x02"[..], b"\x03\x02"] {
            let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
            press(&mut h, b"\x02,\x15");
            press(&mut h, read);
            assert_eq!(titles(&h), NO_TITLES, "{read:?} closed the prompt");
            press(&mut h, b"d");
            assert!(
                h.state.clients[&ClientId(1)].attached.is_some(),
                "{read:?}: the next read's d is not a detach"
            );
        }
    }

    #[test]
    fn a_program_s_long_name_is_offered_whole_and_refused_whole() {
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.allow_rename = true);
        let long = "中".repeat(22);
        h.state
            .pane_output(P0, format!("\x1bk{long}\x1b\\").as_bytes());
        assert_eq!(h.window_of(0).name, long);
        press(&mut h, b"\x02,");
        assert_eq!(h.state.floats_on(ClientId(1))[0].content.body, long);
        press(&mut h, b"\r");
        assert_eq!(h.window_of(0).name, long, "not renamed to a cut name");
        assert!(
            row_message(&h).is_some_and(|m| m.starts_with("invalid window name")),
            "{:?}",
            row_message(&h)
        );
    }

    #[test]
    fn a_prompt_ends_with_its_client() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        press(&mut h, b"\x02,");
        h.detach(1);
        assert_eq!(titles(&h), NO_TITLES);
        assert_eq!(h.window_of(0).name, "sh");
    }

    const NO_ROOM: &str = "the screen is too small for the rename prompt";

    #[test]
    fn a_rename_prompt_the_screen_cannot_show_says_so() {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(80, 2));
        press(&mut h, b"\x02,");
        assert_eq!(titles(&h), NO_TITLES);
        assert_eq!(row_message(&h).as_deref(), Some(NO_ROOM));
    }

    #[test]
    fn a_rename_prompt_a_resize_ends_says_so() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        press(&mut h, b"\x02,");
        assert_eq!(titles(&h), ["Rename window"]);
        h.resize(1, Size::new(80, 2)).unwrap();
        assert_eq!(titles(&h), NO_TITLES);
        assert_eq!(row_message(&h).as_deref(), Some(NO_ROOM));
    }

    #[test]
    fn a_rename_prompt_behind_eight_asking_boxes_says_so() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        for n in 0..8 {
            h.state
                .open_float(ClientId(1), float(&n.to_string(), &[Y], None));
        }
        h.state
            .open_rename_prompt(ClientId(1), Renaming::Window(WindowId(0)))
            .unwrap();
        assert_eq!(
            row_message(&h).as_deref(),
            Some("too many boxes are waiting for the rename prompt")
        );
    }

    #[test]
    fn a_cancelled_rename_prompt_says_nothing() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        press(&mut h, b"\x02,\x07");
        assert_eq!(titles(&h), NO_TITLES);
        assert_eq!(row_message(&h), None);
    }
}
