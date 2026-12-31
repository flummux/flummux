//! Identifiers and the session model.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::ops::Range;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use flummux_protocol::{Cell, ClientEnvironment, HostColors, Size};

use crate::command::Axis;
use crate::copy::{CopyMode, LastSearch};
use crate::floating::{Boxes, MessageLayer, Unshown};
use crate::format::Span;
use crate::keys::{Button, PrefixDecoder, Taker};
use crate::layout::{Layout, Rect, Separator};
use crate::outbox::OutboxSender;
use crate::peer::Lineage;
use crate::pty::PaneHandle;
use crate::recent::Recent;
use crate::render::{Grid, styled_cells};
use crate::screen::{MouseReport, Screen};
use crate::session_options::SessionOptions;
use crate::start_dir::StartDir;

mod history;
mod pane_agent;
mod recent;

pub(crate) use history::History;
pub use pane_agent::AgentState;
pub(crate) use pane_agent::PaneAgent;
pub(crate) use recent::{RecentOutput, Since};

/// The most characters [`visible_label`] keeps.
const LABEL_CHARS: usize = 32;

/// `text` made safe to log and to draw: only alphanumeric characters, ASCII
/// punctuation and plain spaces are kept and every other character (control
/// characters, bidirectional overrides and other invisible format characters
/// among them) becomes U+FFFD, so it cannot forge log lines, reorder them or
/// drive a terminal that shows them. At most [`LABEL_CHARS`] characters are
/// kept.
pub(crate) fn visible_label(text: &str) -> String {
    text.chars()
        .take(LABEL_CHARS)
        .map(|ch| {
            if ch.is_alphanumeric() || ch.is_ascii_punctuation() || ch == ' ' {
                ch
            } else {
                '\u{FFFD}'
            }
        })
        .collect()
}

/// The bidirectional formatting characters of Unicode Standard Annex #9
/// (Unicode Bidirectional Algorithm), section 2: ALM, LRM, RLM, LRE, RLE, PDF,
/// LRO, RLO, LRI, RLI, FSI and PDI. These code points only, not all of
/// category Cf.
const BIDI_FORMATTING: [char; 12] = [
    '\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];

/// The zero-width characters: ZERO WIDTH SPACE, ZERO WIDTH NON-JOINER, ZERO
/// WIDTH JOINER, WORD JOINER and ZERO WIDTH NO-BREAK SPACE. These code points
/// only, not all of category Cf.
const ZERO_WIDTH: [char; 5] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{feff}'];

/// Whether `c` is a control character (C0, DEL or C1), which a terminal
/// showing it would act on, or a bidi formatting or zero-width character,
/// which can make one text look like another. No name a person or agent
/// gives may hold one.
pub(crate) fn is_hidden(c: char) -> bool {
    c.is_control() || BIDI_FORMATTING.contains(&c) || ZERO_WIDTH.contains(&c)
}

/// What caret notation writes after `^` for `c`, a C0 control character or
/// DEL (`[` for escape, `?` for DEL); `None` for any other character.
pub(crate) fn caret_letter(c: char) -> Option<char> {
    c.is_ascii_control().then(|| char::from(c as u8 ^ 0x40))
}

/// `text`, set by a program in a pane, with each [`is_hidden`] character
/// made U+FFFD, for an agent, whose host may show it to a person.
pub(crate) fn hidden_marked(text: String) -> String {
    if text.chars().any(is_hidden) {
        text.chars()
            .map(|c| if is_hidden(c) { '\u{FFFD}' } else { c })
            .collect()
    } else {
        text
    }
}

/// Declares an id newtype that displays as `prefix` followed by the number.
macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident($inner:ty), $prefix:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub(crate) $inner);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }
    };
}

id_type!(
    /// Identifies a pane for the lifetime of the server.
    PaneId(u32),
    "%"
);
/// The variable that holds a pane's [`PaneId`] in the environment of the
/// pane's process.
pub(crate) const PANE_VAR: &str = "FLUMMUX_PANE";
id_type!(
    /// Identifies a window for the lifetime of the server.
    WindowId(u32),
    "@"
);
id_type!(
    /// Identifies a session for the lifetime of the server.
    SessionId(u32),
    "$"
);
id_type!(
    /// Identifies a connected client (a human's terminal).
    ClientId(u64),
    "client "
);
id_type!(
    /// Identifies an agent (an MCP connection).
    AgentId(u64),
    "agent "
);

/// How a pane's process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneExit {
    /// It exited with this status.
    Status(i32),
    /// This signal killed it.
    Signal(i32),
    /// Its status could not be read.
    Unknown,
}

impl PaneExit {
    /// How the process whose wait gave `wait` ended.
    pub(crate) fn of(wait: &std::io::Result<ExitStatus>) -> PaneExit {
        let Ok(status) = wait else {
            return PaneExit::Unknown;
        };
        status
            .code()
            .map(PaneExit::Status)
            .or_else(|| status.signal().map(PaneExit::Signal))
            .unwrap_or(PaneExit::Unknown)
    }

    /// Whether the process failed: anything but an exit with status 0.
    pub(crate) fn failed(self) -> bool {
        self != PaneExit::Status(0)
    }
}

