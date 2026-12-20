//! Wall-clock scheduling in America/Los_Angeles (handles PST/PDT).

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Datelike, Duration, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::America::Los_Angeles;

/// Parse `HH:MM`.
pub fn parse_run_at(s: &str) -> Result<NaiveTime> {
    let (h, m) = s.split_once(':').context("RUN_AT must look like 14:00")?;
    let t = NaiveTime::from_hms_opt(h.trim().parse()?, m.trim().parse()?, 0);
    match t {
        Some(t) => Ok(t),
        None => bail!("RUN_AT {s:?} is not a valid time"),
    }
}

/// Next Mon-Fri occurrence of `at` (Pacific time) strictly after `now`.
pub fn next_run(now: DateTime<Utc>, at: NaiveTime) -> DateTime<Utc> {
    let mut date = now.with_timezone(&Los_Angeles).date_naive();
    loop {
        if !matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            if let Some(t) = Los_Angeles.from_local_datetime(&date.and_time(at)).earliest() {
                let t = t.with_timezone(&Utc);
                if t > now {
                    return t;
                }
            }
        }
        date += Duration::days(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at2pm() -> NaiveTime {
        NaiveTime::from_hms_opt(14, 0, 0).unwrap()
    }

    #[test]
    fn winter_is_pst() {
        // Mon 2026-12-14 10:00Z is before 14:00 PST (22:00Z) that day.
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 10, 0, 0).unwrap();
        assert_eq!(next_run(now, at2pm()), Utc.with_ymd_and_hms(2026, 12, 14, 22, 0, 0).unwrap());
    }

    #[test]
    fn summer_is_pdt() {
        // 14:00 PDT = 21:00Z
        let now = Utc.with_ymd_and_hms(2026, 7, 7, 10, 0, 0).unwrap();
        assert_eq!(next_run(now, at2pm()), Utc.with_ymd_and_hms(2026, 7, 7, 21, 0, 0).unwrap());
    }

    #[test]
    fn friday_after_run_goes_to_monday() {
        // Fri 2026-12-18 23:00Z (15:00 PST) is past 14:00 -> Mon 2026-12-21.
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 23, 0, 0).unwrap();
        assert_eq!(next_run(now, at2pm()), Utc.with_ymd_and_hms(2026, 12, 21, 22, 0, 0).unwrap());
    }

    #[test]
    fn parses_run_at() {
        assert_eq!(parse_run_at("14:00").unwrap(), at2pm());
        assert!(parse_run_at("25:00").is_err());
        assert!(parse_run_at("noon").is_err());
    }
}
