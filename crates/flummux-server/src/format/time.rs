//! The time conversions of status formats: strftime's `%` letters, written
//! with C locale (English) names from a reading of the local time.

/// A reading of the local time, as plain fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalTime {
    /// The year, such as 2026.
    pub(crate) year: i32,
    /// The month, 1 to 12.
    pub(crate) month: u8,
    /// The day of the month, 1 to 31.
    pub(crate) day: u8,
    /// The hour, 0 to 23.
    pub(crate) hour: u8,
    /// The minute, 0 to 59.
    pub(crate) minute: u8,
    /// The second, 0 to 60.
    pub(crate) second: u8,
    /// The day of the week, 0 for Sunday to 6.
    pub(crate) weekday: u8,
    /// The day of the year, 1 to 366.
    pub(crate) yday: u16,
    /// The offset from UTC, in seconds east.
    pub(crate) offset: i32,
    /// The time zone's abbreviation, such as `UTC`.
    pub(crate) zone: String,
    /// The seconds since the Unix epoch.
    pub(crate) unix: i64,
}

/// A fixed reading for tests: Wednesday 2026-12-09 14:05:09 UTC.
#[cfg(test)]
pub(crate) fn sample_time() -> LocalTime {
    LocalTime {
        year: 2026,
        month: 12,
        day: 9,
        hour: 14,
        minute: 5,
        second: 9,
        weekday: 3,
        yday: 343,
        offset: 0,
        zone: "UTC".into(),
        unix: 1_796_825_109,
    }
}

/// A time conversion: what one `%` letter writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Conversion {
    /// `%a`: the weekday's abbreviated name.
    Weekday,
    /// `%A`: the weekday's full name.
    FullWeekday,
    /// `%b` and `%h`: the month's abbreviated name.
    Month,
    /// `%B`: the month's full name.
    FullMonth,
    /// `%d`: the day of the month, two digits.
    Day,
    /// `%D`: `%m/%d/%y`.
    Date,
    /// `%e`: the day of the month, padded with a space.
    SpaceDay,
    /// `%F`: `%Y-%m-%d`.
    IsoDate,
    /// `%H`: the hour of 24, two digits.
    Hour,
    /// `%I`: the hour of 12, two digits.
    Hour12,
    /// `%j`: the day of the year, three digits.
    YearDay,
    /// `%k`: the hour of 24, padded with a space.
    SpaceHour,
    /// `%l`: the hour of 12, padded with a space.
    SpaceHour12,
    /// `%m`: the month, two digits.
    MonthNumber,
    /// `%M`: the minute, two digits.
    Minute,
    /// `%p`: `AM` or `PM`.
    AmPm,
    /// `%R`: `%H:%M`.
    HourMinute,
    /// `%s`: the seconds since the Unix epoch.
    Unix,
    /// `%S`: the second, two digits.
    Second,
    /// `%T`: `%H:%M:%S`.
    Time,
    /// `%u`: the weekday, 1 for Monday to 7.
    WeekdayFromMonday,
    /// `%w`: the weekday, 0 for Sunday to 6.
    WeekdayFromSunday,
    /// `%y`: the year of the century, two digits.
    ShortYear,
    /// `%Y`: the year.
    Year,
    /// `%z`: the offset from UTC as `+hhmm` or `-hhmm`.
    Offset,
    /// `%Z`: the time zone's abbreviation.
    Zone,
}

impl Conversion {
    /// The conversion the letter after a `%` names, if any.
    pub(super) fn from_char(letter: char) -> Option<Conversion> {
        Some(match letter {
            'a' => Conversion::Weekday,
            'A' => Conversion::FullWeekday,
            'b' | 'h' => Conversion::Month,
            'B' => Conversion::FullMonth,
            'd' => Conversion::Day,
            'D' => Conversion::Date,
            'e' => Conversion::SpaceDay,
            'F' => Conversion::IsoDate,
            'H' => Conversion::Hour,
            'I' => Conversion::Hour12,
            'j' => Conversion::YearDay,
            'k' => Conversion::SpaceHour,
            'l' => Conversion::SpaceHour12,
            'm' => Conversion::MonthNumber,
            'M' => Conversion::Minute,
            'p' => Conversion::AmPm,
            'R' => Conversion::HourMinute,
            's' => Conversion::Unix,
            'S' => Conversion::Second,
            'T' => Conversion::Time,
            'u' => Conversion::WeekdayFromMonday,
            'w' => Conversion::WeekdayFromSunday,
            'y' => Conversion::ShortYear,
            'Y' => Conversion::Year,
            'z' => Conversion::Offset,
            'Z' => Conversion::Zone,
            _ => return None,
        })
    }

