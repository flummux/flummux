//! Seconds, as the tools take them, become the milliseconds of the wire.

use std::ops::RangeInclusive;

use crate::tools::InvalidParams;

/// Seconds as whole milliseconds, rounded to the nearest, within `range`.
/// `what` names the argument in the refusal.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is checked to be finite and within the range argument first"
)]
pub(super) fn millis(
    what: &str,
    seconds: f64,
    range: &RangeInclusive<u32>,
) -> Result<u32, InvalidParams> {
    let millis = (seconds * 1000.0).round();
    let (low, high) = (f64::from(*range.start()), f64::from(*range.end()));
    if !millis.is_finite() || millis < low || millis > high {
        return Err(InvalidParams(format!(
            "{what} must be between {} and {} seconds",
            low / 1000.0,
            high / 1000.0
        )));
    }
    Ok(millis as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_no_number_in_range_is_refused() {
        for seconds in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, 2.001] {
            let Err(InvalidParams(why)) = millis("x", seconds, &(1_000..=2_000)) else {
                panic!("{seconds} was accepted");
            };
            assert_eq!(why, "x must be between 1 and 2 seconds", "{seconds}");
        }
        assert_eq!(millis("x", 1.5, &(1_000..=2_000)).ok(), Some(1_500));
    }
}
