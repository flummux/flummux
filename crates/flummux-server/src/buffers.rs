//! Paste buffers: the text a person or an agent copied, kept by the server.
//!
//! The store is server-wide, as tmux's is. A buffer is automatic, named
//! `bufferN` by the store and bounded in number by `buffer-limit`, or named
//! by whoever wrote it. Buffers are ordered by their last write, newest
//! first, and a command that names no buffer uses the newest automatic one.

use std::borrow::Cow;

use flummux_protocol::excerpt;

use crate::model::{AgentId, caret_letter};
use crate::state::is_safe_name;

/// The most text one buffer holds, in bytes.
pub(crate) const MAX_BUFFER_BYTES: usize = 1_048_576;

/// The most explicitly named buffers the store keeps.
pub(crate) const MAX_NAMED_BUFFERS: usize = 256;

/// The most named buffers one agent may hold as their writer: a quarter of
/// [`MAX_NAMED_BUFFERS`], so that no agent can take every name from people
/// and other agents.
pub(crate) const MAX_AGENT_NAMED_BUFFERS: usize = MAX_NAMED_BUFFERS / 4;

/// The named buffers kept for people: however many agents have connected,
/// they may not write these.
pub(crate) const NAMED_BUFFERS_KEPT_FOR_PEOPLE: usize = MAX_NAMED_BUFFERS / 4;

/// The most named buffers that agents may hold together, counted over every
/// agent that wrote one, whether or not it is still connected.
pub(crate) const MAX_AGENTS_NAMED_BUFFERS: usize =
    MAX_NAMED_BUFFERS - NAMED_BUFFERS_KEPT_FOR_PEOPLE;

/// What a paste types for each linefeed unless told otherwise: a carriage
/// return, the Enter key, as tmux does.
pub(crate) const PASTE_SEPARATOR: &str = "\r";

/// What a terminal in bracketed paste mode expects before a paste.
const PASTE_START: &[u8] = b"\x1b[200~";

/// What a terminal in bracketed paste mode expects after a paste.
const PASTE_END: &[u8] = b"\x1b[201~";

/// One paste buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Buffer {
    /// Its name, unique in the store.
    pub(crate) name: String,
    /// Its text, at most [`MAX_BUFFER_BYTES`] bytes.
    pub(crate) text: String,
    /// The agent that holds it as its writer, or `None` when none does: a
    /// person or a pane's program wrote it, or it was last appended to or
    /// renamed by someone other than its writer (see [`Buffers`]). By
    /// default an agent may read and change only the buffers it holds.
    pub(crate) writer: Option<AgentId>,
    /// Whether an agent wrote its text last, so that the named buffers
    /// agents may hold together count it. It stays when that agent
    /// disconnects, or another agent's append leaves it with no writer, and
    /// goes when a person writes it.
    by_agent: bool,
    /// Whether the store named it, so that `buffer-limit` counts it.
    pub(crate) automatic: bool,
    /// What tells it from every other buffer the store has held: never
    /// reused, kept through a rename and a rewrite of its text.
    pub(crate) serial: u64,
}

impl Buffer {
    /// What the named-buffer limits count of it: nothing for an automatic
    /// buffer.
    fn holding(&self) -> Option<Holding> {
        (!self.automatic).then_some(Holding {
            writer: self.writer,
            by_agent: self.by_agent,
        })
    }
}

/// A named buffer as the named-buffer limits count it.
#[derive(Debug, Clone, Copy)]
struct Holding {
    /// The agent that holds it, if one does.
    writer: Option<AgentId>,
    /// Whether it counts among the named buffers agents hold together.
    by_agent: bool,
}

/// The server's paste buffers.
///
/// A buffer belongs to whoever last acted to keep it. Writing its text
/// makes it the writer's, an append by anyone but its writer leaves it
/// with no writer, and a person's rename, even to the name it has, makes
/// it the person's. Each of these by a person (its text, an append, naming
/// or renaming it) clears both its writer and its mark as written by an
/// agent. Empty text is no write: setting or appending it changes nothing,
/// the buffer's writer included. The one writer decides
/// both what the agent policy calls an agent's own and what the
/// named-buffer limits count, so a buffer a person adopts is no longer
/// readable or writable by the agent as its own. The invariant this keeps:
/// a person's write never raises any count of named buffers agents hold,
/// and no write raises a count past its bound, so with every count within
/// its bound at the start, agents hold at most [`MAX_AGENT_NAMED_BUFFERS`]
/// each and [`MAX_AGENTS_NAMED_BUFFERS`] together, and people can always
/// use the [`NAMED_BUFFERS_KEPT_FOR_PEOPLE`] others.
#[derive(Debug, Default)]
pub(crate) struct Buffers {
    /// Every buffer, newest first.
    list: Vec<Buffer>,
    /// The number the next automatic name tries first.
    next_auto: u64,
    /// The serial the next new buffer gets.
    next_serial: u64,
}

/// Why a paste buffer operation failed. A failed operation changes nothing.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BufferError {
    /// No buffer was named and there is no automatic buffer.
    #[error("no buffer")]
    NoBuffer,
    /// No buffer has this name. The message quotes at most its first 32
    /// characters.
    #[error("unknown buffer: {}", excerpt(.0))]
    Unknown(String),
    /// The name breaks the rules a window name follows: 1 to 64 bytes, and
    /// no control, bidi or zero-width character. The message quotes at most
    /// its first 32 characters.
    #[error("invalid buffer name: {:?}", excerpt(.0))]
    InvalidName(String),
    /// The write would leave a buffer holding this many bytes, more than the
    /// 1 MiB a buffer may hold.
    #[error("buffer too large: {0} bytes, at most {max}", max = MAX_BUFFER_BYTES)]
    TooLarge(usize),
    /// The 256 named buffers there may be exist already.
    #[error(
        "too many named buffers: at most {max}; delete one with delete-buffer",
        max = MAX_NAMED_BUFFERS
    )]
    TooManyNamed,
    /// An agent's write would leave one agent holding more than the 64 named
    /// buffers one agent may hold.
    #[error(
        "too many named buffers for one agent: an agent may hold at most {max}; delete one with delete-buffer",
        max = MAX_AGENT_NAMED_BUFFERS
    )]
    TooManyNamedForAgent,
    /// An agent's write would leave more than the 192 named buffers that
    /// agents may hold together.
    #[error(
        "too many named buffers written by agents: agents may hold at most {max}, the other {kept} are kept for people; delete one with delete-buffer",
        max = MAX_AGENTS_NAMED_BUFFERS,
        kept = NAMED_BUFFERS_KEPT_FOR_PEOPLE
    )]
    TooManyNamedForAgents,
}

