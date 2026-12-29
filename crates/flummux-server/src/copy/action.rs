//! Copy mode's commands, the names `send-keys -X` knows them by, and
//! running them on a copy.

use super::{CopyMode, Ctx, Motion, Pos};
use crate::model::AgentId;

/// One copy-mode command, as `send-keys -X NAME` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyAction {
    /// Moves the cursor or the view.
    Move(Motion),
    /// Starts a selection by character at the cursor.
    BeginSelection,
    /// Drops the selection.
    ClearSelection,
    /// Starts a selection of whole lines at the cursor.
    SelectLine,
    /// Selects the word under the cursor.
    SelectWord,
    /// Changes the rectangle setting.
    Rect(RectChange),
    /// Swaps the selection's anchor and the cursor.
    OtherEnd,
    /// Ends copy mode.
    Cancel,
    /// Copies text into a paste buffer.
    Copy(CopyWhat),
}

/// What a copy-mode step at a cell does once the cursor is on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtCell {
    /// Nothing more.
    Move,
    /// Starts a selection by character there, or on the selection takes
    /// hold of its nearer end, to adjust it.
    BeginSelection,
    /// Selects the word there.
    SelectWord,
    /// Selects the line there.
    SelectLine,
}

impl AtCell {
    /// The copy-mode command run once the cursor is on the cell, if any.
    pub(crate) fn action(self) -> Option<CopyAction> {
        match self {
            AtCell::Move => None,
            AtCell::BeginSelection => Some(CopyAction::BeginSelection),
            AtCell::SelectWord => Some(CopyAction::SelectWord),
            AtCell::SelectLine => Some(CopyAction::SelectLine),
        }
    }
}

/// A change to the rectangle setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RectChange {
    /// Turns it on if it is off, and off if it is on.
    Toggle,
    /// Turns it on.
    On,
    /// Turns it off.
    Off,
}

/// What a copy copies, where it puts it and what happens next. Only the
/// names table builds one, so every copy has a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyWhat {
    source: CopySource,
    append: bool,
    then: AfterCopy,
}

impl CopyWhat {
    /// The text copied.
    #[cfg(test)]
    pub(crate) fn source(self) -> CopySource {
        self.source
    }

    /// Whether the text is appended to the newest automatic buffer rather
    /// than put in a new one.
    pub(crate) fn append(self) -> bool {
        self.append
    }

    /// What happens after a copy that did not fail.
    #[cfg(test)]
    pub(crate) fn then(self) -> AfterCopy {
        self.then
    }
}

/// What bounds a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CopyLimits {
    /// The agent that asks for it, or `None` for a person. With no
    /// selection, [`CopySource::Selection`] gives an agent no match of a
    /// search it did not type.
    pub(crate) agent: Option<AgentId>,
    /// The bytes past which its text is built no further.
    pub(crate) bytes: usize,
}

/// The text a copy copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopySource {
    /// The selection, or with none the search match at the cursor.
    Selection,
    /// From the cursor to the end of its logical line.
    EndOfLine,
    /// The cursor's logical line.
    Line,
}

/// What happens after a copy that did not fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterCopy {
    /// The selection is dropped.
    Clear,
    /// The selection stays.
    Keep,
    /// Copy mode ends.
    Cancel,
}

/// What an action came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Acted {
    /// The pane stays in copy mode.
    Stayed,
    /// Copy mode ends.
    Left,
    /// Text to copy, and what to do once it is copied.
    Copied {
        /// The text, empty when there is nothing to copy.
        text: String,
        /// Whether it is appended to the newest automatic buffer.
        append: bool,
        /// What happens after a copy that did not fail.
        then: AfterCopy,
    },
}

const fn copy(source: CopySource, append: bool, then: AfterCopy) -> CopyAction {
    CopyAction::Copy(CopyWhat {
        source,
        append,
        then,
    })
}

