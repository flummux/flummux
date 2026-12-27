//! The table of actions: what each one runs and which keys it has by default.

use crate::load::ConfigError;

/// The default actions in a stable order: action, variant, command and key,
/// with `""` for no variant or no key. The layouts are in tmux's order, each
/// with the key tmux gives it.
const DEFAULTS: &[(&str, &str, &str, &str)] = &[
    ("new-window", "", "new-window", "c"),
    ("detach-client", "", "detach-client", "d"),
    ("source-file", "", "source-file", ""),
    ("kill-pane", "", "kill-pane", ""),
    ("break-pane", "", "break-pane", ""),
    ("split-window", "horizontal", "split-window -h", "%"),
    ("split-window", "vertical", "split-window -v", "\""),
    ("select-window", "next", "next-window", "n"),
    ("select-window", "previous", "previous-window", "p"),
    ("select-window", "last", "last-window", "l"),
    ("select-window", "0", "select-window -t :=0", "0"),
    ("select-window", "1", "select-window -t :=1", "1"),
    ("select-window", "2", "select-window -t :=2", "2"),
    ("select-window", "3", "select-window -t :=3", "3"),
    ("select-window", "4", "select-window -t :=4", "4"),
    ("select-window", "5", "select-window -t :=5", "5"),
    ("select-window", "6", "select-window -t :=6", "6"),
    ("select-window", "7", "select-window -t :=7", "7"),
    ("select-window", "8", "select-window -t :=8", "8"),
    ("select-window", "9", "select-window -t :=9", "9"),
    ("select-pane", "up", "select-pane -U", "Up"),
    ("resize-pane", "up", "resize-pane -U", "C-Up"),
    ("resize-pane", "up-fast", "resize-pane -U 5", "M-Up"),
    ("select-pane", "down", "select-pane -D", "Down"),
    ("resize-pane", "down", "resize-pane -D", "C-Down"),
    ("resize-pane", "down-fast", "resize-pane -D 5", "M-Down"),
    ("select-pane", "left", "select-pane -L", "Left"),
    ("resize-pane", "left", "resize-pane -L", "C-Left"),
    ("resize-pane", "left-fast", "resize-pane -L 5", "M-Left"),
    ("select-pane", "right", "select-pane -R", "Right"),
    ("resize-pane", "right", "resize-pane -R", "C-Right"),
    ("resize-pane", "right-fast", "resize-pane -R 5", "M-Right"),
    (
        "select-layout",
        "even-horizontal",
        "select-layout even-horizontal",
        "M-1",
    ),
    (
        "select-layout",
        "even-vertical",
        "select-layout even-vertical",
        "M-2",
    ),
    (
        "select-layout",
        "main-horizontal",
        "select-layout main-horizontal",
        "M-3",
    ),
    (
        "select-layout",
        "main-horizontal-mirrored",
        "select-layout main-horizontal-mirrored",
        "M-6",
    ),
    (
        "select-layout",
        "main-vertical",
        "select-layout main-vertical",
        "M-4",
    ),
    (
        "select-layout",
        "main-vertical-mirrored",
        "select-layout main-vertical-mirrored",
        "M-7",
    ),
    ("select-layout", "tiled", "select-layout tiled", "M-5"),
    ("select-layout", "next", "next-layout", "Space"),
    ("select-layout", "previous", "previous-layout", ""),
    ("swap-pane", "up", "swap-pane -U", "{"),
    ("swap-pane", "down", "swap-pane -D", "}"),
    ("rotate-window", "up", "rotate-window", "C-o"),
    ("rotate-window", "down", "rotate-window -D", "M-o"),
    ("select-pane", "next", "select-pane -t :.+", "o"),
    ("select-pane", "previous", "select-pane -t :.-", ""),
    ("select-pane", "last", "last-pane", ";"),
    ("resize-pane", "zoom", "resize-pane -Z", "z"),
    ("paste-buffer", "", "paste-buffer -p", "]"),
    ("delete-buffer", "", "delete-buffer", "-"),
    ("rename-window", "", "rename-window", ","),
    ("rename-session", "", "rename-session", "$"),
    ("display-panes", "", "display-panes", "q"),
    ("choose-tree", "sessions", "choose-tree -s", "s"),
    ("choose-tree", "windows", "choose-tree -w", "w"),
    ("copy-mode", "", "copy-mode", "["),
    ("copy-mode", "page-up", "copy-mode -u", "PPage"),
];

