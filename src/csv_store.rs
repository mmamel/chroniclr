//! Append-only CSV store: `{DATA_DIR}/{TICKER}_1min_candle.csv`.
//!
//! Format: `time,open,high,low,close,volume` with RFC 3339 UTC timestamps.
//! Memory use is constant: the last timestamp is found by reading only the
//! tail of the file, and new rows are appended without loading the file.

use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const HEADER: &str = "time,open,high,low,close,volume";

#[derive(Clone, Debug, PartialEq)]
pub struct Candle {
    pub time: DateTime<Utc>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

pub fn csv_path(dir: &Path, ticker: &str) -> PathBuf {
    dir.join(format!("{ticker}_1min_candle.csv"))
}

/// Timestamp of the last row, or `None` if the file is missing or has no rows.
pub fn last_time(path: &Path) -> Result<Option<DateTime<Utc>>> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("opening {}", path.display())),
    };
    let len = f.metadata()?.len();
    let take = len.min(4096);
    f.seek(SeekFrom::Start(len - take))?;
    let mut tail = String::new();
    f.take(take)
        .read_to_string(&mut tail)
        .with_context(|| format!("reading tail of {}", path.display()))?;
    let Some(line) = tail.lines().rev().find(|l| !l.trim().is_empty()) else {
        return Ok(None);
    };
    if line.starts_with("time,") {
        return Ok(None);
    }
    let ts = line.split(',').next().unwrap_or("");
    let t = DateTime::parse_from_rfc3339(ts)
        .with_context(|| format!("bad timestamp {ts:?} in last row of {}", path.display()))?;
    Ok(Some(t.with_timezone(&Utc)))
}

/// Append candles (already sorted, deduped and newer than the file's tail).
/// Creates the file with a header if needed.
pub fn append(path: &Path, candles: &[Candle]) -> Result<()> {
    if candles.is_empty() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    let len = f.metadata()?.len();
    let mut out = String::with_capacity(candles.len() * 64 + 64);
    if len == 0 {
        out.push_str(HEADER);
        out.push('\n');
    } else {
        // Guard against a file that doesn't end in a newline.
        f.seek(SeekFrom::Start(len - 1))?;
        let mut last = [0u8; 1];
        f.read_exact(&mut last)?;
        if last[0] != b'\n' {
            out.push('\n');
        }
    }
    for c in candles {
        out.push_str(&format!(
            "{},{},{},{},{},{}\n",
            c.time.to_rfc3339_opts(SecondsFormat::Secs, true),
            c.open,
            c.high,
            c.low,
            c.close,
            c.volume
        ));
    }
    f.write_all(out.as_bytes())?;
    f.sync_data()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn bar(min: i64) -> Candle {
        Candle {
            time: Utc.with_ymd_and_hms(2026, 11, 2, 14, 30, 0).unwrap() + Duration::minutes(min),
            open: 1.5,
            high: 2.0,
            low: 1.0,
            close: 1.75,
            volume: 100.0,
        }
    }

    #[test]
    fn append_and_read_last() {
        let dir = std::env::temp_dir().join(format!("chroniclr-test-{}", std::process::id()));
        let path = csv_path(&dir, "TST");
        let _ = std::fs::remove_file(&path);
        assert_eq!(last_time(&path).unwrap(), None);
        append(&path, &[bar(0), bar(1)]).unwrap();
        assert_eq!(last_time(&path).unwrap(), Some(bar(1).time));
        append(&path, &[bar(2)]).unwrap();
        assert_eq!(last_time(&path).unwrap(), Some(bar(2).time));
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 4);
        assert!(text.starts_with(HEADER));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
