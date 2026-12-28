//! `paste-buffer`: types a paste buffer into a pane.

use crate::tools::{Hints, ReplyKind};
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Where to paste, and what.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The pane to paste into, by its id, like "%3". Defaults to the pane
    /// this agent runs in.
    target: Option<String>,
    /// The buffer, by name. Defaults to the newest automatic buffer (named
    /// bufferN by the server); with none, nothing is pasted.
    name: Option<String>,
    /// Whether to delete the buffer once it is pasted. Defaults to false.
    #[serde(default)]
    delete: bool,
    /// Whether to wrap the text in bracketed paste markers when the pane's
    /// program asked for them, so that a shell or editor takes it as one
    /// paste and does not run it line by line. Defaults to true.
    #[serde(default = "brackets_by_default")]
    bracket: bool,
    /// What each linefeed in the buffer is typed as. Defaults to a carriage
    /// return, as Enter types; "\n" keeps linefeeds.
    separator: Option<String>,
}

/// A paste is bracketed unless the call says otherwise.
fn brackets_by_default() -> bool {
    true
}

target_params!(Params => Pane);

target_tool!(
    PasteBuffer,
    "paste-buffer",
    Params,
    concat!(
        "Types a flummux paste buffer into a pane, as tmux paste-buffer does: each linefeed is \
            typed as the separator, a carriage return by default, and the text is wrapped as a \
            bracketed paste when the pane's program asked for one. Other C0 control characters \
            and DEL are typed as visible text (^[ for escape, ^C for Ctrl-C), but for tab, \
            carriage return, bell and backspace, so the text cannot end its bracket, or send an \
            escape or Ctrl-C: use send-keys to type one. The separator is typed as given, so one \
            that holds a control character sends it, and can end the bracket. Typing into a \
            shell runs commands as the user. By default ([agents] input = \"own-panes\") an agent may paste only into \
            panes it created, and a refusal names the setting. ",
        missing_target!(pane),
        "Reading the buffer is kind buffer.read, and deleting it after (delete) kind \
            buffer.write: both allowed on buffers this agent wrote, denied on others by default. \
            The paste is typed whole or not at all: a pane whose input is backed up is busy and \
            nothing is typed. Returns {\"typed\": true, \"output_at\": N} once the paste is \
            queued for the pane, and {\"typed\": false, \"output_at\": N} when there was no \
            buffer to paste, or nothing was left of its text once its linefeeds were \
            replaced: nothing was typed, no bracket markers either, and the buffer is kept even \
            with delete. output_at is the pane's output cursor when the paste was queued, or at \
            the call when nothing was typed, and null when you may not read the pane (kind pane.read): \
            pass it to wait-for-output as after to read what the paste made the pane print, \
            even before the wait started, from the latest 64 KiB the server keeps.",
    ),
    reply: ReplyKind::Pasted,
    hints: Hints::DESTROYS,
    |target, params| {
        Ok(AgentRequest::PasteBuffer {
            pane: target,
            name: params.name,
            delete: params.delete,
            bracket: params.bracket,
            separator: params.separator,
        })
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Tool;
    use crate::tools::test_support::{assert_invalid, finished, request};
    use flummux_protocol::AgentReply;
    use serde_json::json;

    /// A paste into `pane` of `name`, with `delete`, bracketed when
    /// `bracket`, each linefeed typed as `separator`.
    fn pasting(
        pane: Option<u32>,
        name: Option<&str>,
        delete: bool,
        bracket: bool,
        separator: Option<&str>,
    ) -> AgentRequest {
        AgentRequest::PasteBuffer {
            pane,
            name: name.map(str::to_owned),
            delete,
            bracket,
            separator: separator.map(str::to_owned),
        }
    }

    #[test]
    fn a_bare_call_pastes_the_newest_buffer_bracketed() {
        let newest = pasting(None, None, false, true, None);
        assert_eq!(request::<PasteBuffer>(&json!({})), newest);
    }

    #[test]
    fn every_argument_reaches_the_request() {
        let args = json!({
            "target": "%2",
            "name": "n",
            "delete": true,
            "bracket": false,
            "separator": "\n",
        });
        let all = pasting(Some(2), Some("n"), true, false, Some("\n"));
        assert_eq!(request::<PasteBuffer>(&args), all);
        assert_invalid::<PasteBuffer>(&[json!({"target": "@1"}), json!({"raw": true})]);
    }

    #[test]
    fn pasting_says_whether_anything_was_typed() {
        for (typed, output_at, json_at) in [
            (true, Some(7), json!(7)),
            (false, Some(7), json!(7)),
            (true, None, json!(null)),
            (false, None, json!(null)),
        ] {
            assert_eq!(
                finished::<PasteBuffer>(&json!({}), AgentReply::Pasted { typed, output_at }),
                Ok(json!({ "typed": typed, "output_at": json_at }))
            );
        }
        let description = PasteBuffer::DESCRIPTION;
        for part in [
            "own-panes",
            "buffer.read",
            "bracketed paste",
            "as visible text",
            "send-keys",
            "\"output_at\": N",
            "wait-for-output as after",
            "null when you may not read the pane",
        ] {
            assert!(description.contains(part), "{description}");
        }
    }
}
