//! Flattening both binding layers into one list.

use std::fmt;

use serde::Deserialize;

use crate::actions::{self, Entry};
use crate::copy_mode;
use crate::load::ConfigError;
use crate::schema::Config;

/// Where a binding came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// Built in.
    Default {
        /// The action.
        action: String,
        /// Its variant, if it has any.
        variant: Option<String>,
    },
    /// The user's `[actions]` table.
    Action {
        /// The action.
        action: String,
        /// Its variant, if it has any.
        variant: Option<String>,
    },
    /// The user's `[bindings]` table.
    Binding {
        /// The key as written.
        key: String,
    },
    /// The user's `[root-bindings]` table.
    RootBinding {
        /// The key as written.
        key: String,
    },
    /// Built into one of the copy-mode tables.
    CopyModeDefault {
        /// The table: `copy-mode` or `copy-mode-vi`.
        table: &'static str,
        /// The copy-mode command the key runs.
        command: &'static str,
    },
    /// A table the user declared as `[key-tables.NAME]`.
    KeyTable {
        /// The table's name.
        table: String,
        /// The key as written.
        key: String,
    },
}

impl Origin {
    /// Whether the user wrote this binding.
    #[must_use]
    pub fn is_user(&self) -> bool {
        !matches!(self, Self::Default { .. } | Self::CopyModeDefault { .. })
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default { action, variant } => {
                write!(f, "default binding for {action}")?;
                variant.iter().try_for_each(|v| write!(f, " {v}"))
            }
            Self::Action {
                action,
                variant: Some(variant),
            } => write!(f, "[actions.{action}] {variant}"),
            Self::Action {
                action,
                variant: None,
            } => write!(f, "[actions] {action}"),
            Self::Binding { key } => write!(f, "[bindings] {key:?}"),
            Self::RootBinding { key } => write!(f, "[root-bindings] {key:?}"),
            Self::CopyModeDefault { table, command } => {
                write!(f, "default binding in {table} for {command}")
            }
            Self::KeyTable { table, key } => write!(f, "[key-tables.{table}] {key:?}"),
        }
    }
}

/// Most bytes the name of a table declared under `[key-tables]` may have.
pub const MAX_TABLE_NAME: usize = 32;

/// The name of copy mode's table under `mode-keys = "emacs"`.
pub const COPY_MODE_TABLE: &str = "copy-mode";
/// The name of copy mode's table under `mode-keys = "vi"`.
pub const COPY_MODE_VI_TABLE: &str = "copy-mode-vi";

/// The key table a binding lives in.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub enum Table {
    /// Keys typed after the prefix.
    #[default]
    Prefix,
    /// Keys typed without the prefix.
    Root,
    /// A table declared as `[key-tables.NAME]`, by its name.
    Named(String),
    /// Copy mode's keys under `mode-keys = "emacs"`: `[key-tables.copy-mode]`
    /// laid over the built-in defaults.
    CopyMode,
    /// Copy mode's keys under `mode-keys = "vi"`:
    /// `[key-tables.copy-mode-vi]` laid over the built-in defaults.
    CopyModeVi,
}

/// The built-in table `[key-tables.NAME]` lays the user's keys over, if
/// `name` is one.
fn builtin_table(name: &str) -> Option<Table> {
    match name {
        COPY_MODE_TABLE => Some(Table::CopyMode),
        COPY_MODE_VI_TABLE => Some(Table::CopyModeVi),
        _ => None,
    }
}

/// One key bound to one command line. The names are not yet checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingSpec {
    /// The key table the binding is in.
    pub table: Table,
    /// The key name as written.
    pub key: String,
    /// The command line, or `None` to unbind the key.
    pub command: Option<String>,
    /// Whether the binding repeats without the prefix.
    pub repeat: bool,
    /// Where the binding came from.
    pub origin: Origin,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Detailed {
    command: String,
    #[serde(default)]
    repeat: bool,
}

fn command_of(text: String) -> Option<String> {
    (text != "none").then_some(text)
}

fn entry_specs(entry: &Entry, user: bool) -> impl Iterator<Item = BindingSpec> + '_ {
    let action = entry.action.to_string();
    let variant = entry.variant.clone();
    entry.keys.iter().map(move |key| BindingSpec {
        table: Table::Prefix,
        key: key.clone(),
        command: Some(entry.command.clone()),
        repeat: entry.repeat,
        origin: if user {
            Origin::Action {
                action: action.clone(),
                variant: variant.clone(),
            }
        } else {
            Origin::Default {
                action: action.clone(),
                variant: variant.clone(),
            }
        },
    })
}