    /// Appends the conversion of `time` to `out`.
    pub(super) fn write(self, time: &LocalTime, out: &mut String) {
        let hour12 = (time.hour + 11) % 12 + 1;
        match self {
            Conversion::Weekday => out.push_str(abbreviated(weekday_name(time))),
            Conversion::FullWeekday => out.push_str(weekday_name(time)),
            Conversion::Month => out.push_str(abbreviated(month_name(time))),
            Conversion::FullMonth => out.push_str(month_name(time)),
            Conversion::Day => number(out, time.day, 2, '0'),
            Conversion::Date => joined(
                time,
                out,
                '/',
                &[Self::MonthNumber, Self::Day, Self::ShortYear],
            ),
            Conversion::SpaceDay => number(out, time.day, 2, ' '),
            Conversion::IsoDate => {
                joined(time, out, '-', &[Self::Year, Self::MonthNumber, Self::Day]);
            }
            Conversion::Hour => number(out, time.hour, 2, '0'),
            Conversion::Hour12 => number(out, hour12, 2, '0'),
            Conversion::YearDay => number(out, time.yday, 3, '0'),
            Conversion::SpaceHour => number(out, time.hour, 2, ' '),
            Conversion::SpaceHour12 => number(out, hour12, 2, ' '),
            Conversion::MonthNumber => number(out, time.month, 2, '0'),
            Conversion::Minute => number(out, time.minute, 2, '0'),
            Conversion::AmPm => out.push_str(if time.hour < 12 { "AM" } else { "PM" }),
            Conversion::HourMinute => joined(time, out, ':', &[Self::Hour, Self::Minute]),
            Conversion::Unix => number(out, time.unix, 1, '0'),
            Conversion::Second => number(out, time.second, 2, '0'),
            Conversion::Time => joined(time, out, ':', &[Self::Hour, Self::Minute, Self::Second]),
            Conversion::WeekdayFromMonday => number(out, (time.weekday + 6) % 7 + 1, 1, '0'),
            Conversion::WeekdayFromSunday => number(out, time.weekday, 1, '0'),
            Conversion::ShortYear => number(out, time.year.rem_euclid(100), 2, '0'),
            Conversion::Year => number(out, time.year, 1, '0'),
            Conversion::Offset => offset(out, time.offset),
            Conversion::Zone => out.push_str(&time.zone),
        }
    }
}

/// The weekdays' names, from Sunday.
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The months' names, from January.
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The name of `time`'s weekday; empty for a weekday out of range.
fn weekday_name(time: &LocalTime) -> &'static str {
    WEEKDAYS
        .get(usize::from(time.weekday))
        .copied()
        .unwrap_or_default()
}

/// The name of `time`'s month; empty for a month out of range.
fn month_name(time: &LocalTime) -> &'static str {
    usize::from(time.month)
        .checked_sub(1)
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or_default()
}

/// The first three letters of an English name.
fn abbreviated(name: &str) -> &str {
    name.get(..3).unwrap_or(name)
}

/// Appends each of `parts` of `time` to `out`, with `separator` between.
fn joined(time: &LocalTime, out: &mut String, separator: char, parts: &[Conversion]) {
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(separator);
        }
        part.write(time, out);
    }
}

/// Appends an offset of `seconds` east of UTC as `+hhmm` or `-hhmm`.
fn offset(out: &mut String, seconds: i32) {
    out.push(if seconds < 0 { '-' } else { '+' });
    let minutes = seconds.unsigned_abs() / 60;
    number(out, minutes / 60, 2, '0');
    number(out, minutes % 60, 2, '0');
}

/// Appends `value` in decimal, `fill` before it up to `width` characters.
fn number(out: &mut String, value: impl std::fmt::Display, width: usize, fill: char) {
    let digits = value.to_string();
    out.extend(std::iter::repeat_n(
        fill,
        width.saturating_sub(digits.len()),
    ));
    out.push_str(&digits);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the conversion of `letter` writes for `time`.
    fn converted(letter: char, time: &LocalTime) -> String {
        let mut out = String::new();
        Conversion::from_char(letter)
            .unwrap_or_else(|| panic!("%{letter} converts"))
            .write(time, &mut out);
        out
    }

    #[test]
    fn every_conversion_writes_the_sample() {
        let cases = [
            ('a', "Wed"),
            ('A', "Wednesday"),
            ('b', "Dec"),
            ('h', "Dec"),
            ('B', "December"),
            ('d', "09"),
            ('D', "12/09/26"),
            ('e', " 9"),
            ('F', "2026-12-09"),
            ('H', "14"),
            ('I', "02"),
            ('j', "343"),
            ('k', "14"),
            ('l', " 2"),
            ('m', "12"),
            ('M', "05"),
            ('p', "PM"),
            ('R', "14:05"),
            ('s', "1796825109"),
            ('S', "09"),
            ('T', "14:05:09"),
            ('u', "3"),
            ('w', "3"),
            ('y', "26"),
            ('Y', "2026"),
            ('z', "+0000"),
            ('Z', "UTC"),
        ];
        let time = sample_time();
        for (letter, expected) in cases {
            assert_eq!(converted(letter, &time), expected, "%{letter}");
        }
    }

    #[test]
    fn a_negative_offset_and_midnight() {
        let time = LocalTime {
            offset: -16_200,
            hour: 0,
            weekday: 0,
            ..sample_time()
        };
        assert_eq!(converted('z', &time), "-0430");
        assert_eq!(converted('I', &time), "12");
        assert_eq!(converted('p', &time), "AM");
        assert_eq!(converted('u', &time), "7");
        assert_eq!(converted('a', &time), "Sun");
    }

    #[test]
    fn other_letters_convert_nothing() {
        for letter in ['Q', 'c', 'x', '%', ' '] {
            assert_eq!(Conversion::from_char(letter), None, "%{letter}");
        }
    }
}
