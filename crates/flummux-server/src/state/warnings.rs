//! Showing the person the configuration's warnings and how a reload went: a
//! message that lasts until a key, which its box takes, and the notices built
//! from it.

use std::path::Path;

use flummux_config::ConfigSource;
use flummux_protocol::ServerMessage;

use super::State;
use crate::command::{CommandError, Outcome, Requester};
use crate::floating::{MessageLayer, Notice};
use crate::model::ClientId;

/// `lead` (if any) followed by `warning: W` for each warning, joined by
/// `"; "`.
pub(super) fn notice(lead: Option<&str>, warnings: &[String]) -> String {
    let parts = lead
        .map(str::to_owned)
        .into_iter()
        .chain(warnings.iter().map(|warning| format!("warning: {warning}")));
    parts.collect::<Vec<_>>().join("; ")
}

/// Logs that `client` did not see `what`, if `shown`, the attempt to show it,
/// failed.
pub(super) fn log_unshown(client: ClientId, what: &str, shown: Result<Outcome, CommandError>) {
    if let Err(err) = shown {
        tracing::debug!(%client, "{what} not shown: {err}");
    }
}

/// Every file `source` may read, in the order they are tried, joined by
/// `", "`.
fn listed(source: &ConfigSource) -> String {
    let paths = source.paths().iter().map(|path| path.display().to_string());
    paths.collect::<Vec<_>>().join(", ")
}

/// How a reload of `source` that applied went: it read `file`, or found none
/// of the files it looked for.
pub(super) fn reload_text(source: &ConfigSource, file: Option<&Path>) -> String {
    match file {
        Some(file) => format!("Reloaded {}", file.display()),
        None => format!("{} not found: using the defaults", listed(source)),
    }
}

impl State {
    /// Shows `text` to `client` as [`State::display_message`] does, but it
    /// is a warning, which stays until the client types a key, whatever
    /// `display-time` is. That key closes a box and does nothing else; one
    /// that clears a line acts as it would without it.
    ///
    /// # Errors
    ///
    /// [`CommandError::ClientNotFound`] if `client` is not connected.
    pub(in crate::state) fn display_lasting(
        &mut self,
        client: ClientId,
        text: String,
    ) -> Result<Outcome, CommandError> {
        let lasting = Notice {
            lasts: None,
            ..self.text_notice(text)
        };
        self.show_in_layer(client, lasting, MessageLayer::Warning)
    }

    /// Logs `warnings`, what the configuration the server started with warns
    /// about, and holds them for the first client that attaches.
    pub(crate) fn hold_start_warnings(&mut self, warnings: Vec<String>) {
        for warning in &warnings {
            tracing::warn!("{warning}");
        }
        self.start_warnings = warnings;
    }

    /// Whether warnings wait for the first client that attaches.
    pub(crate) fn holds_start_warnings(&self) -> bool {
        !self.start_warnings.is_empty()
    }

    /// Shows `client` the held start warnings, if any, until it types a
    /// key, and holds none from then on.
    pub(super) fn show_start_warnings(&mut self, client: ClientId) {
        let warnings = std::mem::take(&mut self.start_warnings);
        if warnings.is_empty() {
            return;
        }
        let shown = self.display_lasting(client, notice(None, &warnings));
        log_unshown(client, "start warnings", shown);
    }

