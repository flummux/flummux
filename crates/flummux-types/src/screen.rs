//! What a screen is made of: its size, cells, colours and cursor, and how much
//! of the mouse its program asks for.

use crate::CursorStyle;
use serde::{Deserialize, Serialize};
use std::ops::BitOr;

/// Widest terminal the server accepts, in columns.
pub const MAX_COLS: u16 = 512;
/// Tallest terminal the server accepts, in rows.
pub const MAX_ROWS: u16 = 256;
/// Most marks kept on one cell: the characters drawn in it after its first
/// (see [`Marks`]).
///
/// The emulator keeps at most this many marks on a cell, which keeps a frame
/// of worst-case cells within one message, and decoding rejects a cell with
/// more.
pub const MAX_ZEROWIDTH: usize = 16;

/// A terminal size in cells. Both dimensions are between one and
/// [`MAX_COLS`] / [`MAX_ROWS`] when built by [`Size::new`] or decoded from the
/// wire, which clamps as `new` does. A size built from the public fields must
/// go through `new` to hold the bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Size {
    /// Width in columns.
    pub cols: u16,
    /// Height in rows.
    pub rows: u16,
}

impl Size {
    /// Builds a size, clamping each dimension into `1..=MAX`.
    ///
    /// The lower bound keeps a zero-sized terminal out of layout and PTY code.
    /// The upper bound matters because a wire size is untrusted: the server
    /// allocates a cell grid per frame, so an unbounded size would let one
    /// message exhaust memory. The caps are chosen so that a full frame of
    /// worst-case cells still fits in one message of the protocol, 16 MiB at
    /// most: a cell encodes to at most 98 bytes (a char is a length byte plus 4
    /// of UTF-8, 5; the marks are a length byte plus [`MAX_ZEROWIDTH`] chars,
    /// 81; the width 1; two RGB colours 4 each; the attribute bits at most 3),
    /// and 512 x 256 x 98 is about 12.8 MB.
    pub fn new(cols: u16, rows: u16) -> Size {
        Size {
            cols: cols.clamp(1, MAX_COLS),
            rows: rows.clamp(1, MAX_ROWS),
        }
    }

    /// The per-dimension minimum of two sizes.
    #[must_use]
    pub fn min(self, other: Size) -> Size {
        Size {
            cols: self.cols.min(other.cols),
            rows: self.rows.min(other.rows),
        }
    }

    /// The per-dimension maximum of two sizes.
    #[must_use]
    pub fn max(self, other: Size) -> Size {
        Size {
            cols: self.cols.max(other.cols),
            rows: self.rows.max(other.rows),
        }
    }

    /// Number of cells covered.
    pub fn area(self) -> usize {
        usize::from(self.cols) * usize::from(self.rows)
    }
}

impl<'de> Deserialize<'de> for Size {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Size, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename = "Size")]
        struct Wire {
            cols: u16,
            rows: u16,
        }
        let Wire { cols, rows } = Wire::deserialize(deserializer)?;
        Ok(Size::new(cols, rows))
    }
}

/// A cell colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    /// The terminal's default foreground or background.
    Default,
    /// A palette index.
    Indexed(u8),
    /// A true-colour value.
    Rgb(u8, u8, u8),
}

/// Text attribute bit set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attrs(u16);

impl Attrs {
    /// No attributes.
    pub const EMPTY: Attrs = Attrs(0);
    /// Bold.
    pub const BOLD: Attrs = Attrs(1);
    /// Dim.
    pub const DIM: Attrs = Attrs(1 << 1);
    /// Italic.
    pub const ITALIC: Attrs = Attrs(1 << 2);
    /// Underline.
    pub const UNDERLINE: Attrs = Attrs(1 << 3);
    /// Blink.
    pub const BLINK: Attrs = Attrs(1 << 4);
    /// Swapped foreground and background.
    pub const REVERSE: Attrs = Attrs(1 << 5);
    /// Hidden text.
    pub const HIDDEN: Attrs = Attrs(1 << 6);
    /// Strikethrough.
    pub const STRIKE: Attrs = Attrs(1 << 7);

    /// Every attribute with the SGR parameter that turns it on, in the order
    /// a renderer writes them.
    pub const SGR: [(Attrs, u8); 8] = [
        (Attrs::BOLD, 1),
        (Attrs::DIM, 2),
        (Attrs::ITALIC, 3),
        (Attrs::UNDERLINE, 4),
        (Attrs::BLINK, 5),
        (Attrs::REVERSE, 7),
        (Attrs::HIDDEN, 8),
        (Attrs::STRIKE, 9),
    ];

