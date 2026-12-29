//! The `-t` value of a command line: the session, window or pane it names.
//!
//! A session target is its id, `$N`, or its name, `NAME`, or `=NAME` for a
//! name that starts with `$` or `=`. Names match exactly, with no prefix or
//! pattern matching. A window target is its id, `@N`, or `[SESSION]:INDEX`,
//! or a session target for that session's active window. A pane target is
//! its id, `%N`, or a window target for that window's active pane. A window
//! or pane target with no `:` is first a window index of the current
//! session, then a session, as in tmux. In a window target, `=NAME` is also
//! needed for a name that starts with `@`, and in a pane target for a name
//! that starts with `@` or `%`. The window target of `new-window` names a
//! place, which need not have a window ([`WindowRef::place`]). Parsing a
//! target reads only its text, and resolving one only reads the state: neither
//! changes anything.

use std::collections::BTreeMap;
use std::str::FromStr;

use crate::command::CommandError;
use crate::model::{Focus, PaneId, Session, SessionId, Window, WindowId};

/// The sessions a target is resolved against.
type Sessions = BTreeMap<SessionId, Session>;

/// The longest target, in bytes. A session name is at most 64 bytes, so
/// every valid target fits.
pub(crate) const MAX_TARGET_BYTES: usize = 128;

/// Why a target's text names nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    /// The target, or the name after its `=`, is empty.
    #[error("empty target")]
    Empty,
    /// The target is longer than `MAX_TARGET_BYTES`; it is this many.
    #[error("target too long: {} bytes, at most {}", .0, MAX_TARGET_BYTES)]
    TooLong(usize),
    /// An id's sign is not followed by decimal digits that fit a `u32`.
    #[error("invalid id in target {0:?}")]
    BadId(String),
    /// The window index after a `:` is not decimal digits that fit a `u32`.
    #[error("invalid window index in target {0:?}")]
    BadIndex(String),
}

/// A session, as a target names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionRef {
    /// The session with this id: `$N`.
    Id(SessionId),
    /// The session with exactly this name: `NAME` or `=NAME`.
    Name(String),
}

impl FromStr for SessionRef {
    type Err = TargetError;

    fn from_str(text: &str) -> Result<SessionRef, TargetError> {
        parse(
            text,
            '$',
            |n| SessionRef::Id(SessionId(n)),
            |text| {
                let name = text.strip_prefix('=').unwrap_or(text);
                if name.is_empty() {
                    return Err(TargetError::Empty);
                }
                Ok(SessionRef::Name(name.to_owned()))
            },
        )
    }
}

impl SessionRef {
    /// The id of the session this names in `sessions`.
    ///
    /// # Errors
    ///
    /// [`CommandError::UnknownSession`] for an id no session has, and
    /// [`CommandError::SessionNotFound`] for a name no session has.
    pub(crate) fn resolve(&self, sessions: &Sessions) -> Result<SessionId, CommandError> {
        match self {
            SessionRef::Id(id) if sessions.contains_key(id) => Ok(*id),
            SessionRef::Id(id) => Err(CommandError::UnknownSession(*id)),
            SessionRef::Name(name) => sessions
                .values()
                .find(|s| s.name == *name)
                .map(|s| s.id)
                .ok_or_else(|| CommandError::SessionNotFound(name.clone())),
        }
    }

    /// Where this session's active window and pane are in `sessions`.
    ///
    /// # Errors
    ///
    /// The errors of [`SessionRef::resolve`].
    pub(crate) fn focus(&self, sessions: &Sessions) -> Result<Focus, CommandError> {
        let id = self.resolve(sessions)?;
        active(sessions.get(&id).ok_or(CommandError::UnknownSession(id))?)
    }
}

/// A window, as a target names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WindowRef {
    /// The window with this id: `@N`.
    Id(WindowId),
    /// A window of a session: `[SESSION]:[=][INDEX]`.
    In {
        /// The session; the current one when `None`.
        session: Option<SessionRef>,
        /// The window's index; the session's active window when `None`.
        index: Option<u32>,
    },
    /// A target with no `:`: the current session's window with `index`, if
    /// the target is a number and there is one, else the active window of
    /// `session`.
    Bare {
        /// The number the target spells, after one leading `=`, if it does.
        index: Option<u32>,
        /// The session the whole target names.
        session: SessionRef,
    },
}

impl FromStr for WindowRef {
    type Err = TargetError;

    fn from_str(text: &str) -> Result<WindowRef, TargetError> {
        parse(text, '@', |n| WindowRef::Id(WindowId(n)), window_of_session)
    }
}