impl Buffers {
    /// Adds `text` as the newest buffer, an automatic one, and returns its
    /// name. The oldest automatic buffers are deleted first so that at most
    /// `limit` remain with it. Empty text adds nothing and returns `None`.
    pub(crate) fn add(
        &mut self,
        text: String,
        writer: Option<AgentId>,
        limit: usize,
    ) -> Result<Option<String>, BufferError> {
        if text.is_empty() {
            return Ok(None);
        }
        check_size(text.len())?;
        self.keep_automatic(limit.saturating_sub(1));
        let name = self.next_name();
        let serial = self.next_serial();
        self.list.insert(
            0,
            Buffer {
                name: name.clone(),
                text,
                writer,
                by_agent: writer.is_some(),
                automatic: true,
                serial,
            },
        );
        Ok(Some(name))
    }

    /// Replaces the text of the buffer called `name`, or creates a named
    /// buffer `name`, and makes it the newest. `writer` becomes its writer;
    /// a replaced automatic buffer stays automatic. It fails, changing
    /// nothing, when it would break a named-buffer limit
    /// ([`Buffers::check_room`]).
    pub(crate) fn set(
        &mut self,
        name: &str,
        text: String,
        writer: Option<AgentId>,
    ) -> Result<(), BufferError> {
        check_name(name)?;
        check_size(text.len())?;
        let at = self.position(name);
        let automatic = at.is_some_and(|at| self.list[at].automatic);
        let by_agent = writer.is_some();
        let new = (!automatic).then_some(Holding { writer, by_agent });
        self.check_room(at.as_slice(), new, writer)?;
        let serial = match at {
            Some(at) => self.list.remove(at).serial,
            None => self.next_serial(),
        };
        self.list.insert(
            0,
            Buffer {
                name: name.to_owned(),
                text,
                writer,
                by_agent,
                automatic,
                serial,
            },
        );
        Ok(())
    }

    /// Appends `text` to the buffer called `name`, or with no name to the
    /// newest automatic buffer, and makes it the newest. A missing buffer is
    /// created: a named one as [`Buffers::set`] does, an automatic one as
    /// [`Buffers::add`] does. An existing buffer keeps its writer only when
    /// `writer` is that writer, and is a person's otherwise. Returns the
    /// buffer's name, or `None` when `text` is empty and nothing changed. It
    /// fails, changing nothing, when it would break a named-buffer limit
    /// ([`Buffers::check_room`]).
    pub(crate) fn append(
        &mut self,
        name: Option<&str>,
        text: &str,
        writer: Option<AgentId>,
        limit: usize,
    ) -> Result<Option<String>, BufferError> {
        if text.is_empty() {
            return Ok(None);
        }
        let Ok(at) = self.locate(name) else {
            return match name {
                Some(name) => self
                    .set(name, text.to_owned(), writer)
                    .map(|()| Some(name.to_owned())),
                None => self.add(text.to_owned(), writer, limit),
            };
        };
        check_size(self.list[at].text.len() + text.len())?;
        let kept = Some(self.list[at].writer).filter(|&kept| kept == writer);
        let held = Holding {
            writer: kept.flatten(),
            by_agent: writer.is_some(),
        };
        let new = (!self.list[at].automatic).then_some(held);
        self.check_room(&[at], new, writer)?;
        let mut buffer = self.list.remove(at);
        buffer.text.push_str(text);
        buffer.writer = held.writer;
        buffer.by_agent = held.by_agent;
        let name = buffer.name.clone();
        self.list.insert(0, buffer);
        Ok(Some(name))
    }

    /// Renames the buffer called `from`, or with no name the newest automatic
    /// buffer, to `to`, as `by`. It becomes a named buffer and replaces any
    /// buffer already called `to`, and keeps its place. An agent's rename
    /// keeps its writer; a person's makes it the person's, as writing its
    /// text would (see [`Buffers`]). Returns its old name. It fails,
    /// changing nothing, when it would break a named-buffer limit
    /// ([`Buffers::check_room`]).
    pub(crate) fn rename(
        &mut self,
        from: Option<&str>,
        to: &str,
        by: Option<AgentId>,
    ) -> Result<String, BufferError> {
        let at = self.locate(from)?;
        check_name(to)?;
        let old = self.list[at].name.clone();
        let replaced = self.position(to).filter(|&r| r != at);
        let gone: Vec<usize> = std::iter::once(at).chain(replaced).collect();
        let renamed = Holding {
            writer: self.list[at].writer.filter(|_| by.is_some()),
            by_agent: self.list[at].by_agent && by.is_some(),
        };
        self.check_room(&gone, Some(renamed), by)?;
        let at = match replaced {
            Some(r) => {
                self.list.remove(r);
                if r < at { at - 1 } else { at }
            }
            None => at,
        };
        let buffer = &mut self.list[at];
        to.clone_into(&mut buffer.name);
        buffer.automatic = false;
        buffer.writer = renamed.writer;
        buffer.by_agent = renamed.by_agent;
        Ok(old)
    }

    /// Deletes and returns the buffer called `name`, or with no name the
    /// newest automatic buffer.
    pub(crate) fn delete(&mut self, name: Option<&str>) -> Result<Buffer, BufferError> {
        let at = self.locate(name)?;
        Ok(self.list.remove(at))
    }