/// A pane: a process on a PTY and the screen its output builds.
pub(crate) struct Pane {
    /// This pane's id.
    pub(crate) id: PaneId,
    /// The agent that created it. By default that agent may type into,
    /// resize, scroll, break out and close it, and no other agent may. No
    /// other agent may zoom in while the zoom would hide it or it is the
    /// window's only pane, nor zoom out while it is the zoomed pane.
    pub(crate) owner: Option<AgentId>,
    /// The agent that runs in it, while a connection of an agent started in
    /// it is there.
    pub(crate) agent: Option<PaneAgent>,
    /// The way to talk to the running process, with nothing behind it once
    /// the process is let go ([`Pane::let_go`]).
    pub(crate) handle: PaneHandle,
    /// What the pane currently shows.
    pub(crate) screen: Box<dyn Screen>,
    /// How many times what its live screen shows may have changed, wrapping:
    /// [`Pane::screen_changed`] counts them.
    pub(crate) revision: u64,
    /// The size its screen, and its PTY while it has one, last accepted; it
    /// catches up with the layout at the next render while its window is on
    /// show, and when the window is next shown otherwise.
    pub(crate) size: Size,
    /// When its mark last started: when an agent created the pane or last
    /// typed into it. An agent's own pane keeps the mark; any other pane
    /// loses it when the pulse ends.
    pub(crate) highlight: Option<Highlight>,
    /// When `highlight-pane` last pulsed the pane. It runs beside
    /// [`Pane::highlight`], which is drawn over it while it runs.
    pub(crate) asked: Option<Highlight>,
    /// When the update its screen holds frames for began, if one is open.
    pub(crate) sync_since: Option<Instant>,
    /// The terminal replies refused because this pane's reply budget
    /// ([`REPLY_BACKLOG`](crate::pty::REPLY_BACKLOG)) was full, not yet logged.
    pub(crate) dropped_replies: DroppedReplies,
    /// When its program last sent notifications that reached the person. A
    /// respawn keeps it.
    pub(crate) notified: Recent,
    /// The name of the program the pane was started with, as [`Window::new`]
    /// names a window.
    pub(crate) program: String,
    /// Whether its process runs or has exited.
    pub(crate) life: Life,
    /// The respawn that waits for the check of the directory named for it,
    /// while one does. The pane's process runs on meanwhile.
    pub(crate) checking: Option<CheckedRespawn>,
    /// What its process was started with: what a respawn that names no
    /// command or directory runs again.
    pub(crate) launch: Launched,
    /// Whether the result of its process's start has yet to come back. A
    /// pane kept dead can be waiting for it too: its process can exit before
    /// its start is reported.
    pub(crate) starting: bool,
    /// Whether `respawn-pane` started its process. Such a start that fails
    /// keeps the pane dead rather than closing it: a respawn never removes
    /// a pane.
    pub(crate) respawned: bool,
    /// The pane's copy mode, while it is in it.
    pub(crate) copy: Option<Box<CopyMode>>,
    /// The pane's latest stay in copy mode: the current one while
    /// [`Pane::copy`] is set.
    pub(crate) copy_run: CopyRun,
    /// The search `search-again` repeats, kept after copy mode ends.
    pub(crate) last_search: Option<LastSearch>,
    /// Its output count and, once an agent was handed a cursor on it, its
    /// latest output.
    pub(crate) output: RecentOutput,
}

/// One stay of a pane in copy mode, from entering it to leaving it: the
/// pane's count of the times it entered copy mode. It is part of a
/// [`SelectionRun`], so state bound to a selection cannot act on a later
/// stay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CopyRun(pub(crate) u64);

/// One selection in one stay of a pane in copy mode, from its start to its
/// end: a selection started in its place, or dropped, by any viewer ends
/// it, while moving its ends does not. State bound to a selection, such as
/// a selecting drag or a double click's waiting copy, compares it with the
/// pane's current selection, so it cannot act on another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SelectionRun {
    /// The stay in copy mode.
    pub(crate) copy: CopyRun,
    /// How many times a selection was started or dropped in that stay.
    pub(crate) selection: u64,
}

/// What a pane's process was started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launched {
    /// The program and its arguments, as run.
    pub(crate) argv: Vec<String>,
    /// The name its program saw as argv[0] when not `argv[0]`, so a respawn
    /// of a login shell starts one again.
    pub(crate) arg0: Option<String>,
    /// Where it was to start, which it did unless that was a remembered
    /// directory that could not be used.
    pub(crate) cwd: StartDir,
}

/// A respawn accepted for a pane whose program runs on while the directory
/// named for the new one is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckedRespawn {
    /// Which check it waits for: a result for any other is not its own.
    pub(crate) id: u64,
    /// What starts in the pane once the directory is known to be usable and
    /// the old process has exited.
    pub(crate) launch: Launched,
}

/// Whether a pane's process runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Life {
    /// It runs, or is starting. It still runs while a respawn waits for the
    /// check of its directory ([`Pane::checking`]).
    Live,
    /// It exited and `remain-on-exit` kept the pane.
    Dead(Dead),
    /// `respawn-pane` hung it up: this starts in the pane once it has
    /// exited.
    Respawning(Launched),
}

