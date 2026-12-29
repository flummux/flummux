//! Reading the local time, and writing a time as local time, in the system's
//! time zone.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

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

/// [`Zone::date_and_time`] in the system's time zone.
pub(crate) fn date_and_time(unix: u64) -> String {
    Zone::system().date_and_time(unix)
}

/// A time zone, to write times in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Zone(TimeZone);

/// UTC, for where the system's zone is not known.
impl Default for Zone {
    fn default() -> Zone {
        Zone(TimeZone::UTC)
    }
}

impl Zone {
    /// The system's time zone, as [`now`] takes it. This may read files, so
    /// it never runs on the state task.
    pub(crate) fn system() -> Zone {
        Zone(TimeZone::system())
    }

    /// `unix`, in seconds since the Unix epoch, as `2026-12-29 14:02:11`, in
    /// this zone; as the number itself when it is past what a date can show.
    /// Reads no file.
    pub(crate) fn date_and_time(&self, unix: u64) -> String {
        let second = i64::try_from(unix).ok();
        let time = second.and_then(|second| Timestamp::from_second(second).ok());
        time.map_or_else(
            || unix.to_string(),
            |time| {
                let local = time.to_zoned_datetime(self.0.clone());
                local.strftime("%Y-%m-%d %H:%M:%S").to_string()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn a_time_is_written_as_the_zones_date_and_time() {
        let eastern = || TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let written = |unix, zone| Zone(zone).date_and_time(unix);
        assert_eq!(written(1_700_000_000, TimeZone::UTC), "2023-11-14 22:13:20");
        assert_eq!(written(1_700_000_000, eastern()), "2023-11-14 17:13:20");
        assert_eq!(written(1_689_000_000, eastern()), "2023-07-10 10:40:00");
        assert_eq!(written(u64::MAX, TimeZone::UTC), "18446744073709551615");
    }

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
