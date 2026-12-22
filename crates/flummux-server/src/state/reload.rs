//! Reloading the configuration: `source-file` queues a read, and the result
//! is applied whole once the event loop has it.

use std::path::{Path, PathBuf};

use flummux_config::ConfigSource;
use flummux_protocol::ServerMessage;

use super::warnings::reload_text;
use super::{Effect, State, status};
use crate::command::{CommandError, Outcome, Requester};
use crate::keys::InputAction;
use crate::model::{ClientId, SessionId};
use crate::settings::{LoadError, LoadedConfig, ServerConfig};

/// The reload in force: who asked for it and what it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingReload {
    /// Who hears the result, if anyone.
    requester: Option<Requester>,
    /// What is being read.
    source: ConfigSource,
}

/// Every file `source` may read, in the order they are tried, joined by
/// `", "`.
pub(super) fn listed(source: &ConfigSource) -> String {
    let paths = source.paths().iter().map(|path| path.display().to_string());
    paths.collect::<Vec<_>>().join(", ")
}

/// What `source-file` tells a requester whose reload was replaced before
/// it finished.
const SUPERSEDED: &str = "superseded by a later source-file";

/// What a request the server stopped before answering is told: a
/// `source-file` whose reload had not finished, or a pending reply.
pub(super) const SERVER_EXITED: &str = "server exited";

/// What the server knows about its own configuration file and environment.
#[derive(Debug, Clone, Default)]
pub(crate) struct ReloadEnv {
    /// Where the server's own config file is looked for: the file `-f`
    /// named, else the default locations. `source-file` without a path
    /// searches it again; `None` when there is nowhere to look.
    pub(crate) source: Option<ConfigSource>,
    /// The home directory, for `~/` in paths and for a pane whose own
    /// directory cannot be used to start in.
    pub(crate) home: Option<PathBuf>,
    /// `$SHELL`, for resolving `default-shell`.
    pub(crate) shell: Option<String>,
}

impl ReloadEnv {
    /// What a reload of `path` reads: the server's own source when `None`,
    /// else the file `path` names, a leading `~/` expanded, which must then
    /// be absolute.
    pub(super) fn resolve(&self, path: Option<&Path>) -> Result<ConfigSource, CommandError> {
        let Some(path) = path else {
            return self.source.clone().ok_or(CommandError::NoConfigFile);
        };
        let expanded = match (path.strip_prefix("~"), &self.home) {
            (Ok(rest), Some(home)) => home.join(rest),
            _ => path.to_path_buf(),
        };
        if !expanded.is_absolute() {
            return Err(CommandError::RelativeConfigPath(path.to_path_buf()));
        }
        Ok(ConfigSource::Explicit(expanded))
    }
}

impl State {
    /// Queues a read of the file `path` names. Nothing changes until the
    /// result arrives through [`State::config_loaded`]. A reload already
    /// queued is superseded: its requester, and any agent waiting for it, is
    /// told so.
    pub(super) fn source_file(
        &mut self,
        path: Option<&Path>,
        requester: Option<Requester>,
    ) -> Result<Outcome, CommandError> {
        let source = self.reload.resolve(path)?;
        self.reloads_issued += 1;
        let seq = self.reloads_issued;
        let pending = PendingReload {
            requester,
            source: source.clone(),
        };
        if let Some(older) = self.pending_reload.replace(pending) {
            let superseded = Err(SUPERSEDED.to_owned());
            self.answer_reloads(&superseded);
            self.report(older.requester, superseded);
        }
        self.effects.push(Effect::LoadConfig { seq, source });
        Ok(Outcome::ReloadQueued)
    }

    /// Gives up the pending reload, if there is one, telling its requester
    /// that the server exited. A result that arrives later finds nothing
    /// pending and is not reported.
    pub(super) fn abandon_reload(&mut self) {
        if let Some(pending) = self.pending_reload.take() {
            self.report(pending.requester, Err(SERVER_EXITED.to_owned()));
        }
    }

