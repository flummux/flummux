//! The help of the commands about panes.

use super::{CommandGroup, HelpText, START_DIRECTORY};

pub(in crate::bindings) const BREAK_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Move a pane into a new window",
    usage: &["[-d] [-s PANE]"],
    arguments: &[
        ("-d", "Do not select the window the pane is then in"),
        (
            "-s PANE",
            "The pane to move, from any session (default: the active pane)",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const CAPTURE_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Print the text of a pane",
    usage: &["-p [-e] [-S START] [-E END] [-t PANE]"],
    arguments: &[
        ("-p", "Print the text; required"),
        ("-e", "Keep colours and attributes, as escape sequences"),
        (
            "-S START",
            "The first line (default: 0, the top of the screen)",
        ),
        (
            "-E END",
            "The last line (default: the bottom of the screen)",
        ),
        ("-t PANE", "The pane to print (default: the active one)"),
    ],
    details: "A negative line is in the history, -1 being the one just above the screen.\n\
        \"-S -\" starts at the oldest line, and \"-E -\" ends at the bottom of the screen.",
};

pub(in crate::bindings) const COPY_MODE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Put a pane in copy mode",
    usage: &["[-e] [-u] [-t PANE]"],
    arguments: &[
        ("-e", "Leave copy mode on scrolling back down to the bottom"),
        ("-u", "Move a page up at once"),
        ("-t PANE", "The pane (default: the active one)"),
    ],
    details: "",
};

pub(in crate::bindings) const DISPLAY_PANES: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Show the panes' numbers, to select one by",
    usage: &[""],
    arguments: &[],
    details: "The numbers show on an attached client, until a key or display-panes-time.",
};

pub(in crate::bindings) const HIGHLIGHT_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Pulse a pane's border to draw the eye to it",
    usage: &["[-d DURATION] [-t PANE]"],
    arguments: &[
        (
            "-d DURATION",
            "How long, in milliseconds: 100 to 10000 (default: 3000)",
        ),
        ("-t PANE", "The pane (default: the active one)"),
    ],
    details: "",
};

pub(in crate::bindings) const IF_PANE_COMMAND: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Run a command line if a pane runs a program",
    usage: &["PATTERN THEN [ELSE]"],
    arguments: &[
        (
            "PATTERN",
            "Regular expression for the name of the active pane's program",
        ),
        ("THEN", "Command line to run if it matches, as one word"),
        ("ELSE", "Command line to run if it does not"),
    ],
    details: "",
};

pub(in crate::bindings) const JOIN_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Move a pane beside another",
    usage: &["[-d] [-h|-v] [-s PANE] [-t PANE]"],
    arguments: &[
        ("-d", "Leave the focus where it is"),
        ("-h", "Put it to the right of the other"),
        ("-v", "Put it below the other (the default)"),
        ("-s PANE", "The pane to move (default: the active one)"),
        (
            "-t PANE",
            "The pane to put it beside (default: the active one)",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const KILL_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Close a pane",
    usage: &["[-t PANE]"],
    arguments: &[("-t PANE", "The pane to close (default: the active one)")],
    details: "",
};

pub(in crate::bindings) const LAST_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Select the pane active before this one",
    usage: &[""],
    arguments: &[],
    details: "",
};

pub(in crate::bindings) const LIST_PANES: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "List the panes of a window",
    usage: &["[-a] [-s] [-F FORMAT] [-t WINDOW]"],
    arguments: &[
        ("-a", "Every pane of every session; not with -s or -t"),
        ("-s", "Every pane of the window's session"),
        ("-F FORMAT", "What each line says, as a format"),
        ("-t WINDOW", "The window to list (default: the current one)"),
    ],
    details: "",
};

pub(in crate::bindings) const NEXT_AGENT: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Go to the next pane whose agent waits for you",
    usage: &[""],
    arguments: &[],
    details: "The agent that has waited longest comes first, in any window or session. From a\n\
        pane whose agent waits, it goes to the one after it.",
};

pub(in crate::bindings) const RESIZE_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Resize or zoom a pane",
    usage: &["[-t PANE] -U|-D|-L|-R [N]", "[-t PANE] -Z"],
    arguments: &[
        (
            "-t PANE",
            "The pane to resize or zoom (default: the active pane)",
        ),
        ("-U", "Move its border up"),
        ("-D", "Move its border down"),
        ("-L", "Move its border left"),
        ("-R", "Move its border right"),
        (
            "N",
            "By how many cells (default: 1); a negative count goes the other way",
        ),
        (
            "-Z",
            "Give it the whole window, or give the others their places back",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const RESPAWN_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Start a program in a pane again",
    usage: &["[-k] [-c DIR] [-t PANE] [COMMAND...]"],
    arguments: &[
        ("-k", "End the program that still runs in it first"),
        START_DIRECTORY,
        ("-t PANE", "The pane (default: the active one)"),
        (
            "COMMAND...",
            "What to run (default: what the pane last started)",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const SELECT_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Select a pane",
    usage: &["[-t PANE] -U|-D|-L|-R|-l", "-t PANE", "-t :.+|:.-"],
    arguments: &[
        ("-U", "The pane above"),
        ("-D", "The pane below"),
        ("-L", "The pane to the left"),
        ("-R", "The pane to the right"),
        ("-l", "The pane active before this one"),
        (
            "-t PANE",
            "Select this pane, or start from it (default: the active pane)",
        ),
        (
            "-t :.+|:.-",
            "The next pane (:.+) or the previous one (:.-)",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const SEND_KEYS: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Type into a pane, or drive its copy mode",
    usage: &[
        "[-l] [-t PANE] KEY...",
        "-X [-N COUNT] [-t PANE] NAME [PATTERN]",
    ],
    arguments: &[
        ("-l", "Type every KEY as text, even one that names a key"),
        ("KEY...", "A key, such as C-w or Enter, or text to type"),
        ("-X", "Run a copy-mode command, on a pane in copy mode"),
        (
            "-N COUNT",
            "How many times to run it: 1 to 65535 (default: 1)",
        ),
        ("-t PANE", "The pane to act on (default: the active pane)"),
        ("NAME", "The copy-mode command, such as page-up"),
        (
            "PATTERN",
            "What to look for, for search-forward and search-backward",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const SEND_PREFIX: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Send the prefix key to the pane",
    usage: &["[-2]"],
    arguments: &[("-2", "Send prefix2 instead")],
    details: "Only for a key: it is refused from the command line.",
};

pub(in crate::bindings) const SPLIT_WINDOW: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Split a pane in two",
    usage: &["[-h|-v] [-d] [-c DIR] [-t PANE] [COMMAND...]"],
    arguments: &[
        ("-h", "Side by side"),
        ("-v", "One above the other (the default)"),
        ("-d", "Leave the focus where it is"),
        START_DIRECTORY,
        ("-t PANE", "The pane (default: the active one)"),
        ("COMMAND...", "What to run (default: default-command)"),
    ],
    details: "",
};

pub(in crate::bindings) const SWAP_PANE: HelpText = HelpText {
    group: CommandGroup::Panes,
    summary: "Exchange the places of two panes",
    usage: &["[-d] [-D|-U] [-s PANE] [-t PANE]"],
    arguments: &[
        ("-d", "Leave the focus where it is"),
        ("-D", "Exchange with the pane after it; not with -s"),
        ("-U", "Exchange with the pane before it; not with -s"),
        ("-s PANE", "The one pane (default: the active one)"),
        ("-t PANE", "The other pane (default: the active one)"),
    ],
    details: "",
};
