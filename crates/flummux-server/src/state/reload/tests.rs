use std::path::PathBuf;

use flummux_config::{Agents, ConfigSource, InputMode};
use flummux_protocol::ServerMessage;
use tokio::sync::mpsc;

use super::super::harness::{Harness, WindowId, agent, human};
use super::*;
use crate::command::{Axis, Command, CommandKind, PaneTarget};
use crate::model::ClientId;
use crate::policy::Policy;
use crate::settings::ServerConfig;
use crate::testing::{config_from, load_error};

fn source(path: &str) -> ConfigSource {
    ConfigSource {
        path: path.into(),
        required: true,
    }
}

fn load(seq: u64, path: &str) -> Effect {
    Effect::LoadConfig {
        seq,
        source: source(path),
    }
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

#[test]
fn agent_source_file_is_denied_in_every_configuration() {
    let requested = Policy::from_config(&Agents {
        request: vec!["source-file".to_owned()],
        ..Agents::default()
    })
    .unwrap();
    for policy in [Policy::safe(), permissive(), requested] {
        let mut h = Harness::new(policy, 16);
        h.state.reload.source = Some(source("/etc/flummux.toml"));
        let denied = h.run(agent(1), source_file(None));
        assert!(
            matches!(denied, Err(CommandError::Denied(d)) if d.kind == CommandKind::SourceFile),
            "{denied:?}"
        );
        let explicit = h.run(agent(1), source_file(Some("/x.toml")));
        assert!(matches!(explicit, Err(CommandError::Denied(_))));
        assert_eq!(h.state.take_effects(), []);
        assert!(h.run(human(1), source_file(None)).is_ok());
    }
}

#[test]
fn source_file_queues_a_load() {
    let mut h = reloading(Some("/etc/flummux.toml"), None);
    let before = h.state.config.clone();
    let outcome = h.run(human(1), source_file(None)).unwrap();
    assert_eq!(outcome, Outcome::ReloadQueued);
    assert_eq!(h.state.take_effects(), [load(1, "/etc/flummux.toml")]);
    assert_eq!(h.state.take_effects(), []);
    assert_eq!(h.state.config, before);
}

#[test]
fn path_rules() {
    let mut h = reloading(Some("/own.toml"), Some("/h"));
    let queued = |h: &mut Harness, path: Option<&str>| {
        h.run(human(1), source_file(path)).unwrap();
        h.state.take_effects()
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
    assert_eq!(h.state.take_effects(), []);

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
    assert_eq!(bare.state.take_effects(), []);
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
        .apply_config(config_from("[agents]\nallow = [\"select-pane\"]\n"));
    assert!(h.run(agent(7), select).is_ok());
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
    let seqs: Vec<u64> = h
        .state
        .take_effects()
        .into_iter()
        .map(|Effect::LoadConfig { seq, .. }| seq)
        .collect();
    assert_eq!(seqs, [1, 2]);
    let older = config_from("[options]\nbase-index = 5\n");
    let newer = config_from("[options]\nbase-index = 7\n");
    h.state.config_loaded(2, Ok(newer.clone()));
    h.state.config_loaded(1, Ok(older.clone()));
    assert_eq!(h.state.config, newer);

    h.run(human(1), source_file(None)).unwrap();
    h.state.config_loaded(3, Err(load_error("/own.toml")));
    h.state.config_loaded(2, Ok(older.clone()));
    assert_eq!(h.state.config, newer, "an older success must not win");
}

/// Client 1, attached, whose server reads `/path/config.toml`.
fn viewing_reloader() -> (Harness, mpsc::Receiver<ServerMessage>) {
    let (mut h, outbox) = Harness::viewing(16);
    h.state.reload.source = Some(source("/path/config.toml"));
    (h, outbox)
}

fn message(h: &Harness) -> Option<&str> {
    let entry = &h.state.clients[&ClientId(1)];
    entry.message.as_ref().map(|m| m.text.as_str())
}

#[test]
fn reload_from_key_shows_result() {
    let (mut h, _outbox) = viewing_reloader();
    h.run(human(1), source_file_from(1)).unwrap();
    assert_eq!(h.state.take_effects().len(), 1, "one load was queued");
    let pending = h
        .state
        .pending_reload
        .as_ref()
        .expect("a reload is pending");
    assert_eq!(pending.requester, Some(Requester::Attached(ClientId(1))));
    assert_eq!(message(&h), None, "nothing to say until the file is read");
    h.state.config_loaded(1, Ok(config_from("")));
    assert_eq!(message(&h), Some("Reloaded /path/config.toml"));
}

#[test]
fn reload_clears_a_message_when_it_forwards_a_half_typed_key() {
    let text = "[options]\ndisplay-time = 0\n[root-bindings]\n\"M-h\" = \"select-pane -L\"";
    let resolved =
        ServerConfig::resolve(&flummux_config::parse(text).unwrap(), Some("/bin/sh")).unwrap();
    let mut h = Harness::configured(resolved, 16);
    let _rx = h.client(1, 80, 24);
    h.create(Some("a"));
    h.attach(1, Some("a")).unwrap();
    let show = Command::DisplayMessage {
        client: ClientId(1),
        text: "hi".into(),
    };
    h.run(human(1), show).unwrap();
    assert_eq!(h.state.feed_keys(ClientId(1), b"\x1b[1;"), []);
    assert_eq!(message(&h), Some("hi"));
    h.state.apply_config(config_from(text));
    assert_eq!(message(&h), None);
}

#[test]
fn failed_reload_shows_error_and_keeps_config() {
    let (mut h, _outbox) = viewing_reloader();
    let before = h.state.config.clone();
    h.run(human(1), source_file_from(1)).unwrap();
    let error = load_error("/path/config.toml");
    let shown = error.to_string();
    h.state.config_loaded(1, Err(error));
    assert_eq!(message(&h), Some(shown.as_str()));
    assert_eq!(h.state.config, before);
}

#[test]
fn superseded_reload_reports_superseded() {
    let (mut h, _outbox) = viewing_reloader();
    h.run(human(1), source_file_from(1)).unwrap();
    h.run(human(1), source_file_from(1)).unwrap();
    assert_eq!(message(&h), Some("superseded by a later source-file"));
    h.state.config_loaded(1, Ok(config_from("")));
    assert_eq!(
        message(&h),
        Some("superseded by a later source-file"),
        "the older result is dropped"
    );
    h.state.config_loaded(2, Ok(config_from("")));
    assert_eq!(message(&h), Some("Reloaded /path/config.toml"));
}

#[test]
fn reload_without_a_client_shows_nothing() {
    let (mut h, _outbox) = viewing_reloader();
    h.run(human(1), source_file(None)).unwrap();
    h.state.config_loaded(1, Ok(config_from("")));
    assert_eq!(message(&h), None);
}

fn source_file_from_cli(client: u64) -> Command {
    Command::SourceFile {
        path: None,
        requester: Some(Requester::Cli(ClientId(client))),
    }
}

/// A command-line client 2, next to the viewing client 1.
fn with_cli() -> (Harness, mpsc::Receiver<ServerMessage>) {
    let (mut h, _outbox) = viewing_reloader();
    let cli = h.client(2, 80, 24);
    (h, cli)
}

fn results(rx: &mut mpsc::Receiver<ServerMessage>) -> Vec<Option<String>> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|msg| match msg {
            ServerMessage::CommandResult { error } => Some(error),
            _ => None,
        })
        .collect()
}

#[test]
fn command_line_requester_gets_the_result_not_a_screen_message() {
    let (mut h, mut cli) = with_cli();
    h.run(human(2), source_file_from_cli(2)).unwrap();
    assert_eq!(results(&mut cli), Vec::<Option<String>>::new());
    h.state.config_loaded(1, Ok(config_from("")));
    assert_eq!(results(&mut cli), [None]);
    assert_eq!(message(&h), None);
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
    h.state.config_loaded(1, Ok(config_from("")));
    assert_eq!(results(&mut cli), Vec::<Option<String>>::new());
    h.state.config_loaded(2, Ok(config_from("")));
    assert_eq!(results(&mut cli), [None]);
}
