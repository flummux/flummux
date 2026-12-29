//! Running the paste buffer commands, and sending text to a client's host
//! clipboard.

use flummux_config::SetClipboard;
use flummux_protocol::ServerMessage;

use super::State;
use super::events::offer;
use crate::buffers::{BufferError, PasteAs, paste_bytes};
use crate::command::{Actor, BufferRow, Command, CommandError, Outcome};
use crate::model::{ClientId, PaneId};
use crate::outbox::Delivery;

/// How many characters of a buffer's text a listing shows.
const SAMPLE_CHARS: usize = 50;

impl State {
    /// Runs a command on paste buffers, which [`Self::execute`] sends here.
    /// Any other command names no paste buffer and fails as
    /// [`BufferError::NoBuffer`].
    pub(super) fn execute_buffer(
        &mut self,
        actor: &Actor,
        cmd: Command,
    ) -> Result<Outcome, CommandError> {
        match cmd {
            Command::SetBuffer {
                name,
                text,
                append,
                clipboard,
                ..
            } => self.set_buffer(actor, name, text, append, clipboard),
            Command::RenameBuffer { name, new_name, .. } => {
                self.rename_buffer(actor, name.as_deref(), &new_name)
            }
            Command::DeleteBuffer { name, .. } => self.delete_buffer(name.as_deref()),
            Command::ListBuffers => Ok(self.list_buffers()),
            Command::PasteBuffer {
                pane,
                name,
                delete,
                bracket,
                separator,
                raw,
                ..
            } => {
                let how = PasteAs {
                    separator: &separator,
                    bracket,
                    raw,
                };
                self.paste_buffer(actor, pane, name.as_deref(), delete, how)
            }
            _ => Err(BufferError::NoBuffer.into()),
        }
    }

    /// Writes a paste buffer as `actor`, and with a `clipboard` client sends
    /// the buffer's whole text to that client's host clipboard. Empty `text`
    /// changes nothing and sends nothing.
    pub(super) fn set_buffer(
        &mut self,
        actor: &Actor,
        name: Option<String>,
        text: String,
        append: bool,
        clipboard: Option<ClientId>,
    ) -> Result<Outcome, CommandError> {
        let (writer, limit) = (actor.agent(), self.config.buffers.limit);
        let written = match name {
            _ if text.is_empty() => None,
            name if append => self.buffers.append(name.as_deref(), &text, writer, limit)?,
            Some(name) => {
                self.buffers.set(&name, text, writer)?;
                Some(name)
            }
            None => self.buffers.add(text, writer, limit)?,
        };
        let sent = match (&written, clipboard) {
            (Some(name), Some(client)) => self
                .buffers
                .find(name)
                .is_some_and(|buffer| self.send_clipboard(client, &buffer.text)),
            _ => false,
        };
        Ok(Outcome::BufferSet {
            name: written,
            clipboard: sent,
        })
    }

    /// Renames the paste buffer `name`, or the newest automatic one, to
    /// `new_name`, as `actor`.
    pub(super) fn rename_buffer(
        &mut self,
        actor: &Actor,
        name: Option<&str>,
        new_name: &str,
    ) -> Result<Outcome, CommandError> {
        self.buffers.rename(name, new_name, actor.agent())?;
        Ok(Outcome::BufferRenamed {
            name: new_name.to_owned(),
        })
    }

    /// Deletes the paste buffer `name`, or the newest automatic one.
    pub(super) fn delete_buffer(&mut self, name: Option<&str>) -> Result<Outcome, CommandError> {
        self.buffers.delete(name)?;
        Ok(Outcome::BufferDeleted)
    }

    /// Every paste buffer, newest first.
    pub(super) fn list_buffers(&self) -> Outcome {
        let rows = self
            .buffers
            .iter()
            .map(|buffer| BufferRow {
                name: buffer.name.clone(),
                bytes: buffer.text.len(),
                automatic: buffer.automatic,
                writer: buffer.writer,
                sample: buffer.text.chars().take(SAMPLE_CHARS).collect(),
            })
            .collect();
        Outcome::BuffersListed { rows }
    }

    /// The text the buffer `name`, or with no name the newest automatic one,
    /// holds: what a paste of it types, and what an append adds to. Empty
    /// when there is no such buffer.
    pub(super) fn held_text(&self, name: Option<&str>) -> &str {
        self.buffers
            .get(name)
            .ok()
            .flatten()
            .map_or("", |buffer| buffer.text.as_str())
    }

