//! Flattening both binding layers into one list.

use std::fmt;

use serde::Deserialize;

use crate::actions::{self, Entry};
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
}

impl Origin {
    /// Whether the user wrote this binding.
    #[must_use]
    pub fn is_user(&self) -> bool {
        !matches!(self, Self::Default { .. })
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
        }
    }
}

/// The key table a binding lives in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Table {
    /// Keys typed after the prefix.
    #[default]
    Prefix,
    /// Keys typed without the prefix.
    Root,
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
    let origin = match table {
        Table::Prefix => Origin::Binding { key: key.into() },
        Table::Root => Origin::RootBinding { key: key.into() },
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

impl Config {
    /// Both binding layers as one list: defaults not replaced by the user,
    /// then the user's `[actions]`, then `[bindings]`, then `[root-bindings]`.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Invalid`] for an unknown action or variant, or a value
    /// of the wrong shape.
    pub fn bindings(&self) -> Result<Vec<BindingSpec>, ConfigError> {
        let table = actions::table(&self.options.prefix);
        let user = actions::user_entries(&self.actions, &table)?;
        let mut specs: Vec<BindingSpec> = table
            .iter()
            .filter(|e| !user.iter().any(|u| u.same_slot(e)))
            .flat_map(|e| entry_specs(e, false))
            .collect();
        specs.extend(user.iter().flat_map(|e| entry_specs(e, true)));
        for (key, value) in &self.bindings {
            specs.push(raw_spec(key, value, Table::Prefix)?);
        }
        for (key, value) in &self.root_bindings {
            specs.push(raw_spec(key, value, Table::Root)?);
        }
        Ok(specs)
    }
}
