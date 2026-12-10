//! Reading the local time, in the system's time zone.

use jiff::ZonedDateTime;

use crate::format::LocalTime;

/// The local time now, in the system's time zone (`TZ`, else the system's
/// configured zone, else UTC).
pub(crate) fn now() -> LocalTime {
    let now = ZonedDateTime::now();
    let timestamp = now.timestamp();
    let zone = now
        .time_zone()
        .to_offset_info(timestamp)
        .abbreviation()
        .to_owned();
    let [month, day, hour, minute, second, weekday] = [
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
        now.weekday().to_sunday_zero_offset(),
    ]
    .map(i8::unsigned_abs);
    LocalTime {
        year: i32::from(now.year()),
        month,
        day,
        hour,
        minute,
        second,
        weekday,
        yday: now.day_of_year().unsigned_abs(),
        offset: now.offset().seconds(),
        zone,
        unix: timestamp.as_second(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn now_is_consistent_with_the_system_clock() {
        let time = now();
        let system = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let system = i64::try_from(system).unwrap();
        assert!((time.unix - system).abs() <= 5, "{time:?} against {system}");
        assert!((1..=12).contains(&time.month), "{time:?}");
        assert!((1..=31).contains(&time.day), "{time:?}");
        assert!(time.hour < 24 && time.minute < 60 && time.second <= 60);
        assert!(time.weekday < 7 && (1..=366).contains(&time.yday));
        assert!(time.offset.abs() <= 18 * 3600, "{time:?}");
        assert!(!time.zone.is_empty(), "{time:?}");
        let of_day =
            i64::from(time.hour) * 3600 + i64::from(time.minute) * 60 + i64::from(time.second);
        assert_eq!(
            of_day,
            (time.unix + i64::from(time.offset)).rem_euclid(86_400)
        );
    }
}
