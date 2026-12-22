//! Local calendar days. A day is counted from 1970-01-01 in the user's own time zone, so
//! "today" turns over at local midnight.

/// Local calendar days since 1970-01-01.
pub type Day = i64;

/// The local day at `utc_seconds`, with the user's offset east of UTC in seconds.
pub fn local_day(utc_seconds: i64, utc_offset: i32) -> Day {
    utc_seconds
        .saturating_add(i64::from(utc_offset))
        .div_euclid(86_400)
}

/// (year, month, day) of `day`. Howard Hinnant's `civil_from_days`.
pub fn civil(day: Day) -> (i64, u32, u32) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Three letters for the day of the week. 1970-01-01 was a Thursday.
pub fn weekday(day: Day) -> &'static str {
    ["THU", "FRI", "SAT", "SUN", "MON", "TUE", "WED"][day.rem_euclid(7) as usize]
}

/// The month and day, as `12-24`.
pub fn month_day(day: Day) -> String {
    let (_, m, d) = civil(day);
    format!("{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_turn_over_at_local_midnight() {
        // 2026-12-21T23:30:00Z is already the 22nd in Tokyo (UTC+9) and still the 21st in UTC.
        let t = 1_797_895_800;
        assert_eq!(local_day(t, 0) + 1, local_day(t, 9 * 3600));
        assert_eq!(civil(local_day(t, 0)), (2026, 12, 21));
        assert_eq!(civil(local_day(t, 9 * 3600)), (2026, 12, 22));
        // Before the epoch, days still run back one at a time.
        assert_eq!(local_day(-1, 0), -1);
    }

    #[test]
    fn names_and_dates() {
        assert_eq!(weekday(0), "THU");
        let d = local_day(1_797_895_800, 0);
        assert_eq!(weekday(d), "MON");
        assert_eq!(month_day(d), "12-21");
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }
}