    /// Tells `requester`, if there is one, how its request went: `Ok` with
    /// what to show on success, `Err` with why it failed. A pane start's
    /// requester, and a failed or superseded reload's, are told this way,
    /// each exactly once; a successful reload is told through
    /// [`State::report_reloaded`].
    pub(super) fn report(&mut self, requester: Option<Requester>, result: Result<String, String>) {
        match requester {
            Some(Requester::Attached(client)) => {
                let (Ok(text) | Err(text)) = result;
                if let Err(err) = self.display_message(client, text) {
                    tracing::debug!(%client, "reload result not shown: {err}");
                }
            }
            Some(Requester::Cli(client)) => {
                let error = result.err();
                self.answer(
                    client,
                    ServerMessage::CommandResult {
                        error,
                        output: String::new(),
                    },
                );
            }
            None => {}
        }
    }

    /// `$SHELL`, which loading a configuration needs.
    pub(crate) fn shell_env(&self) -> Option<String> {
        self.reload.shell.clone()
    }

    /// Handles the result of load `seq`. Only the latest request counts, so
    /// a slow older read cannot replace a newer one's configuration. A
    /// failed load is logged and changes nothing; one that found no file is
    /// logged too, and applies the defaults. Its requester, and every
    /// agent waiting for it, hears how it went; a requester also hears what
    /// the new configuration warns about.
    pub(crate) fn config_loaded(&mut self, seq: u64, result: Result<LoadedConfig, LoadError>) {
        if seq != self.reloads_issued {
            tracing::debug!(
                seq,
                latest = self.reloads_issued,
                "stale configuration dropped"
            );
            return;
        }
        let pending = self.pending_reload.take();
        let applied = result.map(|LoadedConfig { config, file }| {
            self.apply_config(config);
            file
        });
        if let Err(error) = &applied {
            tracing::warn!("configuration not reloaded: {error}");
        }
        let Some(PendingReload { requester, source }) = pending else {
            return;
        };
        match applied {
            Ok(file) => {
                let text = reload_text(&source, file.as_deref());
                if file.is_none() {
                    tracing::warn!("{text}");
                }
                self.answer_reloads(&Ok(text));
                self.report_reloaded(requester, &source, file.as_deref());
            }
            Err(error) => {
                let result = Err(error.to_string());
                self.answer_reloads(&result);
                self.report(requester, result);
            }
        }
    }

