//! US equity regular-session helpers (US/Eastern), copied from daytradr-2.

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Utc, Weekday};
use chrono_tz::America::New_York;

fn market_open() -> NaiveTime {
    NaiveTime::from_hms_opt(9, 30, 0).unwrap()
}

/// True on NYSE early-close (13:00 ET) days: July 3 and Dec 24 when Mon-Thu,
/// and the Friday after Thanksgiving.
fn is_early_close(date: NaiveDate) -> bool {
    let wd = date.weekday();
    let mon_thu = matches!(wd, Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu);
    match (date.month(), date.day()) {
        (7, 3) | (12, 24) => mon_thu,
        (11, d) => wd == Weekday::Fri && (23..=29).contains(&d),
        _ => false,
    }
}

fn session_close(date: NaiveDate) -> NaiveTime {
    let h = if is_early_close(date) { 13 } else { 16 };
    NaiveTime::from_hms_opt(h, 0, 0).unwrap()
}

/// True for bars starting Mon-Fri between 09:30 ET and the session close.
/// Schwab occasionally returns stray bars outside this.
pub fn is_regular_hours(t: DateTime<Utc>) -> bool {
    let et = t.with_timezone(&New_York);
    let weekday = !matches!(et.weekday(), Weekday::Sat | Weekday::Sun);
    weekday && et.time() >= market_open() && et.time() < session_close(et.date_naive())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn regular_hours() {
        // 2026-11-02 (Mon) 09:30 ET = 14:30Z
        assert!(is_regular_hours(Utc.with_ymd_and_hms(2026, 11, 2, 14, 30, 0).unwrap()));
        assert!(!is_regular_hours(Utc.with_ymd_and_hms(2026, 11, 2, 14, 29, 0).unwrap()));
        // 15:59 ET = 20:59Z is in, 16:00 ET is out
        assert!(is_regular_hours(Utc.with_ymd_and_hms(2026, 11, 2, 20, 59, 0).unwrap()));
        assert!(!is_regular_hours(Utc.with_ymd_and_hms(2026, 11, 2, 21, 0, 0).unwrap()));
        // Saturday
        assert!(!is_regular_hours(Utc.with_ymd_and_hms(2026, 11, 7, 15, 0, 0).unwrap()));
    }

    #[test]
    fn early_close_day() {
        // 2026-11-27 (Fri after Thanksgiving) closes 13:00 ET = 18:00Z
        assert!(is_regular_hours(Utc.with_ymd_and_hms(2026, 11, 27, 17, 59, 0).unwrap()));
        assert!(!is_regular_hours(Utc.with_ymd_and_hms(2026, 11, 27, 18, 0, 0).unwrap()));
    }
}
