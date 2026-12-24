//! User options: the `[user-options]` table, named strings that formats read
//! as `#{@name}` and expand as formats with `#{E:@name}`, and the values a
//! session holds of its own, which come before them.

use std::collections::BTreeMap;

use super::{Format, FormatError, MAX_FORMAT_BYTES, Reading, Scope};
use crate::settings::SettingsError;

/// The most user options a configuration may set, and the most a session may
/// hold of its own.
pub(crate) const MAX_USER_OPTIONS: usize = 256;

/// The longest user option name, in bytes.
pub(crate) const MAX_USER_OPTION_NAME: usize = 64;

/// Where in the configuration user options are set.
const TABLE: &str = "[user-options]";

/// One user option.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UserOption {
    /// Its value, with the environment variables it names replaced.
    text: String,
    /// Its value parsed as a format, or why it is not one.
    format: Result<Format, FormatError>,
}

/// The user options, each value also parsed as a format once, so that an
/// `E:` expands without parsing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UserOptions {
    /// Each option by its name.
    options: BTreeMap<String, UserOption>,
}

impl UserOptions {
    /// Checks the `[user-options]` table and parses each value as a format.
    /// A value that is not a format is kept (a colour such as `#1e1e2e` is
    /// not one); only an `E:` of it fails. The environment variables that a
    /// value names are those of `reading`, which gathers a warning for each
    /// that is not set.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] if there are more than 256 options, or at the first
    /// option whose name is not 1 to 64 ASCII letters, digits, `-` or `_`,
    /// or whose value is longer than [`MAX_FORMAT_BYTES`] as written or holds
    /// a `${` that is not a whole `${NAME}`.
    pub(crate) fn resolve(
        table: &BTreeMap<String, String>,
        reading: &mut Reading,
    ) -> Result<UserOptions, SettingsError> {
        if table.len() > MAX_USER_OPTIONS {
            return Err(SettingsError {
                at: TABLE.to_owned(),
                message: format!("at most {MAX_USER_OPTIONS} user options"),
            });
        }
        let mut options = BTreeMap::new();
        for (name, written) in table {
            let at = || format!("{TABLE} {name}");
            if !is_user_option_name(name) {
                return Err(SettingsError {
                    at: at(),
                    message: format!(
                        "a user option name is 1 to {MAX_USER_OPTION_NAME} letters, digits, - or _"
                    ),
                });
            }
            if written.len() > MAX_FORMAT_BYTES {
                return Err(SettingsError {
                    at: at(),
                    message: format!("longer than {MAX_FORMAT_BYTES} bytes"),
                });
            }
            let environment = reading.environment();
            let text = environment
                .substitute(written)
                .map_err(|error| SettingsError {
                    at: at(),
                    message: error.to_string(),
                })?;
            let format = Format::parse_in(written, Scope::Pane, TABLE, Some(environment));
            reading.note_unset(&at(), written);
            options.insert(name.clone(), UserOption { text, format });
        }
        Ok(UserOptions { options })
    }

    /// The value of the option `name`, if it is set.
    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(|option| option.text.as_str())
    }

    /// The value of the option `name` parsed as a format, or why it is not
    /// one, if it is set.
    pub(crate) fn format(&self, name: &str) -> Option<&Result<Format, FormatError>> {
        self.options.get(name).map(|option| &option.format)
    }
}

/// The user options as one session's formats read them: the session's own
/// value of a name, else the configuration's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UserValues<'a> {
    /// The options of the configuration.
    config: &'a UserOptions,
    /// The session's own values by name, without the `@`.
    session: Option<&'a BTreeMap<String, String>>,
}

/// What `#{E:@name}` gives for an option that is set.
pub(super) enum Expansion<'a> {
    /// A session's own value: inserted as text, never read as a format.
    Text(&'a str),
    /// The configuration's value parsed as a format, or why it is not one.
    Format(&'a Result<Format, FormatError>),
}

impl<'a> UserValues<'a> {
    /// The options of `config` under the values of `session`, whose names
    /// have no `@`; those of `config` alone when it is `None`.
    pub(crate) fn new(
        config: &'a UserOptions,
        session: Option<&'a BTreeMap<String, String>>,
    ) -> UserValues<'a> {
        UserValues { config, session }
    }

    /// The value of the option `name`, if it is set. An empty value of the
    /// session is a value: it hides the configuration's.
    pub(crate) fn text(self, name: &str) -> Option<&'a str> {
        self.own(name).or_else(|| self.config.text(name))
    }

    /// What an `E:` of the option `name` gives, if it is set.
    pub(super) fn expansion(self, name: &str) -> Option<Expansion<'a>> {
        self.own(name)
            .map(Expansion::Text)
            .or_else(|| self.config.format(name).map(Expansion::Format))
    }

    /// The session's own value of the option `name`, if it has one.
    fn own(self, name: &str) -> Option<&'a str> {
        self.session?.get(name).map(String::as_str)
    }
}

/// Whether `name` can name a user option: 1 to 64 ASCII letters, digits, `-`
/// or `_`.
pub(crate) fn is_user_option_name(name: &str) -> bool {
    (1..=MAX_USER_OPTION_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table of `entries`.
    fn table(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    /// The text of the error resolving `table` gives.
    fn error(table: &BTreeMap<String, String>) -> String {
        UserOptions::resolve(table, &mut Reading::default())
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn user_options_are_validated() {
        let most: BTreeMap<_, _> = (0..256).map(|i| (format!("o{i}"), String::new())).collect();
        assert!(UserOptions::resolve(&most, &mut Reading::default()).is_ok());
        let more: BTreeMap<_, _> = (0..257).map(|i| (format!("o{i}"), String::new())).collect();
        assert_eq!(error(&more), "[user-options]: at most 256 user options");
        let bad_name = "a user option name is 1 to 64 letters, digits, - or _";
        assert_eq!(
            error(&table(&[("a.b", "")])),
            format!("[user-options] a.b: {bad_name}")
        );
        let longest = "n".repeat(64);
        assert!(
            UserOptions::resolve(
                &table(&[(&longest, ""), ("A-z_9", "")]),
                &mut Reading::default()
            )
            .is_ok()
        );
        let longer = "n".repeat(65);
        assert_eq!(
            error(&table(&[(&longer, "")])),
            format!("[user-options] {longer}: {bad_name}")
        );
        assert!(UserOptions::resolve(&table(&[("", "")]), &mut Reading::default()).is_err());
        assert!(
            UserOptions::resolve(&table(&[("x", &"v".repeat(1024))]), &mut Reading::default())
                .is_ok()
        );
        assert_eq!(
            error(&table(&[("x", &"v".repeat(1025))])),
            "[user-options] x: longer than 1024 bytes"
        );
    }

    #[test]
    fn a_value_that_is_not_a_format_is_kept() {
        let options =
            UserOptions::resolve(&table(&[("accent", "#1e1e2e")]), &mut Reading::default())
                .unwrap();
        assert_eq!(options.text("accent"), Some("#1e1e2e"));
        assert!(options.format("accent").is_some_and(Result::is_err));
        assert_eq!(options.text("nope"), None);
        assert!(options.format("nope").is_none());
    }
}