/// A pane kept after its process exited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dead {
    /// How the process ended.
    pub(crate) exit: PaneExit,
    /// Whether a person typing into the pane closes it.
    pub(crate) closes_on_key: bool,
}

/// The shortest time between two log lines about one pane's dropped replies.
pub(crate) const REPLY_DROP_LOG_EVERY: Duration = Duration::from_secs(10);

/// Counts the terminal replies refused because a pane's reply budget
/// (`REPLY_BACKLOG`) was full, so a program that floods queries without
/// reading its input does not flood the log too.
pub(crate) struct DroppedReplies {
    /// The pane the replies were for.
    pane: PaneId,
    /// Bytes dropped since the last line.
    bytes: usize,
    /// When the last line was written, if one was.
    logged: Option<Instant>,
}

impl DroppedReplies {
    /// A count for `pane` with nothing dropped yet.
    pub(crate) fn new(pane: PaneId) -> DroppedReplies {
        DroppedReplies {
            pane,
            bytes: 0,
            logged: None,
        }
    }

    /// Counts `bytes` dropped at `now`. Returns the bytes to report when a
    /// line is due (none written yet, or [`REPLY_DROP_LOG_EVERY`] since the
    /// last) and starts the count again.
    pub(crate) fn record(&mut self, bytes: usize, now: Instant) -> Option<usize> {
        self.bytes += bytes;
        let due = self
            .logged
            .is_none_or(|last| now.saturating_duration_since(last) >= REPLY_DROP_LOG_EVERY);
        if !due {
            return None;
        }
        self.logged = Some(now);
        Some(std::mem::take(&mut self.bytes))
    }
}

impl Drop for DroppedReplies {
    fn drop(&mut self) {
        if self.bytes > 0 {
            tracing::warn!(
                pane = %self.pane,
                bytes = self.bytes,
                "pane closed with terminal replies dropped"
            );
        }
    }
}

impl Pane {
    /// Lets go of its process. Its terminal closes, as when a pane closes,
    /// which hangs up whatever still runs on it, and input not yet written
    /// to it is dropped.
    pub(crate) fn let_go(&mut self) {
        self.handle = PaneHandle::unconnected(self.size);
    }

    /// Counts a change to what its live screen shows, so that a tree that
    /// previews the pane is drawn again.
    pub(crate) fn screen_changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Whether its process exited and the pane was kept.
    pub(crate) fn is_dead(&self) -> bool {
        self.exit().is_some()
    }

    /// Whether its process runs or is starting: what a respawn with `kill`
    /// would stop.
    pub(crate) fn runs(&self) -> bool {
        matches!(self.life, Life::Live)
    }

    /// Whether the start of its first process has yet to settle. A pane kept
    /// dead before that start was reported has settled, and a start by
    /// `respawn-pane` is not its first.
    pub(crate) fn awaits_first_start(&self) -> bool {
        self.starting && !self.respawned && self.runs()
    }

    /// How its process ended, if it has and the pane was kept.
    pub(crate) fn exit(&self) -> Option<PaneExit> {
        match &self.life {
            Life::Dead(dead) => Some(dead.exit),
            Life::Live | Life::Respawning(_) => None,
        }
    }

    /// The highlight on show at state tick `tick` and what it marks: agent
    /// activity while its pulse runs, else a requested highlight while its
    /// time runs, else the steady mark of an agent's own pane; `None` for a
    /// plain border.
    pub(crate) fn border_mark(&self, tick: u64) -> Option<(Cause, Highlight)> {
        let activity = self.highlight.filter(|mark| mark.running(tick));
        let asked = self.asked.filter(|mark| mark.running(tick));
        let steady = self.highlight.filter(|_| self.owner.is_some());
        activity
            .map(|mark| (Cause::Activity, mark))
            .or(asked.map(|mark| (Cause::Asked, mark)))
            .or(steady.map(|mark| (Cause::Activity, mark)))
    }

    /// Ends each of its highlights whose time is up at `now`, and returns
    /// whether one of them still pulsed at state tick `tick`. Its activity
    /// mark stays, no longer pulsing: an agent's own pane keeps it.
    pub(crate) fn end_due_highlights(&mut self, now: Instant, tick: u64) -> bool {
        let asked = self.asked.take_if(|mark| mark.due(now));
        let activity = self.highlight.filter(|mark| mark.due(now));
        if let Some(mark) = activity {
            self.highlight = Some(mark.settled());
        }
        [asked, activity]
            .into_iter()
            .flatten()
            .any(|mark| mark.running(tick))
    }
}

/// What a pane's highlight marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    /// An agent created the pane or typed into it.
    Activity,
    /// A person or an agent asked for it with `highlight-pane`.
    Asked,
}

/// A pane's highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Highlight {
    /// The state tick at which it was set.
    pub(crate) started: u64,
    /// How many ticks it pulses.
    pub(crate) ticks: u64,
    /// When it ends even if fewer ticks have passed, as ticks can be dropped
    /// and stop while no window on show pulses (see [`Window::pulses`]);
    /// `None` once that has ended it.
    pub(crate) expires: Option<Instant>,
}

impl Highlight {
    /// How many ticks it has lasted at state tick `now`.
    pub(crate) fn age(self, now: u64) -> u64 {
        now.saturating_sub(self.started)
    }