/// Every copy-mode command by its name, which is tmux's.
pub(super) const NAMES: &[(&str, CopyAction)] = &[
    ("cursor-left", CopyAction::Move(Motion::CursorLeft)),
    ("cursor-right", CopyAction::Move(Motion::CursorRight)),
    ("cursor-up", CopyAction::Move(Motion::CursorUp)),
    ("cursor-down", CopyAction::Move(Motion::CursorDown)),
    ("start-of-line", CopyAction::Move(Motion::StartOfLine)),
    ("end-of-line", CopyAction::Move(Motion::EndOfLine)),
    (
        "back-to-indentation",
        CopyAction::Move(Motion::BackToIndentation),
    ),
    ("next-word", CopyAction::Move(Motion::NextWord)),
    ("next-word-end", CopyAction::Move(Motion::NextWordEnd)),
    ("previous-word", CopyAction::Move(Motion::PreviousWord)),
    ("next-space", CopyAction::Move(Motion::NextSpace)),
    ("next-space-end", CopyAction::Move(Motion::NextSpaceEnd)),
    ("previous-space", CopyAction::Move(Motion::PreviousSpace)),
    ("top-line", CopyAction::Move(Motion::TopLine)),
    ("middle-line", CopyAction::Move(Motion::MiddleLine)),
    ("bottom-line", CopyAction::Move(Motion::BottomLine)),
    ("scroll-up", CopyAction::Move(Motion::ScrollUp)),
    ("scroll-down", CopyAction::Move(Motion::ScrollDown)),
    ("page-up", CopyAction::Move(Motion::PageUp)),
    ("page-down", CopyAction::Move(Motion::PageDown)),
    ("halfpage-up", CopyAction::Move(Motion::HalfpageUp)),
    ("halfpage-down", CopyAction::Move(Motion::HalfpageDown)),
    ("history-top", CopyAction::Move(Motion::HistoryTop)),
    ("history-bottom", CopyAction::Move(Motion::HistoryBottom)),
    ("begin-selection", CopyAction::BeginSelection),
    ("clear-selection", CopyAction::ClearSelection),
    ("select-line", CopyAction::SelectLine),
    ("select-word", CopyAction::SelectWord),
    ("rectangle-toggle", CopyAction::Rect(RectChange::Toggle)),
    ("rectangle-on", CopyAction::Rect(RectChange::On)),
    ("rectangle-off", CopyAction::Rect(RectChange::Off)),
    ("other-end", CopyAction::OtherEnd),
    ("cancel", CopyAction::Cancel),
    (
        "copy-selection",
        copy(CopySource::Selection, false, AfterCopy::Clear),
    ),
    (
        "copy-selection-no-clear",
        copy(CopySource::Selection, false, AfterCopy::Keep),
    ),
    (
        "copy-selection-and-cancel",
        CopyAction::COPY_SELECTION_AND_CANCEL,
    ),
    (
        "append-selection",
        copy(CopySource::Selection, true, AfterCopy::Clear),
    ),
    (
        "append-selection-and-cancel",
        copy(CopySource::Selection, true, AfterCopy::Cancel),
    ),
    (
        "copy-end-of-line",
        copy(CopySource::EndOfLine, false, AfterCopy::Clear),
    ),
    (
        "copy-end-of-line-and-cancel",
        copy(CopySource::EndOfLine, false, AfterCopy::Cancel),
    ),
    ("copy-line", copy(CopySource::Line, false, AfterCopy::Clear)),
    (
        "copy-line-and-cancel",
        copy(CopySource::Line, false, AfterCopy::Cancel),
    ),
];

/// tmux's `copy-pipe` names, each with the copy it stands for when it is
/// given no command.
pub(super) const ALIASES: &[(&str, &str)] = &[
    ("copy-pipe", "copy-selection"),
    ("copy-pipe-no-clear", "copy-selection-no-clear"),
    ("copy-pipe-and-cancel", "copy-selection-and-cancel"),
    ("copy-pipe-end-of-line", "copy-end-of-line"),
    (
        "copy-pipe-end-of-line-and-cancel",
        "copy-end-of-line-and-cancel",
    ),
    ("copy-pipe-line", "copy-line"),
    ("copy-pipe-line-and-cancel", "copy-line-and-cancel"),
];

impl CopyAction {
    /// `copy-selection-and-cancel`: what releasing a mouse drag runs, and
    /// what copies the word or line a double or triple click selected.
    pub(crate) const COPY_SELECTION_AND_CANCEL: CopyAction =
        copy(CopySource::Selection, false, AfterCopy::Cancel);

    /// The command named `name`, or one of the `copy-pipe` names; `None`
    /// for any other name.
    pub(crate) fn from_name(name: &str) -> Option<CopyAction> {
        let name = ALIASES
            .iter()
            .find(|&&(alias, _)| alias == name)
            .map_or(name, |&(_, canonical)| canonical);
        NAMES
            .iter()
            .find(|&&(known, _)| known == name)
            .map(|&(_, action)| action)
    }

