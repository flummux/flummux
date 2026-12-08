//! User options: the `[user-options]` table, named strings that formats read
//! as `#{@name}` and expand as formats with `#{E:@name}`.

use std::collections::BTreeMap;

use super::{Format, FormatError, MAX_FORMAT_BYTES, Scope};
use crate::settings::SettingsError;

/// The most user options a configuration may set.
const MAX_USER_OPTIONS: usize = 256;

/// The longest user option name, in bytes.
const MAX_USER_OPTION_NAME: usize = 64;

/// Where in the configuration user options are set.
const TABLE: &str = "[user-options]";

/// One user option.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UserOption {
    /// Its value, as written.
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
    /// not one); only an `E:` of it fails.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] if there are more than 256 options, or at the first
    /// option whose name is not 1 to 64 ASCII letters, digits, `-` or `_`,
    /// or whose value is longer than [`MAX_FORMAT_BYTES`].
    pub(crate) fn resolve(table: &BTreeMap<String, String>) -> Result<UserOptions, SettingsError> {
        if table.len() > MAX_USER_OPTIONS {
            return Err(SettingsError {
                at: TABLE.to_owned(),
                message: format!("at most {MAX_USER_OPTIONS} user options"),
            });
        }
        let mut options = BTreeMap::new();
        for (name, text) in table {
            let at = || format!("{TABLE} {name}");
            if !is_user_option_name(name) {
                return Err(SettingsError {
                    at: at(),
                    message: format!(
                        "a user option name is 1 to {MAX_USER_OPTION_NAME} letters, digits, - or _"
                    ),
                });
            }
            if text.len() > MAX_FORMAT_BYTES {
                return Err(SettingsError {
                    at: at(),
                    message: format!("longer than {MAX_FORMAT_BYTES} bytes"),
                });
            }
            let format = Format::parse(text, Scope::Pane, TABLE);
            let text = text.clone();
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
        UserOptions::resolve(table).unwrap_err().to_string()
    }

    #[test]
    fn user_options_are_validated() {
        let most: BTreeMap<_, _> = (0..256).map(|i| (format!("o{i}"), String::new())).collect();
        assert!(UserOptions::resolve(&most).is_ok());
        let more: BTreeMap<_, _> = (0..257).map(|i| (format!("o{i}"), String::new())).collect();
        assert_eq!(error(&more), "[user-options]: at most 256 user options");
        let bad_name = "a user option name is 1 to 64 letters, digits, - or _";
        assert_eq!(
            error(&table(&[("a.b", "")])),
            format!("[user-options] a.b: {bad_name}")
        );
        let longest = "n".repeat(64);
        assert!(UserOptions::resolve(&table(&[(&longest, ""), ("A-z_9", "")])).is_ok());
        let longer = "n".repeat(65);
        assert_eq!(
            error(&table(&[(&longer, "")])),
            format!("[user-options] {longer}: {bad_name}")
        );
        assert!(UserOptions::resolve(&table(&[("", "")])).is_err());
        assert!(UserOptions::resolve(&table(&[("x", &"v".repeat(1024))])).is_ok());
        assert_eq!(
            error(&table(&[("x", &"v".repeat(1025))])),
            "[user-options] x: longer than 1024 bytes"
        );
    }

    #[test]
    fn a_value_that_is_not_a_format_is_kept() {
        let options = UserOptions::resolve(&table(&[("accent", "#1e1e2e")])).unwrap();
        assert_eq!(options.text("accent"), Some("#1e1e2e"));
        assert!(options.format("accent").is_some_and(Result::is_err));
        assert_eq!(options.text("nope"), None);
        assert!(options.format("nope").is_none());
    }
}