    /// Whether its pulse still runs at state tick `now`.
    pub(crate) fn running(self, now: u64) -> bool {
        self.age(now) < self.ticks
    }

    /// Whether its time is up at `now`.
    fn due(self, now: Instant) -> bool {
        self.expires.is_some_and(|at| at <= now)
    }

    /// The steady mark it leaves once its time is up.
    fn settled(self) -> Highlight {
        Highlight {
            ticks: 0,
            expires: None,
            ..self
        }
    }
}

/// A window: panes arranged by a layout, one of them active. Its panes
/// follow the layout's sizes only while it is its session's active window.
pub(crate) struct Window {
    /// This window's id.
    pub(crate) id: WindowId,
    /// Its position in the session's window list.
    pub(crate) index: u32,
    /// Where each pane sits.
    pub(crate) layout: Layout,
    /// The panes, by id.
    pub(crate) panes: BTreeMap<PaneId, Pane>,
    /// The pane that has focus.
    pub(crate) active: PaneId,
    /// The panes that had focus before it, for `last-pane` and for when the
    /// active one closes.
    pub(crate) last_panes: History<PaneId>,
    /// Whether the active pane fills the whole window.
    pub(crate) zoomed: bool,
    /// The window's name: the program of its first pane until
    /// `rename-window`, a program or automatic renaming changes it.
    pub(crate) name: String,
    /// Whether the name follows the active pane's command while
    /// `automatic-rename` is on: until a person, an agent or a program names
    /// the window.
    pub(crate) automatic: bool,
    /// Whether the active pane printed since the name was last checked or
    /// scheduled for a check.
    pub(crate) name_stale: bool,
    /// The active pane when the name was last checked.
    pub(crate) named_for: Option<PaneId>,
    /// When the name is checked next, and the active pane the check was
    /// scheduled for, if a check is scheduled.
    pub(crate) name_due: Option<(Instant, PaneId)>,
    /// The panes `highlight-pane` named while they were not on show and no
    /// client has shown since, which flag the window. One that closed or
    /// moved away stays until the next is added or a client shows the window.
    pub(crate) unseen_highlights: BTreeSet<PaneId>,
}

impl Window {
    /// A window of one pane, laid out at the pane's size.
    pub(crate) fn new(id: WindowId, index: u32, pane: Pane) -> Window {
        let active = pane.id;
        let name = pane.program.clone();
        let window = Window {
            id,
            index,
            layout: Layout::new(active, pane.size),
            panes: BTreeMap::from([(active, pane)]),
            active,
            last_panes: History::new(),
            zoomed: false,
            name,
            automatic: true,
            name_stale: false,
            named_for: Some(active),
            name_due: None,
            unseen_highlights: BTreeSet::new(),
        };
        tracing::debug!(window = %id, index, name = %window.name, "window opened");
        window
    }

    /// The panes on show and where: each pane at its rectangle, or only the
    /// active pane over the whole window when zoomed.
    pub(crate) fn visible_rects(&self) -> Vec<(PaneId, Rect)> {
        if self.zoomed {
            vec![(self.active, self.layout.whole())]
        } else {
            self.layout.rects()
        }
    }

    /// Whether `pane` is on show when this window is: every pane, or only
    /// the active one when zoomed.
    pub(crate) fn shows(&self, pane: PaneId) -> bool {
        !self.zoomed || pane == self.active
    }

    /// Whether `pane` is one of the window's own, behind its zoomed one.
    fn covers(&self, pane: PaneId) -> bool {
        self.panes.contains_key(&pane) && !self.shows(pane)
    }

    /// Whether the window is flagged for a highlight not yet seen. While it
    /// is its session's `active` window, only that of a pane behind its zoomed
    /// one flags it.
    pub(crate) fn flagged(&self, active: bool) -> bool {
        self.unseen_highlights
            .iter()
            .any(|&pane| !active || self.covers(pane))
    }

    /// Notes that `pane`, one of the window's, was highlighted while not on
    /// show. It takes the place of any pane that is gone.
    pub(crate) fn flag_for(&mut self, pane: PaneId) {
        self.unseen_highlights
            .retain(|unseen| self.panes.contains_key(unseen));
        self.unseen_highlights.insert(pane);
    }

    /// Notes that a client shows the window: only the highlights of panes
    /// behind its zoomed one are still unseen.
    pub(crate) fn seen(&mut self) {
        let mut unseen = std::mem::take(&mut self.unseen_highlights);
        unseen.retain(|&pane| self.covers(pane));
        self.unseen_highlights = unseen;
    }

    /// The separators on show: none when zoomed.
    pub(crate) fn visible_separators(&self) -> Vec<Separator> {
        if self.zoomed {
            Vec::new()
        } else {
            self.layout.separators()
        }
    }

    /// Whether ticks move a highlight on show at state tick `tick`: any while
    /// a border is on show, and without one only a requested highlight that
    /// ripples `inward`.
    pub(crate) fn pulses(&self, tick: u64, inward: bool) -> bool {
        let runs = |mark: fn(&Pane) -> Option<Highlight>| {
            self.panes
                .values()
                .filter(|pane| self.shows(pane.id))
                .filter_map(mark)
                .any(|mark| mark.running(tick))
        };
        let asked = runs(|pane| pane.asked);
        (asked && inward)
            || ((asked || runs(|pane| pane.highlight)) && !self.visible_separators().is_empty())
    }