    /// Types the paste buffer `name`, or the newest automatic one, into
    /// `pane` as `actor` types, in the way `how` says, but with no
    /// bracketed paste markers unless the pane's program asked for them.
    /// With `delete`, deletes the buffer once it is queued. With no
    /// buffer named and none to paste, or when nothing is left of the
    /// text once its linefeeds are replaced, nothing is queued, no
    /// markers either, and the buffer is kept even with `delete`. A paste
    /// longer than a pane's input backlog, separators and visible control
    /// characters counted, is refused as busy before it is built, as
    /// typing it would be refused. A dead pane, or one whose respawn
    /// waits, refuses the paste as it refuses typing, before any buffer
    /// is looked up, and the buffer is kept even with `delete`; a paste
    /// is never a key press, so it closes no pane kept in a key mode.
    pub(super) fn paste_buffer(
        &mut self,
        actor: &Actor,
        pane: PaneId,
        name: Option<&str>,
        delete: bool,
        how: PasteAs<'_>,
    ) -> Result<Outcome, CommandError> {
        let modes = self
            .pane_modes(pane)
            .ok_or(CommandError::PaneNotFound(pane))?;
        self.check_takes_input(pane)?;
        let Some(buffer) = self.buffers.get(name)? else {
            return self.pasted_nothing(actor, pane);
        };
        let how = PasteAs {
            bracket: how.bracket && modes.bracketed_paste,
            ..how
        };
        let Some(bytes) = paste_bytes(&buffer.text, how, self.input_backlog()) else {
            return Err(CommandError::PaneBusy(pane));
        };
        if bytes.is_empty() {
            return self.pasted_nothing(actor, pane);
        }
        let pasted = buffer.name.clone();
        let output_at = self.type_input(actor, pane, bytes, true)?;
        if delete {
            self.buffers.delete(Some(&pasted))?;
        }
        Ok(Outcome::Pasted {
            typed: true,
            output_at,
        })
    }

    /// The outcome of a paste into `pane` by `actor` that typed nothing,
    /// with the pane's output cursor at the call (see
    /// [`State::hand_cursor`]).
    fn pasted_nothing(&mut self, actor: &Actor, pane: PaneId) -> Result<Outcome, CommandError> {
        Ok(Outcome::Pasted {
            typed: false,
            output_at: self.hand_cursor(actor, pane)?,
        })
    }

    /// Sends `text` to `client`'s host clipboard, unless `set-clipboard` is
    /// `off` or the client is not attached. Returns whether it was queued.
    pub(crate) fn send_clipboard(&self, client: ClientId, text: &str) -> bool {
        if self.config.buffers.clipboard == SetClipboard::Off {
            return false;
        }
        let Some(entry) = self
            .clients
            .get(&client)
            .filter(|entry| entry.attached.is_some())
        else {
            return false;
        };
        let msg = ServerMessage::SetClipboard {
            text: text.to_owned(),
        };
        offer(client, &entry.tx, msg) == Delivery::Sent
    }
}

#[cfg(test)]
mod confirm_tests;
#[cfg(test)]
mod policy_tests;

#[cfg(test)]
pub(super) mod tests {
    use flummux_config::{InputMode, SetClipboard};
    use flummux_protocol::{ServerMessage, Size};

    use super::super::harness::{
        Harness, INPUT_BACKLOG, P0, P1, PaneId, Policy, agent, dead_split, drain, failure, human,
        viewing_remaining,
    };
    use crate::buffers::BufferError;
    use crate::command::{Axis, BufferRow, Command, CommandError, CommandKind, Outcome};
    use crate::model::ClientId;
    use crate::testing::config_from;

    /// A person's session `$0` with its pane `%0`, and agent 1's own pane
    /// `%1` split off it, under `policy`.
    pub(super) fn agent_pane_under(policy: Policy) -> Harness {
        let mut h = Harness::with_session();
        assert_eq!(h.agent_split(1, 0), P1);
        h.state.config.policy = policy;
        h
    }

    /// The default policy with `buffer.read` in `[agents] request`.
    pub(super) fn requesting_buffer_read() -> Policy {
        config_from("[agents]\nrequest = [\"buffer.read\"]\n").policy
    }

    /// `set-buffer`, appending when `append`, and with `-w` from client
    /// `copy_to` when it is given.
    pub(in crate::state) fn writing(
        name: Option<&str>,
        text: &str,
        append: bool,
        copy_to: Option<u64>,
    ) -> Command {
        Command::SetBuffer {
            name: name.map(str::to_owned),
            text: text.to_owned(),
            append,
            clipboard: copy_to.map(ClientId),
            shown: None,
            pin: None,
        }
    }

