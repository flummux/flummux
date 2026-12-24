//! Where the server gets the time from, so tests can control it.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// A source of the current time.
pub(crate) trait Clock: Send {
    /// The current instant.
    fn now(&self) -> Instant;

    /// The current wall-clock time, in whole seconds since the Unix epoch,
    /// or 0 when the clock is set before it. It moves with the system's
    /// clock, so it may go back.
    fn unix_seconds(&self) -> u64;
}

/// The real clock.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn unix_seconds(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs())
    }
}

/// The Unix time a [`ManualClock`] starts at.
#[cfg(test)]
pub(crate) const MANUAL_START: u64 = 1_700_000_000;

/// A clock that only moves when a test advances it, or on each reading once
/// a test has given it a step. Clones share one time and one step, so a test
/// keeps a handle while the state owns another. Its Unix time starts at
/// [`MANUAL_START`] and moves with it.
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub(crate) struct ManualClock {
    shared: std::sync::Arc<std::sync::Mutex<Reading>>,
}

/// What every handle on a [`ManualClock`] shares.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
struct Reading {
    /// The time it gave at first.
    started: Instant,
    /// The time the next reading gives.
    now: Instant,
    /// How far each reading moves the clock on afterwards.
    step: std::time::Duration,
}

#[cfg(test)]
impl Default for Reading {
    fn default() -> Self {
        let now = Instant::now();
        Reading {
            started: now,
            now,
            step: std::time::Duration::ZERO,
        }
    }
}

#[cfg(test)]
impl ManualClock {
    /// Moves the clock forward by `by`.
    pub(crate) fn advance(&self, by: std::time::Duration) {
        self.shared.lock().unwrap().now += by;
    }

    /// From now on, each reading of [`Clock::now`] gives the current time and
    /// then moves the clock forward by `by`, so a test can let time pass
    /// between the steps of code it cannot pause.
    pub(crate) fn step_each_read(&self, by: std::time::Duration) {
        self.shared.lock().unwrap().step = by;
    }
}

#[cfg(test)]
impl Clock for ManualClock {
    fn now(&self) -> Instant {
        let mut reading = self.shared.lock().unwrap();
        let Reading { now, step, .. } = *reading;
        reading.now = now + step;
        now
    }

    fn unix_seconds(&self) -> u64 {
        let Reading { started, now, .. } = *self.shared.lock().unwrap();
        MANUAL_START + now.duration_since(started).as_secs()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_manual_clock_tells_unix_time_in_whole_seconds() {
        let clock = ManualClock::default();
        assert_eq!(clock.unix_seconds(), MANUAL_START);
        clock.advance(Duration::from_millis(1999));
        assert_eq!(clock.unix_seconds(), MANUAL_START + 1);
        clock.advance(Duration::from_millis(1));
        assert_eq!(clock.unix_seconds(), MANUAL_START + 2);
    }

    #[test]
    fn the_system_clock_tells_the_unix_time() {
        let local = u64::try_from(crate::local_time::now().unix).unwrap();
        assert!(SystemClock.unix_seconds().abs_diff(local) <= 5);
    }
}