    /// Each pane in layout order with its number: its position in that
    /// order counted from `base` (`pane-base-index`), held at `u32::MAX`.
    pub(crate) fn numbered_panes(&self, base: u32) -> Vec<(u32, PaneId)> {
        let numbers = (0..).map(|position: u32| base.saturating_add(position));
        numbers.zip(self.layout.panes()).collect()
    }

    /// The size each pane should be: its rectangle, or the whole window for
    /// a zoomed active pane.
    pub(crate) fn pane_sizes(&self) -> Vec<(PaneId, Size)> {
        let window = self.layout.size();
        self.layout
            .rects()
            .into_iter()
            .map(|(id, rect)| {
                let zoomed = self.zoomed && id == self.active;
                (id, if zoomed { window } else { rect.size() })
            })
            .collect()
    }
}

/// A named session: windows, one of them active.
pub(crate) struct Session {
    /// This session's id.
    pub(crate) id: SessionId,
    /// The name clients attach by.
    pub(crate) name: String,
    /// The windows, by id.
    pub(crate) windows: BTreeMap<WindowId, Window>,
    /// The pane it was created with, which may have closed or moved to
    /// another session since.
    pub(crate) first_pane: PaneId,
    /// The window clients see.
    pub(crate) active: WindowId,
    /// The windows that were active before it, for `last-window` and for
    /// when the active one closes.
    pub(crate) last_windows: History<WindowId>,
    /// The size its windows are laid out at, which its attached clients give
    /// it under `window-size`; kept while none is attached and under `manual`.
    pub(crate) size: Size,
    /// Where new panes start while it can be used; in the home directory
    /// when it cannot, or when `None`.
    pub(crate) cwd: Option<PathBuf>,
    /// The variables its panes start with, from the client that created it or
    /// attached to it last. `None` while no client has given it any: its panes
    /// then start with the server's.
    pub(crate) environment: Option<ClientEnvironment>,
    /// The options it holds of its own.
    pub(crate) options: SessionOptions,
    /// When it was last used, in whole seconds since the Unix epoch: when a
    /// client last attached or moved to it, or sent input while attached to
    /// it, else when it was created.
    pub(crate) activity: u64,
    /// Whether the screen changed since frames were last sent, other than as
    /// [`Session::printed`] says.
    pub(crate) dirty: bool,
    /// Whether a pane on show printed, or an update one held ended, since
    /// frames were last sent. A client whose tree covers the panes is sent no
    /// frame for it.
    pub(crate) printed: bool,
}

impl Session {
    /// The window clients see.
    pub(crate) fn active_window(&self) -> Option<&Window> {
        self.windows.get(&self.active)
    }

    /// Whether `pane` is on show to whoever views the session: it is in the
    /// active window, and no other pane is zoomed over it.
    pub(crate) fn shows(&self, pane: PaneId) -> bool {
        self.active_window()
            .is_some_and(|window| window.panes.contains_key(&pane) && window.shows(pane))
    }

    /// Its first pane, while the session is still starting: the pane is in
    /// one of its windows, and the start of the pane's first process has yet
    /// to settle.
    pub(crate) fn first_start(&self) -> Option<PaneId> {
        self.windows
            .values()
            .find_map(|window| window.panes.get(&self.first_pane))
            .filter(|pane| pane.awaits_first_start())
            .map(|pane| pane.id)
    }
}

/// Where a client's keystrokes go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Focus {
    /// The session it is attached to.
    pub(crate) session: SessionId,
    /// That session's active window.
    pub(crate) window: WindowId,
    /// That window's active pane.
    pub(crate) pane: PaneId,
}

/// What a pressed mouse button is doing until it comes up. It belongs to
/// the buttons whose presses made it (the left button for a border drag
/// and a selecting drag, and each button its program heard pressed for a
/// program's): only their drags carry it on, and only their releases end
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grab {
    /// Dragging the border on the far side of `pane` along `axis`.
    Border {
        /// A pane against the border, on its first side.
        pane: PaneId,
        /// The axis of the split whose border moves.
        axis: Axis,
    },
    /// Held inside `pane`, whose program heard the press of each of
    /// `buttons`: it hears the drags while its pane is not in copy mode,
    /// and each of their releases while its pane is still on show
    /// (`State::mouse` names when it is dropped). It ends when the last of
    /// them comes up.
    Program {
        /// The pane.
        pane: PaneId,
        /// The buttons held whose presses the program heard.
        buttons: Buttons,
    },
    /// Held inside a pane whose press copy mode took: a drag selects.
    Select(Selecting),
}

impl Grab {
    /// The pane the button is held in; `None` for a border drag.
    pub(crate) fn pane(self) -> Option<PaneId> {
        match self {
            Grab::Border { .. } => None,
            Grab::Program { pane, .. } => Some(pane),
            Grab::Select(selecting) => Some(selecting.pane),
        }
    }

