//! Tests of environment variables in the options and user options.

use super::*;

/// `toml` resolved in an environment that holds `variables`, or the text of
/// the error it gives.
fn resolve(toml: &str, variables: &[(&str, &str)]) -> Result<ServerConfig, String> {
    let config = flummux_config::parse(toml).unwrap();
    let environment = variables.iter().copied().collect();
    ServerConfig::resolve_in(&config, Some("/bin/sh"), &environment)
        .map_err(|error| error.to_string())
}

/// Each format option of `[options]`.
const OPTIONS: [&str; 6] = [
    "set-titles-string",
    "status-left",
    "status-right",
    "window-status-format",
    "window-status-current-format",
    "window-status-separator",
];

#[test]
fn every_format_option_reads_the_environment_and_warns_of_an_unset_variable() {
    for option in OPTIONS {
        let toml = format!("[options]\n{option} = \"$NAME $NAME\"\n");
        let warning = format!("[options] {option}: environment variable NAME is not set");
        assert_eq!(
            resolve(&toml, &[]).unwrap().warnings(),
            [warning],
            "{option}"
        );
        for value in ["val", ""] {
            let set = resolve(&toml, &[("NAME", value)]).unwrap();
            assert_eq!(set.warnings(), [""; 0], "{option}");
        }
        let bad = format!("[options]\n{option} = \"${{NAME:-x}}\"\n");
        assert_eq!(
            resolve(&bad, &[("NAME", "val")]).unwrap_err(),
            format!(
                "[options] {option}: invalid environment variable ${{NAME:-x}}: \
                 write ${{NAME}}, or $$ for a $"
            )
        );
    }
}

#[test]
fn a_user_option_is_text_and_a_format_with_its_variables_replaced() {
    let toml = "[user-options]\nx = \"$V$$V #S\"\njob = \"$V#(echo $V)\"\ncolour = \"#1e1e2e\"\n";
    let options = resolve(toml, &[("V", "#S")]).unwrap().user_options;
    assert_eq!(options.text("x"), Some("#S$V #S"));
    assert_eq!(options.text("job"), Some("#S#(echo $V)"));
    assert_eq!(options.text("colour"), Some("#1e1e2e"));
}

#[test]
fn a_user_option_warns_and_is_checked_at_its_name() {
    let unset = resolve("[user-options]\nhome = \"$NOPE\"\n", &[]).unwrap();
    assert_eq!(
        unset.warnings(),
        ["[user-options] home: environment variable NOPE is not set"]
    );
    assert_eq!(
        resolve("[user-options]\nhome = \"${}\"\n", &[]).unwrap_err(),
        "[user-options] home: invalid environment variable ${}: write ${NAME}, or $$ for a $"
    );
}

#[test]
fn hiding_the_warnings_about_agents_hides_no_unset_variable() {
    let toml =
        "[agents]\nwarning = false\nallow = [\"pane.focus\"]\n[user-options]\nhome = \"$NOPE\"\n";
    assert_eq!(
        resolve(toml, &[]).unwrap().warnings(),
        ["[user-options] home: environment variable NOPE is not set"]
    );
}

#[test]
fn no_value_keeps_a_config_from_loading() {
    let toml = "[options]\nstatus-left = \"#[fg=$V]x\"\nset-titles-string = \"$V\"\n\
                [user-options]\nx = \"$V\"\n";
    let long = "v".repeat(100_000);
    for value in ["", "nope", "#{nope}", "%Q", "#{pane_current_path}", &long] {
        assert!(resolve(toml, &[("V", value)]).is_ok(), "{value:.20}");
    }
    assert!(resolve(toml, &[]).is_ok());
}

#[test]
fn no_value_keeps_a_pattern_from_loading() {
    let long = "v".repeat(100_000);
    let toml = r"options.status-left = '#{s!^$V(/|$)!~\1!:pane_current_path}'";
    for value in ["", "(", "[", "a{9999}", &long] {
        let loaded = resolve(toml, &[("V", value)]).unwrap();
        assert_eq!(loaded.warnings(), [""; 0], "{value:.20}");
    }
    assert_eq!(
        resolve(toml, &[]).unwrap().warnings(),
        ["[options] status-left: environment variable V is not set"]
    );
    let no_group = r"options.status-left = '#{s/$V/\3/:session_name}'";
    for variables in [&[][..], &[("V", "v")], &[("V", &long)]] {
        assert_eq!(
            resolve(no_group, variables).unwrap_err(),
            r"[options] status-left: the replacement names \3, a group the pattern does not have"
        );
    }
}

#[test]
fn other_options_keep_their_dollar() {
    let config = resolve("[options]\ndefault-command = \"$V\"\n", &[("V", "val")]).unwrap();
    assert_eq!(config.panes.command, ["/bin/sh", "-c", "$V"]);
    assert_eq!(config.warnings(), [""; 0]);
}