/// The window target `text` is when it is not a window id.
fn window_of_session(text: &str) -> Result<WindowRef, TargetError> {
    let Some((session, index)) = text.split_once(':') else {
        return Ok(WindowRef::Bare {
            index: decimal(text.strip_prefix('=').unwrap_or(text)),
            session: text.parse()?,
        });
    };
    let session = match session {
        "" => None,
        session => Some(session.parse()?),
    };
    let index = match index {
        "" => None,
        index => Some(
            decimal(index.strip_prefix('=').unwrap_or(index))
                .ok_or_else(|| TargetError::BadIndex(text.to_owned()))?,
        ),
    };
    Ok(WindowRef::In { session, index })
}

impl WindowRef {
    /// Where this window target points in `sessions`, when the command runs
    /// in the session `current`: the window and its active pane.
    ///
    /// # Errors
    ///
    /// [`CommandError::WindowNotFound`] for an id no window has,
    /// [`CommandError::WindowIndexNotFound`] for an index the session has no
    /// window at, and the session's error for a session that does not exist.
    pub(crate) fn resolve(
        &self,
        sessions: &Sessions,
        current: SessionId,
    ) -> Result<Focus, CommandError> {
        match self {
            WindowRef::Id(id) => find(sessions, |window| {
                (window.id == *id).then_some(window.active)
            })
            .ok_or(CommandError::WindowNotFound(*id)),
            WindowRef::In { session, index } => {
                let id = session
                    .as_ref()
                    .map_or(Ok(current), |session| session.resolve(sessions))?;
                let session = sessions.get(&id).ok_or(CommandError::UnknownSession(id))?;
                match index {
                    Some(index) => {
                        at_index(session, *index).ok_or(CommandError::WindowIndexNotFound(*index))
                    }
                    None => active(session),
                }
            }
            WindowRef::Bare { index, session } => {
                let indexed = index.and_then(|index| at_index(sessions.get(&current)?, index));
                if let Some(found) = indexed {
                    return Ok(found);
                }
                session
                    .focus(sessions)
                    .map_err(|err| index.map_or(err, CommandError::WindowIndexNotFound))
            }
        }
    }

    /// Where this target says a new window goes, when the command runs in the
    /// session `current`: the session, as the focus on its active window and
    /// pane, and the index named, if one is, whether or not a window has it.
    /// A bare number is always an index of `current`, and a window's id is
    /// that window's own place.
    ///
    /// # Errors
    ///
    /// [`CommandError::WindowNotFound`] for an id no window has, and the
    /// session's error for a session that does not exist.
    pub(crate) fn place(
        &self,
        sessions: &Sessions,
        current: SessionId,
    ) -> Result<(Focus, Option<u32>), CommandError> {
        let (id, index) = match self {
            WindowRef::Id(id) => sessions
                .values()
                .find_map(|session| Some((session.id, Some(session.windows.get(id)?.index))))
                .ok_or(CommandError::WindowNotFound(*id))?,
            WindowRef::In {
                session: None,
                index,
            }
            | WindowRef::Bare {
                index: index @ Some(_),
                ..
            } => (current, *index),
            WindowRef::In {
                session: Some(session),
                index,
            }
            | WindowRef::Bare { index, session } => (session.resolve(sessions)?, *index),
        };
        let session = sessions.get(&id).ok_or(CommandError::UnknownSession(id))?;
        Ok((active(session)?, index))
    }
}

/// A pane, as a target names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaneRef {
    /// The pane with this id: `%N`.
    Id(PaneId),
    /// The active pane of the window this window target names.
    Window(WindowRef),
}

impl FromStr for PaneRef {
    type Err = TargetError;

    fn from_str(text: &str) -> Result<PaneRef, TargetError> {
        parse(
            text,
            '%',
            |n| PaneRef::Id(PaneId(n)),
            |text| Ok(PaneRef::Window(text.parse()?)),
        )
    }
}

impl PaneRef {
    /// Where this pane target points in `sessions`, when the command runs in
    /// the session `current`: the pane, its window and its session.
    ///
    /// # Errors
    ///
    /// [`CommandError::PaneNotFound`] for an id no pane has, and the window
    /// target's errors for a window target.
    pub(crate) fn resolve(
        &self,
        sessions: &Sessions,
        current: SessionId,
    ) -> Result<Focus, CommandError> {
        match self {
            PaneRef::Id(pane) => find(sessions, |window| {
                window.panes.contains_key(pane).then_some(*pane)
            })
            .ok_or(CommandError::PaneNotFound(*pane)),
            PaneRef::Window(window) => window.resolve(sessions, current),
        }
    }
}

