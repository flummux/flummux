//! What one grid cell holds.

/// A colour as a program set it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Color {
    /// The terminal's default foreground or background.
    #[default]
    Default,
    /// A palette index.
    Indexed(u8),
    /// A true-colour value.
    Rgb(u8, u8, u8),
}

/// A set of text attributes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Attrs(u8);

impl Attrs {
    /// No attributes.
    pub const EMPTY: Attrs = Attrs(0);
    /// Bold.
    pub const BOLD: Attrs = Attrs(1);
    /// Dim.
    pub const DIM: Attrs = Attrs(1 << 1);
    /// Italic.
    pub const ITALIC: Attrs = Attrs(1 << 2);
    /// Underline, of any style.
    pub const UNDERLINE: Attrs = Attrs(1 << 3);
    /// Foreground and background swapped.
    pub const REVERSE: Attrs = Attrs(1 << 4);
    /// Hidden.
    pub const HIDDEN: Attrs = Attrs(1 << 5);
    /// Struck through.
    pub const STRIKE: Attrs = Attrs(1 << 6);

    /// Whether every attribute in `other` is set.
    pub fn contains(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }

    /// Sets every attribute in `other`.
    pub fn insert(&mut self, other: Attrs) {
        self.0 |= other.0;
    }

    /// Clears every attribute in `other`.
    pub fn remove(&mut self, other: Attrs) {
        self.0 &= !other.0;
    }
}

/// How a cell occupies the grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Width {
    /// One column.
    #[default]
    Normal,
    /// The first column of a double-width character. The cell to its right
    /// is always its [`Width::WideSpacer`].
    Wide,
    /// The second column of a double-width character; draws nothing.
    WideSpacer,
}

/// One grid cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The base character.
    pub ch: char,
    /// Column occupancy.
    pub width: Width,
    /// Foreground colour.
    pub fg: Color,
    /// Background colour.
    pub bg: Color,
    /// Text attributes.
    pub attrs: Attrs,
    marks: Option<Box<[char]>>,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            ch: ' ',
            width: Width::Normal,
            fg: Color::Default,
            bg: Color::Default,
            attrs: Attrs::EMPTY,
            marks: None,
        }
    }
}

impl Cell {
    /// The combining marks drawn over [`Cell::ch`], in the order they
    /// arrived.
    pub fn marks(&self) -> &[char] {
        self.marks.as_deref().unwrap_or_default()
    }

    /// Appends `mark` unless the cell already holds `cap` marks.
    pub(crate) fn push_mark(&mut self, mark: char, cap: usize) {
        let held = self.marks();
        if held.len() >= cap {
            return;
        }
        let mut grown = Vec::with_capacity(held.len() + 1);
        grown.extend_from_slice(held);
        grown.push(mark);
        self.marks = Some(grown.into_boxed_slice());
    }

    /// Turns the first half of a wide character into a blank `Normal` cell,
    /// keeping its colours and attributes.
    pub(crate) fn clear_wide(&mut self) {
        self.ch = ' ';
        self.width = Width::Normal;
        self.marks = None;
    }

    /// `ch` printed with `pen`'s colours and attributes.
    pub(crate) fn printed(ch: char, width: Width, pen: &Cell) -> Cell {
        Cell {
            ch,
            width,
            fg: pen.fg,
            bg: pen.bg,
            attrs: pen.attrs,
            marks: None,
        }
    }

    /// A blank cell with background `bg`, as erasing and scrolling leave.
    pub(crate) fn blank_with_bg(bg: Color) -> Cell {
        Cell {
            bg,
            ..Cell::default()
        }
    }
}
