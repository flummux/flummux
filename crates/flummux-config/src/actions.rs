//! The table of actions: what each one runs and which keys it has by default.

use crate::load::ConfigError;

#[cfg(test)]
mod tests;

const DIRECTIONS: [(&str, &str); 4] = [("up", "U"), ("down", "D"), ("left", "L"), ("right", "R")];
const FAST_STEP: u32 = 5;
const DIGITS: u32 = 10;

/// One action variant: its command string, whether it repeats and its keys.
pub(crate) struct Entry {
    pub(crate) action: &'static str,
    pub(crate) variant: Option<String>,
    pub(crate) command: String,
    pub(crate) repeat: bool,
    pub(crate) keys: Vec<String>,
}

impl Entry {
    fn new(
        action: &'static str,
        variant: Option<&str>,
        command: impl Into<String>,
        repeat: bool,
        keys: &[&str],
    ) -> Self {
        Self {
            action,
            variant: variant.map(Into::into),
            command: command.into(),
            repeat,
            keys: keys.iter().map(|k| (*k).into()).collect(),
        }
    }

    pub(crate) fn same_slot(&self, other: &Self) -> bool {
        self.action == other.action && self.variant == other.variant
    }

    fn with_keys(&self, variant: &str, keys: Vec<String>) -> Self {
        Self {
            action: self.action,
            variant: Some(variant.into()),
            command: self.command.clone(),
            repeat: self.repeat,
            keys,
        }
    }
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn direction_entries() -> Vec<Entry> {
    let mut out = Vec::new();
    for (name, flag) in DIRECTIONS {
        let key = capitalised(name);
        out.push(Entry::new(
            "select-pane",
            Some(name),
            format!("select-pane -{flag}"),
            false,
            &[&key],
        ));
        out.push(Entry::new(
            "resize-pane",
            Some(name),
            format!("resize-pane -{flag}"),
            true,
            &[&format!("C-{key}")],
        ));
        out.push(Entry::new(
            "resize-pane",
            Some(&format!("{name}-fast")),
            format!("resize-pane -{flag} {FAST_STEP}"),
            true,
            &[&format!("M-{key}")],
        ));
    }
    out
}

fn window_entries() -> Vec<Entry> {
    let mut out = vec![
        Entry::new("select-window", Some("next"), "next-window", false, &["n"]),
        Entry::new(
            "select-window",
            Some("previous"),
            "previous-window",
            false,
            &["p"],
        ),
        Entry::new("select-window", Some("last"), "last-window", false, &["l"]),
    ];
    for n in 0..DIGITS {
        let digit = n.to_string();
        out.push(Entry::new(
            "select-window",
            Some(&digit),
            format!("select-window -t :={n}"),
            false,
            &[&digit],
        ));
    }
    out
}

/// Every action variant in a stable order. `send-prefix` defaults to `prefix`
/// and comes last, so it wins a clash with any other default key.
pub(crate) fn table(prefix: &str) -> Vec<Entry> {
    let mut out = vec![
        Entry::new("new-window", None, "new-window", false, &["c"]),
        Entry::new("detach-client", None, "detach-client", false, &["d"]),
        Entry::new("source-file", None, "source-file", false, &[]),
        Entry::new("kill-pane", None, "kill-pane", false, &[]),
        Entry::new("break-pane", None, "break-pane", false, &[]),
        Entry::new(
            "split-window",
            Some("horizontal"),
            "split-window -h",
            false,
            &["%"],
        ),
        Entry::new(
            "split-window",
            Some("vertical"),
            "split-window -v",
            false,
            &["\""],
        ),
    ];
    out.extend(window_entries());
    out.extend(direction_entries());
    out.extend([
        Entry::new(
            "select-pane",
            Some("next"),
            "select-pane -t :.+",
            false,
            &["o"],
        ),
        Entry::new(
            "select-pane",
            Some("previous"),
            "select-pane -t :.-",
            false,
            &[],
        ),
        Entry::new("select-pane", Some("last"), "last-pane", false, &[";"]),
        Entry::new("resize-pane", Some("zoom"), "resize-pane -Z", false, &["z"]),
        Entry::new("send-prefix", None, "send-prefix", false, &[prefix]),
    ]);
    out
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
        return Some(e.with_keys(variant, Vec::new()));
    }
    let n: u32 = variant.parse().ok().filter(|_| action == "select-window")?;
    Some(Entry::new(
        "select-window",
        Some(variant),
        format!("select-window -t :={n}"),
        false,
        &[],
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
            format!("{all}, or a number")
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
        out.push(template.with_keys(variant, keys));
    }
    Ok(out)
}

/// Turns the user's `[actions]` table into entries holding the user's keys.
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
        if first.variant.is_some() {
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
            action: first.action,
            variant: None,
            command: first.command.clone(),
            repeat: first.repeat,
            keys,
        });
    }
    Ok(out)
}
