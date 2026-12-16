//! The options a session holds of its own, over those of the configuration.

use std::collections::BTreeMap;

use flummux_protocol::excerpt;

use crate::command::Actor;
use crate::format::{
    MAX_FORMAT_BYTES, MAX_USER_OPTION_NAME, MAX_USER_OPTIONS, is_user_option_name,
};

/// The option that ends a session once no client shows it, `on` or `off`.
const DESTROY_UNATTACHED: &str = "destroy-unattached";

/// One session's own options. They belong to the session, not to the
/// configuration, and go when it does.
#[derive(Debug, Default)]
pub(crate) struct SessionOptions {
    /// The values of its user options, by name without the `@`.
    user: BTreeMap<String, String>,
    /// Who turned `destroy-unattached` on last; `None` while it is off.
    destroy_unattached: Option<Actor>,
}

impl SessionOptions {
    /// The values of its user options, by name without the `@`.
    pub(crate) fn user(&self) -> &BTreeMap<String, String> {
        &self.user
    }

    /// Who turned `destroy-unattached` on last; `None` while it is off.
    pub(crate) fn destroy_unattached(&self) -> Option<Actor> {
        self.destroy_unattached
    }

    /// Sets the option `name` to `value` for `by`. A user option's name is
    /// written with its `@`.
    ///
    /// # Errors
    ///
    /// What [`check_option`] refuses, and [`OptionError::TooMany`] for a user
    /// option not set yet when the session holds as many as it may.
    pub(crate) fn set(&mut self, name: &str, value: String, by: Actor) -> Result<(), OptionError> {
        check_option(name, Some(&value))?;
        match named(name)? {
            Named::DestroyUnattached => {
                self.destroy_unattached = on_or_off(&value)?.then_some(by);
            }
            Named::User(user) => {
                if !self.user.contains_key(user) && self.user.len() >= MAX_USER_OPTIONS {
                    return Err(OptionError::TooMany);
                }
                self.user.insert(user.to_owned(), value);
            }
        }
        Ok(())
    }

    /// Returns the option `name` to its default, if it is set: a user option,
    /// written with its `@`, is removed, and `destroy-unattached` is off.
    ///
    /// # Errors
    ///
    /// What [`check_option`] refuses of a name.
    pub(crate) fn unset(&mut self, name: &str) -> Result<(), OptionError> {
        match named(name)? {
            Named::DestroyUnattached => self.destroy_unattached = None,
            Named::User(user) => {
                self.user.remove(user);
            }
        }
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
    /// The value given for `destroy-unattached` is neither `on` nor `off`. The
    /// message quotes at most its first 32 characters.
    #[error("destroy-unattached must be on or off, not {:?}", excerpt(.0))]
    NotOnOrOff(String),
}

/// Checks that a session's option `name` may be set to `value`, or unset when
/// it is `None`, as far as that can be told without the session: the name,
/// then the value.
///
/// # Errors
///
/// [`OptionError::NotSettable`] or [`OptionError::UserName`] for the name,
/// [`OptionError::NotOnOrOff`] or [`OptionError::TooLong`] for the value.
pub(crate) fn check_option(name: &str, value: Option<&str>) -> Result<(), OptionError> {
    match (named(name)?, value) {
        (Named::DestroyUnattached, Some(value)) => on_or_off(value).map(drop),
        (Named::User(_), Some(value)) if value.len() > MAX_FORMAT_BYTES => {
            Err(OptionError::TooLong(name.to_owned()))
        }
        _ => Ok(()),
    }
}

/// Whether setting the option `name` to `value`, or unsetting it when it is
/// `None`, turns `destroy-unattached` on.
pub(crate) fn turns_on_destroy_unattached(name: &str, value: Option<&str>) -> bool {
    name == DESTROY_UNATTACHED && value.is_some_and(|value| on_or_off(value) == Ok(true))
}

/// An option a session can have of its own.
enum Named<'a> {
    /// `destroy-unattached`.
    DestroyUnattached,
    /// The user option of this name, without its `@`.
    User(&'a str),
}

/// The option that `name` means.
fn named(name: &str) -> Result<Named<'_>, OptionError> {
    if name == DESTROY_UNATTACHED {
        return Ok(Named::DestroyUnattached);
    }
    let user = name
        .strip_prefix('@')
        .ok_or_else(|| OptionError::NotSettable(name.to_owned()))?;
    if !is_user_option_name(user) {
        return Err(OptionError::UserName(name.to_owned()));
    }
    Ok(Named::User(user))
}

