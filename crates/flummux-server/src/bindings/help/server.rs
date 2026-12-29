//! The help of the commands about the config and the server.

use super::{CommandGroup, HelpText};

pub(in crate::bindings) const SET_OPTION: HelpText = HelpText {
    group: CommandGroup::Config,
    summary: "Set an option of one session",
    usage: &["[-u] [-t SESSION] NAME [VALUE]"],
    arguments: &[
        ("-u", "Unset it; not with VALUE"),
        ("-t SESSION", "The session (default: the current one)"),
        (
            "NAME",
            "A user option, such as @name, or destroy-unattached",
        ),
        ("VALUE", "Its value; required without -u"),
    ],
    details: "",
};

pub(in crate::bindings) const SOURCE_FILE: HelpText = HelpText {
    group: CommandGroup::Config,
    summary: "Read the config file again",
    usage: &["[PATH]"],
    arguments: &[("PATH", "Another file to read instead, as an absolute path")],
    details: "",
};

pub(in crate::bindings) const KILL_SERVER: HelpText = HelpText {
    group: CommandGroup::Server,
    summary: "Stop the server and every program in it",
    usage: &[""],
    arguments: &[],
    details: "",
};

pub(in crate::bindings) const LIST_AGENT_ACTIVITY: HelpText = HelpText {
    group: CommandGroup::Server,
    summary: "List what agents did, oldest first",
    usage: &["[-d] [-a AGENT]"],
    arguments: &[
        ("-a AGENT", "Only this agent, by its id, such as 3"),
        ("-d", "Only what was denied or refused"),
    ],
    details: "It does not show what an agent's own shell or the programs in its panes do.",
};