    /// Runs on `config` from now on. Windows and panes that exist keep their
    /// indices and owners, and every session is fitted to its clients under
    /// the new `window-size`; clients start over with the new keys and
    /// redraw, a tree on screen laid out again in the rows the status bar now
    /// leaves. Bytes a client's decoder held and hands on are acted on as
    /// input, and a client whose handed-on input is a use becomes the one
    /// `window-size = "latest"` follows. The warnings the server started
    /// with are no longer held for a client: the new configuration's own
    /// went to whoever asked for the reload.
    pub(crate) fn apply_config(&mut self, config: ServerConfig) {
        for warning in config.warnings() {
            tracing::warn!("{warning}");
        }
        self.config = config;
        self.start_warnings.clear();
        self.status.stale = true;
        self.status.timer = status::Timer::Unarmed;
        self.status.keep_only(&self.config.status.commands);
        self.start_status_commands();
        self.rejudge_waits();
        let sessions: Vec<SessionId> = self.sessions.keys().copied().collect();
        for session in sessions {
            self.recompute_size(session);
        }
        let mouse_on = self.config.keys.mouse();
        let mut held = Vec::new();
        for (&id, client) in &mut self.clients {
            held.push((id, client.keys.reset()));
            client.needs_full = true;
            if !mouse_on {
                client.waiting_copy = None;
            }
        }
        let attached: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, client)| client.attached.is_some())
            .map(|(&id, _)| id)
            .collect();
        for id in attached {
            self.send_host_modes(id);
            self.resize_floats(id);
        }
        held.sort_unstable_by_key(|(id, _)| *id);
        if !mouse_on {
            for &(id, _) in &held {
                self.end_gesture(id);
            }
        }
        for (id, actions) in held {
            if actions.iter().any(InputAction::is_use) {
                self.mark_used(id);
            }
            self.clear_message_on_keys(id, &actions);
            if let Err(err) = self.act_on(id, actions) {
                tracing::warn!(client = %id, "typed input lost on reload: {err}");
            }
            self.fit_to_latest(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::outbox::OutboxReceiver;
    use flummux_config::{Agents, ConfigSource, InputMode};
    use flummux_protocol::{ServerMessage, Size};

    use super::super::authorize::Confirmed;
    use super::super::harness::{Harness, INPUT_BACKLOG, WindowId, agent, human};
    use super::*;
    use crate::command::{Axis, Command, CommandKind, PaneTarget};
    use crate::model::ClientId;
    use crate::policy::Policy;
    use crate::settings::ServerConfig;
    use crate::testing::{config_from, load_error, loaded_config};

    fn source(path: &str) -> ConfigSource {
        ConfigSource::Explicit(path.into())
    }

    /// The load of `path` that request `seq` queues.
    fn load(seq: u64, path: &str) -> (u64, ConfigSource) {
        (seq, source(path))
    }

    /// The loads queued since the last look, in order.
    fn loads(h: &mut Harness) -> Vec<(u64, ConfigSource)> {
        h.state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::LoadConfig { seq, source } => Some((seq, source)),
                Effect::StartPane(_)
                | Effect::CheckDirectory { .. }
                | Effect::Match(_)
                | Effect::Status(_) => None,
            })
            .collect()
    }

    fn source_file(path: Option<&str>) -> Command {
        Command::SourceFile {
            path: path.map(PathBuf::from),
            requester: None,
        }
    }

    fn source_file_from(client: u64) -> Command {
        Command::SourceFile {
            path: None,
            requester: Some(Requester::Attached(ClientId(client))),
        }
    }

    fn reloading(own: Option<&str>, home: Option<&str>) -> Harness {
        let mut h = Harness::safe();
        h.state.reload = ReloadEnv {
            source: own.map(source),
            home: home.map(PathBuf::from),
            shell: Some("/bin/sh".into()),
        };
        h
    }

    fn permissive() -> Policy {
        let allow = CommandKind::ALL
            .into_iter()
            .filter(|kind| !matches!(kind, CommandKind::SourceFile | CommandKind::SendInput))
            .map(|kind| kind.to_string())
            .collect();
        let agents = Agents {
            allow,
            input: InputMode::Any,
            ..Agents::default()
        };
        Policy::from_config(&agents).unwrap()
    }

    /// A policy with `config.reload` in `[agents] request`.
    fn requesting_reload() -> Policy {
        Policy::from_config(&Agents {
            request: vec!["config.reload".to_owned()],
            ..Agents::default()
        })
        .unwrap()
    }

    /// Whether `result` refuses `config.reload` outright, or asks the user
    /// about it when `asks`.
    fn refuses_reload(result: &Result<Outcome, CommandError>, asks: bool) -> bool {
        match result {
            Err(CommandError::Denied(denied)) => !asks && denied.kind == CommandKind::SourceFile,
            Err(CommandError::NeedsConfirmation(ask)) => {
                asks && ask.kinds == [CommandKind::SourceFile]
            }
            _ => false,
        }
    }

    #[test]
    fn agent_source_file_never_runs_unconfirmed() {
        for (policy, asks) in [
            (Policy::safe(), false),
            (permissive(), false),
            (requesting_reload(), true),
        ] {
            let mut h = Harness::new(policy, INPUT_BACKLOG);
            h.state.reload.source = Some(source("/etc/flummux.toml"));
            let refused = h.run(agent(1), source_file(None));
            assert!(refuses_reload(&refused, asks), "{refused:?}");
            let explicit = h.run(agent(1), source_file(Some("/x.toml")));
            assert!(refuses_reload(&explicit, asks), "{explicit:?}");
            assert_eq!(loads(&mut h), []);
            assert!(h.run(human(1), source_file(None)).is_ok());
        }
    }

    #[test]
    fn a_confirmed_reload_is_queued() {
        let mut h = Harness::new(requesting_reload(), INPUT_BACKLOG);
        h.state.reload.source = Some(source("/etc/flummux.toml"));
        let kinds = vec![CommandKind::SourceFile];
        let grant = Confirmed::new(agent(1), vec![source_file(None)], kinds, ClientId(1));
        let outcomes = h.state.dispatch_confirmed(grant).unwrap();
        assert_eq!(outcomes, [Outcome::ReloadQueued]);
        assert_eq!(loads(&mut h), [load(1, "/etc/flummux.toml")]);
    }

    #[test]
    fn source_file_queues_a_load() {
        let mut h = reloading(Some("/etc/flummux.toml"), None);
        let before = h.state.config.clone();
        let outcome = h.run(human(1), source_file(None)).unwrap();
        assert_eq!(outcome, Outcome::ReloadQueued);
        assert_eq!(loads(&mut h), [load(1, "/etc/flummux.toml")]);
        assert_eq!(loads(&mut h), []);
        assert_eq!(h.state.config, before);
    }

    #[test]
    fn a_reload_searches_every_location_again() {
        let mut h = Harness::safe();
        let search = ConfigSource::Search(vec!["/a.toml".into(), "/b.toml".into()]);
        h.state.reload.source = Some(search.clone());
        h.run(human(1), source_file(None)).unwrap();
        assert_eq!(loads(&mut h), [(1, search)]);
    }

    #[test]
    fn path_rules() {
        let mut h = reloading(Some("/own.toml"), Some("/h"));
        let queued = |h: &mut Harness, path: Option<&str>| {
            h.run(human(1), source_file(path)).unwrap();
            loads(h)
        };
        assert_eq!(queued(&mut h, Some("~/x.toml")), [load(1, "/h/x.toml")]);
        assert_eq!(
            queued(&mut h, Some("/abs/y.toml")),
            [load(2, "/abs/y.toml")]
        );
        assert_eq!(queued(&mut h, None), [load(3, "/own.toml")]);
        let relative = h.run(human(1), source_file(Some("x.toml"))).unwrap_err();
        assert_eq!(
            relative.to_string(),
            "source-file needs an absolute path: x.toml"
        );
        assert_eq!(loads(&mut h), []);

        let mut bare = reloading(None, None);
        let missing = bare.run(human(1), source_file(None)).unwrap_err();
        assert_eq!(missing.to_string(), "no config file to reload");
        let homeless = bare
            .run(human(1), source_file(Some("~/x.toml")))
            .unwrap_err();
        assert_eq!(
            homeless.to_string(),
            "source-file needs an absolute path: ~/x.toml"
        );
        assert_eq!(loads(&mut bare), []);
    }

    #[test]
    fn apply_replaces_policy() {
        let mut h = Harness::viewing_split(&[(0, Axis::LeftRight, false)]).0;
        let select = Command::SelectPane {
            window: WindowId(0),
            origin: None,
            target: PaneTarget::Next,
        };
        assert!(h.run(agent(7), select.clone()).is_err());
        h.state
            .apply_config(config_from("[agents]\nallow = [\"pane.focus\"]\n"));
        assert!(h.run(agent(7), select).is_ok());
    }

    #[test]
    fn agents_keep_their_panes_through_a_reload() {
        let (mut h, _rx) = Harness::viewing(INPUT_BACKLOG);
        let pane = h.agent_split(7, 0);
        h.state.apply_config(config_from(""));
        let kill = Command::KillPane { pane };
        assert_eq!(h.run(agent(7), kill).ok(), Some(Outcome::PaneKilled));
    }

    #[test]
    fn failed_reload_changes_nothing() {
        let mut h = Harness::safe();
        h.state
            .apply_config(config_from("[options]\nprefix = \"C-a\"\n"));
        let before = h.state.config.clone();
        h.state.config_loaded(0, Err(load_error("/c.toml")));
        assert_eq!(h.state.config, before);
    }

    #[test]
    fn a_reload_that_finds_no_file_restores_the_defaults() {
        let mut h = reloading(Some("/own.toml"), None);
        h.state
            .apply_config(config_from("[agents]\nallow = [\"pane.focus\"]\n"));
        h.run(human(1), source_file(None)).unwrap();
        let defaults = LoadedConfig {
            config: config_from(""),
            file: None,
        };
        h.state.config_loaded(1, Ok(defaults));
        assert_eq!(h.state.config, config_from(""));
    }

    #[test]
    fn existing_windows_keep_indices() {
        let mut h = Harness::with_session();
        h.new_window(0, true);
        h.state
            .apply_config(config_from("[options]\nbase-index = 1\n"));
        let indices =
            |h: &Harness| -> Vec<u32> { h.session(0).windows.values().map(|w| w.index).collect() };
        assert_eq!(indices(&h), [0, 1]);
        h.new_window(0, true);
        assert_eq!(indices(&h), [0, 1, 2]);
    }

    #[test]
    fn only_the_latest_reload_counts() {
        let mut h = reloading(Some("/own.toml"), None);
        h.run(human(1), source_file(None)).unwrap();
        h.run(human(1), source_file(None)).unwrap();
        let seqs: Vec<u64> = loads(&mut h).into_iter().map(|(seq, _)| seq).collect();
        assert_eq!(seqs, [1, 2]);
        let older = config_from("[options]\nbase-index = 5\n");
        let newer = config_from("[options]\nbase-index = 7\n");
        h.state.config_loaded(2, Ok(loaded_config(newer.clone())));
        h.state.config_loaded(1, Ok(loaded_config(older.clone())));
        assert_eq!(h.state.config, newer);

        h.run(human(1), source_file(None)).unwrap();
        h.state.config_loaded(3, Err(load_error("/own.toml")));
        h.state.config_loaded(2, Ok(loaded_config(older.clone())));
        assert_eq!(h.state.config, newer, "an older success must not win");
    }

    /// Client 1, attached, whose server reads `/path/config.toml`.
    fn viewing_reloader() -> (Harness, OutboxReceiver) {
        let (mut h, outbox) = Harness::viewing(INPUT_BACKLOG);
        h.state.reload.source = Some(source("/path/config.toml"));
        (h, outbox)
    }

    fn message(h: &Harness) -> Option<String> {
        let entry = &h.state.clients[&ClientId(1)];
        entry.message.as_ref().map(crate::model::Message::text)
    }

    #[test]
    fn reload_from_key_shows_result() {
        let (mut h, _outbox) = viewing_reloader();
        h.run(human(1), source_file_from(1)).unwrap();
        assert_eq!(loads(&mut h).len(), 1, "one load was queued");
        let pending = h
            .state
            .pending_reload
            .as_ref()
            .expect("a reload is pending");
        assert_eq!(pending.requester, Some(Requester::Attached(ClientId(1))));
        assert_eq!(
            message(&h).as_deref(),
            None,
            "nothing to say until the file is read"
        );
        h.state.config_loaded(1, Ok(loaded_config(config_from(""))));
        assert_eq!(message(&h).as_deref(), Some("Reloaded /path/config.toml"));
    }

    #[test]
    fn reload_clears_a_message_when_it_forwards_a_half_typed_key() {
        let text = "[options]\ndisplay-time = 0\n[root-bindings]\n\"M-h\" = \"select-pane -L\"";
        let resolved =
            ServerConfig::resolve(&flummux_config::parse(text).unwrap(), Some("/bin/sh")).unwrap();
        let (mut h, _rx) = Harness::viewing_configured(resolved, INPUT_BACKLOG, Size::new(80, 24));
        let show = Command::DisplayMessage {
            client: ClientId(1),
            text: "hi".into(),
        };
        h.run(human(1), show).unwrap();
        assert_eq!(h.state.feed_keys(ClientId(1), b"\x1b[1;"), []);
        assert_eq!(message(&h).as_deref(), Some("hi"));
        h.state.apply_config(config_from(text));
        assert_eq!(message(&h).as_deref(), None);
    }

    #[test]
    fn failed_reload_shows_error_and_keeps_config() {
        let (mut h, _outbox) = viewing_reloader();
        let before = h.state.config.clone();
        h.run(human(1), source_file_from(1)).unwrap();
        let error = load_error("/path/config.toml");
        let shown = error.to_string();
        h.state.config_loaded(1, Err(error));
        assert_eq!(message(&h).as_deref(), Some(shown.as_str()));
        assert_eq!(h.state.config, before);
    }

    #[test]
    fn superseded_reload_reports_superseded() {
        let (mut h, _outbox) = viewing_reloader();
        h.run(human(1), source_file_from(1)).unwrap();
        h.run(human(1), source_file_from(1)).unwrap();
        assert_eq!(
            message(&h).as_deref(),
            Some("superseded by a later source-file")
        );
        h.state.config_loaded(1, Ok(loaded_config(config_from(""))));
        assert_eq!(
            message(&h).as_deref(),
            Some("superseded by a later source-file"),
            "the older result is dropped"
        );
        h.state.config_loaded(2, Ok(loaded_config(config_from(""))));
        assert_eq!(message(&h).as_deref(), Some("Reloaded /path/config.toml"));
    }

    #[test]
    fn reload_without_a_client_shows_nothing() {
        let (mut h, _outbox) = viewing_reloader();
        h.run(human(1), source_file(None)).unwrap();
        h.state.config_loaded(1, Ok(loaded_config(config_from(""))));
        assert_eq!(message(&h).as_deref(), None);
    }

    fn source_file_from_cli(client: u64) -> Command {
        Command::SourceFile {
            path: None,
            requester: Some(Requester::Cli(ClientId(client))),
        }
    }

    /// A command-line client 2, next to the viewing client 1.
    fn with_cli() -> (Harness, OutboxReceiver) {
        let (mut h, _outbox) = viewing_reloader();
        let cli = h.client(2, 80, 24);
        (h, cli)
    }

    fn results(rx: &mut OutboxReceiver) -> Vec<Option<String>> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|msg| match msg {
                ServerMessage::CommandResult { error, .. } => Some(error),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn command_line_requester_gets_the_result_not_a_screen_message() {
        let (mut h, mut cli) = with_cli();
        h.run(human(2), source_file_from_cli(2)).unwrap();
        assert_eq!(results(&mut cli), Vec::<Option<String>>::new());
        h.state.config_loaded(1, Ok(loaded_config(config_from(""))));
        assert_eq!(results(&mut cli), [None]);
        assert_eq!(message(&h).as_deref(), None);
    }

    #[test]
    fn command_line_requester_gets_the_load_error() {
        let (mut h, mut cli) = with_cli();
        h.run(human(2), source_file_from_cli(2)).unwrap();
        let error = load_error("/path/config.toml");
        let shown = error.to_string();
        h.state.config_loaded(1, Err(error));
        assert_eq!(results(&mut cli), [Some(shown)]);
    }

    #[test]
    fn superseded_command_line_requester_is_answered_once() {
        let (mut h, mut cli) = with_cli();
        h.run(human(2), source_file_from_cli(2)).unwrap();
        h.run(human(2), source_file_from_cli(2)).unwrap();
        assert_eq!(
            results(&mut cli),
            [Some("superseded by a later source-file".to_owned())]
        );
        h.state.config_loaded(1, Ok(loaded_config(config_from(""))));
        assert_eq!(results(&mut cli), Vec::<Option<String>>::new());
        h.state.config_loaded(2, Ok(loaded_config(config_from(""))));
        assert_eq!(results(&mut cli), [None]);
    }
}