/// Whether `value` is `on` rather than `off`.
fn on_or_off(value: &str) -> Result<bool, OptionError> {
    match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(OptionError::NotOnOrOff(value.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AgentId, ClientId};

    fn person() -> Actor {
        Actor::Human {
            client: ClientId(1),
        }
    }

    #[test]
    fn destroy_unattached_is_on_off_or_unset() {
        let agent = Actor::Agent {
            id: AgentId(7),
            origin_pane: None,
        };
        let name = "destroy-unattached";
        let mut options = SessionOptions::default();
        assert_eq!(options.destroy_unattached(), None);
        options.set(name, "on".into(), agent).unwrap();
        assert_eq!(options.destroy_unattached(), Some(agent));
        options.set(name, "on".into(), person()).unwrap();
        let last = options.destroy_unattached();
        assert_eq!(last, Some(person()), "the last to set it");
        options.set(name, "off".into(), agent).unwrap();
        assert_eq!(options.destroy_unattached(), None);
        options.set(name, "on".into(), person()).unwrap();
        for _ in 0..2 {
            options.unset(name).unwrap();
            assert_eq!(options.destroy_unattached(), None);
        }
        assert!(options.user().is_empty());
    }

    #[test]
    fn destroy_unattached_takes_no_other_value() {
        let name = "destroy-unattached";
        let long = "v".repeat(1025);
        let cut = format!("{}…", "v".repeat(32));
        for (value, quoted) in [
            ("yes", "yes"),
            ("1", "1"),
            ("ON", "ON"),
            ("", ""),
            ("keep-last", "keep-last"),
            ("keep-group", "keep-group"),
            (long.as_str(), cut.as_str()),
        ] {
            let mut options = SessionOptions::default();
            options.set(name, "on".into(), person()).unwrap();
            let refused = options.set(name, value.into(), person()).unwrap_err();
            let message = format!("destroy-unattached must be on or off, not {quoted:?}");
            assert_eq!(refused.to_string(), message);
            assert_eq!(check_option(name, Some(value)), Err(refused));
            assert_eq!(options.destroy_unattached(), Some(person()), "unchanged");
        }
    }

    #[test]
    fn a_user_option_may_share_its_name() {
        let mut options = SessionOptions::default();
        options
            .set("@destroy-unattached", "yes".into(), person())
            .unwrap();
        assert_eq!(options.user()["destroy-unattached"], "yes");
        assert_eq!(options.destroy_unattached(), None);
    }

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
                options
                    .set(name, "1".into(), person())
                    .unwrap_err()
                    .to_string(),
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
        options.set("@x", "v".repeat(1024), person()).unwrap();
        let long = options.set("@x", "w".repeat(1025), person()).unwrap_err();
        assert_eq!(
            long.to_string(),
            "the value of @x is longer than 1024 bytes"
        );
        assert_eq!(options.user()["x"], "v".repeat(1024));
        for n in 1..256 {
            options
                .set(&format!("@o{n}"), String::new(), person())
                .unwrap();
        }
        let more = options.set("@more", String::new(), person()).unwrap_err();
        assert_eq!(more.to_string(), "a session holds at most 256 user options");
        options
            .set("destroy-unattached", "on".into(), person())
            .unwrap();
        options.set("@x", "replaced".into(), person()).unwrap();
        options.unset("@x").unwrap();
        options.unset("@x").unwrap();
        options.set("@more", String::new(), person()).unwrap();
        assert_eq!(options.user().len(), 256);
    }
}