/// The target of a binding (`Binding::target`), by the kind of object it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindingTarget<'b> {
    /// A pane.
    Pane(&'b PaneRef),
    /// A window.
    Window(&'b WindowRef),
    /// A session.
    Session(&'b SessionRef),
}

/// The focus on `window` of `session`: its active pane.
fn focus(session: &Session, window: &Window) -> Focus {
    Focus {
        session: session.id,
        window: window.id,
        pane: window.active,
    }
}

/// The focus on the window of `session` with `index`, if it has one.
fn at_index(session: &Session, index: u32) -> Option<Focus> {
    let window = session.windows.values().find(|w| w.index == index)?;
    Some(focus(session, window))
}

/// The focus on the active window of `session`.
fn active(session: &Session) -> Result<Focus, CommandError> {
    let window = session
        .active_window()
        .ok_or(CommandError::WindowNotFound(session.active))?;
    Ok(focus(session, window))
}

/// The focus on the first pane of `sessions` that `pane_of` picks out of its
/// window, if it picks one.
fn find(sessions: &Sessions, pane_of: impl Fn(&Window) -> Option<PaneId>) -> Option<Focus> {
    sessions.values().find_map(|session| {
        session.windows.values().find_map(|window| {
            Some(Focus {
                session: session.id,
                window: window.id,
                pane: pane_of(window)?,
            })
        })
    })
}

/// Parses `text` as a target that is `sign` followed by an id, made into a
/// target by `id`, or else one of the forms `other` parses. A target longer
/// than [`MAX_TARGET_BYTES`] is refused before any of it is read or copied.
fn parse<T>(
    text: &str,
    sign: char,
    id: impl FnOnce(u32) -> T,
    other: impl FnOnce(&str) -> Result<T, TargetError>,
) -> Result<T, TargetError> {
    if text.len() > MAX_TARGET_BYTES {
        return Err(TargetError::TooLong(text.len()));
    }
    match text.strip_prefix(sign) {
        Some(digits) => decimal(digits)
            .map(id)
            .ok_or_else(|| TargetError::BadId(text.to_owned())),
        None => other(text),
    }
}

/// The number `digits` spells, when it is only ASCII decimal digits and fits
/// a `u32` (`u32::from_str` alone accepts a leading `+`).
pub(crate) fn decimal(digits: &str) -> Option<u32> {
    let all_digits = digits.bytes().all(|b| b.is_ascii_digit());
    all_digits.then(|| digits.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::super::lex::tests::every_string;
    use super::*;

    #[test]
    fn session_targets_parse() {
        let name = |text: &str| Ok(SessionRef::Name(text.to_owned()));
        let long = "a".repeat(MAX_TARGET_BYTES + 1);
        let longest = "a".repeat(MAX_TARGET_BYTES);
        assert_parse(vec![
            ("$0", Ok(SessionRef::Id(SessionId(0)))),
            ("$4294967295", Ok(SessionRef::Id(SessionId(u32::MAX)))),
            ("$4294967296", bad_id("$4294967296")),
            ("$", bad_id("$")),
            ("$x", bad_id("$x")),
            ("$+3", bad_id("$+3")),
            ("$-1", bad_id("$-1")),
            ("work", name("work")),
            ("=work", name("work")),
            ("=$1", name("$1")),
            ("==x", name("=x")),
            ("3", name("3")),
            ("%x", name("%x")),
            ("@1", name("@1")),
            ("", Err(TargetError::Empty)),
            ("=", Err(TargetError::Empty)),
            (&long, Err(TargetError::TooLong(129))),
            (&longest, name(&longest)),
        ]);
    }

    /// Asserts that each text parses as its expected value.
    fn assert_parse<T>(cases: Vec<(&str, Result<T, TargetError>)>)
    where
        T: FromStr<Err = TargetError> + PartialEq + std::fmt::Debug,
    {
        for (text, expected) in cases {
            assert_eq!(text.parse::<T>(), expected, "{text:?}");
        }
    }

    /// The error for the bad id `text`.
    fn bad_id<T>(text: &str) -> Result<T, TargetError> {
        Err(TargetError::BadId(text.to_owned()))
    }

    /// The window target `[SESSION]:[INDEX]`.
    fn within(session: Option<SessionRef>, index: Option<u32>) -> WindowRef {
        WindowRef::In { session, index }
    }

    /// A window target with no `:`.
    fn bare(index: Option<u32>, session: SessionRef) -> WindowRef {
        WindowRef::Bare { index, session }
    }

    #[test]
    fn window_targets_parse() {
        let name = |text: &str| SessionRef::Name(text.to_owned());
        let bad_index = |text: &str| Err(TargetError::BadIndex(text.to_owned()));
        assert_parse(vec![
            ("@3", Ok(WindowRef::Id(WindowId(3)))),
            ("@", bad_id("@")),
            ("@x", bad_id("@x")),
            ("=@x", Ok(bare(None, name("@x")))),
            ("@4294967296", bad_id("@4294967296")),
            (":3", Ok(within(None, Some(3)))),
            (":=3", Ok(within(None, Some(3)))),
            (":", Ok(within(None, None))),
            ("work:2", Ok(within(Some(name("work")), Some(2)))),
            ("$1:", Ok(within(Some(SessionRef::Id(SessionId(1))), None))),
            ("=a:0", Ok(within(Some(name("a")), Some(0)))),
            (":x", bad_index(":x")),
            (":.+", bad_index(":.+")),
            (":=", bad_index(":=")),
            ("a:b:c", bad_index("a:b:c")),
            (":4294967296", bad_index(":4294967296")),
            ("3", Ok(bare(Some(3), name("3")))),
            ("=3", Ok(bare(Some(3), name("3")))),
            ("work", Ok(bare(None, name("work")))),
            ("$2", Ok(bare(None, SessionRef::Id(SessionId(2))))),
            ("%3", Ok(bare(None, name("%3")))),
            ("99999999999", Ok(bare(None, name("99999999999")))),
            ("$x:1", bad_id("$x")),
            ("", Err(TargetError::Empty)),
        ]);
    }

    #[test]
    fn pane_targets_parse() {
        assert_parse(vec![
            ("%0", Ok(PaneRef::Id(PaneId(0)))),
            ("%", bad_id("%")),
            ("%x", bad_id("%x")),
            ("%-1", bad_id("%-1")),
            ("@2", Ok(PaneRef::Window(WindowRef::Id(WindowId(2))))),
            ("@x", bad_id("@x")),
            (
                "=@x",
                Ok(PaneRef::Window(bare(None, SessionRef::Name("@x".into())))),
            ),
            (":1", Ok(PaneRef::Window(within(None, Some(1))))),
            (
                "=%x",
                Ok(PaneRef::Window(bare(None, SessionRef::Name("%x".into())))),
            ),
        ]);
    }

    #[test]
    fn every_target_is_bounded() {
        let too_long = Some(TargetError::TooLong(129));
        for text in ["a", "$", "@", "%", ":"].map(|c| c.repeat(129)) {
            assert_eq!(text.parse::<SessionRef>().err(), too_long, "{text:?}");
            assert_eq!(text.parse::<WindowRef>().err(), too_long, "{text:?}");
            assert_eq!(text.parse::<PaneRef>().err(), too_long, "{text:?}");
        }
    }

    #[test]
    fn target_errors_read_well() {
        assert_eq!(
            TargetError::BadIndex(":x".into()).to_string(),
            "invalid window index in target \":x\""
        );
        assert_eq!(
            TargetError::BadId("$x".into()).to_string(),
            "invalid id in target \"$x\""
        );
        assert_eq!(TargetError::Empty.to_string(), "empty target");
        assert_eq!(
            TargetError::TooLong(129).to_string(),
            "target too long: 129 bytes, at most 128"
        );
    }

    /// Every string of up to four characters over an alphabet of target
    /// syntax, digits, letters and a multibyte character, then a few long
    /// ones.
    fn short_strings() -> impl Iterator<Item = String> {
        const ALPHABET: [char; 12] = ['$', '@', '%', '=', ':', '.', '0', '9', 'a', '-', '+', 'é'];
        every_string(&ALPHABET, 4).chain([
            "9".repeat(200),
            format!("${}", "9".repeat(20)),
            "é".repeat(70),
            "a".repeat(1 << 20),
        ])
    }

    #[test]
    fn no_string_panics_the_parser() {
        let mut count = 0;
        for text in short_strings() {
            if let Ok(SessionRef::Name(name)) = text.parse() {
                assert!(!name.is_empty() && name.len() <= MAX_TARGET_BYTES);
            }
            let window = text.parse::<WindowRef>();
            let pane = text.parse::<PaneRef>();
            if !text.starts_with('%') {
                assert_eq!(pane, window.map(PaneRef::Window), "{text:?}");
            }
            count += 1;
        }
        assert_eq!(count, 1 + 12 + 144 + 1728 + 20736 + 4);
    }
}
