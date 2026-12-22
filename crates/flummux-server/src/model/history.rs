//! What was active before, for going back.

/// What was active before, oldest first: each item at most once, and never
/// the one that is active now, which the history's owner holds.
pub(crate) struct History<T>(Vec<T>);

impl<T: Copy + PartialEq> History<T> {
    /// A history of nothing.
    pub(crate) fn new() -> History<T> {
        History(Vec::new())
    }

    /// Makes `item` the most recent one, moving it up if it is remembered
    /// already.
    pub(crate) fn visit(&mut self, item: T) {
        self.forget(item);
        self.0.push(item);
    }

    /// Removes `item`, if it is remembered.
    pub(crate) fn forget(&mut self, item: T) {
        self.0.retain(|remembered| *remembered != item);
    }

    /// The most recent one.
    pub(crate) fn previous(&self) -> Option<T> {
        self.0.last().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_recent_visit_is_the_previous_one_and_older_ones_move_up() {
        let mut history = History::new();
        assert_eq!(history.previous(), None);
        for item in [1, 2, 3] {
            history.visit(item);
        }
        assert_eq!(history.previous(), Some(3));
        history.forget(3);
        assert_eq!(history.previous(), Some(2));
        history.forget(1);
        history.forget(9);
        assert_eq!(history.previous(), Some(2));
        history.forget(2);
        assert_eq!(history.previous(), None);
    }

    #[test]
    fn a_second_visit_moves_an_item_up_without_repeating_it() {
        let mut history = History::new();
        for item in [1, 2, 1] {
            history.visit(item);
        }
        assert_eq!(history.0, [2, 1]);
        assert_eq!(history.previous(), Some(1));
    }
}