    /// Whether `button` is one of the buttons it belongs to.
    pub(crate) fn held_by(self, button: Button) -> bool {
        match self {
            Grab::Border { .. } | Grab::Select(_) => button == Button::Left,
            Grab::Program { buttons, .. } => buttons.contains(button),
        }
    }
}

/// A set of mouse buttons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Buttons(u8);

impl Buttons {
    /// The bit standing for `button`.
    fn bit(button: Button) -> u8 {
        match button {
            Button::Left => 1,
            Button::Middle => 2,
            Button::Right => 4,
            Button::Back => 8,
            Button::Forward => 16,
            Button::Tenth => 32,
            Button::Eleventh => 64,
        }
    }

    /// This set with `button` in it.
    pub(crate) fn with(self, button: Button) -> Buttons {
        Buttons(self.0 | Self::bit(button))
    }

    /// This set without `button`.
    pub(crate) fn without(self, button: Button) -> Buttons {
        Buttons(self.0 & !Self::bit(button))
    }

    /// Whether `button` is in it.
    pub(crate) fn contains(self, button: Button) -> bool {
        self.0 & Self::bit(button) != 0
    }

    /// Whether it has no button.
    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// A client's recent left presses that copy mode took, counted to tell a
/// double or triple click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Clicks {
    /// The pane pressed in.
    pub(crate) pane: PaneId,
    /// When the last press was.
    pub(crate) at: Instant,
    /// How many presses in a row: 1, 2 or 3.
    pub(crate) count: u8,
}

/// The copy of the word or line a double or triple click selected, waiting
/// to see whether a third press comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WaitingCopy {
    /// The pane.
    pub(crate) pane: PaneId,
    /// The selection the click made: the copy is made only while it lasts.
    pub(crate) run: SelectionRun,
    /// When it is made.
    pub(crate) due: Instant,
}

/// A left button held in a pane to select its text in copy mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selecting {
    /// The pane.
    pub(crate) pane: PaneId,
    /// The cell pressed, column then row from the pane's top-left corner:
    /// where the selection begins or is taken hold of.
    pub(crate) from: (u16, u16),
    /// The cell of the client's terminal the pointer was last on, column
    /// then row: at first the one pressed.
    pub(crate) pointer: (u16, u16),
    /// The selection, once a drag has started it or taken hold of it: the
    /// rest of the drag acts only while it lasts.
    pub(crate) run: Option<SelectionRun>,
    /// The scrolling at the top or bottom row of the part of the pane the
    /// client shows, or beyond it, while the drag scrolls there.
    pub(crate) edge: Option<EdgeScroll>,
}

/// The scrolling of a selecting drag that came to the top or bottom row of
/// the part of a pane its client shows, or is beyond it: copy mode moves a
/// line at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EdgeScroll {
    /// Whether its last step went up, at the top row, rather than down: a
    /// drag report at the other edge starts a new pace. Each step takes
    /// its way afresh from where [`Selecting::pointer`] now is.
    pub(crate) up: bool,
    /// When it next moves a line.
    pub(crate) next: Instant,
}

/// Where a client stands with the reporting modes its terminal should have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostModesSent {
    /// `HostModes` was dropped on a full outbox and is owed again.
    Owed,
    /// Nothing is owed.
    Current {
        /// How much of the mouse its terminal was last told to report in
        /// `HostModes`, `Off` before any.
        mouse: MouseReport,
        /// Whether its terminal was last told to report its focus, `false`
        /// before any.
        focus_events: bool,
    },
}

/// Where a window's entry is drawn on a frame's status bar row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusEntry {
    /// The columns it takes, never empty.
    pub(crate) cols: Range<u16>,
    /// The window it names.
    pub(crate) window: WindowId,
}

/// How one of a client's frames lays out the window it shows, and where its
/// status bar draws each window's entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Placement {
    /// Where the frame starts in the window, column then row.
    pub(crate) offset: (u16, u16),
    /// The row of the frame its status bar takes, if it has one.
    pub(crate) bar: Option<u16>,
    /// The window the frame shows, the session's active window when it was
    /// composed; `None` in the placement of no frame, before the client
    /// takes its first.
    pub(crate) window: Option<WindowId>,
    /// The window-list entries drawn on its status bar row, left to right,
    /// less any columns a box covers; none when it has no bar or a message
    /// covers the bar.
    pub(crate) entries: Vec<StatusEntry>,
}

impl Placement {
    /// Whether an event placed with this frame can be hit-tested against
    /// `window`: the frame shows it, or the client has taken no frame yet.
    pub(crate) fn places_on(&self, window: WindowId) -> bool {
        self.window.is_none_or(|shown| shown == window)
    }

    /// The window whose entry the frame's bar draws at `col`, if any.
    pub(crate) fn window_at(&self, col: u16) -> Option<WindowId> {
        self.entries
            .iter()
            .find(|entry| entry.cols.contains(&col))
            .map(|entry| entry.window)
    }
}

/// How a client's frames lay out the window they show. A frame handed to
/// the outbox is not on the client's screen until the client takes it, and
/// one replaced before that never is, so a mouse event is placed as the
/// frame taken last lays the window out, and dropped when that frame shows
/// another window than the one on show, unless it is the release of a held
/// button, which picks no target by where it lands. A placement also keeps
/// the bar's window entries, so a press on one is resolved against the frame
/// the client saw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FrameOffsets {
    /// The placement of the last frame the client took.
    taken: Placement,
    /// The placement of the last frame handed to the outbox.
    queued: Placement,
}