    /// Tells `requester` that the reload of `source` succeeded, which `file`
    /// of it was read, if any was found, and what the new configuration
    /// warns about. A client that pressed a key is shown all of it, until it
    /// types a key when there is a warning or no file was found. A
    /// command-line client is sent that no file was found, then each warning,
    /// before its result, and is not told which file was read.
    pub(super) fn report_reloaded(
        &mut self,
        requester: Option<Requester>,
        source: &ConfigSource,
        file: Option<&Path>,
    ) {
        let warnings = self.config.warnings();
        let done = reload_text(source, file);
        match requester {
            Some(Requester::Attached(client)) if file.is_none() || !warnings.is_empty() => {
                let text = notice(Some(&done), &warnings);
                let shown = self.display_lasting(client, text);
                log_unshown(client, "reload result", shown);
            }
            Some(Requester::Cli(client)) => {
                let not_found = file.is_none().then(|| done.clone());
                for message in not_found.into_iter().chain(warnings) {
                    self.send_to(client, ServerMessage::Warning { message });
                }
                self.report(requester, Ok(done));
            }
            _ => self.report(requester, Ok(done)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use flummux_config::Agents;
    use flummux_protocol::Size;

    use super::super::authorize::Confirmed;
    use super::super::harness::{Harness, INPUT_BACKLOG, agent, human, row_message};
    use super::*;
    use crate::command::{Command, CommandKind};
    use crate::outbox::OutboxReceiver;
    use crate::policy::Policy;
    use crate::settings::LoadedConfig;
    use crate::testing::{config_from, load_error, loaded_config};

    const GRANT: &str = "[agents]\nallow = [\"pane.read\", \"pane.focus\"]\n";
    const W: &str = "agents may run dangerous actions: pane.read, pane.focus (set warning = false in [agents] to hide this)";
    const CONFIG: &str = "/path/config.toml";
    const H: &str = "agents may run dangerous actions: pane.focus";
    const LONG: &str = "0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789";

    fn reloading(size: Size) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = Harness::viewing_sized(INPUT_BACKLOG, size);
        h.state.reload.source = Some(ConfigSource::Explicit(CONFIG.into()));
        (h, rx)
    }

    fn reload_from(h: &mut Harness, requester: Requester, config: &str) {
        let own = ConfigSource::Explicit(CONFIG.into());
        reload_finding(h, requester, own, Some(CONFIG), config);
    }

    /// Reloads `source`, of which `file` is found and holds `config`.
    fn reload_finding(
        h: &mut Harness,
        requester: Requester,
        source: ConfigSource,
        file: Option<&str>,
        config: &str,
    ) {
        h.state.reload.source = Some(source);
        let command = Command::SourceFile {
            path: None,
            requester: Some(requester),
        };
        h.run(human(1), command).unwrap();
        let seq = h.state.reloads_issued;
        let loaded = LoadedConfig {
            config: config_from(config),
            file: file.map(PathBuf::from),
        };
        h.state.config_loaded(seq, Ok(loaded));
    }

    /// Two default locations.
    fn two_locations() -> ConfigSource {
        ConfigSource::Search(vec!["/a.toml".into(), "/b.toml".into()])
    }

    /// What a reload that finds neither of [`two_locations`] says.
    const NOT_FOUND: &str = "/a.toml, /b.toml not found: using the defaults";

    /// Client 1 of 300 columns, whose key has just reloaded `config`.
    fn reloaded(config: &str) -> (Harness, OutboxReceiver) {
        let (mut h, rx) = reloading(Size::new(300, 24));
        reload_from(&mut h, Requester::Attached(ClientId(1)), config);
        (h, rx)
    }

    fn sent(rx: &mut OutboxReceiver) -> Vec<ServerMessage> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// All a command-line client is sent for a reload that succeeded with
    /// `warnings`.
    fn success_with(warnings: &[&str]) -> Vec<ServerMessage> {
        let warned = warnings.iter().map(|&text| ServerMessage::Warning {
            message: text.to_owned(),
        });
        let result = ServerMessage::CommandResult {
            error: None,
            output: String::new(),
        };
        warned.chain([result]).collect()
    }

    /// The topmost message on client `n` and its next overlay deadline.
    fn message(h: &Harness, n: u64) -> Option<(String, Option<Instant>)> {
        let due = h.state.clients.get(&ClientId(n))?.overlay_due();
        Some((h.shown(n)?, due))
    }

    /// Lets an hour pass, and what is due by then be done.
    fn pass_an_hour(h: &mut Harness) {
        h.clock.advance(Duration::from_secs(3600));
        h.state.on_deadline();
    }

    /// Asserts that `text` is up in a box at the top right of client 1's
    /// screen that takes its input, stays for an hour, and closes on a key
    /// that goes no further.
    fn assert_warned_in_a_box(h: &mut Harness, text: &str) {
        let shown = Some((text.to_owned(), None));
        assert_eq!(h.state.notices_on(ClientId(1)), [text]);
        assert_eq!(message(h, 1), shown);
        let entry = &h.state.clients[&ClientId(1)];
        assert!(entry.boxes.taker().is_some(), "it takes input");
        let places = h.state.notice_places(ClientId(1));
        assert_eq!((places[0].row, places[0].right()), (0, entry.size.cols));
        pass_an_hour(h);
        assert_eq!(message(h, 1), shown);
        h.input(1, b"x");
        assert_eq!(message(h, 1), None);
        h.input(1, b"y");
        assert_eq!(h.typed(0), [b"y".to_vec()], "the first key was swallowed");
    }

    /// Asserts that `text` is on client 1's bottom row alone, stays for an
    /// hour, and goes with a key, which reaches the pane.
    fn assert_warned_on_a_line(h: &mut Harness, text: &str) {
        assert_eq!(h.state.notices_on(ClientId(1)), [""; 0]);
        pass_an_hour(h);
        assert_eq!(row_message(h).as_deref(), Some(text));
        h.input(1, b"x");
        assert_eq!(message(h, 1), None);
        assert_eq!(h.typed(0), [b"x".to_vec()]);
    }

    #[test]
    fn notice_joins_the_lead_and_each_warning() {
        let warnings = ["a".to_owned(), "b".to_owned()];
        assert_eq!(
            notice(Some("Reloaded /c.toml"), &warnings),
            "Reloaded /c.toml; warning: a; warning: b"
        );
        assert_eq!(notice(None, &warnings[..1]), "warning: a");
    }

    #[test]
    fn a_lasting_message_waits_for_a_key() {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(200, 24));
        h.state
            .display_message(ClientId(1), "plain".into())
            .unwrap();
        assert!(
            message(&h, 1).unwrap().1.is_some(),
            "display-time applies to a plain message"
        );
        h.state
            .display_lasting(ClientId(1), "warning: x".into())
            .unwrap();
        assert_eq!(h.state.notices_on(ClientId(1)), ["plain", "warning: x"]);
        pass_an_hour(&mut h);
        assert_eq!(message(&h, 1), Some(("warning: x".to_owned(), None)));
        h.input(1, b"x");
        assert_eq!(message(&h, 1), None);
    }

    #[test]
    fn a_lasting_box_that_cannot_show_falls_back_to_a_lasting_line() {
        let (mut h, _rx) = Harness::viewing_sized(INPUT_BACKLOG, Size::new(20, 5));
        h.state.display_lasting(ClientId(1), LONG.into()).unwrap();
        assert_eq!(row_message(&h).as_deref(), Some(LONG));
        assert_eq!(message(&h, 1), Some((LONG.to_owned(), None)));
    }

    #[test]
    fn a_reload_from_a_key_shows_its_warnings_until_a_key() {
        let (mut h, _rx) = reloading(Size::new(300, 24));
        let _other = h.client(2, 300, 24);
        h.attach(2, None).unwrap();
        reload_from(&mut h, Requester::Attached(ClientId(1)), GRANT);
        let shown = format!("Reloaded {CONFIG}; warning: {W}");
        assert_eq!(message(&h, 1), Some((shown, None)));
        assert_eq!(message(&h, 2), None, "only the requester is told");
    }

    #[test]
    fn warning_false_leaves_the_plain_reload_message() {
        let config = format!("{GRANT}warning = false\n");
        let (h, _rx) = reloaded(&config);
        let (text, expiry) = message(&h, 1).unwrap();
        assert_eq!(text, format!("Reloaded {CONFIG}"));
        assert!(expiry.is_some(), "display-time applies");
    }

    #[test]
    fn a_prefix_clash_is_shown_too() {
        let config = "[options]\nprefix = \"c\"\n";
        let (h, _rx) = reloaded(config);
        let (text, _) = message(&h, 1).unwrap();
        let lead = format!("Reloaded {CONFIG}; warning: prefix \"c\" is also");
        assert!(text.starts_with(&lead), "{text}");
    }

    #[test]
    fn a_command_line_reload_is_sent_each_warning_before_its_result() {
        let (mut h, _rx) = reloading(Size::new(80, 24));
        let mut cli = h.client(2, 80, 24);
        reload_from(&mut h, Requester::Cli(ClientId(2)), GRANT);
        assert_eq!(sent(&mut cli), success_with(&[W]));
    }

    /// What client 1 is shown when its reload of [`two_locations`] finds
    /// `file`, which sets nothing.
    fn row_after_finding(file: Option<&str>) -> (String, Option<Instant>) {
        let (mut h, _rx) = reloading(Size::new(300, 24));
        let person = Requester::Attached(ClientId(1));
        reload_finding(&mut h, person, two_locations(), file, "");
        message(&h, 1).unwrap()
    }

    #[test]
    fn a_reload_names_the_file_it_read() {
        let (text, expiry) = row_after_finding(Some("/b.toml"));
        assert_eq!(text, "Reloaded /b.toml");
        assert!(expiry.is_some(), "display-time applies");
    }

    #[test]
    fn a_reload_from_a_key_that_finds_no_file_says_so_until_a_key() {
        assert_eq!(row_after_finding(None), (NOT_FOUND.to_owned(), None));
    }

    /// What a command-line client is sent when its reload of
    /// [`two_locations`] finds `file`, which sets nothing.
    fn sent_for_a_reload_finding(file: Option<&str>) -> Vec<ServerMessage> {
        let (mut h, _rx) = reloading(Size::new(80, 24));
        let mut cli = h.client(2, 80, 24);
        let requester = Requester::Cli(ClientId(2));
        reload_finding(&mut h, requester, two_locations(), file, "");
        sent(&mut cli)
    }

    #[test]
    fn a_command_line_reload_that_finds_no_file_is_warned() {
        assert_eq!(sent_for_a_reload_finding(None), success_with(&[NOT_FOUND]));
    }

    #[test]
    fn a_command_line_reload_that_reads_a_file_is_quiet() {
        assert_eq!(
            sent_for_a_reload_finding(Some("/b.toml")),
            success_with(&[])
        );
    }

    #[test]
    fn a_failed_command_line_reload_sends_no_warning() {
        let (mut h, _rx) = reloading(Size::new(80, 24));
        let mut cli = h.client(2, 80, 24);
        let command = Command::SourceFile {
            path: None,
            requester: Some(Requester::Cli(ClientId(2))),
        };
        h.run(human(1), command).unwrap();
        let shown = load_error(CONFIG).to_string();
        let seq = h.state.reloads_issued;
        h.state.config_loaded(seq, Err(load_error(CONFIG)));
        assert_eq!(
            sent(&mut cli),
            [ServerMessage::CommandResult {
                error: Some(shown),
                output: String::new()
            }]
        );
    }

    /// What client 1 is shown once it confirmed an agent's reload of
    /// `source`, which gave `loaded`.
    fn message_after_confirming(
        source: ConfigSource,
        loaded: LoadedConfig,
    ) -> Option<(String, Option<Instant>)> {
        let policy = Policy::from_config(&Agents {
            request: vec!["config.reload".to_owned()],
            ..Agents::default()
        })
        .unwrap();
        let (mut h, _rx) = Harness::viewing_under(policy, INPUT_BACKLOG, Size::new(300, 24));
        h.state.reload.source = Some(source);
        let command = Command::SourceFile {
            path: None,
            requester: None,
        };
        let grant = Confirmed::new(
            agent(1),
            vec![command],
            vec![CommandKind::SourceFile],
            ClientId(1),
        );
        h.state.dispatch_confirmed(grant).unwrap();
        h.state.config_loaded(1, Ok(loaded));
        message(&h, 1)
    }

    #[test]
    fn a_confirmed_agent_reload_reports_to_the_person_who_confirmed_it() {
        let own = ConfigSource::Explicit(CONFIG.into());
        let shown = format!("Reloaded {CONFIG}; warning: {W}");
        assert_eq!(
            message_after_confirming(own, loaded_config(config_from(GRANT))),
            Some((shown, None))
        );
    }

    #[test]
    fn the_person_who_confirmed_a_reload_is_told_no_file_was_found() {
        let defaults = LoadedConfig {
            config: config_from(""),
            file: None,
        };
        assert_eq!(
            message_after_confirming(two_locations(), defaults),
            Some((NOT_FOUND.to_owned(), None))
        );
    }

    /// A harness holding `H` as its start warnings, with client 1 connected
    /// and session `a` created, and nobody attached.
    fn holding() -> (Harness, OutboxReceiver) {
        let mut h = Harness::safe();
        let rx = h.client(1, 200, 24);
        h.create(Some("a"));
        h.state.hold_start_warnings(vec![H.to_owned()]);
        (h, rx)
    }

    #[test]
    fn the_first_client_to_attach_is_shown_the_start_warnings_once() {
        let (mut h, _rx) = holding();
        let _other = h.client(2, 200, 24);
        h.attach(1, Some("a")).unwrap();
        assert_eq!(message(&h, 1), Some((format!("warning: {H}"), None)));
        h.attach(2, Some("a")).unwrap();
        assert_eq!(message(&h, 2), None);
        h.detach(1);
        h.attach(1, Some("a")).unwrap();
        assert_eq!(message(&h, 1), None);
    }

    #[test]
    fn start_warnings_are_one_box_that_a_key_closes() {
        let (mut h, _rx) = holding();
        h.state
            .hold_start_warnings(vec!["a".to_owned(), "b".to_owned()]);
        h.attach(1, Some("a")).unwrap();
        assert_warned_in_a_box(&mut h, "warning: a; warning: b");
    }

    #[test]
    fn a_reloads_warnings_are_one_box_that_a_key_closes() {
        let (mut h, _rx) = reloaded(GRANT);
        assert_warned_in_a_box(&mut h, &format!("Reloaded {CONFIG}; warning: {W}"));
    }

    #[test]
    fn a_reload_without_warnings_takes_no_input() {
        let (mut h, _rx) = reloaded("");
        let shown = format!("Reloaded {CONFIG}");
        assert_eq!(h.state.notices_on(ClientId(1)), [shown.as_str()]);
        h.input(1, b"x");
        assert_eq!(h.typed(0), [b"x".to_vec()]);
        assert_eq!(h.shown(1), Some(shown), "it stays for display-time");
        pass_an_hour(&mut h);
        assert_eq!(h.shown(1), None);
    }

    #[test]
    fn a_warning_of_type_line_stays_on_the_row_until_a_key_which_the_pane_gets() {
        const LINE: &str = "[options.message]\ntype = \"line\"\n";
        let (mut h, _rx) = holding();
        h.state.apply_config(config_from(LINE));
        h.state.hold_start_warnings(vec![H.to_owned()]);
        h.attach(1, Some("a")).unwrap();
        assert_warned_on_a_line(&mut h, &format!("warning: {H}"));

        let config = format!("{LINE}{GRANT}");
        let (mut h, _rx) = reloaded(&config);
        assert_warned_on_a_line(&mut h, &format!("Reloaded {CONFIG}; warning: {W}"));
    }

    #[test]
    fn a_failed_attach_keeps_the_start_warnings() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 200, 24);
        h.state.hold_start_warnings(vec![H.to_owned()]);
        assert!(h.attach(1, None).is_err(), "no session yet");
        h.create(Some("a"));
        h.attach(1, Some("a")).unwrap();
        assert_eq!(message(&h, 1), Some((format!("warning: {H}"), None)));
    }

    #[test]
    fn a_reload_drops_the_start_warnings_and_a_failed_one_keeps_them() {
        let (mut failed, _rx) = holding();
        failed.state.config_loaded(0, Err(load_error("/x.toml")));
        failed.attach(1, Some("a")).unwrap();
        assert_eq!(message(&failed, 1), Some((format!("warning: {H}"), None)));

        let (mut loaded, _rx) = holding();
        loaded.state.apply_config(config_from(""));
        loaded.attach(1, Some("a")).unwrap();
        assert_eq!(message(&loaded, 1), None);
    }

    #[test]
    fn no_start_warnings_show_nothing() {
        let mut h = Harness::safe();
        let _rx = h.client(1, 200, 24);
        h.create(Some("a"));
        h.state.hold_start_warnings(Vec::new());
        h.attach(1, Some("a")).unwrap();
        assert_eq!(message(&h, 1), None);
    }
}
