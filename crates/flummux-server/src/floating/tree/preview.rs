//! The preview under a tree's list: whether it shows, how large it is, and
//! which columns the items in it take. Sizes and columns are tmux's.

use std::ops::Range;

use flummux_protocol::Size;

/// The smallest panel body with a preview: a box of 40x21 without its frame.
const MIN_BODY: Size = Size { cols: 36, rows: 19 };
/// The columns of the preview there must be for each item shown, when several
/// are, before the arrows and the lines take theirs.
const MIN_COLUMN: u16 = 24;
/// The columns an arrow takes with the line beside it.
const ARROW_COLS: u16 = 3;
/// The fewest rows of the list over a big preview.
const MIN_LIST: usize = 2;

/// What a tree shows of its selected item under the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preview {
    /// Nothing: the list has every row.
    Off,
    /// The preview has about a third of the rows, or half under a short
    /// list.
    Normal,
    /// The preview has about three quarters of the rows.
    Big,
}

impl Preview {
    /// The one after it, in the order a key goes through them.
    pub(crate) fn next(self) -> Preview {
        match self {
            Preview::Off => Preview::Big,
            Preview::Big => Preview::Normal,
            Preview::Normal => Preview::Off,
        }
    }
}

/// Whether a panel body of this size has room for a preview.
pub(crate) fn has_room(body: Size) -> bool {
    body.cols >= MIN_BODY.cols && body.rows >= MIN_BODY.rows
}

/// How the rows of a tree's body are shared. With a preview, one row between
/// the list and it is the divider's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Split {
    /// The rows of the list.
    pub(crate) list: usize,
    /// The size of the preview, if one is on show.
    pub(crate) preview: Option<Size>,
}

/// Shares a tree's `body` between its list of `lines` lines and `preview`,
/// which is not on show in a body smaller than [`MIN_BODY`].
pub(crate) fn split(preview: Preview, lines: usize, body: Size) -> Split {
    let whole = Split {
        list: usize::from(body.rows),
        preview: None,
    };
    if !has_room(body) {
        return whole;
    }
    let rows = whole.list + 1;
    let list = match preview {
        Preview::Off => return whole,
        Preview::Normal if rows / 3 * 2 > lines => rows / 2,
        Preview::Normal => rows / 3 * 2,
        Preview::Big => (rows / 4).min(lines).max(MIN_LIST),
    };
    let left = u16::try_from(rows - list - 2).unwrap_or(u16::MAX);
    Split {
        list,
        preview: Some(Size::new(body.cols, left)),
    }
}

/// Which items a preview shows side by side, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Strip {
    /// The items shown.
    pub(crate) items: Range<usize>,
    /// The shift, brought within the ends.
    pub(crate) shift: isize,
    /// Whether items are left out on the left.
    pub(crate) left: bool,
    /// Whether items are left out on the right.
    pub(crate) right: bool,
    /// The preview's columns each item takes, without the line after it.
    pub(crate) columns: Vec<Range<u16>>,
}

/// Lays `total` items out in a preview of `cols` columns: all of them if
/// that is [`MIN_COLUMN`] for each, else as many as it is enough for and at
/// least one, `shift` items to the right of where item `current` is in view.
/// The arrows and the lines take their columns after that, so an item can have
/// fewer.
pub(crate) fn strip(total: usize, current: usize, shift: isize, cols: u16) -> Strip {
    let width = usize::from(cols);
    let narrowest = usize::from(MIN_COLUMN);
    let visible = if total * narrowest <= width {
        total
    } else {
        (width / narrowest).max(1)
    };
    let start = if current < visible {
        0
    } else if current >= total - visible {
        total - visible
    } else {
        current - visible / 2
    };
    let shift = shift.clamp(-signed(start), signed(total - start - visible));
    let start = start.saturating_add_signed(shift);
    let items = start..start + visible;
    let (left, right) = (items.start > 0, items.end < total);
    Strip {
        columns: columns(visible, left, right, cols),
        items,
        shift,
        left,
        right,
    }
}

/// `count` as a shift.
fn signed(count: usize) -> isize {
    isize::try_from(count).unwrap_or(isize::MAX)
}

/// The columns of `visible` items between the arrows on the `left` and the
/// `right`: all alike, each with a line after it but the last, which takes
/// what is left over.
fn columns(visible: usize, left: bool, right: bool, cols: u16) -> Vec<Range<u16>> {
    let lead = if left { ARROW_COLS } else { 0 };
    let tail = if right { ARROW_COLS } else { 0 };
    let count = u16::try_from(visible).unwrap_or(u16::MAX);
    let end = cols.saturating_sub(tail);
    let Some(each) = end.saturating_sub(lead).checked_div(count) else {
        return Vec::new();
    };
    (0..count)
        .map(|at| {
            let start = lead + at * each;
            let line = start + each.saturating_sub(1);
            start..if at + 1 == count { end } else { line }
        })
        .collect()
}

#[cfg(test)]
mod tests;