impl FrameOffsets {
    /// Records a frame placed at `placement` handed to the outbox.
    /// `replaced` says whether it replaced a frame the client never took;
    /// otherwise the frame queued before it was taken.
    pub(crate) fn queue(&mut self, placement: Placement, replaced: bool) {
        if !replaced {
            self.taken = std::mem::take(&mut self.queued);
        }
        self.queued = placement;
    }

    /// The placement of the frame on the client's screen: the one queued
    /// last unless it is still `waiting` to be taken.
    pub(crate) fn shown(&self, waiting: bool) -> &Placement {
        if waiting { &self.taken } else { &self.queued }
    }
}

/// A connected client as the state sees it.
pub(crate) struct ClientEntry {
    /// Where messages for this client go. Never waits.
    pub(crate) tx: OutboxSender,
    /// The client's terminal size.
    pub(crate) size: Size,
    /// The colours of the client's terminal, as far as it has told them.
    pub(crate) host_colors: HostColors,
    /// The variables it gives the sessions it creates or attaches to, or
    /// `None` until it has sent them.
    pub(crate) environment: Option<ClientEnvironment>,
    /// The session it shows, if any.
    pub(crate) attached: Option<SessionId>,
    /// Whether its next frame must be a full one rather than a diff: set
    /// when it connects or attaches, when it or its session is resized, and
    /// when the config is reloaded.
    pub(crate) needs_full: bool,
    /// Whether it is owed `HostModes`, and what it was last sent.
    pub(crate) host_modes: HostModesSent,
    /// The last frame handed to its outbox, which the next one is diffed
    /// against once the client has taken it.
    pub(crate) last_frame: Option<Grid>,
    /// How its frames lay out the window they show: its mouse events are
    /// placed as the frame it took last lays it out.
    pub(crate) offsets: FrameOffsets,
    /// The last terminal title queued for it; `None` until one is.
    pub(crate) title: Option<String>,
    /// Its prefix key state, kept between reads.
    pub(crate) keys: PrefixDecoder,
    /// The message on its message line: the status bar's row, or the bottom
    /// row without a bar.
    pub(crate) message: Option<Message>,
    /// The boxes shown over its panes, and those waiting.
    pub(crate) boxes: Boxes,
    /// The pane numbers `display-panes` put on its screen, while they show.
    pub(crate) picker: Option<Picker>,
    /// How many times `display-panes` has put pane numbers on its screen.
    pub(crate) pickers_shown: u64,
    /// What the mouse button it holds down is doing.
    pub(crate) grab: Option<Grab>,
    /// Its recent clicks, for telling a double or triple click.
    pub(crate) clicks: Option<Clicks>,
    /// Its double or triple click's copy, while it waits.
    pub(crate) waiting_copy: Option<WaitingCopy>,
    /// Whether its terminal has focus, as it last said, or `None` while that
    /// is not known: it has not said since it was attached, or it had focus
    /// when it was told not to report it any more.
    pub(crate) host_focused: Option<bool>,
    /// What took its keys when the paste in progress began, which takes all
    /// of that paste, whatever comes or goes meanwhile.
    pub(crate) paste_taker: Taker,
    /// The agent this connection is, once it has said hello as one. A seat
    /// is never attached to a session.
    pub(crate) agent: Option<AgentSeat>,
    /// The process behind the connection, as it was when it connected, or
    /// `None` if it could not be read.
    pub(crate) peer: Option<Lineage>,
    /// When it was last used, by input that counts as a use (see
    /// [`Activity::used`](crate::keys::Activity::used)) or by attaching, a
    /// move to another session included, in the state's count of uses: the
    /// attached client with the highest is the one a confirmation prompt asks,
    /// and of those attached to a session the one with the highest is the one
    /// a command line acts on.
    pub(crate) touched: u64,
}

impl ClientEntry {
    /// When the first of its message line and its boxes goes away by itself,
    /// if one does.
    pub(crate) fn overlay_due(&self) -> Option<Instant> {
        self.line_due().into_iter().chain(self.boxes.due()).min()
    }

    /// How the frame it took last is laid out.
    pub(crate) fn placement(&self) -> &Placement {
        self.offsets.shown(self.tx.frame_waiting())
    }

    /// When its message line goes away by itself, if it does.
    pub(crate) fn line_due(&self) -> Option<Instant> {
        self.message.as_ref()?.expiry
    }
}

/// The pane numbers on a client's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Picker {
    /// The window whose panes are numbered: the client's active window when
    /// they were put up.
    pub(crate) window: WindowId,
    /// The moment they go away by themselves, if they do.
    pub(crate) until: Option<Instant>,
    /// Which of the pane numbers put on the client's screen they are,
    /// counting from 1: numbers put up again over them are others.
    pub(crate) nth: u64,
}