    pub(in crate::state) fn set(name: Option<&str>, text: &str) -> Command {
        writing(name, text, false, None)
    }

    pub(super) fn copied(name: Option<&str>, text: &str, client: u64) -> Command {
        writing(name, text, false, Some(client))
    }

    pub(super) fn rename(name: Option<&str>, new_name: &str) -> Command {
        Command::RenameBuffer {
            name: name.map(str::to_owned),
            new_name: new_name.to_owned(),
            pin: None,
        }
    }

    pub(super) fn delete(name: Option<&str>) -> Command {
        Command::DeleteBuffer {
            name: name.map(str::to_owned),
            pin: None,
        }
    }

    /// `paste-buffer` into `%pane`, each linefeed typed as a carriage return.
    pub(super) fn pasting(pane: u32, name: Option<&str>, delete: bool, bracket: bool) -> Command {
        Command::PasteBuffer {
            pane: PaneId(pane),
            name: name.map(str::to_owned),
            delete,
            bracket,
            separator: "\r".to_owned(),
            raw: false,
            shown: None,
            pin: None,
        }
    }

    pub(in crate::state) fn paste(pane: u32, name: Option<&str>, delete: bool) -> Command {
        pasting(pane, name, delete, false)
    }

    pub(super) fn bracketed(pane: u32, name: Option<&str>) -> Command {
        pasting(pane, name, false, true)
    }

    pub(in crate::state) fn list(h: &mut Harness) -> Vec<BufferRow> {
        match h.run(human(1), Command::ListBuffers) {
            Ok(Outcome::BuffersListed { rows }) => rows,
            other => panic!("not a listing: {other:?}"),
        }
    }

    pub(in crate::state) fn names(h: &mut Harness) -> Vec<String> {
        list(h).into_iter().map(|row| row.name).collect()
    }