    /// The command's name.
    #[expect(
        clippy::expect_used,
        reason = "only NAMES builds a CopyWhat and it lists every other action, which every_name_round_trips_and_aliases_map_to_copies pins"
    )]
    pub(crate) fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|&&(_, action)| action == self)
            .map(|&(name, _)| name)
            .expect("every action is in NAMES: motions and selections are all listed, and only NAMES builds a CopyWhat")
    }

    /// What the command copies, if it is a copy.
    pub(crate) fn copies(self) -> Option<CopyWhat> {
        match self {
            CopyAction::Copy(what) => Some(what),
            _ => None,
        }
    }
}

impl CopyMode {
    /// Runs `action`. A motion runs `count` times, stopping once nothing
    /// moves; any other action runs once. Copies copy nothing themselves:
    /// they give the text, built only until it is longer than `limits`
    /// allow. With `-e`, scrolling down to the bottom ends copy mode. An
    /// action that ends a rectangle brings a cursor past the text back to it,
    /// and one on the right half of a wide character to its left.
    pub(crate) fn act(
        &mut self,
        action: CopyAction,
        count: u32,
        ctx: &Ctx<'_>,
        limits: CopyLimits,
    ) -> Acted {
        match action {
            CopyAction::Move(motion) => return self.repeat(motion, count, ctx),
            CopyAction::BeginSelection => self.begin_selection(),
            CopyAction::ClearSelection => self.clear_selection(ctx),
            CopyAction::SelectLine => {
                self.return_to_text(ctx);
                self.select_line();
            }
            CopyAction::SelectWord => {
                self.return_to_text(ctx);
                self.select_word(ctx);
            }
            CopyAction::Rect(change) => {
                self.set_rect(match change {
                    RectChange::Toggle => !self.rect(),
                    RectChange::On => true,
                    RectChange::Off => false,
                });
                if !self.rect() {
                    self.return_to_text(ctx);
                }
            }
            CopyAction::OtherEnd => self.other_end(ctx),
            CopyAction::Cancel => return Acted::Left,
            CopyAction::Copy(what) => return self.copied(what, ctx, limits),
        }
        Acted::Stayed
    }

    fn repeat(&mut self, motion: Motion, count: u32, ctx: &Ctx<'_>) -> Acted {
        for _ in 0..count.max(1) {
            let before = (self.cursor, self.top);
            self.motion(motion, ctx);
            if (self.cursor, self.top) == before {
                break;
            }
        }
        let scrolls_down = matches!(
            motion,
            Motion::ScrollDown | Motion::PageDown | Motion::HalfpageDown
        );
        if scrolls_down && self.exit_at_bottom && self.at_bottom(ctx.rows) {
            Acted::Left
        } else {
            Acted::Stayed
        }
    }

    fn copied(&self, what: CopyWhat, ctx: &Ctx<'_>, limits: CopyLimits) -> Acted {
        let text = match what.source {
            CopySource::Selection if self.selection.is_some() => {
                self.selection_text(ctx.keys, limits.bytes)
            }
            CopySource::Selection => self.match_text(ctx.rows, limits),
            CopySource::EndOfLine => self.end_of_line_text(limits.bytes),
            CopySource::Line => self.line_text(self.cursor.line, ctx.keys, limits.bytes),
        };
        Acted::Copied {
            text,
            append: what.append,
            then: what.then,
        }
    }

    /// Moves the cursor to `pos`, as [`Self::move_to`] does, then runs
    /// what `then` asks for there. A selection to begin on the one there is
    /// takes hold of that one instead: see [`Self::take_hold`]. Any other
    /// also begins before the move, so that with the rectangle setting on
    /// its anchor may be past the text.
    pub(crate) fn act_at(&mut self, pos: Pos, then: AtCell, ctx: &Ctx<'_>) {
        if then == AtCell::BeginSelection {
            if self.take_hold(pos, ctx) {
                return;
            }
            self.begin_selection();
        }
        self.move_to(pos, ctx);
        if let Some(action) = then.action() {
            let no_copy = CopyLimits {
                agent: None,
                bytes: 0,
            };
            self.act(action, 1, ctx, no_copy);
        }
    }
}
