//! The help of the commands about paste buffers.

use super::{CommandGroup, HelpText};

pub(in crate::bindings) const DELETE_BUFFER: HelpText = HelpText {
    group: CommandGroup::Buffers,
    summary: "Delete a paste buffer",
    usage: &["[-b NAME]"],
    arguments: &[(
        "-b NAME",
        "The buffer to delete (default: the newest automatic one)",
    )],
    details: "",
};

pub(in crate::bindings) const LIST_BUFFERS: HelpText = HelpText {
    group: CommandGroup::Buffers,
    summary: "List the paste buffers, newest first",
    usage: &[""],
    arguments: &[],
    details: "",
};

pub(in crate::bindings) const PASTE_BUFFER: HelpText = HelpText {
    group: CommandGroup::Buffers,
    summary: "Type a paste buffer into a pane",
    usage: &["[-d] [-p] [-r] [-S] [-b NAME] [-s SEP] [-t PANE]"],
    arguments: &[
        ("-d", "Delete the buffer afterwards"),
        (
            "-p",
            "Bracket the paste, if the pane's program asked for that",
        ),
        (
            "-r",
            "Keep each linefeed, rather than type a carriage return",
        ),
        (
            "-S",
            "Type control characters as they are, not as visible text",
        ),
        (
            "-b NAME",
            "The buffer to paste (default: the newest automatic one)",
        ),
        ("-s SEP", "What to type for each linefeed; not with -r"),
        (
            "-t PANE",
            "The pane to paste into (default: the active one)",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const SET_BUFFER: HelpText = HelpText {
    group: CommandGroup::Buffers,
    summary: "Write or rename a paste buffer",
    usage: &["[-a] [-w] [-b NAME] DATA", "-n NEW [-b NAME]"],
    arguments: &[
        ("-a", "Append to the buffer"),
        ("-w", "Send the text to the terminal's clipboard too"),
        (
            "-b NAME",
            "The buffer (default: a new one; the newest automatic one for -a, -n)",
        ),
        ("DATA", "The text"),
        ("-n NEW", "The buffer's new name"),
    ],
    details: "",
};