/// What the server knows of the agent behind a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentSeat {
    /// The agent's id, never reused while the server lives.
    pub(crate) id: AgentId,
    /// The pane `None` targets: the pane the bridge was started in, if it
    /// existed when the agent said hello.
    pub(crate) origin_pane: Option<PaneId>,
    /// The name its MCP client gave, made safe to log and to show: it is
    /// logged and shown as the creator of the panes the agent made.
    pub(crate) label: String,
    /// The process its processes descend from ([`Lineage::root`]), if it runs
    /// in a pane. Gone with the seat, so a pid used again never matches it.
    pub(crate) root: Option<u32>,
    /// The questions the agent withdrew before they came, oldest first:
    /// they are not to show.
    pub(crate) withdrawn: VecDeque<String>,
    /// Whether a question or confirmation of it was open when the agents'
    /// states were last worked out.
    pub(crate) asks: bool,
}

/// A message on a client's message line, laid out once for the width it is
/// shown at rather than on every frame.
#[derive(Debug, Clone)]
pub(crate) struct Message {
    /// What was asked to be shown, as runs of text in their styles.
    pub(crate) spans: Vec<Span>,
    /// `spans` laid out on one row of the client's width.
    pub(crate) cells: Vec<Cell>,
    /// The moment it goes away by itself, if it does.
    pub(crate) expiry: Option<Instant>,
    /// Whether it is a warning, which is drawn over message boxes; any other
    /// is drawn under them.
    pub(crate) warning: bool,
    /// Which of the boxes and messages shown to the client it is, as
    /// [`Unshown::nth`] counts them.
    nth: u64,
}

impl Message {
    /// `unshown` laid out for a row of `cols` columns.
    pub(crate) fn new(unshown: Unshown, cols: u16) -> Message {
        let Unshown {
            notice,
            layer,
            expiry,
            nth,
        } = unshown;
        Message {
            cells: styled_cells(&notice.line, cols),
            spans: notice.line,
            expiry,
            warning: layer == MessageLayer::Warning,
            nth,
        }
    }

    /// Whether it leaves the line to `unshown`. A warning keeps the line,
    /// as does a message shown after `unshown`.
    pub(crate) fn yields_to(&self, unshown: &Unshown) -> bool {
        !self.warning && self.nth < unshown.nth
    }

    /// Lays the text out again for a row of `cols` columns.
    pub(crate) fn relayout(&mut self, cols: u16) {
        self.cells = styled_cells(&self.spans, cols);
    }

    /// The message's text, without its styles.
    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_label_keeps_only_visible_characters_and_keeps_32() {
        assert_eq!(visible_label("a\nb\x1b[31m"), "a\u{FFFD}b\u{FFFD}[31m");
        assert_eq!(
            visible_label("a\u{202E}b\u{200B}c\td"),
            "a\u{FFFD}b\u{FFFD}c\u{FFFD}d"
        );
        assert_eq!(visible_label("Claude Code 1.0 (x)"), "Claude Code 1.0 (x)");
        assert_eq!(visible_label(&"é".repeat(40)), "é".repeat(32));
        assert_eq!(visible_label(""), "");
    }

    #[test]
    fn dropped_replies_are_logged_at_once_then_at_most_every_interval() {
        let t0 = Instant::now();
        let mut dropped = DroppedReplies::new(PaneId(0));
        assert_eq!(dropped.record(6, t0), Some(6));
        assert_eq!(dropped.record(6, t0 + Duration::from_secs(1)), None);
        assert_eq!(dropped.record(6, t0 + Duration::from_secs(9)), None);
        assert_eq!(dropped.record(6, t0 + REPLY_DROP_LOG_EVERY), Some(18));
        assert_eq!(
            dropped.record(6, t0 + REPLY_DROP_LOG_EVERY + Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn only_a_zero_status_is_not_a_failure() {
        assert!(!PaneExit::Status(0).failed());
        for exit in [PaneExit::Status(1), PaneExit::Signal(9), PaneExit::Unknown] {
            assert!(exit.failed(), "{exit:?}");
        }
    }

    #[test]
    fn pane_id_displays_with_percent_prefix() {
        assert_eq!(PaneId(3).to_string(), "%3");
    }

    #[test]
    fn window_id_displays_with_at_prefix() {
        assert_eq!(WindowId(2).to_string(), "@2");
    }

    #[test]
    fn a_placement_places_on_the_window_its_frame_shows_or_on_any_before_a_frame() {
        assert!(Placement::default().places_on(WindowId(3)));
        let shown = Placement {
            window: Some(WindowId(1)),
            ..Placement::default()
        };
        assert!(shown.places_on(WindowId(1)));
        assert!(!shown.places_on(WindowId(0)));
    }

    #[test]
    fn a_placement_finds_the_window_drawn_at_a_column() {
        assert_eq!(
            Placement::default().window_at(5),
            None,
            "no frame, no entries"
        );
        let shown = Placement {
            entries: vec![
                StatusEntry {
                    cols: 4..8,
                    window: WindowId(0),
                },
                StatusEntry {
                    cols: 9..12,
                    window: WindowId(1),
                },
            ],
            ..Placement::default()
        };
        let at = |col| shown.window_at(col);
        assert_eq!(
            [at(3), at(4), at(7), at(8), at(9), at(11), at(12)],
            [
                None,
                Some(WindowId(0)),
                Some(WindowId(0)),
                None,
                Some(WindowId(1)),
                Some(WindowId(1)),
                None
            ]
        );
    }
}
