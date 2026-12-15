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