    pub(in crate::state) fn clipboards(messages: Vec<ServerMessage>) -> Vec<String> {
        messages
            .into_iter()
            .filter_map(|msg| match msg {
                ServerMessage::SetClipboard { text } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// Runs `cmd` as person 1 and checks that it wrote the buffer `name`
    /// (`None`: nothing), and sent its text to a clipboard when `clipboard`.
    fn assert_set(h: &mut Harness, cmd: Command, name: Option<&str>, clipboard: bool) {
        let expected = Outcome::BufferSet {
            name: name.map(str::to_owned),
            clipboard,
        };
        assert_eq!(h.run(human(1), cmd).ok(), Some(expected));
    }

    /// Runs `cmd` as person 1 and checks that it fails with `message`.
    fn assert_fails(h: &mut Harness, cmd: Command, message: &str) {
        let err = h.run(human(1), cmd).unwrap_err();
        assert_eq!(err.to_string(), message);
    }

    #[test]
    fn set_then_paste_types_the_text_with_cr_for_lf() {
        let mut h = Harness::with_session();
        assert_set(&mut h, set(None, "echo hi\n"), Some("buffer0"), false);
        assert_eq!(
            h.run(human(1), paste(0, None, false)).ok(),
            Some(Outcome::Pasted {
                typed: true,
                output_at: Some(0)
            })
        );
        assert_eq!(h.typed(0).concat(), b"echo hi\r");
    }

    #[test]
    fn a_command_on_no_paste_buffer_is_not_run_as_one() {
        let mut h = Harness::with_session();
        let result = h.state.execute_buffer(&human(1), Command::ListSessions);
        assert!(
            matches!(result, Err(CommandError::Buffer(BufferError::NoBuffer))),
            "{result:?}"
        );
    }

    #[test]
    fn a_separator_and_a_named_buffer_are_pasted() {
        let mut h = Harness::with_session();
        h.run(human(1), set(Some("n"), "a\nb")).unwrap();
        h.run(human(1), set(None, "newest")).unwrap();
        let cmd = Command::PasteBuffer {
            pane: P0,
            name: Some("n".into()),
            delete: false,
            bracket: false,
            separator: ", ".into(),
            raw: false,
            shown: None,
            pin: None,
        };
        h.run(human(1), cmd).unwrap();
        assert_eq!(h.typed(0).concat(), b"a, b");
    }

    #[test]
    fn paste_into_a_bracketed_pane_wraps_visible_text() {
        let mut h = Harness::with_session();
        h.state.pane_output(P0, b"\x1b[?2004h");
        h.run(human(1), set(None, "a\x1b[201~b")).unwrap();
        h.run(human(1), bracketed(0, None)).unwrap();
        assert_eq!(h.typed(0).concat(), b"\x1b[200~a^[[201~b\x1b[201~");
        h.run(human(1), paste(0, None, false)).unwrap();
        assert_eq!(h.typed(0).concat(), b"a^[[201~b");
    }

    #[test]
    fn a_bracketed_paste_into_a_pane_without_the_mode_is_plain() {
        let mut h = Harness::with_session();
        h.run(human(1), set(None, "a\x1b[201~b")).unwrap();
        h.run(human(1), bracketed(0, None)).unwrap();
        assert_eq!(h.typed(0).concat(), b"a^[[201~b");
    }

    #[test]
    fn paste_without_a_buffer_does_nothing() {
        let mut h = Harness::with_session();
        assert_eq!(
            h.run(human(1), paste(0, None, false)).ok(),
            Some(Outcome::Pasted {
                typed: false,
                output_at: Some(0)
            })
        );
        assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
        assert_fails(&mut h, paste(0, Some("x"), false), "unknown buffer: x");
    }

    #[test]
    fn paste_into_a_missing_pane_is_an_error() {
        let mut h = Harness::with_session();
        h.run(human(1), set(None, "x")).unwrap();
        assert_fails(&mut h, paste(9, None, true), "can't find pane: %9");
        assert_eq!(names(&mut h), ["buffer0"]);
    }

    /// `paste-buffer -d` of the newest automatic buffer into `%0`, each
    /// linefeed typed as nothing, bracketed when `bracket`.
    fn pasting_linefeeds_as_nothing(bracket: bool) -> Command {
        Command::PasteBuffer {
            pane: P0,
            name: None,
            delete: true,
            bracket,
            separator: String::new(),
            raw: false,
            shown: None,
            pin: None,
        }
    }

    #[test]
    fn a_paste_returns_the_cursor_typed_or_not() {
        let mut h = Harness::with_session();
        h.state.pane_output(P0, b"abc");
        assert_eq!(
            h.run(human(1), paste(0, None, false)).ok(),
            Some(Outcome::Pasted {
                typed: false,
                output_at: Some(3)
            })
        );
        assert!(!h.pane(0).output.is_kept());
        h.run(human(1), set(None, "x")).unwrap();
        assert_eq!(
            h.run(human(1), paste(0, None, false)).ok(),
            Some(Outcome::Pasted {
                typed: true,
                output_at: Some(3)
            })
        );
    }

    #[test]
    fn a_paste_that_types_nothing_keeps_the_buffer() {
        let mut h = Harness::with_session();
        h.run(human(1), set(None, "\n\n")).unwrap();
        for (bracketed_paste_mode, output_at) in [(false, 0), (true, 8)] {
            if bracketed_paste_mode {
                h.state.pane_output(P0, b"\x1b[?2004h");
            }
            assert_eq!(
                h.run(human(1), pasting_linefeeds_as_nothing(true)).ok(),
                Some(Outcome::Pasted {
                    typed: false,
                    output_at: Some(output_at)
                })
            );
            assert_eq!(h.typed(0), [] as [Vec<u8>; 0]);
            assert_eq!(names(&mut h), ["buffer0"]);
        }
    }

    #[test]
    fn paste_with_delete_removes_the_buffer() {
        let mut h = Harness::with_session();
        h.run(human(1), set(Some("keep"), "k")).unwrap();
        h.run(human(1), set(None, "x")).unwrap();
        h.run(human(1), paste(0, None, true)).unwrap();
        assert_eq!(h.typed(0).concat(), b"x");
        assert_eq!(names(&mut h), ["keep"]);
    }

    /// Runs `cmd`, a paste of `buffer0` into `%pane`, as person 1 and checks
    /// that it failed saying `message`: nothing typed, the buffer kept.
    fn assert_paste_refused(h: &mut Harness, cmd: Command, pane: u32, message: &str) {
        assert_eq!(failure(h.run(human(1), cmd)), message);
        assert_eq!(h.typed(pane), [] as [Vec<u8>; 0]);
        assert_eq!(names(h), ["buffer0"]);
    }

    #[test]
    fn a_dead_pane_refuses_the_paste_and_keeps_the_buffer() {
        for mode in ["on", "key"] {
            let (mut h, _rx) = dead_split(mode);
            h.run(human(1), set(None, "x")).unwrap();
            assert_paste_refused(&mut h, paste(1, None, true), 1, "pane %1 is dead");
            assert!(
                h.state.locate(P1).is_some(),
                "a paste is not a key press ({mode})"
            );
        }
    }

    #[test]
    fn a_dead_pane_refuses_a_paste_of_nothing() {
        let (mut h, _rx) = dead_split("on");
        assert_eq!(
            failure(h.run(human(1), paste(1, None, false))),
            "pane %1 is dead"
        );
    }

    #[test]
    fn a_pane_whose_respawn_waits_refuses_the_paste() {
        let (mut h, _rx) = viewing_remaining("off", "");
        let respawn = Command::RespawnPane {
            pane: P0,
            kill: true,
            command: None,
            cwd: None,
        };
        h.run(human(1), respawn).unwrap();
        h.run(human(1), set(None, "x")).unwrap();
        assert_paste_refused(
            &mut h,
            paste(0, None, true),
            0,
            "pane %0 has not started yet",
        );
    }

    #[test]
    fn a_busy_pane_refuses_the_paste_and_keeps_the_buffer() {
        let mut h = Harness::new(Policy::safe(), 4);
        h.create(None);
        h.run(human(1), set(None, "too long")).unwrap();
        assert_paste_refused(&mut h, paste(0, None, true), 0, "pane %0 is busy");
    }

    #[test]
    fn a_paste_whose_separators_outgrow_the_backlog_is_refused() {
        let mut h = Harness::with_session();
        h.run(human(1), set(None, &"\n".repeat(1000))).unwrap();
        let huge = Command::PasteBuffer {
            pane: P0,
            name: None,
            delete: true,
            bracket: false,
            separator: "x".repeat(INPUT_BACKLOG),
            raw: false,
            shown: None,
            pin: None,
        };
        assert_paste_refused(&mut h, huge, 0, "pane %0 is busy");
    }

    #[test]
    fn a_paste_returns_a_scrolled_pane_to_live_output() {
        let mut h = Harness::with_session();
        h.print_lines(0, 50);
        let scroll = Command::ScrollPane { pane: P0, lines: 5 };
        h.run(human(1), scroll).unwrap();
        assert!(h.pane(0).screen.scroll_position().0 > 0);
        h.run(human(1), set(None, "x")).unwrap();
        h.run(human(1), paste(0, None, false)).unwrap();
        assert_eq!(h.pane(0).screen.scroll_position().0, 0);
    }

    #[test]
    fn an_agents_paste_pulses_the_pane() {
        let policy = Policy::with_dangerous([CommandKind::BufferRead], InputMode::Any);
        let mut h = Harness::new(policy, INPUT_BACKLOG);
        h.create(None);
        h.split(0, Axis::LeftRight, false);
        h.run(human(1), set(None, "x")).unwrap();
        assert!(!h.state.is_animating());
        h.run(agent(1), paste(0, None, false)).unwrap();
        assert_eq!(h.typed(0).concat(), b"x");
        assert!(h.state.is_animating());
    }

    #[test]
    fn list_buffers_is_newest_first_with_a_raw_sample() {
        let mut h = Harness::safe();
        assert_eq!(list(&mut h), []);
        h.run(human(1), set(None, "a\n")).unwrap();
        h.run(human(1), set(Some("n"), &"é".repeat(60))).unwrap();
        let rows = list(&mut h);
        let shown: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.name.as_str(),
                    r.bytes,
                    r.automatic,
                    r.writer,
                    r.sample.as_str(),
                )
            })
            .collect();
        let sample = "é".repeat(50);
        assert_eq!(
            shown,
            [
                ("n", 120, false, None, sample.as_str()),
                ("buffer0", 2, true, None, "a\n")
            ]
        );
    }