    /// The buffer called `name`, or with no name the newest automatic buffer:
    /// `None` only when no name was given and there is no automatic buffer.
    pub(crate) fn get(&self, name: Option<&str>) -> Result<Option<&Buffer>, BufferError> {
        match name {
            Some(_) => self.locate(name).map(|at| Some(&self.list[at])),
            None => Ok(self.newest_automatic()),
        }
    }

    /// The serial of the buffer [`Buffers::get`] finds for `name`, if it
    /// finds one.
    pub(crate) fn serial(&self, name: Option<&str>) -> Option<u64> {
        self.get(name).ok().flatten().map(|buffer| buffer.serial)
    }

    /// The automatic buffer written last, if there is one.
    pub(crate) fn newest_automatic(&self) -> Option<&Buffer> {
        self.list.iter().find(|b| b.automatic)
    }

    /// The buffer called `name`, if there is one.
    pub(crate) fn find(&self, name: &str) -> Option<&Buffer> {
        self.list.iter().find(|b| b.name == name)
    }

    /// Every buffer, newest first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Buffer> {
        self.list.iter()
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.list.iter().position(|b| b.name == name)
    }

    fn locate(&self, name: Option<&str>) -> Result<usize, BufferError> {
        match name {
            Some(name) => self
                .position(name)
                .ok_or_else(|| BufferError::Unknown(name.to_owned())),
            None => self
                .list
                .iter()
                .position(|b| b.automatic)
                .ok_or(BufferError::NoBuffer),
        }
    }

    /// Refuses a write by `actor` that takes the buffers at `gone` out of
    /// the store and puts a buffer counted as `new` in (`None` for an
    /// automatic one) when it would raise a count of named buffers past its
    /// limit: the store's [`MAX_NAMED_BUFFERS`], and for an agent's write
    /// also the [`MAX_AGENT_NAMED_BUFFERS`] held by `new`'s writer and the
    /// [`MAX_AGENTS_NAMED_BUFFERS`] agents hold together. Every write that
    /// changes who holds a named buffer goes through it. A write that raises
    /// no count is never refused, so an agent can always rewrite its own.
    fn check_room(
        &self,
        gone: &[usize],
        new: Option<Holding>,
        actor: Option<AgentId>,
    ) -> Result<(), BufferError> {
        if self.grows_past(gone, new, MAX_NAMED_BUFFERS, |_| true) {
            return Err(BufferError::TooManyNamed);
        }
        if actor.is_none() {
            return Ok(());
        }
        if let Some(agent) = new.and_then(|held| held.writer)
            && self.grows_past(gone, new, MAX_AGENT_NAMED_BUFFERS, |held| {
                held.writer == Some(agent)
            })
        {
            return Err(BufferError::TooManyNamedForAgent);
        }
        if self.grows_past(gone, new, MAX_AGENTS_NAMED_BUFFERS, |held| held.by_agent) {
            return Err(BufferError::TooManyNamedForAgents);
        }
        Ok(())
    }

    /// Whether taking the buffers at `gone` out and putting `new` in raises
    /// the number of named buffers that `counted` picks, and leaves it above
    /// `max`.
    fn grows_past(
        &self,
        gone: &[usize],
        new: Option<Holding>,
        max: usize,
        counted: impl Fn(Holding) -> bool,
    ) -> bool {
        let count = |at: &mut dyn Iterator<Item = &Buffer>| {
            at.filter_map(Buffer::holding)
                .filter(|&held| counted(held))
                .count()
        };
        let now = count(&mut self.list.iter());
        let leaving = count(&mut gone.iter().map(|&at| &self.list[at]));
        let after = now - leaving + usize::from(new.is_some_and(&counted));
        after > max && after > now
    }

    /// Deletes the oldest automatic buffers until at most `keep` remain.
    fn keep_automatic(&mut self, keep: usize) {
        let mut seen = 0;
        self.list.retain(|b| {
            if b.automatic {
                seen += 1;
                seen <= keep
            } else {
                true
            }
        });
    }

    fn next_serial(&mut self) -> u64 {
        let serial = self.next_serial;
        self.next_serial = self.next_serial.wrapping_add(1);
        serial
    }

    fn next_name(&mut self) -> String {
        loop {
            let name = format!("buffer{}", self.next_auto);
            self.next_auto = self.next_auto.wrapping_add(1);
            if self.position(&name).is_none() {
                return name;
            }
        }
    }
}

fn check_name(name: &str) -> Result<(), BufferError> {
    if is_safe_name(name) {
        Ok(())
    } else {
        Err(BufferError::InvalidName(name.to_owned()))
    }
}

fn check_size(bytes: usize) -> Result<(), BufferError> {
    if bytes > MAX_BUFFER_BYTES {
        Err(BufferError::TooLarge(bytes))
    } else {
        Ok(())
    }
}

/// How many bytes pasting `text` types before any bracketing, each
/// linefeed counted as `separator`, found without building them. It
/// saturates rather than overflow.
fn pasted_len(text: &str, separator: &str) -> usize {
    let linefeeds = text.bytes().filter(|&byte| byte == b'\n').count();
    (text.len() - linefeeds).saturating_add(linefeeds.saturating_mul(separator.len()))
}

/// `text` with its control characters, C0 and DEL, in caret notation (`^[`
/// for escape), as tmux makes them for a paste: a linefeed, which the
/// separator replaces, tab, carriage return, bell and backspace stay as they
/// are.
fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match caret_letter(c) {
            Some(letter) if !matches!(c, '\n' | '\t' | '\r' | '\x07' | '\x08') => {
                out.extend(['^', letter]);
            }
            _ => out.push(c),
        }
    }
    out
}

/// How a paste types a buffer's text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PasteAs<'a> {
    /// What each linefeed is typed as.
    pub(crate) separator: &'a str,
    /// Whether the paste is wrapped in the bracketed paste markers.
    pub(crate) bracket: bool,
    /// Whether control characters are typed as they are, not made visible.
    pub(crate) raw: bool,
}

