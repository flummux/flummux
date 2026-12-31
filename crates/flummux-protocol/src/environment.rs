//! The environment variables that a session takes from its clients.

use std::ffi::{OsStr, OsString};

use serde::{Deserialize, Serialize};

/// The variables' names. A [`ClientEnvironment`] holds its values in this
/// order, so the order is part of the wire format.
const NAMES: [&str; 5] = [
    "SSH_AUTH_SOCK",
    "SSH_CONNECTION",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
];

/// The environment variables that a session takes from its clients, as one
/// client has them: `SSH_AUTH_SOCK`, `SSH_CONNECTION`, `DISPLAY`,
/// `WAYLAND_DISPLAY` and `XAUTHORITY`. Only the values are sent, so a peer
/// cannot name any other variable. The default is a client that has none of
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientEnvironment([Option<OsString>; NAMES.len()]);

impl ClientEnvironment {
    /// The variables as `lookup`, such as [`std::env::var_os`], gives them.
    pub fn read(lookup: impl Fn(&'static str) -> Option<OsString>) -> ClientEnvironment {
        ClientEnvironment(NAMES.map(lookup))
    }

    /// Each variable's name with its value, `None` for one that the client
    /// does not have.
    pub fn vars(&self) -> impl Iterator<Item = (&'static str, Option<&OsStr>)> {
        NAMES.into_iter().zip(self.0.iter().map(Option::as_deref))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    use super::*;

    /// A client with an agent, an empty `DISPLAY` and an `XAUTHORITY` that is
    /// not UTF-8.
    fn client() -> ClientEnvironment {
        ClientEnvironment::read(|name| match name {
            "SSH_AUTH_SOCK" => Some("a".into()),
            "DISPLAY" => Some(OsString::new()),
            "XAUTHORITY" => Some(OsString::from_vec(vec![0xff])),
            _ => None,
        })
    }

    #[test]
    fn each_variable_keeps_its_value_or_its_absence() {
        let expected = [
            ("SSH_AUTH_SOCK", Some(OsStr::new("a"))),
            ("SSH_CONNECTION", None),
            ("DISPLAY", Some(OsStr::new(""))),
            ("WAYLAND_DISPLAY", None),
            ("XAUTHORITY", Some(OsStr::from_bytes(&[0xff]))),
        ];
        assert!(client().vars().eq(expected));
    }

    #[test]
    fn encoding_is_frozen() {
        let bytes = postcard::to_stdvec(&client()).unwrap();
        let expected = [
            0x01, 0x00, 0x01, b'a', 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0xff,
        ];
        assert_eq!(bytes, expected);
        assert_eq!(
            postcard::from_bytes::<ClientEnvironment>(&bytes).unwrap(),
            client()
        );
    }
}
