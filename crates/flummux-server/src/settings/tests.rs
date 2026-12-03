use flummux_config::{Config, ConfigSource, Options, PulseEffect};

use std::time::Duration;

use super::*;

type Edit = fn(&mut Options);

fn resolve_with(edit: impl FnOnce(&mut Options)) -> Result<ServerConfig, SettingsError> {
    let mut config = Config::default();
    edit(&mut config.options);
    ServerConfig::resolve(&config, Some("/bin/sh"))
}

fn command(shell_env: Option<&str>, edit: impl FnOnce(&mut Options)) -> Vec<String> {
    let mut config = Config::default();
    edit(&mut config.options);
    let resolved = ServerConfig::resolve(&config, shell_env).unwrap();
    resolved.panes.command
}

#[test]
fn default_command_rules() {
    assert_eq!(command(Some("/bin/zsh"), |_| ()), ["/bin/zsh"]);
    assert_eq!(command(None, |_| ()), ["/bin/sh"]);
    assert_eq!(command(Some(""), |_| ()), ["/bin/sh"]);
    let both = |o: &mut Options| {
        o.default_shell = "/bin/bash".into();
        o.default_command = "htop -d 5".into();
    };
    assert_eq!(
        command(Some("/bin/zsh"), both),
        ["/bin/bash", "-c", "htop -d 5"]
    );
    let only_command = |o: &mut Options| o.default_command = "htop".into();
    assert_eq!(
        command(Some("/bin/zsh"), only_command),
        ["/bin/zsh", "-c", "htop"]
    );
}

#[test]
fn empty_default_terminal_is_an_error() {
    let err = resolve_with(|o| o.default_terminal.clear()).unwrap_err();
    assert_eq!(err.at, "[options] default-terminal");
    let ok = resolve_with(|o| o.default_terminal = "tmux-256color".into()).unwrap();
    assert_eq!(ok.panes.term, "tmux-256color");
}

#[test]
fn errors_carry_location() {
    let cases: [(&str, Edit); 3] = [
        ("[options] pane-border-style", |o| {
            o.pane_border_style = "fg=grene".into();
        }),
        ("[options] pane-active-border-style", |o| {
            o.pane_active_border_style = "bold,wobbly".into();
        }),
        ("[options] pane-highlight-colour", |o| {
            o.pane_highlight_colour = "#12".into();
        }),
    ];
    for (at, edit) in cases {
        let err = resolve_with(edit).unwrap_err();
        assert_eq!(err.at, at);
        assert_ne!(err.message, "");
    }
}

#[test]
fn key_table_errors_keep_their_origin() {
    let err = resolve_with(|o| o.prefix = "C-Up".into()).unwrap_err();
    assert_eq!(err.at, "[options] prefix");
}

#[test]
fn options_reach_the_parts() {
    let config = resolve_with(|o| {
        o.base_index = 3;
        o.renumber_windows = true;
        o.pane_highlight_pulse = vec![PulseEffect::Brightness];
    })
    .unwrap();
    assert_eq!(
        config.windows,
        WindowOptions {
            base_index: 3,
            renumber: true
        }
    );
    let pulse = config.look.pulse;
    assert!(!pulse.colour && pulse.brightness);
}

#[test]
fn warnings_are_exposed() {
    let mut config = Config::default();
    config.agents.allow = vec!["select-pane".to_owned()];
    let resolved = ServerConfig::resolve(&config, None).unwrap();
    assert_eq!(resolved.warnings().len(), 1);
    assert_eq!(ServerConfig::defaults(None).warnings(), [] as [String; 0]);
}

#[test]
fn defaults_resolve() {
    let resolved = ServerConfig::resolve(&Config::default(), Some("/bin/sh")).unwrap();
    assert_eq!(resolved, ServerConfig::defaults(Some("/bin/sh")));
}

fn load_text(text: &str) -> (String, Result<ServerConfig, LoadError>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).unwrap();
    let source = ConfigSource {
        path: path.clone(),
        required: true,
    };
    let loaded = load_server_config(&source, Some("/bin/sh"));
    (path.display().to_string(), loaded)
}

#[test]
fn load_server_config_reads_and_resolves() {
    let (_, loaded) = load_text("[options]\nbase-index = 1\n");
    assert_eq!(loaded.unwrap().windows.base_index, 1);
}

#[test]
fn load_server_config_errors_name_the_file_once() {
    let (path, syntax) = load_text("[options\n");
    let syntax = syntax.unwrap_err().to_string();
    assert!(syntax.starts_with(&format!("{path}: ")), "{syntax}");
    assert_eq!(syntax.matches(&path).count(), 1, "{syntax}");

    let (path, setting) = load_text("[options]\ndefault-terminal = \"\"\n");
    assert_eq!(
        setting.unwrap_err().to_string(),
        format!("{path}: [options] default-terminal: the terminal name cannot be empty")
    );

    let missing = ConfigSource {
        path: "/nonexistent/flummux.toml".into(),
        required: true,
    };
    let err = load_server_config(&missing, None).unwrap_err().to_string();
    assert!(
        err.starts_with("/nonexistent/flummux.toml: cannot read: "),
        "{err}"
    );
}

#[test]
fn base_index_above_i32_max_is_rejected() {
    let at_limit = resolve_with(|o| o.base_index = i32::MAX.unsigned_abs());
    assert!(at_limit.is_ok());
    let err = resolve_with(|o| o.base_index = i32::MAX.unsigned_abs() + 1).unwrap_err();
    assert_eq!(err.at, "[options] base-index");
}

#[test]
fn display_time_is_in_milliseconds() {
    let default = resolve_with(|_| {}).unwrap();
    assert_eq!(default.display_time, Some(Duration::from_millis(750)));
    let set = resolve_with(|o| o.display_time = 2000).unwrap();
    assert_eq!(set.display_time, Some(Duration::from_millis(2000)));
    let until_key = resolve_with(|o| o.display_time = 0).unwrap();
    assert_eq!(until_key.display_time, None);
}

#[test]
fn escape_time_above_ten_seconds_is_rejected() {
    assert!(resolve_with(|o| o.escape_time = 10_000).is_ok());
    let err = resolve_with(|o| o.escape_time = 10_001).unwrap_err();
    assert_eq!(err.at, "[options] escape-time");
}

#[test]
fn history_limit_reaches_new_panes_and_is_capped() {
    assert_eq!(resolve_with(|_| {}).unwrap().panes.history, 2000);
    let set = resolve_with(|o| o.history_limit = 1_000_000).unwrap();
    assert_eq!(set.panes.history, 1_000_000);
    let err = resolve_with(|o| o.history_limit = 1_000_001).unwrap_err();
    assert_eq!(err.at, "[options] history-limit");
}

#[test]
fn warnings_join_policy_and_prefix_clashes() {
    let mut config = Config::default();
    config.agents.allow = vec!["select-pane".to_owned()];
    config.options.prefix = "c".to_owned();
    let warnings = ServerConfig::resolve(&config, None).unwrap().warnings();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("prefix \"c\" is also"))
    );
}