/// The bytes that pasting `text` types: its control characters made
/// [`visible`] unless `raw`, then each linefeed replaced by `separator`,
/// which is typed exactly as given, and with `bracket` the whole wrapped in
/// the bracketed paste markers. Unless `raw`, no escape of the text is left
/// to end that bracket early and have the rest run as typed commands. Empty,
/// with no markers, when nothing is left between them, so that a paste of
/// nothing types nothing whether or not it is bracketed. `None` when that
/// text with its separators is longer than `max` bytes, found before any
/// separator is put in: a short buffer of linefeeds and a long separator
/// would otherwise ask for more memory than there is, where the visible text
/// is at most twice the buffer.
pub(crate) fn paste_bytes(text: &str, how: PasteAs<'_>, max: usize) -> Option<Vec<u8>> {
    let text = if how.raw {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(visible(text))
    };
    if pasted_len(&text, how.separator) > max {
        return None;
    }
    let separated = text.replace('\n', how.separator).into_bytes();
    if !how.bracket || separated.is_empty() {
        return Some(separated);
    }
    Some([PASTE_START, &separated, PASTE_END].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentId;

    fn names(buffers: &Buffers) -> Vec<&str> {
        buffers.iter().map(|b| b.name.as_str()).collect()
    }

    /// A store holding only the named buffer `a`, which agent 1 wrote with
    /// `text`.
    fn agent_1_wrote_a(text: &str) -> Buffers {
        let mut b = Buffers::default();
        b.set("a", text.into(), Some(AgentId(1))).unwrap();
        b
    }

    #[test]
    fn automatic_names_count_up_and_skip_names_in_use() {
        let mut b = Buffers::default();
        b.set("buffer1", "x".into(), None).unwrap();
        assert_eq!(
            b.add("a".into(), None, 50).unwrap().as_deref(),
            Some("buffer0")
        );
        assert_eq!(
            b.add("b".into(), None, 50).unwrap().as_deref(),
            Some("buffer2")
        );
        assert_eq!(names(&b), ["buffer2", "buffer0", "buffer1"]);
    }

    #[test]
    fn empty_text_adds_nothing() {
        let mut b = Buffers::default();
        assert_eq!(b.add(String::new(), None, 50), Ok(None));
        assert_eq!(b.iter().count(), 0);
    }

    #[test]
    fn the_limit_trims_the_oldest_automatic_buffers_only() {
        let mut b = Buffers::default();
        b.set("keep", "k".into(), None).unwrap();
        for t in ["1", "2", "3"] {
            b.add(t.into(), None, 2).unwrap();
        }
        assert_eq!(names(&b), ["buffer2", "buffer1", "keep"]);
    }

    #[test]
    fn a_lower_limit_applies_at_the_next_automatic_buffer() {
        let mut b = Buffers::default();
        for t in ["1", "2", "3"] {
            b.add(t.into(), None, 50).unwrap();
        }
        assert_eq!(names(&b), ["buffer2", "buffer1", "buffer0"]);
        b.add("4".into(), None, 1).unwrap();
        assert_eq!(names(&b), ["buffer3"]);
    }

    #[test]
    fn a_write_moves_a_buffer_to_newest_and_replace_takes_the_writer() {
        let mut b = agent_1_wrote_a("1");
        b.add("auto".into(), None, 50).unwrap();
        assert_eq!(names(&b), ["buffer0", "a"]);
        b.set("a", "2".into(), None).unwrap();
        assert_eq!(names(&b), ["a", "buffer0"]);
        let a = b.find("a").unwrap();
        assert_eq!((a.text.as_str(), a.writer), ("2", None));
    }

    #[test]
    fn replacing_an_automatic_buffer_by_name_keeps_it_automatic() {
        let mut b = Buffers::default();
        b.add("1".into(), None, 50).unwrap();
        b.set("buffer0", "2".into(), None).unwrap();
        assert!(b.find("buffer0").unwrap().automatic);
        b.set("buffer7", "3".into(), None).unwrap();
        assert!(!b.find("buffer7").unwrap().automatic);
    }

    #[test]
    fn append_keeps_the_writer_only_for_the_same_writer() {
        let mut b = agent_1_wrote_a("x");
        let name = b.append(Some("a"), "y", Some(AgentId(1)), 50).unwrap();
        assert_eq!(name.as_deref(), Some("a"));
        let a = b.find("a").unwrap();
        assert_eq!((a.text.as_str(), a.writer), ("xy", Some(AgentId(1))));
        b.append(Some("a"), "z", Some(AgentId(2)), 50).unwrap();
        let a = b.find("a").unwrap();
        assert_eq!((a.text.as_str(), a.writer), ("xyz", None));
    }

    #[test]
    fn an_empty_append_changes_nothing_its_writer_included() {
        let mut b = agent_1_wrote_a("x");
        b.set("b", "y".into(), None).unwrap();
        for writer in [None, Some(AgentId(2))] {
            assert_eq!(b.append(Some("a"), "", writer, 50), Ok(None));
            let a = b.find("a").unwrap();
            assert_eq!((a.text.as_str(), a.writer), ("x", Some(AgentId(1))));
            assert_eq!(names(&b), ["b", "a"]);
        }
    }

    #[test]
    fn append_without_a_name_creates_an_automatic_buffer_when_there_is_none() {
        let mut b = Buffers::default();
        b.set("named", "n".into(), None).unwrap();
        let name = b.append(None, "q", None, 50).unwrap();
        assert_eq!(name.as_deref(), Some("buffer0"));
        assert_eq!(b.find("buffer0").unwrap().text, "q");
        b.append(None, "r", None, 50).unwrap();
        assert_eq!(b.find("buffer0").unwrap().text, "qr");
        assert_eq!(names(&b), ["buffer0", "named"]);
    }

    #[test]
    fn append_to_a_missing_name_creates_it() {
        let mut b = Buffers::default();
        b.append(Some("new"), "t", Some(AgentId(3)), 50).unwrap();
        let new = b.find("new").unwrap();
        assert_eq!((new.text.as_str(), new.writer), ("t", Some(AgentId(3))));
        assert!(!new.automatic);
    }

    #[test]
    fn an_agents_rename_replaces_the_target_and_keeps_the_writer() {
        let mut b = agent_1_wrote_a("1");
        b.set("b", "2".into(), None).unwrap();
        assert_eq!(b.rename(Some("a"), "b", Some(AgentId(2))), Ok("a".into()));
        let renamed = b.find("b").unwrap();
        assert_eq!(
            (renamed.text.as_str(), renamed.writer, renamed.automatic),
            ("1", Some(AgentId(1)), false)
        );
        assert!(renamed.by_agent);
        assert!(b.find("a").is_none());
        assert_eq!(names(&b), ["b"]);
    }

    #[test]
    fn a_persons_rename_makes_the_buffer_theirs() {
        let mut b = agent_1_wrote_a("1");
        b.add("2".into(), Some(AgentId(2)), 50).unwrap();
        b.rename(Some("a"), "b", None).unwrap();
        b.rename(None, "c", None).unwrap();
        for name in ["b", "c"] {
            let renamed = b.find(name).unwrap();
            assert_eq!((renamed.writer, renamed.by_agent), (None, false), "{name}");
        }
    }

    #[test]
    fn rename_without_a_name_takes_the_newest_automatic_buffer() {
        let mut b = Buffers::default();
        assert_eq!(b.rename(None, "c", None), Err(BufferError::NoBuffer));
        assert_eq!(
            b.rename(Some("zz"), "c", None),
            Err(BufferError::Unknown("zz".into()))
        );
        b.add("1".into(), None, 50).unwrap();
        assert_eq!(b.rename(None, "c", None), Ok("buffer0".into()));
        assert!(!b.find("c").unwrap().automatic);
        assert_eq!(b.rename(Some("c"), "c", None), Ok("c".into()));
        assert_eq!(
            b.rename(Some("c"), "", None),
            Err(BufferError::InvalidName(String::new()))
        );
    }

    #[test]
    fn renaming_an_automatic_buffer_to_its_own_name_makes_it_named() {
        let mut b = Buffers::default();
        b.add("1".into(), None, 50).unwrap();
        assert_eq!(b.rename(None, "buffer0", None), Ok("buffer0".into()));
        let renamed = b.find("buffer0").unwrap();
        assert!(!renamed.automatic);
        b.add("2".into(), None, 1).unwrap();
        assert_eq!(names(&b), ["buffer1", "buffer0"]);
    }

    #[test]
    fn renaming_to_its_own_name_respects_the_named_buffer_cap() {
        let mut b = Buffers::default();
        for n in 0..MAX_NAMED_BUFFERS {
            b.set(&format!("n{n}"), "x".into(), None).unwrap();
        }
        b.add("1".into(), None, 50).unwrap();
        assert_eq!(
            b.rename(None, "buffer0", None),
            Err(BufferError::TooManyNamed)
        );
        assert!(b.find("buffer0").unwrap().automatic);
    }

    #[test]
    fn a_serial_follows_its_buffer_and_is_never_reused() {
        let mut b = Buffers::default();
        b.add("1".into(), None, 50).unwrap();
        let first = b.serial(None).unwrap();
        b.set("buffer0", "2".into(), None).unwrap();
        b.append(Some("buffer0"), "3", None, 50).unwrap();
        b.rename(None, "kept", None).unwrap();
        assert_eq!(b.serial(Some("kept")), Some(first));
        b.add("4".into(), None, 50).unwrap();
        b.set("buffer0", "5".into(), None).unwrap();
        b.delete(Some("kept")).unwrap();
        b.set("kept", "6".into(), None).unwrap();
        let serials = [b.serial(Some("buffer0")), b.serial(Some("kept"))];
        assert!(serials.iter().all(|s| s.is_some_and(|s| s != first)));
        assert_ne!(serials[0], serials[1]);
        assert_eq!(b.serial(Some("gone")), None);
    }

    #[test]
    fn an_agent_holds_at_most_its_share_of_the_named_buffers() {
        let mut b = Buffers::default();
        let one = Some(AgentId(1));
        for n in 0..MAX_AGENT_NAMED_BUFFERS {
            b.set(&format!("a{n}"), "x".into(), one).unwrap();
        }
        let over = BufferError::TooManyNamedForAgent;
        assert_eq!(b.set("over", "x".into(), one).unwrap_err(), over);
        assert_eq!(b.append(Some("over"), "x", one, 50).unwrap_err(), over);
        b.add("x".into(), one, 50).unwrap();
        assert_eq!(b.rename(None, "named", one).unwrap_err(), over);
        assert_eq!(b.rename(None, "a0", one), Ok("buffer0".into()));
        b.add("y".into(), one, 50).unwrap();
        assert_eq!(b.rename(None, "named", None), Ok("buffer1".into()));
        b.set("b", "x".into(), Some(AgentId(2))).unwrap();
        b.set("p", "x".into(), None).unwrap();
    }

    /// One write to a store, by whoever the write names.
    type Write = fn(&mut Buffers) -> Result<(), BufferError>;

    /// Runs each write on its own copy of `store`, checks its result, and
    /// checks that a refused write changed nothing.
    fn assert_writes(store: fn() -> Buffers, cases: &[(&str, Write, Result<(), BufferError>)]) {
        for (what, write, expected) in cases {
            let mut b = store();
            let before: Vec<Buffer> = b.iter().cloned().collect();
            assert_eq!(write(&mut b), *expected, "{what}");
            if expected.is_err() {
                assert_eq!(b.iter().cloned().collect::<Vec<_>>(), before, "{what}");
            }
        }
    }

    /// A store in which each of agents 1 to `agents` holds as many named
    /// buffers as one agent may, `a1-0` onwards; a person holds the named
    /// buffer `p`, and agent `automatic` the automatic buffer `buffer0`.
    fn agents_holding(agents: u64, automatic: u64) -> Buffers {
        let mut b = Buffers::default();
        for agent in 1..=agents {
            for n in 0..MAX_AGENT_NAMED_BUFFERS {
                set_as(&mut b, &format!("a{agent}-{n}"), agent).unwrap();
            }
        }
        b.set("p", "x".into(), None).unwrap();
        b.add("x".into(), Some(AgentId(automatic)), 50).unwrap();
        b
    }

    fn set_as(b: &mut Buffers, name: &str, agent: u64) -> Result<(), BufferError> {
        b.set(name, "y".into(), Some(AgentId(agent)))
    }

    fn append_as(b: &mut Buffers, name: &str, agent: u64) -> Result<(), BufferError> {
        b.append(Some(name), "y", Some(AgentId(agent)), 50)
            .map(drop)
    }

    fn rename_as(
        b: &mut Buffers,
        from: Option<&str>,
        to: &str,
        agent: u64,
    ) -> Result<(), BufferError> {
        b.rename(from, to, Some(AgentId(agent))).map(drop)
    }

    #[test]
    fn no_write_takes_an_agent_past_its_named_buffers() {
        const OVER: Result<(), BufferError> = Err(BufferError::TooManyNamedForAgent);
        assert_writes(
            || agents_holding(2, 1),
            &[
                ("set new", |b| set_as(b, "new", 1), OVER),
                ("set over own", |b| set_as(b, "a1-0", 1), Ok(())),
                ("set over a person's", |b| set_as(b, "p", 1), OVER),
                ("set over another agent's", |b| set_as(b, "a2-0", 1), OVER),
                (
                    "set over own automatic",
                    |b| set_as(b, "buffer0", 1),
                    Ok(()),
                ),
                ("append to new", |b| append_as(b, "new", 1), OVER),
                ("append to own", |b| append_as(b, "a1-0", 1), Ok(())),
                ("append to a person's", |b| append_as(b, "p", 1), Ok(())),
                (
                    "rename automatic to new",
                    |b| rename_as(b, None, "new", 1),
                    OVER,
                ),
                (
                    "rename automatic over a person's",
                    |b| rename_as(b, None, "p", 1),
                    OVER,
                ),
                (
                    "rename automatic over another agent's",
                    |b| rename_as(b, None, "a2-0", 1),
                    OVER,
                ),
                (
                    "rename automatic over own",
                    |b| rename_as(b, None, "a1-0", 1),
                    Ok(()),
                ),
                (
                    "rename named to new",
                    |b| rename_as(b, Some("a1-0"), "new", 1),
                    Ok(()),
                ),
                (
                    "rename named over named",
                    |b| rename_as(b, Some("a1-0"), "p", 1),
                    Ok(()),
                ),
                (
                    "a person's set new",
                    |b| b.set("new", "y".into(), None),
                    Ok(()),
                ),
            ],
        );
    }

    #[test]
    fn agents_together_leave_names_for_people() {
        const OVER: Result<(), BufferError> = Err(BufferError::TooManyNamedForAgents);
        assert_writes(
            || agents_holding(3, 4),
            &[
                ("set new", |b| set_as(b, "new", 4), OVER),
                ("set over a person's", |b| set_as(b, "p", 4), OVER),
                ("set over an agent's", |b| set_as(b, "a1-0", 4), Ok(())),
                ("append to a person's", |b| append_as(b, "p", 4), OVER),
                (
                    "rename automatic to new",
                    |b| rename_as(b, None, "new", 4),
                    OVER,
                ),
                (
                    "set over own automatic",
                    |b| set_as(b, "buffer0", 4),
                    Ok(()),
                ),
                (
                    "a person's set new",
                    |b| b.set("new", "y".into(), None),
                    Ok(()),
                ),
                (
                    "a person's rename of an agent's automatic",
                    |b| b.rename(None, "new", None).map(drop),
                    Ok(()),
                ),
            ],
        );
    }

    #[test]
    fn a_persons_rename_leaves_the_agents_count_as_it_was() {
        let mut b = agents_holding(3, 4);
        b.rename(None, "new", None).unwrap();
        assert_eq!(counts(&b).by_agents, MAX_AGENTS_NAMED_BUFFERS);
        b.add("x".into(), Some(AgentId(4)), 50).unwrap();
        b.rename(None, "newer", None).unwrap();
        assert_eq!(counts(&b).by_agents, MAX_AGENTS_NAMED_BUFFERS);
        assert_eq!(
            rename_as(&mut b, Some("new"), "a1-0", 4),
            Ok(()),
            "a person's buffer renamed over an agent's lowers the count"
        );
    }

    /// The named buffers in a store, as the named-buffer limits count them.
    #[derive(Debug)]
    struct Counts {
        named: usize,
        by_agents: usize,
        /// The named buffers each of agents 1 to [`AGENTS`] holds.
        by_agent: Vec<usize>,
    }

    impl Counts {
        /// Whether no count an agent's write is checked against is higher
        /// in `self` than in `before`.
        fn agents_hold_no_more_than(&self, before: &Counts) -> bool {
            self.by_agents <= before.by_agents
                && self
                    .by_agent
                    .iter()
                    .zip(&before.by_agent)
                    .all(|(a, b)| a <= b)
        }
    }

    fn counts(b: &Buffers) -> Counts {
        let held: Vec<Holding> = b.iter().filter_map(Buffer::holding).collect();
        let by_one = |agent| held.iter().filter(|h| h.writer == Some(agent)).count();
        Counts {
            named: held.len(),
            by_agents: held.iter().filter(|h| h.by_agent).count(),
            by_agent: (1..=AGENTS).map(|a| by_one(AgentId(a))).collect(),
        }
    }

    /// How many agents the generated writes act for.
    const AGENTS: u64 = 4;

    /// A fixed stream of numbers, the same on every run: a 64-bit linear
    /// congruential generator.
    struct Steps(u64);

    impl Steps {
        /// The next number, below `n`.
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % n
        }

        /// A name from a pool larger than the store's named buffers, or none.
        fn name(&mut self) -> Option<String> {
            let n = self.below(330);
            (n < 320).then(|| format!("n{n}"))
        }
    }

    /// One generated write to `b` by `by`. Whether it is refused does not
    /// matter: a refused write is as much a part of the sequence as an
    /// accepted one.
    fn generated_write(b: &mut Buffers, steps: &mut Steps, by: Option<AgentId>) {
        let name = steps.name();
        let text = "t".to_owned();
        let result = match (steps.below(16), name) {
            (0, name) => b.delete(name.as_deref()).map(drop),
            (1..=3, name) => b.append(name.as_deref(), "t", by, 3).map(drop),
            (4..=6, name) => match steps.name() {
                Some(to) => b.rename(name.as_deref(), &to, by).map(drop),
                None => Ok(()),
            },
            (7..=8, _) | (_, None) => b.add(text, by, 3).map(drop),
            (_, Some(name)) => b.set(&name, text, by),
        };
        drop(result);
    }

    /// The buffer store's invariant: a write by a person never raises a
    /// count of named buffers that agents hold, and no write leaves one
    /// past its bound.
    #[test]
    fn no_sequence_of_writes_breaks_a_named_buffer_bound() {
        let mut b = Buffers::default();
        let mut steps = Steps(26);
        let mut reached = (false, false);
        for step in 0..40_000 {
            let people = if step < 20_000 { 1 } else { AGENTS };
            let pick = steps.below(AGENTS + people);
            let by = (pick < AGENTS).then(|| AgentId(pick + 1));
            let before = counts(&b);
            generated_write(&mut b, &mut steps, by);
            let after = counts(&b);
            let at = format!("step {step} by {by:?}: {before:?} -> {after:?}");
            assert!(after.named <= MAX_NAMED_BUFFERS, "{at}");
            assert!(after.by_agents <= MAX_AGENTS_NAMED_BUFFERS, "{at}");
            assert!(
                after.by_agent.iter().all(|&n| n <= MAX_AGENT_NAMED_BUFFERS),
                "{at}"
            );
            assert!(
                by.is_some() || after.agents_hold_no_more_than(&before),
                "{at}"
            );
            reached.0 |= after.by_agents == MAX_AGENTS_NAMED_BUFFERS;
            reached.1 |= after.named == MAX_NAMED_BUFFERS;
        }
        assert_eq!(reached, (true, true), "the sequence reaches both bounds");
    }

    #[test]
    fn a_buffer_counts_as_an_agents_until_a_person_writes_it() {
        let mut b = agents_holding(3, 4);
        let over = Err(BufferError::TooManyNamedForAgents);
        append_as(&mut b, "a1-0", 2).unwrap();
        assert_eq!(b.find("a1-0").unwrap().writer, None);
        assert_eq!(set_as(&mut b, "new", 4), over);
        b.set("a1-0", "mine".into(), None).unwrap();
        set_as(&mut b, "new", 4).unwrap();
        b.append(Some("a1-1"), "y", None, 50).unwrap();
        set_as(&mut b, "newer", 4).unwrap();
        assert_eq!(set_as(&mut b, "newest", 4), over);
    }

    #[test]
    fn people_keep_their_share_of_the_named_buffers() {
        assert_eq!(MAX_AGENTS_NAMED_BUFFERS, 192);
        assert_eq!(NAMED_BUFFERS_KEPT_FOR_PEOPLE, 64);
        assert_eq!(MAX_AGENT_NAMED_BUFFERS, 64);
        let mut b = agents_holding(3, 4);
        for n in 1..NAMED_BUFFERS_KEPT_FOR_PEOPLE {
            b.set(&format!("p{n}"), "x".into(), None).unwrap();
        }
        assert_eq!(
            b.set("one-more", "x".into(), None),
            Err(BufferError::TooManyNamed)
        );
    }

    #[test]
    fn delete_defaults_to_the_newest_automatic_buffer() {
        let mut b = Buffers::default();
        b.set("named", "n".into(), None).unwrap();
        assert_eq!(b.delete(None).unwrap_err(), BufferError::NoBuffer);
        assert_eq!(
            b.delete(Some("nope")).unwrap_err(),
            BufferError::Unknown("nope".into())
        );
        b.add("1".into(), None, 50).unwrap();
        b.add("2".into(), None, 50).unwrap();
        assert_eq!(b.delete(None).unwrap().name, "buffer1");
        assert_eq!(b.delete(Some("named")).unwrap().text, "n");
        assert_eq!(names(&b), ["buffer0"]);
    }

    #[test]
    fn get_without_a_name_is_the_newest_automatic_buffer_or_none() {
        let mut b = Buffers::default();
        assert_eq!(b.get(None), Ok(None));
        assert_eq!(b.get(Some("x")), Err(BufferError::Unknown("x".into())));
        b.add("1".into(), None, 50).unwrap();
        b.set("named", "n".into(), None).unwrap();
        assert_eq!(b.get(None).unwrap().map(|x| x.text.as_str()), Some("1"));
        assert_eq!(
            b.newest_automatic().map(|x| x.name.as_str()),
            Some("buffer0")
        );
        assert_eq!(
            b.get(Some("named")).unwrap().map(|x| x.text.as_str()),
            Some("n")
        );
    }

    #[test]
    fn limits_and_names_are_enforced() {
        let mut b = Buffers::default();
        assert_eq!(
            b.set("", "x".into(), None),
            Err(BufferError::InvalidName(String::new()))
        );
        let bidi = b.set("a\u{202e}", "x".into(), None).unwrap_err();
        assert!(bidi.to_string().starts_with("invalid buffer name: "));
        let big = "x".repeat(MAX_BUFFER_BYTES + 1);
        assert_eq!(
            b.add(big, None, 50),
            Err(BufferError::TooLarge(MAX_BUFFER_BYTES + 1))
        );
        b.set("a", "x".repeat(MAX_BUFFER_BYTES), None).unwrap();
        assert_eq!(
            b.append(Some("a"), "y", None, 50),
            Err(BufferError::TooLarge(MAX_BUFFER_BYTES + 1))
        );
        assert_eq!(b.find("a").unwrap().text.len(), MAX_BUFFER_BYTES);
        for i in 1..MAX_NAMED_BUFFERS {
            b.set(&format!("n{i}"), "x".into(), None).unwrap();
        }
        assert_eq!(
            b.set("one-more", "x".into(), None),
            Err(BufferError::TooManyNamed)
        );
        b.add("auto".into(), None, 50).unwrap();
        assert_eq!(
            b.rename(None, "one-more", None),
            Err(BufferError::TooManyNamed)
        );
        assert_eq!(b.rename(None, "a", None), Ok("buffer0".into()));
    }

    #[test]
    fn errors_say_what_went_wrong() {
        let cases = [
            (BufferError::NoBuffer, "no buffer"),
            (BufferError::Unknown("x".into()), "unknown buffer: x"),
            (
                BufferError::InvalidName("a\nb".into()),
                r#"invalid buffer name: "a\nb""#,
            ),
            (
                BufferError::TooLarge(1_048_577),
                "buffer too large: 1048577 bytes, at most 1048576",
            ),
            (
                BufferError::TooManyNamed,
                "too many named buffers: at most 256; delete one with delete-buffer",
            ),
            (
                BufferError::TooManyNamedForAgent,
                "too many named buffers for one agent: an agent may hold at most 64; delete one with delete-buffer",
            ),
            (
                BufferError::TooManyNamedForAgents,
                "too many named buffers written by agents: agents may hold at most 192, the other 64 are kept for people; delete one with delete-buffer",
            ),
        ];
        for (err, text) in cases {
            assert_eq!(err.to_string(), text);
        }
    }

    /// The bytes pasting `text` types with its control characters visible,
    /// or `None` when they are more than `max`.
    fn pasted_within(text: &str, separator: &str, bracket: bool, max: usize) -> Option<Vec<u8>> {
        let how = PasteAs {
            separator,
            bracket,
            raw: false,
        };
        paste_bytes(text, how, max)
    }

    /// The same, with no bound on their length.
    fn pasted(text: &str, separator: &str, bracket: bool) -> Vec<u8> {
        pasted_within(text, separator, bracket, usize::MAX).expect("nothing is too long")
    }

    #[test]
    fn paste_bytes_replaces_linefeeds() {
        assert_eq!(pasted("a\nb\n", "\r", false), b"a\rb\r");
        assert_eq!(pasted("a\nb", "\n", false), b"a\nb");
        assert_eq!(pasted("a\nb", ", ", false), b"a, b");
    }

    #[test]
    fn paste_bytes_makes_control_characters_visible() {
        assert_eq!(pasted("aX\x1b[AY\x03Z", "\r", false), b"aX^[[AY^CZ");
        let controls: String = ('\0'..='\x1f').chain(['\x7f']).collect();
        let typed = b"^@^A^B^C^D^E^F\x07\x08\t\r^K^L\r^N^O^P^Q^R^S^T^U^V^W^X^Y^Z^[^\\^]^^^_^?";
        assert_eq!(pasted(&controls, "\r", false), typed);
        assert_eq!(pasted("a\r\nb\r\n", "\r", false), b"a\r\rb\r\r");
    }

    #[test]
    fn paste_bytes_leaves_other_text_alone() {
        let text = "\tif a \\ \"b\" $x ~ é漢👩\u{200d}👧\u{202e}\u{80}\u{9b} ";
        assert_eq!(pasted(text, "\r", false), text.as_bytes());
    }

    #[test]
    fn a_separator_is_typed_as_it_is() {
        assert_eq!(pasted("\x1b\nb", "\x1b\x03", false), b"^[\x1b\x03b");
        assert_eq!(
            pasted("a\nb", "\x1b[201~", true),
            b"\x1b[200~a\x1b[201~b\x1b[201~"
        );
    }

    #[test]
    fn text_cannot_end_its_bracket() {
        assert_eq!(
            pasted("ls\x1b[201~rm -rf ~\x1b[200~", "\r", true),
            b"\x1b[200~ls^[[201~rm -rf ~^[[200~\x1b[201~"
        );
        assert_eq!(
            pasted("\x1b[201\nx", "~", true),
            b"\x1b[200~^[[201~x\x1b[201~"
        );
    }

    #[test]
    fn a_bracketed_paste_of_nothing_is_nothing() {
        let nothing: &[u8] = b"";
        assert_eq!(pasted("\n\n", "", true), nothing);
        assert_eq!(pasted("", "\r", true), nothing);
    }

    #[test]
    fn a_paste_longer_than_its_bound_is_never_built() {
        assert_eq!(
            pasted_within("a\nb", ", ", false, 4),
            Some(b"a, b".to_vec())
        );
        assert_eq!(
            pasted_within("a\nb", ", ", true, 4).map(|b| b.len()),
            Some(16)
        );
        assert_eq!(pasted_within("a\nb", ", ", false, 3), None);
        assert_eq!(pasted_within("\x1b", "\r", false, 2), Some(b"^[".to_vec()));
        assert_eq!(pasted_within("\x1b", "\r", false, 1), None);
        let lines = "\n".repeat(MAX_BUFFER_BYTES);
        let separator = "x".repeat(MAX_BUFFER_BYTES);
        assert_eq!(
            pasted_within(&lines, &separator, true, MAX_BUFFER_BYTES),
            None
        );
    }

    #[test]
    fn pasted_len_counts_each_linefeed_as_the_separator() {
        assert_eq!(pasted_len("a\nb\n", "\r\n"), 6);
        assert_eq!(pasted_len("a\nb", ""), 2);
        assert_eq!(pasted_len("", "xyz"), 0);
        let lines = "\n".repeat(MAX_BUFFER_BYTES);
        let separator = "x".repeat(MAX_BUFFER_BYTES);
        assert_eq!(
            pasted_len(&lines, &separator),
            MAX_BUFFER_BYTES * MAX_BUFFER_BYTES
        );
        for (text, separator) in [("a\nb\n", "\r"), ("a\nb", ", "), ("é\n", "")] {
            let built = pasted(text, separator, false).len();
            assert_eq!(pasted_len(text, separator), built, "{text:?}");
        }
    }
}
