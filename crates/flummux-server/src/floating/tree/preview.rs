//! The preview under a tree's list: whether it shows and how large it is.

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