fn raw_spec(key: &str, value: &toml::Value, table: Table) -> Result<BindingSpec, ConfigError> {
    let declared = |name: &str| Origin::KeyTable {
        table: name.into(),
        key: key.into(),
    };
    let origin = match &table {
        Table::Prefix => Origin::Binding { key: key.into() },
        Table::Root => Origin::RootBinding { key: key.into() },
        Table::Named(name) => declared(name),
        Table::CopyMode => declared(COPY_MODE_TABLE),
        Table::CopyModeVi => declared(COPY_MODE_VI_TABLE),
    };
    let at = || origin.to_string();
    let (command, repeat) = match value {
        toml::Value::String(text) => (text.clone(), false),
        toml::Value::Table(_) => {
            let detailed: Detailed =
                value
                    .clone()
                    .try_into()
                    .map_err(|e: toml::de::Error| ConfigError::Invalid {
                        at: at(),
                        message: e.message().to_string(),
                    })?;
            (detailed.command, detailed.repeat)
        }
        _ => {
            return Err(ConfigError::Invalid {
                at: at(),
                message: "expected a command line or { command, repeat }".into(),
            });
        }
    };
    Ok(BindingSpec {
        table,
        key: key.into(),
        command: command_of(command),
        repeat,
        origin: origin.clone(),
    })
}

/// `name` as the name of a table declared under `[key-tables]`, or the error
/// that says why it cannot be.
fn check_table_name(name: &str) -> Result<(), ConfigError> {
    let valid = (1..=MAX_TABLE_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let (at, message) = match name {
        _ if !valid => (
            "[key-tables]".to_string(),
            format!(
                "invalid key table name {name:?}: use 1 to {MAX_TABLE_NAME} letters, digits, - or _"
            ),
        ),
        "prefix" => (
            "[key-tables.prefix]".to_string(),
            "the prefix table is [bindings]".to_string(),
        ),
        "root" => (
            "[key-tables.root]".to_string(),
            "the root table is [root-bindings]".to_string(),
        ),
        _ => return Ok(()),
    };
    Err(ConfigError::Invalid { at, message })
}

impl Config {
    /// The tables declared under `[key-tables]`, each with its keys, in name
    /// order.
    fn declared_tables(&self) -> Result<Vec<(&str, &toml::Table)>, ConfigError> {
        self.key_tables
            .iter()
            .map(|(name, value)| {
                check_table_name(name)?;
                value
                    .as_table()
                    .map(|keys| (name.as_str(), keys))
                    .ok_or_else(|| ConfigError::Invalid {
                        at: format!("[key-tables.{name}]"),
                        message: "expected a table of keys and command lines".into(),
                    })
            })
            .collect()
    }

    /// The names of the tables declared under `[key-tables]`, in name order,
    /// leaving out the built-in copy-mode tables, which a declaration only
    /// adds keys to.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Invalid`] for a name that is not 1 to
    /// [`MAX_TABLE_NAME`] ASCII letters, digits, `-` or `_`, for `prefix` or
    /// `root`, which have tables of their own, or for a table that is not a
    /// table.
    pub fn key_tables(&self) -> Result<Vec<String>, ConfigError> {
        Ok(self
            .declared_tables()?
            .into_iter()
            .filter(|(name, _)| builtin_table(name).is_none())
            .map(|(name, _)| name.to_string())
            .collect())
    }

    /// Every binding layer as one list: defaults not replaced by the user,
    /// then the copy-mode tables' defaults, then the user's `[actions]`,
    /// then `[bindings]`, then `[root-bindings]`, then each table of
    /// `[key-tables]`.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Invalid`] for an unknown action or variant, a value of
    /// the wrong shape, or a key table that [`Config::key_tables`] refuses.
    pub fn bindings(&self) -> Result<Vec<BindingSpec>, ConfigError> {
        let table = actions::table(&self.options.prefix);
        let user = actions::user_entries(&self.actions, &table)?;
        let mut specs: Vec<BindingSpec> = table
            .iter()
            .filter(|e| !user.iter().any(|u| u.same_slot(e)))
            .flat_map(|e| entry_specs(e, false))
            .collect();
        specs.extend(copy_mode::default_specs());
        specs.extend(user.iter().flat_map(|e| entry_specs(e, true)));
        for (key, value) in &self.bindings {
            specs.push(raw_spec(key, value, Table::Prefix)?);
        }
        for (key, value) in &self.root_bindings {
            specs.push(raw_spec(key, value, Table::Root)?);
        }
        for (name, keys) in self.declared_tables()? {
            for (key, value) in keys {
                let table = builtin_table(name).unwrap_or_else(|| Table::Named(name.into()));
                specs.push(raw_spec(key, value, table)?);
            }
        }
        Ok(specs)
    }
}
