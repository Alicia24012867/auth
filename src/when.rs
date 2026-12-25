//! Times as people read them, in the site's time zone.

use crate::db::{DAY, HOUR, MINUTE, now};

/// The site keeps the time of Shanghai, which has no summer time.
const ZONE: i64 = 8 * HOUR;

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

/// A moment taken apart: year, month from 0, day, hour, minute.
fn parts(at: i64) -> (i64, usize, i64, i64, i64) {
    let local = at + ZONE;
    let (days, rest) = (local.div_euclid(DAY), local.rem_euclid(DAY));
    // Years here begin in March, so a leap day is the last of its year.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = (month + 2) % 12;
    let year = era * 400 + year + i64::from(month < 2);
    (year, month.unsigned_abs() as usize, day, rest / HOUR, rest % HOUR / MINUTE)
}

/// 24 December 2026
pub fn date(at: i64) -> String {
    let (year, month, day, ..) = parts(at);
    format!("{day} {} {year}", MONTHS[month])
}

/// 24 Dec 2026, 08:31
pub fn time(at: i64) -> String {
    let (year, month, day, hour, minute) = parts(at);
    format!("{day} {} {year}, {hour:02}:{minute:02}", &MONTHS[month][..3])
}

/// 08:31
pub fn clock(at: i64) -> String {
    let (.., hour, minute) = parts(at);
    format!("{hour:02}:{minute:02}")
}

/// Today, Yesterday, 22 December, or with its year if that is over
pub fn day(at: i64) -> String {
    match (now() + ZONE).div_euclid(DAY) - (at + ZONE).div_euclid(DAY) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => {
            let (year, month, day, ..) = parts(at);
            let this_year = parts(now()).0 == year;
            if this_year { format!("{day} {}", MONTHS[month]) } else { date(at) }
        }
    }
}

/// For the `datetime` of an element, in UTC.
pub fn machine(at: i64) -> String {
    let (year, month, day, hour, minute) = parts(at - ZONE);
    format!("{year:04}-{:02}-{day:02}T{hour:02}:{minute:02}Z", month + 1)
}

fn some(count: i64, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// How long a stretch of time is, roughly: 5 minutes, 3 hours, 12 days.
fn length(seconds: i64) -> String {
    match seconds {
        MINUTE..HOUR => some(seconds / MINUTE, "minute"),
        ..DAY => some(seconds / HOUR, "hour"),
        _ => some(seconds / DAY, "day"),
    }
}

/// just now, 5 minutes ago, 3 days ago, or the date once it is long past
pub fn ago(at: i64) -> String {
    match now() - at {
        ..MINUTE => "just now".into(),
        past if past < 14 * DAY => format!("{} ago", length(past)),
        _ => {
            let (year, month, day, ..) = parts(at);
            format!("{day} {} {year}", &MONTHS[month][..3])
        }
    }
}

/// What is left until then: 5 minutes, 3 days
pub fn left(at: i64) -> String {
    // Rounded, or a link made for a week would have six days left at once.
    let seconds = (at - now()).max(0);
    let unit = if seconds >= DAY {
        DAY
    } else if seconds >= HOUR {
        HOUR
    } else {
        MINUTE
    };
    length((seconds + unit / 2) / unit * unit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_have_their_dates() {
        assert_eq!(time(0), "1 Jan 1970, 08:00");
        assert_eq!(time(1_798_041_600), "24 Dec 2026, 00:00");
        assert_eq!(date(1_798_041_599), "23 December 2026");
        assert_eq!(date(951_782_400), "29 February 2000");
        assert_eq!(date(1_709_222_400), "1 March 2024");
        assert_eq!(date(1_709_222_399), "29 February 2024");
        assert_eq!(machine(1_798_041_600), "2026-12-23T16:00Z");
        assert_eq!(time(-1), "1 Jan 1970, 07:59");
    }

    #[test]
    fn days_have_names() {
        assert_eq!(clock(1_798_041_600 + 8 * HOUR + 31 * MINUTE + 59), "08:31");
        assert_eq!(day(now()), "Today");
        assert_eq!(day(now() - DAY), "Yesterday");
        assert_eq!(day(1_709_222_400), "1 March 2024");
        let before = now() - 2 * DAY;
        assert!(date(before).starts_with(&day(before)));
    }

    #[test]
    fn stretches_of_time_are_rough() {
        assert_eq!(ago(now()), "just now");
        assert_eq!(ago(now() - 61), "1 minute ago");
        assert_eq!(ago(now() - 3 * HOUR), "3 hours ago");
        assert_eq!(ago(now() - 26 * HOUR), "1 day ago");
        assert_eq!(left(now() + 7 * DAY - 2), "7 days");
        assert_eq!(left(now() + HOUR), "1 hour");
        assert_eq!(left(now() + 90 * MINUTE), "2 hours");
        assert_eq!(left(now() + 40 * MINUTE), "40 minutes");
    }
}
