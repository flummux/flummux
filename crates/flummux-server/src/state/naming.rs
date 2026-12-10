//! Naming windows after what runs in them.
//!
//! A window nobody has named takes the name of its active pane's foreground
//! process, so the name follows `vim` as it starts and stops. The process is
//! asked about only [`RENAME_DELAY`] after the active pane prints or the
//! active pane changes, and again at most that often while it keeps
//! printing: a shell echoes a command before it runs it, so a check at once
//! would still find the shell, and a check on every frame would cost a
//! system call per window per frame. While nothing prints there is no
//! deadline, so an idle server never wakes for this.
//!
//! The name is the process's own, which any program can choose, so it is
//! made safe with [`visible_label`] as the first program's name is.

use std::time::{Duration, Instant};

use super::State;
use crate::model::{PaneId, SessionId, WindowId, visible_label};

/// How long after the active pane prints, or changes, a window's name is
/// checked.
pub(crate) const RENAME_DELAY: Duration = Duration::from_millis(500);

impl State {
    /// Schedules a check, [`RENAME_DELAY`] from now, for every window whose
    /// name may be out of date (its active pane printed, or is not the pane
    /// it was last checked for) and that has no check scheduled for its
    /// active pane. A check scheduled for a pane that is no longer active is
    /// put off, so the new one gets the whole delay. Does nothing while
    /// `automatic-rename` is off.
    pub(in crate::state) fn schedule_names(&mut self) {
        if !self.config.naming.automatic_rename {
            return;
        }
        let due = self.clock.now() + RENAME_DELAY;
        for session in self.sessions.values_mut() {
            for window in session.windows.values_mut() {
                let stale = window.name_stale || window.named_for != Some(window.active);
                let scheduled = window
                    .name_due
                    .is_some_and(|(_, pane)| pane == window.active);
                if window.automatic && !scheduled && stale {
                    window.name_due = Some((due, window.active));
                    window.name_stale = false;
                }
            }
        }
    }

    /// Checks the name of every window whose check has come: while
    /// `automatic-rename` is on, a window nobody has named takes its active
    /// pane's foreground command, unless that cannot be read or is empty.
    /// While it is off, a check that comes is kept as owed, so a reload that
    /// turns it on schedules it again. A name that changes has the status
    /// lines expanded again.
    pub(crate) fn rename_due(&mut self) {
        let now = self.clock.now();
        let enabled = self.config.naming.automatic_rename;
        let mut checks: Vec<(SessionId, WindowId, PaneId)> = Vec::new();
        for (&session, entry) in &mut self.sessions {
            for (&id, window) in &mut entry.windows {
                if window.name_due.is_none_or(|(due, _)| due > now) {
                    continue;
                }
                window.name_due = None;
                if !enabled {
                    window.name_stale = true;
                    continue;
                }
                window.named_for = Some(window.active);
                if window.automatic {
                    checks.push((session, id, window.active));
                }
            }
        }
        let mut renamed = false;
        for (session, window, pane) in checks {
            let Some(command) = self.pane_command(pane).filter(|name| !name.is_empty()) else {
                continue;
            };
            let found = self.sessions.get_mut(&session);
            if let Some(window) = found.and_then(|entry| entry.windows.get_mut(&window)) {
                let name = visible_label(&command);
                if window.name != name {
                    window.name = name;
                    renamed = true;
                }
            }
        }
        if renamed {
            self.status.stale = true;
        }
    }

    /// Applies the name a program in one of `window`'s panes set with
    /// `ESC k`. Nothing happens while `allow-rename` is off. A name renames
    /// the window to [`visible_label`] of it, and nothing renames it
    /// automatically from then on; an empty one gives the name back to the
    /// active pane's command. A name that changes has the status lines
    /// expanded again.
    pub(in crate::state) fn program_named(&mut self, window: WindowId, name: &str) {
        if !self.config.naming.allow_rename {
            return;
        }
        let Ok((_, found)) = self.window_by_id_mut(window) else {
            return;
        };
        if name.is_empty() {
            found.automatic = true;
            found.named_for = None;
        } else {
            let name = visible_label(name);
            found.automatic = false;
            found.name_due = None;
            if found.name != name {
                found.name = name;
                self.status.stale = true;
            }
        }
    }

    /// The earliest moment a window's name is checked.
    pub(crate) fn name_deadline(&self) -> Option<Instant> {
        self.sessions
            .values()
            .flat_map(|session| session.windows.values())
            .filter_map(|window| window.name_due.map(|(due, _)| due))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::RENAME_DELAY;
    use crate::command::Axis;
    use crate::outbox::OutboxReceiver;
    use crate::settings::ServerConfig;
    use crate::state::harness::{Command, Harness, INPUT_BACKLOG, P0, WindowId, agent, human};

    fn names_after(h: &mut Harness, output: &[u8]) {
        h.state.pane_output(P0, output);
        h.state.render_dirty();
    }

    /// A harness whose client views a session whose panes report `program`
    /// as their foreground process.
    fn viewing_running(program: &str) -> (Harness, OutboxReceiver) {
        let (h, rx) = Harness::viewing(INPUT_BACKLOG);
        *h.foreground.lock().unwrap() = Some(program.into());
        (h, rx)
    }

    /// Like [`viewing_running`], once the active pane has printed, so a check
    /// of the window's name is scheduled.
    fn printed_while_running(program: &str) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = viewing_running(program);
        names_after(&mut h, b"x");
        (h, rx)
    }