    /// Whether every bit of `other` is set.
    pub fn contains(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }

    /// These attributes with every bit of `other` cleared.
    #[must_use]
    pub fn without(self, other: Attrs) -> Attrs {
        Attrs(self.0 & !other.0)
    }

    /// Sets every bit of `other`.
    pub fn insert(&mut self, other: Attrs) {
        self.0 |= other.0;
    }
}

impl BitOr for Attrs {
    type Output = Attrs;

    fn bitor(self, rhs: Attrs) -> Attrs {
        Attrs(self.0 | rhs.0)
    }
}

/// How a cell occupies the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellWidth {
    /// One column.
    Normal,
    /// The first column of a double-width character.
    Wide,
    /// The trailing column of a double-width character; draws nothing.
    WideSpacer,
}

/// The marks of one cell: the characters drawn in it after its first. They are
/// combining marks and other zero-width characters, the further characters of
/// an emoji, and any character joined by a zero-width joiner (U+200D), a letter
/// included. The last two kinds may take columns when printed alone.
///
/// Almost no cell has any, so they are held behind a thin pointer that is null
/// when there are none, which keeps a [`Cell`] small. It is empty exactly when
/// the pointer is null, so equality is exact. It encodes as a plain sequence
/// of chars.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Marks(Option<Box<Box<[char]>>>);

impl Marks {
    /// No marks.
    pub const fn new() -> Marks {
        Marks(None)
    }

    /// The marks, in order.
    pub fn as_slice(&self) -> &[char] {
        self.0.as_deref().map_or(&[], |marks| &**marks)
    }

    /// An iterator over the marks.
    pub fn iter(&self) -> std::slice::Iter<'_, char> {
        self.as_slice().iter()
    }

    /// How many marks there are.
    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    /// Whether there are no marks.
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Appends a mark. The caller enforces any cap.
    pub fn push(&mut self, mark: char) {
        let mut marks = Vec::with_capacity(self.len() + 1);
        marks.extend_from_slice(self.as_slice());
        marks.push(mark);
        let marks = marks.into_boxed_slice();
        match &mut self.0 {
            Some(held) => **held = marks,
            None => self.0 = Some(Box::new(marks)),
        }
    }
}

impl From<Vec<char>> for Marks {
    fn from(marks: Vec<char>) -> Marks {
        if marks.is_empty() {
            Marks::new()
        } else {
            Marks(Some(Box::new(marks.into_boxed_slice())))
        }
    }
}

impl<'a> IntoIterator for &'a Marks {
    type Item = &'a char;
    type IntoIter = std::slice::Iter<'a, char>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl std::fmt::Debug for Marks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl Serialize for Marks {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.as_slice())
    }
}

/// Decoding rejects more than [`MAX_ZEROWIDTH`] marks: no emulator cell holds
/// more, and a client keeps unpainted cells, so an uncapped cell would let a
/// peer pin memory well beyond one message.
impl<'de> Deserialize<'de> for Marks {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Marks, D::Error> {
        deserializer.deserialize_seq(MarksVisitor)
    }
}

struct MarksVisitor;

impl<'de> serde::de::Visitor<'de> for MarksVisitor {
    type Value = Marks;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "at most {MAX_ZEROWIDTH} marks")
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Marks, A::Error> {
        let mut marks = Vec::new();
        while let Some(mark) = seq.next_element::<char>()? {
            if marks.len() == MAX_ZEROWIDTH {
                return Err(serde::de::Error::invalid_length(MAX_ZEROWIDTH + 1, &self));
            }
            marks.push(mark);
        }
        Ok(Marks::from(marks))
    }
}

/// One grid cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    /// The base character. It may be `'\t'`, marking the blank a tab started
    /// from; a renderer draws it, like any control character, as a
    /// space.
    pub ch: char,
    /// The characters drawn in the cell after `ch` (see [`Marks`]).
    pub zerowidth: Marks,
    /// Column occupancy.
    pub width: CellWidth,
    /// Foreground colour.
    pub fg: Color,
    /// Background colour.
    pub bg: Color,
    /// Text attributes.
    pub attrs: Attrs,
}

