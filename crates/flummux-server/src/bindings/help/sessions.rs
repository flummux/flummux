//! The help of the commands about sessions and clients.

use super::{CommandGroup, HelpText};

pub(in crate::bindings) const CHOOSE_TREE: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "Choose a session, window or pane from a tree",
    usage: &["[-s|-w|-A] [-Z] [-N] [-F FORMAT] [TEMPLATE]"],
    arguments: &[
        ("-s", "Start with the sessions folded"),
        ("-w", "Start with the windows folded"),
        (
            "-A",
            "List only the panes with an agent, the most urgent first",
        ),
        ("-Z", "Accepted as tmux's flag; does nothing"),
        (
            "-N",
            "Start without the preview; given twice, with the larger one",
        ),
        (
            "-F FORMAT",
            "The text after a line's name, as a format; the whole line with -A",
        ),
        (
            "TEMPLATE",
            "Command line to run, with the chosen id in place of %%",
        ),
    ],
    details: "Without TEMPLATE, the client goes to what is chosen. The tree opens on an\n\
        attached client. Under its list is a preview of the selected item.\n\
        Keys v, < and > change and scroll the preview, which needs a tree of at least\n\
        40 columns and 21 rows. With -A it opens only while an agent runs in\n\
        some pane. There, a shows what the agents of the selected pane did,\n\
        newest first; d then switches to only what was denied, and q goes back.",
};

pub(in crate::bindings) const DETACH_CLIENT: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "Detach a client, or a whole session",
    usage: &["[-s SESSION]"],
    arguments: &[("-s SESSION", "Detach every client of this session")],
    details: "Without -s, a key detaches the client that pressed it. The command line\n\
        detaches the one used last in the current session, or in any if it has none.",
};

pub(in crate::bindings) const DISPLAY_MESSAGE: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "Show a message, or print a format",
    usage: &[
        "[-d MS] [-P POSITION] [-T TYPE] [-t PANE] TEXT...",
        "-p [-t PANE] TEXT...",
    ],
    arguments: &[
        ("-p", "Print TEXT to the command line instead of showing it"),
        (
            "-d MS",
            "How long to show it, in milliseconds; 0 waits for a key",
        ),
        ("-P POSITION", "Where to show its box, such as bottom-left"),
        ("-T TYPE", "How to show it: box or line"),
        (
            "-t PANE",
            "The pane TEXT is about (default: the active one)",
        ),
        (
            "TEXT...",
            "The words, joined by spaces and expanded as a format",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const HAS_SESSION: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "Check that a session exists",
    usage: &["[-t SESSION]"],
    arguments: &[(
        "-t SESSION",
        "The session to look for (default: the current one)",
    )],
    details: "Prints nothing: the exit status is the answer.",
};

pub(in crate::bindings) const KILL_SESSION: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "Close a session and every pane in it",
    usage: &["[-t SESSION]"],
    arguments: &[(
        "-t SESSION",
        "The session to close (default: the current one)",
    )],
    details: "",
};

pub(in crate::bindings) const LIST_SESSIONS: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "List the sessions",
    usage: &["[-F FORMAT]"],
    arguments: &[("-F FORMAT", "What each line says, as a format")],
    details: "",
};

pub(in crate::bindings) const RENAME_SESSION: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "Rename a session",
    usage: &["[-t SESSION] [NAME]"],
    arguments: &[
        (
            "-t SESSION",
            "The session to rename (default: the current one)",
        ),
        (
            "NAME",
            "The new name; only a key may leave it out, and then asks for it",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const SWITCH_CLIENT: HelpText = HelpText {
    group: CommandGroup::Sessions,
    summary: "Show another session on a client",
    usage: &["-t SESSION", "-T TABLE"],
    arguments: &[
        ("-t SESSION", "The session to show"),
        (
            "-T TABLE",
            "The key table to read the next key in; only for a key",
        ),
    ],
    details: "",
};
