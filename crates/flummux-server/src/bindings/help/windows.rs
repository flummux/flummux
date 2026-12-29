//! The help of the commands about windows.

use super::{CommandGroup, HelpText, START_DIRECTORY};

/// The window that `next-layout` and `previous-layout` take.
const WINDOW_TO_ARRANGE: (&str, &str) = (
    "-t WINDOW",
    "The window to arrange (default: the current one)",
);

pub(in crate::bindings) const KILL_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Close a window and every pane in it",
    usage: &["[-t WINDOW]"],
    arguments: &[(
        "-t WINDOW",
        "The window to close (default: the current one)",
    )],
    details: "",
};

pub(in crate::bindings) const LAST_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Select the window used before this one",
    usage: &[""],
    arguments: &[],
    details: "",
};

pub(in crate::bindings) const LIST_WINDOWS: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "List the windows of a session",
    usage: &["[-a] [-F FORMAT] [-t SESSION]"],
    arguments: &[
        ("-a", "Every window of every session; not with -t"),
        ("-F FORMAT", "What each line says, as a format"),
        (
            "-t SESSION",
            "The session to list (default: the current one)",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const NEW_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Open a window",
    usage: &["[-d] [-c DIR] [-t WINDOW] [COMMAND...]"],
    arguments: &[
        ("-d", "Do not select the new window"),
        START_DIRECTORY,
        (
            "-t WINDOW",
            "Where to open it: SESSION, SESSION:INDEX or INDEX",
        ),
        ("COMMAND...", "What to run (default: default-command)"),
    ],
    details: "Without -t it opens in the current session. Without INDEX it gets the lowest\n\
              free one. An INDEX that a window has is an error.",
};

pub(in crate::bindings) const NEXT_LAYOUT: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Arrange the panes as the next preset",
    usage: &["[-t WINDOW]"],
    arguments: &[WINDOW_TO_ARRANGE],
    details: "",
};

pub(in crate::bindings) const NEXT_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Select the next window",
    usage: &[""],
    arguments: &[],
    details: "",
};

pub(in crate::bindings) const PREVIOUS_LAYOUT: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Arrange the panes as the previous preset",
    usage: &["[-t WINDOW]"],
    arguments: &[WINDOW_TO_ARRANGE],
    details: "",
};

pub(in crate::bindings) const PREVIOUS_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Select the previous window",
    usage: &[""],
    arguments: &[],
    details: "",
};

pub(in crate::bindings) const RENAME_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Rename a window",
    usage: &["[-t WINDOW] [NAME]"],
    arguments: &[
        (
            "-t WINDOW",
            "The window to rename (default: the current one)",
        ),
        (
            "NAME",
            "The new name; only a key may leave it out, and then asks for it",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const ROTATE_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Move every pane of a window one place",
    usage: &["[-D|-U] [-t WINDOW]"],
    arguments: &[
        ("-D", "Move each pane one place on"),
        ("-U", "Move each pane one place back (the default)"),
        (
            "-t WINDOW",
            "The window to rotate (default: the current one)",
        ),
    ],
    details: "",
};

pub(in crate::bindings) const SELECT_LAYOUT: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Arrange the panes as a preset layout",
    usage: &["[-n|-p] [-t PANE] [LAYOUT]"],
    arguments: &[
        (
            "-n",
            "The preset after the window's last one; not with LAYOUT",
        ),
        (
            "-p",
            "The preset before the window's last one; not with LAYOUT",
        ),
        (
            "-t PANE",
            "A pane of the window to arrange (default: the active one)",
        ),
        ("LAYOUT", "The preset to use"),
    ],
    details: "The presets are even-horizontal, even-vertical, main-horizontal,\n\
        main-horizontal-mirrored, main-vertical, main-vertical-mirrored and tiled. With\n\
        no -n, -p or LAYOUT, the window's last preset is applied again.",
};

pub(in crate::bindings) const SELECT_WINDOW: HelpText = HelpText {
    group: CommandGroup::Windows,
    summary: "Select a window",
    usage: &["-t WINDOW"],
    arguments: &[(
        "-t WINDOW",
        "The window, such as :3 for number 3 of the current session",
    )],
    details: "",
};