impl Cell {
    /// A space with default colours and no attributes.
    pub const fn blank() -> Cell {
        Cell {
            ch: ' ',
            zerowidth: Marks::new(),
            width: CellWidth::Normal,
            fg: Color::Default,
            bg: Color::Default,
            attrs: Attrs::EMPTY,
        }
    }
}

/// The visual style of a cell: its colours and attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// Foreground colour.
    pub fg: Color,
    /// Background colour.
    pub bg: Color,
    /// Text attributes.
    pub attrs: Attrs,
}

impl Style {
    /// Default colours and no attributes.
    pub const DEFAULT: Style = Style {
        fg: Color::Default,
        bg: Color::Default,
        attrs: Attrs::EMPTY,
    };

    /// The style of `cell`.
    pub fn of(cell: &Cell) -> Style {
        Style {
            fg: cell.fg,
            bg: cell.bg,
            attrs: cell.attrs,
        }
    }

    /// `ch` as a normal cell in this style.
    pub fn cell(self, ch: char) -> Cell {
        Cell {
            ch,
            fg: self.fg,
            bg: self.bg,
            attrs: self.attrs,
            ..Cell::blank()
        }
    }
}

impl Default for Cell {
    fn default() -> Cell {
        Cell::blank()
    }
}

/// Cursor position, visibility and style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// Zero-based row.
    pub row: u16,
    /// Zero-based column.
    pub col: u16,
    /// Whether the cursor is shown.
    pub visible: bool,
    /// The cursor's shape and blink, kept while it is hidden too.
    pub style: CursorStyle,
}

/// The colours a client's terminal draws text and background in when a
/// program asks for none, each as red, green and blue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostColors {
    /// The colour of text, `None` while it is not known.
    pub fg: Option<[u8; 3]>,
    /// The colour of the background, `None` while it is not known.
    pub bg: Option<[u8; 3]>,
}

/// How much of the mouse a terminal is to report, each level adding to the
/// one before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseReport {
    /// Nothing.
    #[default]
    Off,
    /// Presses, releases and the wheel (mode 1000).
    Click,
    /// Those, and movement while a button is held (mode 1002).
    Drag,
    /// Those, and all movement (mode 1003).
    Motion,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_clamps_to_one() {
        assert_eq!(Size::new(0, 0), Size { cols: 1, rows: 1 });
    }

    #[test]
    fn size_clamps_to_the_maximum() {
        let max = Size::new(MAX_COLS, MAX_ROWS);
        assert_eq!(Size::new(u16::MAX, u16::MAX), max);
        assert_eq!(Size::new(MAX_COLS + 1, MAX_ROWS + 1), max);
        assert_eq!(Size::new(MAX_COLS - 1, MAX_ROWS - 1).cols, MAX_COLS - 1);
        assert_eq!(
            Size::new(MAX_COLS, 3),
            Size {
                cols: MAX_COLS,
                rows: 3
            }
        );
    }

    #[test]
    fn pushed_marks_keep_their_order() {
        let mut marks = Marks::new();
        for mark in ['\u{301}', '\u{302}', '\u{303}'] {
            marks.push(mark);
        }
        assert_eq!(marks.as_slice(), ['\u{301}', '\u{302}', '\u{303}']);
        assert_eq!(marks, Marks::from(vec!['\u{301}', '\u{302}', '\u{303}']));
    }

    #[test]
    fn a_cell_is_24_bytes() {
        assert_eq!(size_of::<Cell>(), 24);
    }

    #[test]
    fn size_min_is_per_dimension() {
        assert_eq!(Size::new(80, 10).min(Size::new(40, 50)), Size::new(40, 10));
    }

    #[test]
    fn size_max_is_per_dimension() {
        assert_eq!(Size::new(80, 10).max(Size::new(40, 50)), Size::new(80, 50));
    }

    #[test]
    fn size_area_multiplies() {
        assert_eq!(Size::new(80, 24).area(), 1920);
    }

    #[test]
    fn attrs_combine_and_test() {
        let mut a = Attrs::BOLD | Attrs::UNDERLINE;
        assert!(a.contains(Attrs::BOLD));
        assert!(!a.contains(Attrs::ITALIC));
        a.insert(Attrs::ITALIC);
        assert!(a.contains(Attrs::BOLD | Attrs::ITALIC));
        assert!(Attrs::EMPTY.contains(Attrs::EMPTY));
    }

    #[test]
    fn default_cell_is_blank() {
        assert_eq!(Cell::default(), Cell::blank());
        assert_eq!(Cell::blank().ch, ' ');
    }
}
