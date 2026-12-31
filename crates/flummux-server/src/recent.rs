//! How often something happened in the last span of time, for what is
//! limited by that.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// When something that is limited last happened, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Recent(VecDeque<Instant>);

impl Recent {
    /// How often it happened in the `span` that ends at `now`.
    pub(crate) fn count(&self, now: Instant, span: Duration) -> usize {
        self.0.iter().filter(|&&at| within(at, now, span)).count()
    }

    /// Notes that it happens at `now`, dropping what is older than `span`.
    pub(crate) fn record(&mut self, now: Instant, span: Duration) {
        self.0.retain(|&at| within(at, now, span));
        self.0.push_back(now);
    }
}

/// Whether `at` is in the `span` that ends at `now`.
fn within(at: Instant, now: Instant, span: Duration) -> bool {
    now.saturating_duration_since(at) < span
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_older_than_the_span_is_dropped() {
        let (t0, span) = (Instant::now(), Duration::from_secs(60));
        let mut recent = Recent::default();
        for _ in 0..5 {
            recent.record(t0, span);
        }
        assert_eq!(recent.count(t0, span), 5);
        let later = t0 + span;
        assert_eq!(recent.count(later, span), 0);
        recent.record(later, span);
        assert_eq!(recent.0.len(), 1);
    }
}
