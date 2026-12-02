use flummux_config::{Config, Options, PulseEffect};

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
    assert_eq!(ServerConfig::defaults(None).warnings(), &[] as &[String]);
}

#[test]
fn defaults_resolve() {
    let resolved = ServerConfig::resolve(&Config::default(), Some("/bin/sh")).unwrap();
    assert_eq!(resolved, ServerConfig::defaults(Some("/bin/sh")));
}