/// One action variant: its command string, whether it repeats and its keys.
#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) action: &'static str,
    pub(crate) variant: Option<String>,
    pub(crate) command: String,
    pub(crate) repeat: bool,
    pub(crate) keys: Vec<String>,
}

impl Entry {
    /// An entry, with no variant if `variant` is empty. Only the steps of
    /// `resize-pane` repeat.
    fn new(action: &'static str, variant: &str, command: &str, keys: Vec<String>) -> Self {
        Self {
            action,
            variant: (!variant.is_empty()).then(|| variant.into()),
            command: command.into(),
            repeat: action == "resize-pane" && variant != "zoom",
            keys,
        }
    }

    pub(crate) fn same_slot(&self, other: &Self) -> bool {
        self.action == other.action && self.variant == other.variant
    }
}

/// Every action variant in a stable order. `send-prefix` defaults to `prefix`
/// and comes last, so it wins a clash with any other default key.
pub(crate) fn table(prefix: &str) -> Vec<Entry> {
    let defaults = DEFAULTS.iter().map(|&(action, variant, command, key)| {
        let keys = (!key.is_empty()).then(|| key.into());
        Entry::new(action, variant, command, keys.into_iter().collect())
    });
    let send_prefix = Entry::new("send-prefix", "", "send-prefix", vec![prefix.into()]);
    defaults.chain([send_prefix]).collect()
}

fn invalid(at: String, message: String) -> ConfigError {
    ConfigError::Invalid { at, message }
}

fn names<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }
    seen.join(", ")
}

fn keys_of(value: &toml::Value) -> Option<Vec<String>> {
    match value {
        toml::Value::String(key) => Some(vec![key.clone()]),
        toml::Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(String::from))
            .collect(),
        _ => None,
    }
}

fn template_for(action: &str, variant: &str, table: &[Entry]) -> Option<Entry> {
    let found = table
        .iter()
        .find(|e| e.action == action && e.variant.as_deref() == Some(variant));
    if let Some(e) = found {
        return Some(e.clone());
    }
    let n: u32 = variant
        .parse()
        .ok()
        .filter(|n: &u32| action == "select-window" && n.to_string() == variant)?;
    Some(Entry::new(
        "select-window",
        variant,
        &format!("select-window -t :={n}"),
        Vec::new(),
    ))
}

fn variant_entries(
    action: &str,
    value: &toml::Value,
    table: &[Entry],
) -> Result<Vec<Entry>, ConfigError> {
    let valid = || {
        let all = names(
            table
                .iter()
                .filter(|e| e.action == action)
                .filter_map(|e| e.variant.as_deref()),
        );
        if action == "select-window" {
            format!("{all}, or a window number without a sign or leading zeros")
        } else {
            all
        }
    };
    let toml::Value::Table(variants) = value else {
        return Err(invalid(
            format!("[actions] {action}"),
            format!(
                "{action} needs variants: use [actions.{action}] with one of: {}",
                valid()
            ),
        ));
    };
    let mut out = Vec::new();
    for (variant, keys) in variants {
        let at = format!("[actions.{action}] {variant}");
        let Some(template) = template_for(action, variant, table) else {
            return Err(invalid(
                at,
                format!("unknown variant; valid variants: {}", valid()),
            ));
        };
        let keys =
            keys_of(keys).ok_or_else(|| invalid(at, "expected a key or a list of keys".into()))?;
        out.push(Entry { keys, ..template });
    }
    Ok(out)
}