    #[test]
    fn a_window_takes_its_active_pane_s_command_a_delay_after_output() {
        let (mut h, _rx) = viewing_running("vim");
        assert_eq!(h.state.next_deadline(), None, "no output, no check");
        names_after(&mut h, b"x");
        let due = h.state.now() + RENAME_DELAY;
        assert_eq!(h.state.next_deadline(), Some(due));
        h.clock
            .advance(RENAME_DELAY.saturating_sub(Duration::from_millis(1)));
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "sh");
        h.clock.advance(Duration::from_millis(1));
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "vim");
        h.state.render_dirty();
        assert_eq!(h.state.next_deadline(), None, "nothing printed since");
    }

    /// When the window's name is checked, counted from its first output,
    /// while its pane prints every fifth of [`RENAME_DELAY`] for three
    /// delays, each step handled as the event loop does: the output, the
    /// check if it is due, then a render.
    fn checks_while_printing(h: &mut Harness) -> Vec<Duration> {
        let start = h.state.now();
        names_after(h, b"x");
        let mut checks = Vec::new();
        for _ in 0..15 {
            h.clock.advance(RENAME_DELAY / 5);
            h.state.pane_output(P0, b"x");
            if h.state
                .next_deadline()
                .is_some_and(|due| due <= h.state.now())
            {
                h.state.rename_due();
                checks.push(h.state.now() - start);
            }
            h.state.render_dirty();
        }
        checks
    }

    #[test]
    fn a_window_that_keeps_printing_is_checked_once_every_delay() {
        let (mut h, _rx) = viewing_running("vim");
        assert_eq!(
            checks_while_printing(&mut h),
            [RENAME_DELAY, RENAME_DELAY * 2, RENAME_DELAY * 3],
            "more output neither puts a check off nor brings one sooner"
        );
    }

    #[test]
    fn a_change_of_active_pane_schedules_a_check() {
        let (mut h, _rx) = Harness::viewing_split(&[(0, Axis::LeftRight, true)]);
        *h.foreground.lock().unwrap() = Some("htop".into());
        h.state.render_dirty();
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "htop");
    }

    #[test]
    fn a_pane_made_active_while_a_check_is_due_gets_the_whole_delay() {
        let (mut h, _rx) = printed_while_running("vim");
        let almost = RENAME_DELAY.saturating_sub(Duration::from_millis(10));
        h.clock.advance(almost);
        h.split(0, Axis::LeftRight, true);
        h.state.render_dirty();
        let due = h.state.now() + RENAME_DELAY;
        assert_eq!(h.state.next_deadline(), Some(due));
        h.clock.advance(Duration::from_millis(10));
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "sh", "the old pane's check is off");
        h.clock.advance(almost);
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "vim");
    }

    #[test]
    fn a_check_that_comes_while_automatic_renaming_is_off_is_owed() {
        let (mut h, _rx) = printed_while_running("vim");
        let off =
            flummux_config::parse("[options]\nstatus = \"off\"\nautomatic-rename = false").unwrap();
        h.state
            .apply_config(ServerConfig::resolve(&off, Some("/bin/sh")).unwrap());
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.state.next_deadline(), None, "no wake-up while off");
        h.state
            .apply_config(ServerConfig::defaults(Some("/bin/sh")));
        h.state.render_dirty();
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "vim", "with no output since");
    }

    #[test]
    fn a_program_name_is_made_visible() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        *h.foreground.lock().unwrap() = Some("ev\x1b[2Jil\u{202e}".into());
        names_after(&mut h, b"x");
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "ev\u{FFFD}[2Jil\u{FFFD}");
        *h.foreground.lock().unwrap() = None;
        names_after(&mut h, b"x");
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(
            h.window_of(0).name,
            "ev\u{FFFD}[2Jil\u{FFFD}",
            "unreadable keeps the name"
        );
        *h.foreground.lock().unwrap() = Some(String::new());
        names_after(&mut h, b"x");
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(
            h.window_of(0).name,
            "ev\u{FFFD}[2Jil\u{FFFD}",
            "empty keeps the name"
        );
    }

    #[test]
    fn a_person_s_rename_stops_automatic_renaming() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let rename = Command::RenameWindow {
            window: WindowId(0),
            name: "mine".into(),
        };
        h.run(human(1), rename).unwrap();
        *h.foreground.lock().unwrap() = Some("vim".into());
        names_after(&mut h, b"x");
        assert_eq!(h.state.next_deadline(), None);
        assert_eq!(h.window_of(0).name, "mine");
    }

    #[test]
    fn a_rename_while_a_check_is_due_wins() {
        let (mut h, _rx) = printed_while_running("vim");
        assert!(h.state.next_deadline().is_some());
        let rename = Command::RenameWindow {
            window: WindowId(0),
            name: "mine".into(),
        };
        h.run(human(1), rename).unwrap();
        assert_eq!(h.state.next_deadline(), None);
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "mine");
    }

    #[test]
    fn an_agent_s_rename_stops_automatic_renaming_too() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let (window, pane) = h.agent_new_window(7);
        let rename = Command::RenameWindow {
            window,
            name: "agent".into(),
        };
        h.run(agent(7), rename).unwrap();
        *h.foreground.lock().unwrap() = Some("vim".into());
        h.state.pane_output(pane, b"x");
        h.state.render_dirty();
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.window_of(pane.0).name, "agent");
    }

    #[test]
    fn automatic_rename_off_renames_nothing_and_schedules_nothing() {
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.automatic_rename = false);
        *h.foreground.lock().unwrap() = Some("vim".into());
        names_after(&mut h, b"x");
        assert_eq!(h.state.next_deadline(), None);
        assert_eq!(h.window_of(0).name, "sh");
    }

    #[test]
    fn esc_k_renames_only_while_allow_rename_is_on() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.pane_output(P0, b"\x1bkignored\x1b\\");
        assert_eq!(h.window_of(0).name, "sh");
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.allow_rename = true);
        h.state.pane_output(P0, b"\x1b]2;a title\x07");
        assert_eq!(
            h.window_of(0).name,
            "sh",
            "OSC 2 names the pane, not the window"
        );
        h.state.pane_output(P0, b"\x1bkbuild\x1b[0m\x1b\\");
        assert_eq!(h.window_of(0).name, "build");
        assert!(!h.window_of(0).automatic);
        h.state.pane_output(P0, b"\x1bka\nb\x1b\\");
        assert_eq!(h.window_of(0).name, "ab");
        h.state.pane_output(P0, "\x1bka\u{202e}b\x1b\\".as_bytes());
        assert_eq!(h.window_of(0).name, "a\u{FFFD}b");
        h.state
            .pane_output(P0, "\x1bk\u{e9}\u{1f642}\x1b\\".as_bytes());
        assert_eq!(h.window_of(0).name, "\u{e9}\u{FFFD}");
    }

    #[test]
    fn an_esc_k_name_is_cut_to_a_label() {
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.allow_rename = true);
        h.state
            .pane_output(P0, format!("\x1bk{}\x1b\\", "x".repeat(500)).as_bytes());
        assert_eq!(h.window_of(0).name, "x".repeat(32));
    }

    #[test]
    fn a_name_set_while_allow_rename_is_off_is_gone() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        h.state.pane_output(P0, b"\x1bklate\x1b\\");
        h.state.apply_config(
            ServerConfig::resolve(
                &flummux_config::parse("[options]\nallow-rename = true").unwrap(),
                Some("/bin/sh"),
            )
            .unwrap(),
        );
        h.state.pane_output(P0, b"x");
        assert_eq!(h.window_of(0).name, "sh");
    }

    #[test]
    fn an_empty_esc_k_gives_the_name_back_to_the_command() {
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.allow_rename = true);
        h.state.pane_output(P0, b"\x1bkfixed\x1b\\");
        *h.foreground.lock().unwrap() = Some("make".into());
        names_after(&mut h, b"x");
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "fixed", "a program's name stays");
        names_after(&mut h, b"\x1bk\x1b\\");
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(h.window_of(0).name, "make");
    }

    #[test]
    fn any_pane_of_the_window_may_name_it_and_a_hidden_one_too() {
        let (mut h, _rx) = Harness::viewing_with_options(|o| o.allow_rename = true);
        let p1 = h.split(0, Axis::LeftRight, false);
        h.state.pane_output(p1, b"\x1bkside\x1b\\");
        assert_eq!(h.window_of(0).name, "side");
        let (_, pane) = h.new_window(0, false);
        h.state.pane_output(pane, b"\x1bkhidden\x1b\\");
        assert_eq!(h.window_of(pane.0).name, "hidden");
    }

    #[test]
    fn a_reload_turns_automatic_renaming_off_and_on() {
        let (mut h, _rx) = printed_while_running("vim");
        h.state.apply_config(
            ServerConfig::resolve(
                &flummux_config::parse("[options]\nstatus = \"off\"\nautomatic-rename = false")
                    .unwrap(),
                Some("/bin/sh"),
            )
            .unwrap(),
        );
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(
            h.window_of(0).name,
            "sh",
            "a check due when it went off renames nothing"
        );
        assert_eq!(h.state.next_deadline(), None);
        h.state
            .apply_config(ServerConfig::defaults(Some("/bin/sh")));
        names_after(&mut h, b"x");
        h.clock.advance(RENAME_DELAY);
        h.state.rename_due();
        assert_eq!(
            h.window_of(0).name,
            "vim",
            "a window never named by hand follows again"
        );
    }
}
