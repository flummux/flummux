//! The built-in copy-mode key tables, `copy-mode` (emacs keys) and
//! `copy-mode-vi`.

use crate::bindings::{BindingSpec, COPY_MODE_TABLE, COPY_MODE_VI_TABLE, Origin, Table};

/// Each copy-mode command with its keys in `copy-mode` and in
/// `copy-mode-vi`. Every key runs `send-keys -X` with the command's name.
const COPY_KEYS: &[(&str, &[&str], &[&str])] = &[
    ("begin-selection", &["C-Space"], &["Space"]),
    ("cancel", &["Escape", "q", "C-c"], &["q", "C-c"]),
    ("clear-selection", &["C-g"], &["Escape"]),
    (
        "copy-selection-and-cancel",
        &["M-w", "C-w"],
        &["Enter", "C-j"],
    ),
    ("copy-end-of-line-and-cancel", &["C-k"], &["D"]),
    ("append-selection-and-cancel", &[], &["A"]),
    ("cursor-left", &["Left", "C-b"], &["h", "Left", "BSpace"]),
    ("cursor-right", &["Right", "C-f"], &["l", "Right"]),
    ("cursor-up", &["Up", "C-p"], &["k", "Up"]),
    ("cursor-down", &["Down", "C-n"], &["j", "Down"]),
    ("start-of-line", &["C-a", "Home"], &["0", "Home"]),
    ("end-of-line", &["C-e", "End"], &["$", "End"]),
    ("back-to-indentation", &["M-m"], &["^"]),
    ("next-word", &[], &["w"]),
    ("next-word-end", &["M-f"], &["e"]),
    ("previous-word", &["M-b"], &["b"]),
    ("next-space", &[], &["W"]),
    ("next-space-end", &[], &["E"]),
    ("previous-space", &[], &["B"]),
    ("top-line", &["M-R"], &["H"]),
    ("middle-line", &["M-r"], &["M"]),
    ("bottom-line", &[], &["L"]),
    ("scroll-up", &["C-Up"], &["C-y", "C-Up", "K"]),
    ("scroll-down", &["C-Down"], &["C-e", "C-Down", "J"]),
    ("page-up", &["M-v", "PPage"], &["C-b", "PPage"]),
    ("page-down", &["C-v", "NPage", "Space"], &["C-f", "NPage"]),
    ("halfpage-up", &["M-Up"], &["C-u"]),
    ("halfpage-down", &["M-Down"], &["C-d"]),
    ("history-top", &["M-<"], &["g"]),
    ("history-bottom", &["M->"], &["G"]),
    ("select-line", &[], &["V"]),
    ("rectangle-toggle", &["R"], &["v", "C-v"]),
    ("other-end", &[], &["o"]),
    ("search-forward", &["C-s"], &["/"]),
    ("search-backward", &["C-r"], &["?"]),
    ("search-again", &["n"], &["n"]),
    ("search-reverse", &["N"], &["N"]),
];

/// The bindings of `keys` in `table`, named `name`, each running
/// `send-keys -X command`.
fn specs_of(
    table: Table,
    name: &'static str,
    command: &'static str,
    keys: &[&str],
) -> impl Iterator<Item = BindingSpec> {
    keys.iter().map(move |key| BindingSpec {
        table: table.clone(),
        key: (*key).to_owned(),
        command: Some(format!("send-keys -X {command}")),
        repeat: false,
        origin: Origin::CopyModeDefault {
            table: name,
            command,
        },
    })
}

/// The default bindings of both copy-mode tables.
pub(crate) fn default_specs() -> Vec<BindingSpec> {
    COPY_KEYS
        .iter()
        .flat_map(|&(command, emacs, vi)| {
            specs_of(Table::CopyMode, COPY_MODE_TABLE, command, emacs).chain(specs_of(
                Table::CopyModeVi,
                COPY_MODE_VI_TABLE,
                command,
                vi,
            ))
        })
        .collect()
}