/// Turns the user's `[actions]` table into entries holding the user's keys.
/// An action whose first entry has no variant takes a key there, or its
/// variants as a table: `copy-mode` and `[actions.copy-mode] page-up`.
pub(crate) fn user_entries(
    actions: &toml::Table,
    table: &[Entry],
) -> Result<Vec<Entry>, ConfigError> {
    let mut out = Vec::new();
    for (name, value) in actions {
        let Some(first) = table.iter().find(|e| e.action == name) else {
            return Err(invalid(
                format!("[actions] {name}"),
                format!(
                    "unknown action; valid actions: {}",
                    names(table.iter().map(|e| e.action))
                ),
            ));
        };
        let has_variants = table
            .iter()
            .any(|e| e.action == first.action && e.variant.is_some());
        if first.variant.is_some() || (has_variants && value.is_table()) {
            out.extend(variant_entries(first.action, value, table)?);
            continue;
        }
        let keys = keys_of(value).ok_or_else(|| {
            invalid(
                format!("[actions] {name}"),
                format!("{name} takes a key or a list of keys, with no variants"),
            )
        })?;
        out.push(Entry {
            keys,
            ..first.clone()
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::{ConfigError, Origin, Table, parse};

    type Row = (String, Option<String>, bool);

    /// The bindings `text` gives outside the built-in copy-mode tables.
    fn specs(text: &str) -> Vec<Row> {
        parse(text)
            .expect("parses")
            .bindings()
            .expect("resolves")
            .into_iter()
            .filter(|s| !matches!(s.table, Table::CopyMode | Table::CopyModeVi))
            .map(|s| (s.key, s.command, s.repeat))
            .collect()
    }

    fn row(key: &str, command: &str, repeat: bool) -> Row {
        (key.into(), Some(command.into()), repeat)
    }

    fn has(list: &[Row], key: &str, command: &str, repeat: bool) -> bool {
        list.contains(&(key.into(), Some(command.into()), repeat))
    }

    fn has_command(list: &[Row], command: &str) -> bool {
        list.iter().any(|(_, c, _)| c.as_deref() == Some(command))
    }

    fn invalid(text: &str) -> (String, String) {
        let config = parse(text).expect("parses");
        match config.bindings().expect_err("rejected") {
            ConfigError::Invalid { at, message } => (at, message),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn defaults_cover_m2_keys() {
        let all = parse("").expect("parses").bindings().expect("resolves");
        let prefix: Vec<_> = all.iter().filter(|s| s.table == Table::Prefix).collect();
        assert_eq!(prefix.len(), 54);
        assert!(
            prefix
                .iter()
                .all(|s| matches!(s.origin, Origin::Default { .. }) && !s.origin.is_user())
        );
        assert!(all.iter().all(|s| !s.origin.is_user()));
        let mut expected: Vec<Row> = vec![
            row("c", "new-window", false),
            row("d", "detach-client", false),
            row("%", "split-window -h", false),
            row("\"", "split-window -v", false),
            row("n", "next-window", false),
            row("p", "previous-window", false),
            row("l", "last-window", false),
        ];
        expected.extend(
            (0..10).map(|n| row(&n.to_string(), &format!("select-window -t :={n}"), false)),
        );
        for (name, flag) in [("Up", "U"), ("Down", "D"), ("Left", "L"), ("Right", "R")] {
            expected.push(row(name, &format!("select-pane -{flag}"), false));
            expected.push(row(
                &format!("C-{name}"),
                &format!("resize-pane -{flag}"),
                true,
            ));
            expected.push(row(
                &format!("M-{name}"),
                &format!("resize-pane -{flag} 5"),
                true,
            ));
        }
        expected.extend([
            row("M-1", "select-layout even-horizontal", false),
            row("M-2", "select-layout even-vertical", false),
            row("M-3", "select-layout main-horizontal", false),
            row("M-6", "select-layout main-horizontal-mirrored", false),
            row("M-4", "select-layout main-vertical", false),
            row("M-7", "select-layout main-vertical-mirrored", false),
            row("M-5", "select-layout tiled", false),
            row("Space", "next-layout", false),
            row("{", "swap-pane -U", false),
            row("}", "swap-pane -D", false),
            row("C-o", "rotate-window", false),
            row("M-o", "rotate-window -D", false),
            row("o", "select-pane -t :.+", false),
            row(";", "last-pane", false),
            row("z", "resize-pane -Z", false),
            row("]", "paste-buffer -p", false),
            row("-", "delete-buffer", false),
            row(",", "rename-window", false),
            row("$", "rename-session", false),
            row("q", "display-panes", false),
            row("s", "choose-tree -s", false),
            row("w", "choose-tree -w", false),
            row("[", "copy-mode", false),
            row("PPage", "copy-mode -u", false),
            row("C-b", "send-prefix", false),
        ]);
        assert_eq!(specs(""), expected);
    }

    #[test]
    fn rename_actions_take_keys_like_any_action() {
        assert!(!has_command(
            &specs("[actions]\nrename-window = []"),
            "rename-window"
        ));
        assert!(has(
            &specs("[actions]\nrename-session = \"S\""),
            "S",
            "rename-session",
            false
        ));
    }

    #[test]
    fn copy_mode_has_a_plain_key_and_a_page_up_variant() {
        let list = specs("[actions.copy-mode]\npage-up = \"u\"");
        assert!(has(&list, "u", "copy-mode -u", false));
        assert!(has(&list, "[", "copy-mode", false));
        assert!(!list.iter().any(|(k, ..)| k == "PPage"));
        let list = specs("[actions]\ncopy-mode = \"y\"");
        assert!(has(&list, "y", "copy-mode", false));
        assert!(has(&list, "PPage", "copy-mode -u", false));
        assert!(!list.iter().any(|(k, ..)| k == "["));
        let (at, message) = invalid("[actions.copy-mode]\nnope = \"u\"");
        assert_eq!(at, "[actions.copy-mode] nope");
        assert!(message.contains("valid variants: page-up"), "{message}");
    }

    #[test]
    fn send_prefix_follows_prefix() {
        let list = specs("[options]\nprefix = \"C-a\"");
        assert!(has(&list, "C-a", "send-prefix", false));
        assert!(!list.iter().any(|(k, ..)| k == "C-b"));
    }

    #[test]
    fn action_variant_replaces_its_defaults() {
        let text = "[actions.split-window]\nhorizontal = \"|\"";
        let all = parse(text).expect("parses").bindings().expect("resolves");
        assert!(!all.iter().any(|s| s.key == "%"));
        let spec = all.iter().find(|s| s.key == "|").expect("bound");
        assert_eq!(spec.command.as_deref(), Some("split-window -h"));
        assert_eq!(
            spec.origin,
            Origin::Action {
                action: "split-window".into(),
                variant: Some("horizontal".into())
            }
        );
        assert!(spec.origin.is_user());
        assert!(has(&specs(text), "\"", "split-window -v", false));
    }

    #[test]
    fn key_list_and_empty_list() {
        let list = specs("[actions.split-window]\nhorizontal = [\"%\", \"|\"]");
        assert!(has(&list, "%", "split-window -h", false));
        assert!(has(&list, "|", "split-window -h", false));
        assert!(!has_command(
            &specs("[actions]\nnew-window = []"),
            "new-window"
        ));
    }

    #[test]
    fn numeric_select_window_variant() {
        let list = specs("[actions.select-window]\n12 = \"F12\"");
        assert!(has(&list, "F12", "select-window -t :=12", false));
        assert!(has(&list, "0", "select-window -t :=0", false));
    }

    #[test]
    fn select_window_numbers_are_plain_decimal() {
        for variant in ["007", "\"+5\"", "00"] {
            let (at, message) = invalid(&format!("[actions.select-window]\n{variant} = \"x\""));
            assert_eq!(
                at,
                format!("[actions.select-window] {}", variant.trim_matches('"'))
            );
            assert!(message.contains("unknown variant"), "{message}");
            assert!(
                message.contains("a window number without a sign or leading zeros"),
                "{message}"
            );
        }
    }

    #[test]
    fn raw_bindings() {
        let text = "[actions]\nnew-window = \"w\"\n[bindings]\n\"|\" = \"split-window -h\"\n\"z\" = \"none\"\n\"C-Up\" = { command = \"resize-pane -U 2\", repeat = true }";
        let all = parse(text).expect("parses").bindings().expect("resolves");
        let tail: Vec<_> = all[all.len() - 3..]
            .iter()
            .map(|s| (s.key.as_str(), s.command.as_deref(), s.repeat))
            .collect();
        assert_eq!(
            tail,
            [
                ("C-Up", Some("resize-pane -U 2"), true),
                ("z", None, false),
                ("|", Some("split-window -h"), false),
            ]
        );
        assert_eq!(all[all.len() - 1].origin.to_string(), "[bindings] \"|\"");
        let user_action = all
            .iter()
            .rfind(|s| s.table == Table::Prefix && s.key == "w")
            .expect("bound");
        assert_eq!(user_action.origin.to_string(), "[actions] new-window");
    }

    #[test]
    fn root_bindings_are_their_own_table() {
        let text = "[root-bindings]\n\"C-\\\\\" = \"select-pane -l\"\n\"M-h\" = { command = \"select-pane -L\", repeat = true }\n\"x\" = \"none\"";
        let all = parse(text).expect("parses").bindings().expect("resolves");
        let root: Vec<_> = all
            .iter()
            .filter(|s| s.table == Table::Root)
            .map(|s| (s.key.as_str(), s.command.as_deref(), s.repeat))
            .collect();
        assert_eq!(
            root,
            [
                ("C-\\", Some("select-pane -l"), false),
                ("M-h", Some("select-pane -L"), true),
                ("x", None, false),
            ]
        );
        let origin = all.iter().find(|s| s.key == "C-\\").expect("bound");
        let origin = origin.origin.to_string();
        assert_eq!(origin, "[root-bindings] \"C-\\\\\"");
        assert!(all.iter().any(|s| s.table == Table::Prefix));
        assert!(
            parse("[root-bindings]\n\"a\" = 3")
                .unwrap()
                .bindings()
                .is_err()
        );
    }

    #[test]
    fn key_tables_are_named_tables() {
        let text = "[key-tables.resize]\nh = { command = \"resize-pane -L 5\", repeat = true }\nz = \"resize-pane -Z\"\nx = \"none\"\n[key-tables.empty]\n";
        let config = parse(text).expect("parses");
        assert_eq!(config.key_tables().unwrap(), ["empty", "resize"]);
        let named: Vec<_> = config
            .bindings()
            .unwrap()
            .into_iter()
            .filter(|s| s.table == Table::Named("resize".into()))
            .map(|s| (s.key, s.command, s.repeat, s.origin.to_string()))
            .collect();
        assert_eq!(
            named,
            [
                (
                    "h".into(),
                    Some("resize-pane -L 5".into()),
                    true,
                    "[key-tables.resize] \"h\"".into()
                ),
                ("x".into(), None, false, "[key-tables.resize] \"x\"".into()),
                (
                    "z".into(),
                    Some("resize-pane -Z".into()),
                    false,
                    "[key-tables.resize] \"z\"".into()
                ),
            ]
        );
    }

    #[test]
    fn key_table_names_are_checked() {
        let err = |text: &str| parse(text).unwrap().key_tables().unwrap_err().to_string();
        let long = "a".repeat(33);
        assert_eq!(
            err(&format!("[key-tables.{long}]")),
            format!(
                "[key-tables]: invalid key table name \"{long}\": use 1 to 32 letters, digits, - or _"
            )
        );
        assert_eq!(
            err("[key-tables.\"a b\"]"),
            "[key-tables]: invalid key table name \"a b\": use 1 to 32 letters, digits, - or _"
        );
        assert_eq!(
            err("[key-tables.\"\"]"),
            "[key-tables]: invalid key table name \"\": use 1 to 32 letters, digits, - or _"
        );
        assert_eq!(
            err("[key-tables.prefix]"),
            "[key-tables.prefix]: the prefix table is [bindings]"
        );
        assert_eq!(
            err("[key-tables.root]"),
            "[key-tables.root]: the root table is [root-bindings]"
        );
        assert_eq!(
            err("[key-tables]\nx = \"y\""),
            "[key-tables.x]: expected a table of keys and command lines"
        );
        let ok = format!("[key-tables.{}]\n[key-tables.copy-mode_2]", "b".repeat(32));
        assert!(parse(&ok).unwrap().key_tables().is_ok());
        assert!(parse("[key-tables.\"a b\"]").unwrap().bindings().is_err());
    }

    #[test]
    fn origin_display() {
        let all = parse("[actions.split-window]\nvertical = \"-\"")
            .expect("parses")
            .bindings()
            .expect("resolves");
        let text = |key: &str| {
            all.iter()
                .rfind(|s| s.key == key)
                .expect("bound")
                .origin
                .to_string()
        };
        assert_eq!(text("%"), "default binding for split-window horizontal");
        assert_eq!(text("c"), "default binding for new-window");
        assert_eq!(text("-"), "[actions.split-window] vertical");
    }

    #[test]
    fn unknown_action_is_an_error() {
        let (at, message) = invalid("[actions]\nsplit-pane = \"x\"");
        assert_eq!(at, "[actions] split-pane");
        assert!(
            message.contains("split-window") && message.contains("new-window"),
            "{message}"
        );
        let (at, message) = invalid("[actions.split-window]\ndiagonal = \"x\"");
        assert_eq!(at, "[actions.split-window] diagonal");
        assert!(
            message.contains("horizontal") && message.contains("vertical"),
            "{message}"
        );
    }

    #[test]
    fn wrong_shape_is_an_error() {
        for (text, at) in [
            ("[actions]\nsplit-window = \"x\"", "[actions] split-window"),
            ("[actions.new-window]\nx = \"c\"", "[actions] new-window"),
            ("[actions]\nnew-window = 3", "[actions] new-window"),
            (
                "[actions.split-window]\nhorizontal = 3",
                "[actions.split-window] horizontal",
            ),
            ("[bindings]\n\"x\" = 3", "[bindings] \"x\""),
            ("[bindings]\n\"x\" = { repeat = true }", "[bindings] \"x\""),
        ] {
            assert_eq!(invalid(text).0, at, "{text}");
        }
    }

    #[test]
    fn layout_actions_take_new_keys() {
        let list = specs("[actions.select-layout]\nnext = [\"n\"]");
        assert!(has(&list, "n", "next-layout", false));
        assert!(!has(&list, "Space", "next-layout", false));
        assert!(has(&list, "M-5", "select-layout tiled", false));
        let list = specs("[actions.swap-pane]\nup = \"u\"\n[actions.rotate-window]\ndown = []");
        assert!(has(&list, "u", "swap-pane -U", false));
        assert!(!has(&list, "{", "swap-pane -U", false));
        assert!(!has_command(&list, "rotate-window -D"));
        assert!(has(&list, "C-o", "rotate-window", false));
        let list = specs("[actions.select-layout]\nprevious = \"P\"");
        assert!(has(&list, "P", "previous-layout", false));
    }

    #[test]
    fn kill_pane_and_break_pane_are_unbound_until_given_keys() {
        let defaults = specs("");
        assert!(!has_command(&defaults, "kill-pane"));
        assert!(!has_command(&defaults, "break-pane"));
        let bound = specs("[actions]\nkill-pane = \"x\"\nbreak-pane = [\"!\"]\n");
        assert!(has(&bound, "x", "kill-pane", false));
        assert!(has(&bound, "!", "break-pane", false));
    }
}
