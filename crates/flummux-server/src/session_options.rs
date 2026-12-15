//! The options a session holds of its own, over those of the configuration.

use std::collections::BTreeMap;

use flummux_protocol::excerpt;

use crate::format::{
    MAX_FORMAT_BYTES, MAX_USER_OPTION_NAME, MAX_USER_OPTIONS, is_user_option_name,
};

/// One session's own options. They belong to the session, not to the
/// configuration, and go when it does.
#[derive(Debug, Default)]
pub(crate) struct SessionOptions {
    /// The values of its user options, by name without the `@`.
    user: BTreeMap<String, String>,
}

impl SessionOptions {
    /// The values of its user options, by name without the `@`.
    pub(crate) fn user(&self) -> &BTreeMap<String, String> {
        &self.user
    }

    /// Sets the option `name`, written with its `@`, to `value`.
    ///
    /// # Errors
    ///
    /// What [`check_option`] refuses, and [`OptionError::TooMany`] for a name
    /// not set yet when the session holds as many as it may.
    pub(crate) fn set(&mut self, name: &str, value: String) -> Result<(), OptionError> {
        check_option(name, Some(&value))?;
        let user = user_name(name)?;
        if !self.user.contains_key(user) && self.user.len() >= MAX_USER_OPTIONS {
            return Err(OptionError::TooMany);
        }
        self.user.insert(user.to_owned(), value);
        Ok(())
    }

    /// Removes the option `name`, written with its `@`, if it is set.
    ///
    /// # Errors
    ///
    /// What [`check_option`] refuses of a name.
    pub(crate) fn unset(&mut self, name: &str) -> Result<(), OptionError> {
        check_option(name, None)?;
        self.user.remove(user_name(name)?);
        Ok(())
    }
}

/// Why an option of a session was not set or unset. A refusal changes
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OptionError {
    /// No option of this name can be set for a session. The message quotes at
    /// most its first 32 characters.
    #[error("set-option cannot set {:?} (a user option is written @name)", excerpt(.0))]
    NotSettable(String),
    /// The name starts with `@` but is not a user option's. The message quotes
    /// at most its first 32 characters.
    #[error(
        "invalid user option name {:?}: 1 to {max} letters, digits, - or _ after the @",
        excerpt(.0),
        max = MAX_USER_OPTION_NAME
    )]
    UserName(String),
    /// The value given for the option of this name is longer than 1024 bytes.
    #[error("the value of {0} is longer than {max} bytes", max = MAX_FORMAT_BYTES)]
    TooLong(String),
    /// The session holds 256 user options of its own already.
    #[error("a session holds at most {max} user options", max = MAX_USER_OPTIONS)]
    TooMany,
}

/// Checks that a session's option `name` may be set to `value`, or unset when
/// it is `None`, as far as that can be told without the session: the name,
/// then the value's length.
///
/// # Errors
///
/// [`OptionError::NotSettable`] or [`OptionError::UserName`] for the name,
/// [`OptionError::TooLong`] for the value.
pub(crate) fn check_option(name: &str, value: Option<&str>) -> Result<(), OptionError> {
    user_name(name)?;
    if value.is_some_and(|value| value.len() > MAX_FORMAT_BYTES) {
        return Err(OptionError::TooLong(name.to_owned()));
    }
    Ok(())
}

/// The user option that `name` means: `name` without its `@`.
fn user_name(name: &str) -> Result<&str, OptionError> {
    let user = name
        .strip_prefix('@')
        .ok_or_else(|| OptionError::NotSettable(name.to_owned()))?;
    if !is_user_option_name(user) {
        return Err(OptionError::UserName(name.to_owned()));
    }
    Ok(user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_cannot_be_set_say_why() {
        let long = format!("@{}", "n".repeat(65));
        let cut = format!("{:?}", format!("@{}…", "n".repeat(31)));
        let rule = "1 to 64 letters, digits, - or _ after the @";
        let cases = [
            (
                "status-left",
                r#"set-option cannot set "status-left" (a user option is written @name)"#
                    .to_owned(),
            ),
            (
                "picker",
                r#"set-option cannot set "picker" (a user option is written @name)"#.to_owned(),
            ),
            (
                "",
                r#"set-option cannot set "" (a user option is written @name)"#.to_owned(),
            ),
            ("@", format!(r#"invalid user option name "@": {rule}"#)),
            (
                "@a.b",
                format!(r#"invalid user option name "@a.b": {rule}"#),
            ),
            (
                long.as_str(),
                format!("invalid user option name {cut}: {rule}"),
            ),
        ];
        for (name, message) in cases {
            let mut options = SessionOptions::default();
            assert_eq!(
                options.set(name, "1".into()).unwrap_err().to_string(),
                message
            );
            assert_eq!(options.unset(name).unwrap_err().to_string(), message);
            assert_eq!(check_option(name, None).unwrap_err().to_string(), message);
            assert!(options.user().is_empty());
        }
    }

    #[test]
    fn values_and_their_number_are_bounded() {
        let mut options = SessionOptions::default();
        options.set("@x", "v".repeat(1024)).unwrap();
        let long = options.set("@x", "w".repeat(1025)).unwrap_err();
        assert_eq!(
            long.to_string(),
            "the value of @x is longer than 1024 bytes"
        );
        assert_eq!(options.user()["x"], "v".repeat(1024));
        for n in 1..256 {
            options.set(&format!("@o{n}"), String::new()).unwrap();
        }
        let more = options.set("@more", String::new()).unwrap_err();
        assert_eq!(more.to_string(), "a session holds at most 256 user options");
        options.set("@x", "replaced".into()).unwrap();
        options.unset("@x").unwrap();
        options.unset("@x").unwrap();
        options.set("@more", String::new()).unwrap();
        assert_eq!(options.user().len(), 256);
    }
}