    #[test]
    fn set_buffer_appends_and_reports_the_name() {
        let mut h = Harness::safe();
        h.run(human(1), set(None, "a")).unwrap();
        assert_set(
            &mut h,
            writing(None, "b", true, None),
            Some("buffer0"),
            false,
        );
        h.run(human(1), writing(Some("n"), "c", true, None))
            .unwrap();
        let rows = list(&mut h);
        let texts: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.sample.as_str()))
            .collect();
        assert_eq!(texts, [("n", "c"), ("buffer0", "ab")]);
    }

    #[test]
    fn empty_data_changes_nothing() {
        let mut h = Harness::safe();
        assert_set(&mut h, copied(Some("n"), "", 1), None, false);
        assert_set(&mut h, writing(None, "", true, None), None, false);
        assert_eq!(list(&mut h), []);
    }

    #[test]
    fn set_buffer_errors_change_nothing() {
        let mut h = Harness::safe();
        let bad = set(Some("a\u{202e}"), "x");
        assert_fails(&mut h, bad, r#"invalid buffer name: "a\u{202e}""#);
        let big = "x".repeat(crate::buffers::MAX_BUFFER_BYTES + 1);
        let too_large = "buffer too large: 1048577 bytes, at most 1048576";
        assert_fails(&mut h, set(None, &big), too_large);
        assert_eq!(list(&mut h), []);
    }

    #[test]
    fn set_buffer_with_a_client_sends_the_clipboard() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        drain(&mut rx);
        assert_set(&mut h, copied(None, "x", 1), Some("buffer0"), true);
        assert_eq!(clipboards(drain(&mut rx)), ["x"]);
    }

    #[test]
    fn an_appended_buffer_sends_its_whole_text() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        h.run(human(1), set(Some("n"), "a")).unwrap();
        drain(&mut rx);
        assert_set(
            &mut h,
            writing(Some("n"), "b", true, Some(1)),
            Some("n"),
            true,
        );
        assert_eq!(clipboards(drain(&mut rx)), ["ab"]);
    }

    #[test]
    fn a_client_that_is_not_attached_gets_no_clipboard() {
        let mut h = Harness::safe();
        let mut rx = h.client(1, 80, 24);
        assert_set(&mut h, copied(None, "x", 1), Some("buffer0"), false);
        assert_eq!(clipboards(drain(&mut rx)), [] as [&str; 0]);
    }

    #[test]
    fn set_clipboard_off_keeps_the_text_from_the_host() {
        let off = config_from("[options]\nset-clipboard = \"off\"\n");
        assert_eq!(off.buffers.clipboard, SetClipboard::Off);
        let (mut h, mut rx) = Harness::viewing_configured(off, INPUT_BACKLOG, Size::new(80, 24));
        drain(&mut rx);
        assert_set(&mut h, copied(None, "x", 1), Some("buffer0"), false);
        assert_eq!(clipboards(drain(&mut rx)), [] as [&str; 0]);
        assert_eq!(names(&mut h), ["buffer0"]);
    }

    #[test]
    fn copy_adds_an_automatic_buffer_and_sends_it() {
        let (mut h, mut rx) = Harness::viewing(INPUT_BACKLOG);
        drain(&mut rx);
        h.run(human(1), set(Some("buffer0"), "taken")).unwrap();
        let copy = Command::SetBuffer {
            name: None,
            text: "yank".into(),
            append: false,
            clipboard: Some(ClientId(1)),
            shown: None,
            pin: None,
        };
        assert_set(&mut h, copy, Some("buffer1"), true);
        assert_eq!(clipboards(drain(&mut rx)), ["yank"]);
        let rows = list(&mut h);
        assert!(rows[0].automatic && rows[0].sample == "yank");
    }

    #[test]
    fn buffers_survive_a_reload() {
        let mut h = Harness::safe();
        h.run(human(1), set(None, "x")).unwrap();
        h.state
            .apply_config(config_from("[options]\nbuffer-limit = 1\n"));
        assert_eq!(names(&mut h), ["buffer0"]);
        h.run(human(1), set(None, "y")).unwrap();
        assert_eq!(names(&mut h), ["buffer1"]);
    }

    #[test]
    fn rename_and_delete_change_the_store() {
        let mut h = Harness::safe();
        h.run(human(1), set(None, "x")).unwrap();
        let rename = Command::RenameBuffer {
            name: None,
            new_name: "kept".into(),
            pin: None,
        };
        let renamed = Outcome::BufferRenamed {
            name: "kept".into(),
        };
        assert_eq!(h.run(human(1), rename).ok(), Some(renamed));
        assert_eq!(names(&mut h), ["kept"]);
        let delete = Command::DeleteBuffer {
            name: Some("kept".into()),
            pin: None,
        };
        assert_eq!(h.run(human(1), delete).ok(), Some(Outcome::BufferDeleted));
        assert_eq!(list(&mut h), []);
    }

    #[test]
    fn rename_and_delete_report_missing_buffers() {
        let mut h = Harness::safe();
        assert_fails(
            &mut h,
            Command::DeleteBuffer {
                name: None,
                pin: None,
            },
            "no buffer",
        );
        let rename = Command::RenameBuffer {
            name: Some("x".into()),
            new_name: "y".into(),
            pin: None,
        };
        assert_fails(&mut h, rename, "unknown buffer: x");
    }
}
