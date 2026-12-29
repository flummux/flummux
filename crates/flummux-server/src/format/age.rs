//! How long ago a time was, for the `t/r` modifier.

/// How long before `now` the time `text` was, both in Unix seconds, in its
/// two largest units as tmux writes it (`2d3h`, `1h1m`, `2m23s`, `5s`), the
/// second left out when it is 0. Empty when `text` is no time, is 0 or comes
/// after `now`.
pub(super) fn relative(text: &str, now: u64) -> String {
    let age = text
        .parse()
        .ok()
        .filter(|&time: &u64| time > 0)
        .and_then(|time| now.checked_sub(time));
    let Some(seconds) = age else {
        return String::new();
    };
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    let (large, unit, small, next) = match (days, hours, minutes) {
        (0, 0, 0) => return format!("{seconds}s"),
        (0, 0, _) => (minutes, 'm', seconds % 60, 's'),
        (0, _, _) => (hours, 'h', minutes % 60, 'm'),
        _ => (days, 'd', hours % 24, 'h'),
    };
    if small == 0 {
        format!("{large}{unit}")
    } else {
        format!("{large}{unit}{small}{next}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_age_is_its_two_largest_units() {
        const NOW: u64 = 1_700_000_000;
        for (age, text) in [
            (0, "0s"),
            (59, "59s"),
            (60, "1m"),
            (61, "1m1s"),
            (143, "2m23s"),
            (3599, "59m59s"),
            (3600, "1h"),
            (3605, "1h"),
            (3661, "1h1m"),
            (86_399, "23h59m"),
            (86_400, "1d"),
            (86_700, "1d"),
            (90_061, "1d1h"),
            (40_000_000, "462d23h"),
        ] {
            assert_eq!(relative(&(NOW - age).to_string(), NOW), text, "{age}");
        }
    }

    #[test]
    fn what_is_no_time_in_the_past_has_no_age() {
        for text in ["", "0", "abc", "12x", "-5", "101"] {
            assert_eq!(relative(text, 100), "", "{text:?}");
        }
    }
}
