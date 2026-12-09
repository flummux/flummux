//! Paste buffers: the text a person or an agent copied, kept by the server.
//!
//! The store is server-wide, as tmux's is. A buffer is automatic, named
//! `bufferN` by the store and bounded in number by `buffer-limit`, or named
//! by whoever wrote it. Buffers are ordered by their last write, newest
//! first, and a command that names no buffer uses the newest automatic one.

use flummux_protocol::excerpt;

use crate::model::AgentId;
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
    /// The agent that wrote it, or `None` when a person or a pane's program
    /// did. By default an agent may read and change only the buffers it
    /// wrote.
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
    /// buffer already called `to`; its writer and its place stay. Returns
    /// its old name. It fails, changing nothing, when it would break a
    /// named-buffer limit ([`Buffers::check_room`]).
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
            writer: self.list[at].writer,
            by_agent: self.list[at].by_agent,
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

/// The bytes that pasting `text` types: each linefeed replaced by
/// `separator`, and with `bracket` the whole wrapped in the bracketed paste
/// markers, after every marker inside it is removed, so that the paste
/// cannot end its bracket early and have the rest run as typed commands.
/// `None`, with nothing built, when the text with its separators is longer
/// than `max` bytes: a short buffer of linefeeds and a long separator would
/// otherwise ask for more memory than there is.
pub(crate) fn paste_bytes(
    text: &str,
    separator: &str,
    bracket: bool,
    max: usize,
) -> Option<Vec<u8>> {
    if pasted_len(text, separator) > max {
        return None;
    }
    let separated = text.replace('\n', separator);
    if !bracket {
        return Some(separated.into_bytes());
    }
    let mut out = Vec::with_capacity(separated.len() + PASTE_START.len() + PASTE_END.len());
    out.extend_from_slice(PASTE_START);
    for &byte in separated.as_bytes() {
        out.push(byte);
        if let Some(marker) = [PASTE_START, PASTE_END]
            .into_iter()
            .find(|marker| out.ends_with(marker))
        {
            out.truncate(out.len() - marker.len());
        }
    }
    out.extend_from_slice(PASTE_END);
    Some(out)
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
    fn rename_replaces_the_target_and_keeps_the_writer() {
        let mut b = agent_1_wrote_a("1");
        b.set("b", "2".into(), None).unwrap();
        assert_eq!(b.rename(Some("a"), "b", None), Ok("a".into()));
        let renamed = b.find("b").unwrap();
        assert_eq!(
            (renamed.text.as_str(), renamed.writer, renamed.automatic),
            ("1", Some(AgentId(1)), false)
        );
        assert!(b.find("a").is_none());
        assert_eq!(names(&b), ["b"]);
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

    /// A store in which agent 1 holds as many named buffers as one agent
    /// may, `a0` onwards, and the automatic buffer `buffer0`; a person holds
    /// the named buffer `p` and agent 2 the named buffer `b`.
    fn agent_1_at_its_limit() -> Buffers {
        let mut b = Buffers::default();
        for n in 0..MAX_AGENT_NAMED_BUFFERS {
            b.set(&format!("a{n}"), "x".into(), Some(AgentId(1)))
                .unwrap();
        }
        b.set("p", "x".into(), None).unwrap();
        b.set("b", "x".into(), Some(AgentId(2))).unwrap();
        b.add("x".into(), Some(AgentId(1)), 50).unwrap();
        b
    }

    #[test]
    fn no_write_takes_an_agent_past_its_named_buffers() {
        const OVER: Result<(), BufferError> = Err(BufferError::TooManyNamedForAgent);
        fn one(b: &mut Buffers, name: &str) -> Result<(), BufferError> {
            b.set(name, "y".into(), Some(AgentId(1)))
        }
        fn rename(b: &mut Buffers, from: Option<&str>, to: &str) -> Result<(), BufferError> {
            b.rename(from, to, Some(AgentId(1))).map(drop)
        }
        fn append(b: &mut Buffers, name: &str) -> Result<(), BufferError> {
            b.append(Some(name), "y", Some(AgentId(1)), 50).map(drop)
        }
        assert_writes(
            agent_1_at_its_limit,
            &[
                ("set new", |b| one(b, "new"), OVER),
                ("set over own", |b| one(b, "a0"), Ok(())),
                ("set over a person's", |b| one(b, "p"), OVER),
                ("set over another agent's", |b| one(b, "b"), OVER),
                ("set over own automatic", |b| one(b, "buffer0"), Ok(())),
                ("append to new", |b| append(b, "new"), OVER),
                ("append to own", |b| append(b, "a0"), Ok(())),
                ("append to a person's", |b| append(b, "p"), Ok(())),
                ("rename automatic to new", |b| rename(b, None, "new"), OVER),
                (
                    "rename automatic over a person's",
                    |b| rename(b, None, "p"),
                    OVER,
                ),
                (
                    "rename automatic over another agent's",
                    |b| rename(b, None, "b"),
                    OVER,
                ),
                (
                    "rename automatic over own",
                    |b| rename(b, None, "a0"),
                    Ok(()),
                ),
                (
                    "rename named to new",
                    |b| rename(b, Some("a0"), "new"),
                    Ok(()),
                ),
                (
                    "rename named over named",
                    |b| rename(b, Some("a0"), "p"),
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

    /// A store in which agents 1 to 3 hold as many named buffers as agents
    /// may together, `a1-0` onwards; agent 4 holds the automatic buffer
    /// `buffer0`, and a person holds the named buffer `p`.
    fn agents_at_their_limit() -> Buffers {
        let mut b = Buffers::default();
        for n in 0..MAX_AGENTS_NAMED_BUFFERS {
            let agent = n / MAX_AGENT_NAMED_BUFFERS + 1;
            let writer = Some(AgentId(u64::try_from(agent).unwrap()));
            b.set(&format!("a{agent}-{n}"), "x".into(), writer).unwrap();
        }
        b.set("p", "x".into(), None).unwrap();
        b.add("x".into(), Some(AgentId(4)), 50).unwrap();
        b
    }

    #[test]
    fn agents_together_leave_names_for_people() {
        const OVER: Result<(), BufferError> = Err(BufferError::TooManyNamedForAgents);
        fn four(b: &mut Buffers, name: &str) -> Result<(), BufferError> {
            b.set(name, "y".into(), Some(AgentId(4)))
        }
        assert_writes(
            agents_at_their_limit,
            &[
                ("set new", |b| four(b, "new"), OVER),
                ("set over a person's", |b| four(b, "p"), OVER),
                ("set over an agent's", |b| four(b, "a1-0"), Ok(())),
                (
                    "append to a person's",
                    |b| b.append(Some("p"), "y", Some(AgentId(4)), 50).map(drop),
                    OVER,
                ),
                (
                    "rename automatic to new",
                    |b| b.rename(None, "new", Some(AgentId(4))).map(drop),
                    OVER,
                ),
                ("set over own automatic", |b| four(b, "buffer0"), Ok(())),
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
    fn a_buffer_counts_as_an_agents_until_a_person_writes_it() {
        let mut b = agents_at_their_limit();
        let four = Some(AgentId(4));
        b.append(Some("a1-0"), "y", Some(AgentId(2)), 50).unwrap();
        assert_eq!(b.find("a1-0").unwrap().writer, None);
        assert_eq!(
            b.set("new", "y".into(), four),
            Err(BufferError::TooManyNamedForAgents)
        );
        b.set("a1-0", "mine".into(), None).unwrap();
        b.set("new", "y".into(), four).unwrap();
        b.append(Some("a1-1"), "y", None, 50).unwrap();
        b.set("newer", "y".into(), four).unwrap();
        assert_eq!(
            b.set("newest", "y".into(), four),
            Err(BufferError::TooManyNamedForAgents)
        );
    }

    #[test]
    fn people_keep_their_share_of_the_named_buffers() {
        assert_eq!(MAX_AGENTS_NAMED_BUFFERS, 192);
        assert_eq!(NAMED_BUFFERS_KEPT_FOR_PEOPLE, 64);
        assert_eq!(MAX_AGENT_NAMED_BUFFERS, 64);
        let mut b = agents_at_their_limit();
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

    /// The bytes pasting `text` types, with no bound on their length.
    fn pasted(text: &str, separator: &str, bracket: bool) -> Vec<u8> {
        paste_bytes(text, separator, bracket, usize::MAX).expect("nothing is too long")
    }

    #[test]
    fn paste_bytes_replaces_linefeeds() {
        assert_eq!(pasted("a\nb\n", "\r", false), b"a\rb\r");
        assert_eq!(pasted("a\nb", "\n", false), b"a\nb");
        assert_eq!(pasted("a\nb", ", ", false), b"a, b");
    }

    #[test]
    fn bracketed_paste_strips_inner_markers() {
        assert_eq!(
            pasted("ls\x1b[201~rm -rf ~\x1b[200~", "\r", true),
            b"\x1b[200~lsrm -rf ~\x1b[201~"
        );
        assert_eq!(
            pasted("\x1b[20\x1b[201~1~", "\r", true),
            b"\x1b[200~\x1b[201~"
        );
        assert_eq!(pasted("\x1b[201~", "\r", false), b"\x1b[201~");
    }

    #[test]
    fn bracketed_paste_strips_markers_the_separator_makes() {
        assert_eq!(pasted("a\nb", "\x1b[201~", true), b"\x1b[200~ab\x1b[201~");
        assert_eq!(pasted("\x1b[201\n", "~", true), b"\x1b[200~\x1b[201~");
    }

    #[test]
    fn a_paste_longer_than_its_bound_is_never_built() {
        assert_eq!(paste_bytes("a\nb", ", ", false, 4), Some(b"a, b".to_vec()));
        assert_eq!(
            paste_bytes("a\nb", ", ", true, 4).map(|b| b.len()),
            Some(16)
        );
        assert_eq!(paste_bytes("a\nb", ", ", false, 3), None);
        let lines = "\n".repeat(MAX_BUFFER_BYTES);
        let separator = "x".repeat(MAX_BUFFER_BYTES);
        assert_eq!(
            paste_bytes(&lines, &separator, true, MAX_BUFFER_BYTES),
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
