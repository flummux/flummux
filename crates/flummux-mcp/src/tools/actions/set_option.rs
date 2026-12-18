//! `set-option`: gives a session an option of its own, or removes it.

use crate::tools::{Hints, InvalidParams};
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which session, which option, and its value or its removal.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The session, by its id, like "$0". Defaults to the session that holds
    /// the pane this agent runs in.
    target: Option<String>,
    /// The option: a user option with its `@`, like "@ticket" (1 to 64
    /// letters, digits, `-` or `_` after the `@`), or "destroy-unattached".
    name: String,
    /// The value, at most 1024 bytes, kept as given and never read as a
    /// format. `on` or `off` for destroy-unattached. Not with `unset`.
    value: Option<String>,
    /// Whether to remove the session's value instead: the config's value, if
    /// any, shows again for a user option, and destroy-unattached turns off.
    /// Defaults to false.
    #[serde(default)]
    unset: bool,
}

target_params!(Params => Session);

target_tool!(
    SetOption,
    "set-option",
    Params,
    concat!(
        "Sets an option of a flummux session, or removes it. A user option, like `@ticket`, is \
            what formats (listings, the status bar) read as `#{@name}`. `destroy-unattached`, \
            `on` or `off`, ends the session once no client shows it: at once when none does, as \
            with a session this agent has just created. Kind session.option: allowed when this \
            agent created every pane in the session, denied otherwise by default. Turning \
            destroy-unattached on is also judged as session.kill, and judged again when the \
            session would end: it stays, with the option on, when whoever turned it on may no \
            longer kill it without asking, so list sessions to check that it ended. ",
        missing_target!("session"),
    ),
    hints: Hints::DESTROYS,
    |target, params| {
        let value = match (params.value, params.unset) {
            (Some(value), false) => Some(value),
            (None, true) => None,
            (None, false) => {
                return Err(InvalidParams(
                    "set-option needs value, or unset to remove the option".to_owned(),
                ));
            }
            (Some(_), true) => {
                return Err(InvalidParams(
                    "unset removes the option: leave out value".to_owned(),
                ));
            }
        };
        Ok(AgentRequest::SetOption {
            session: target,
            name: params.name,
            value,
        })
    }
);

#[cfg(test)]
mod tests {
    use crate::tools::InvalidParams;
    use crate::tools::actions::tests::{prepare, request};
    use flummux_protocol::AgentRequest;
    use serde_json::json;

    #[test]
    fn a_value_sets_and_unset_removes() {
        let set = AgentRequest::SetOption {
            session: Some(3),
            name: "@x".into(),
            value: Some(String::new()),
        };
        let args = json!({"target": "$3", "name": "@x", "value": ""});
        assert_eq!(request("set-option", &args), set);
        let unset = AgentRequest::SetOption {
            session: None,
            name: "@x".into(),
            value: None,
        };
        let args = json!({"name": "@x", "unset": true});
        assert_eq!(request("set-option", &args), unset);
    }

    #[test]
    fn exactly_one_of_value_and_unset_is_needed() {
        let neither = "set-option needs value, or unset to remove the option";
        let both = "unset removes the option: leave out value";
        let cases = [
            (json!({"name": "@x"}), neither),
            (json!({"name": "@x", "unset": false}), neither),
            (json!({"name": "@x", "value": "1", "unset": true}), both),
        ];
        for (args, message) in cases {
            let Err(InvalidParams(told)) = prepare("set-option", &args) else {
                panic!("{args} was accepted");
            };
            assert_eq!(told, message, "{args}");
        }
    }
}
