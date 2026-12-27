//! `source-file`: reloads the configuration, with the person's confirmation.

use super::params::check_absolute;
use crate::tools::Hints;
use flummux_protocol::AgentRequest;
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

/// Which file to load.
#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub(crate) struct Params {
    /// The absolute path of the configuration file. Defaults to the server's
    /// own config file: the one -f named, else the first default location
    /// that has one.
    path: Option<PathBuf>,
}

params_tool!(
    SourceFile,
    "source-file",
    Params,
    "Reloads flummux's configuration from a file. Kind \
        config.reload: always needs the person's confirmation, since a reload can change the \
        policy that governs this agent. It is refused unless [agents] request lists it and the \
        person answers y at the prompt. Returns once the file has been read and applied, or \
        with why it was not. Without path, if -f named no file and no default location has a \
        file, it still succeeds: every setting, [agents] included, goes back to its default, and \
        the reply does not say so.",
    hints: Hints::SETS,
    |params| {
        check_absolute("path", params.path.as_deref())?;
        Ok(AgentRequest::SourceFile { path: params.path })
    }
);

#[cfg(test)]
mod tests {
    use super::SourceFile;
    use crate::tools::Tool;

    #[test]
    fn the_description_says_what_a_missing_default_file_does() {
        let description = SourceFile::DESCRIPTION;
        let says = "no default location has a file, it still succeeds: every setting, [agents] \
            included, goes back to its default";
        assert!(description.contains(says), "{description}");
    }
}
