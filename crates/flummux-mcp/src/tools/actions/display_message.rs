//! `display-message`: shows a message on the clients of a session.

use flummux_protocol::{AgentRequest, MAX_MESSAGE_MS, MessageKind, MessagePosition};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Which session, what to show, and how.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The session, by its id, like "$0". Defaults to the session that holds
    /// the pane this agent runs in.
    target: Option<String>,
    /// The message, at most 1024 bytes.
    text: String,
    /// What the message is shown as. Defaults to the person's
    /// `[options.message]` `type`, which is "box" unless they changed it.
    #[serde(rename = "type")]
    kind: Option<Kind>,
    /// Where its box goes; a line ignores it. Defaults to the person's
    /// `[options.message]` `position`, which is "top-right" unless they
    /// changed it.
    position: Option<Position>,
    /// How long it stays, in milliseconds, from 0 to 60000; a longer time is
    /// refused, and 0 keeps it until the person types a key. A key takes a
    /// line down sooner, but not a box. Defaults to the person's
    /// `[options.message]` `display-time`, which is 750 unless they changed
    /// it.
    #[schemars(range(min = 0, max = MAX_MESSAGE_MS))]
    display_time: Option<u32>,
}

/// What a message is shown as.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "kebab-case")]
enum Kind {
    /// A box over the panes, or a line where the box does not fit.
    Box,
    /// One row of the terminal, cut at its width.
    Line,
}

/// Where a message's box goes.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "kebab-case")]
enum Position {
    /// The top-left corner.
    TopLeft,
    /// The top edge, centred across it.
    Top,
    /// The top-right corner.
    TopRight,
    /// The middle of the terminal.
    Center,
    /// The bottom-left corner.
    BottomLeft,
    /// The bottom edge, centred across it.
    Bottom,
    /// The bottom-right corner.
    BottomRight,
}

steps_from!(Kind => MessageKind, Box, Line);
steps_from!(
    Position => MessagePosition,
    TopLeft,
    Top,
    TopRight,
    Center,
    BottomLeft,
    Bottom,
    BottomRight,
);

target_params!(Params => Session);

target_tool!(
    DisplayMessage,
    "display-message",
    Params,
    "Shows a message to every client attached to a flummux session, in a box over the panes or \
        on a line, as the person's configuration says unless `type`, `position` or \
        `display_time` says otherwise for this message. The box's title, or the start of the \
        line, says that this agent sent it. It is an error if none is attached. Kind \
        client.message: denied by default, since text on a person's screen could pass for flummux's own; the person's \
        [agents] policy must allow it.",
    |target, params| {
        Ok(AgentRequest::DisplayMessage {
            session: target,
            text: params.text,
            kind: params.kind.map(Into::into),
            position: params.position.map(Into::into),
            display_time_ms: params.display_time,
        })
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::InvalidParams;
    use crate::tools::actions::tests::{prepare, request};
    use crate::tools::route;
    use serde_json::{Value, json};

    const TYPES: [&str; 2] = ["box", "line"];
    const POSITIONS: [&str; 7] = [
        "top-left",
        "top",
        "top-right",
        "center",
        "bottom-left",
        "bottom",
        "bottom-right",
    ];

    fn message(
        kind: Option<MessageKind>,
        position: Option<MessagePosition>,
        display_time_ms: Option<u32>,
    ) -> AgentRequest {
        AgentRequest::DisplayMessage {
            session: None,
            text: "hi".to_owned(),
            kind,
            position,
            display_time_ms,
        }
    }

    #[test]
    fn each_option_maps_and_one_left_out_is_left_to_the_config() {
        let corner = Some(MessagePosition::BottomLeft);
        let table = [
            (json!({}), message(None, None, None)),
            (
                json!({"type": "line"}),
                message(Some(MessageKind::Line), None, None),
            ),
            (
                json!({"position": "bottom-left"}),
                message(None, corner, None),
            ),
            (json!({"display_time": 0}), message(None, None, Some(0))),
            (
                json!({"type": "box", "position": "bottom-left", "display_time": 5000}),
                message(Some(MessageKind::Box), corner, Some(5000)),
            ),
        ];
        for (mut args, expected) in table {
            args["text"] = json!("hi");
            assert_eq!(request("display-message", &args), expected, "{args}");
        }
    }

    #[test]
    fn an_unknown_value_is_refused_with_the_valid_ones() {
        for (field, names) in [("type", &TYPES[..]), ("position", &POSITIONS)] {
            let args = json!({"text": "hi", field: "left"});
            let Err(InvalidParams(why)) = prepare("display-message", &args) else {
                panic!("{args} was accepted");
            };
            for name in names {
                assert!(why.contains(&format!("`{name}`")), "{why}");
            }
        }
    }

    /// The values the schema lists for the choice `definition`.
    fn listed(schema: &Value, definition: &str) -> Vec<String> {
        let choices = schema["$defs"][definition]["oneOf"].as_array().unwrap();
        choices
            .iter()
            .map(|choice| choice["const"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn the_schema_lists_the_values_and_requires_only_the_text() {
        let schema = Value::Object((*route::<DisplayMessage>().tool.input_schema).clone());
        assert_eq!(schema["required"], json!(["text"]));
        assert_eq!(listed(&schema, "Kind"), TYPES);
        assert_eq!(listed(&schema, "Position"), POSITIONS);
        let time = &schema["properties"]["display_time"];
        assert_eq!(
            (&time["minimum"], &time["maximum"]),
            (&json!(0), &json!(60_000))
        );
        let says = time["description"].as_str().unwrap();
        assert!(says.contains("from 0 to 60000"), "{says}");
    }
}
