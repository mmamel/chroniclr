//! chroniclr: wakes at 14:00 Pacific (Mon-Fri), fetches 1-minute candles from
//! Schwab for each configured ticker and appends them to
//! `{DATA_DIR}/{TICKER}_1min_candle.csv`. Idle (blocked in a timer) otherwise.
//!
//! Commands: `run` (default, daemon) | `once` (sync now, then exit) | `auth`.

mod auth;
mod csv_store;
mod schedule;
mod schwab;
mod session;

use anyhow::{bail, Context, Result};
use chrono::{Duration, NaiveTime, Utc};
use std::path::{Path, PathBuf};
use std::time::Duration as StdDuration;
use tokio::io::{AsyncBufReadExt, BufReader};

use schwab::SchwabClient;

macro_rules! log {
    ($($arg:tt)*) => {
        eprintln!("{} {}", Utc::now().format("%Y-%m-%dT%H:%M:%SZ"), format!($($arg)*))
    };
}

struct Config {
    tickers: Vec<String>,
    data_dir: PathBuf,
    token_path: PathBuf,
    run_at: NaiveTime,
    backfill_days: i64,
    run_on_start: bool,
}

impl Config {
    fn from_env() -> Result<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let data_dir = PathBuf::from(var("DATA_DIR").unwrap_or_else(|| "/data".into()));
        let tickers: Vec<String> = var("TICKERS")
            .context("missing env var TICKERS (e.g. TICKERS=SPY,QQQ)")?
            .split(',')
            .map(|t| t.trim().to_uppercase())
            .filter(|t| !t.is_empty())
            .collect();
        if tickers.is_empty() {
            bail!("TICKERS is empty");
        }
        for t in &tickers {
            // Tickers become file names; keep them boring.
            if !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_') {
                bail!("invalid ticker {t:?}");
            }
        }
        Ok(Self {
            token_path: var("SCHWAB_TOKEN_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| data_dir.join("tokens.json")),
            data_dir,
            tickers,
            run_at: schedule::parse_run_at(&var("RUN_AT").unwrap_or_else(|| "14:00".into()))?,
            backfill_days: var("BACKFILL_DAYS").map(|v| v.parse()).transpose()?.unwrap_or(60),
            run_on_start: matches!(
                var("RUN_ON_START").as_deref().map(str::to_ascii_lowercase).as_deref(),
                Some("1" | "true" | "yes")
            ),
        })
    }
}

/// Fetch and append everything newer than the CSV's last row (or backfill if
/// the CSV doesn't exist). Returns the number of rows appended.
async fn sync_ticker(
    client: &mut SchwabClient,
    dir: &Path,
    ticker: &str,
    backfill_days: i64,
) -> Result<usize> {
    let path = csv_store::csv_path(dir, ticker);
    let now = Utc::now();
    let mut watermark = csv_store::last_time(&path)?;
    let start = match watermark {
        Some(t) => t + Duration::minutes(1),
        None => {
            log!("{ticker}: no CSV, backfilling up to {backfill_days} days");
            now - Duration::days(backfill_days)
        }
    };
    let mut cursor = start;
    let mut total = 0;
    while cursor < now {
        let chunk_end = (cursor + Duration::days(7)).min(now);
        let mut bars = client.one_minute_history(ticker, cursor, chunk_end).await?;
        // Regular hours only, strictly newer than what's stored, and never a
        // bar that is still forming.
        bars.retain(|c| {
            session::is_regular_hours(c.time)
                && c.time + Duration::minutes(1) <= now
                && watermark.map_or(true, |w| c.time > w)
        });
        bars.dedup_by_key(|c| c.time);
        csv_store::append(&path, &bars)?;
        if let Some(last) = bars.last() {
            watermark = Some(last.time);
        }
        total += bars.len();
        cursor = chunk_end;
        tokio::time::sleep(StdDuration::from_millis(300)).await; // stay far below rate limits
    }
    Ok(total)
}

/// One full pass over all tickers. A failing ticker doesn't stop the others.
/// The client (and its connection pool) is dropped when this returns.
async fn run_all(cfg: &Config) -> Result<()> {
    let mut client = SchwabClient::new(auth::Credentials::from_env()?, cfg.token_path.clone())?;
    let mut failures = 0;
    for t in &cfg.tickers {
        match sync_ticker(&mut client, &cfg.data_dir, t, cfg.backfill_days).await {
            Ok(n) => log!("{t}: appended {n} rows"),
            Err(e) => {
                failures += 1;
                log!("{t}: FAILED: {e:#}");
            }
        }
    }
    if failures > 0 {
        bail!("{failures} ticker(s) failed");
    }
    Ok(())
}

/// A pass with a few delayed retries (Schwab hiccups shouldn't lose the day;
/// appends resume from the CSV tail so retrying is safe).
async fn run_with_retries(cfg: &Config) {
    for attempt in 1..=4 {
        match run_all(cfg).await {
            Ok(()) => return,
            Err(e) => {
                log!("run attempt {attempt}/4 failed: {e:#}");
                if attempt < 4 {
                    tokio::time::sleep(StdDuration::from_secs(300)).await;
                }
            }
        }
    }
}

async fn daemon(cfg: Config) -> Result<()> {
    log!(
        "chroniclr started: tickers={:?} run_at={} PT data_dir={}",
        cfg.tickers,
        cfg.run_at,
        cfg.data_dir.display()
    );
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let work = async {
        if cfg.run_on_start {
            run_with_retries(&cfg).await;
        }
        loop {
            let next = schedule::next_run(Utc::now(), cfg.run_at);
            log!("next run at {next}");
            // Sleep in capped steps so clock changes can't strand us.
            loop {
                let left = next - Utc::now();
                if left <= Duration::zero() {
                    break;
                }
                let step = left.to_std().unwrap_or_default().min(StdDuration::from_secs(3600));
                tokio::time::sleep(step).await;
            }
            run_with_retries(&cfg).await;
        }
    };
    tokio::select! {
        _ = work => {},
        _ = tokio::signal::ctrl_c() => log!("SIGINT, exiting"),
        _ = term.recv() => log!("SIGTERM, exiting"),
    }
    Ok(())
}

async fn interactive_auth(token_path: &Path) -> Result<()> {
    let creds = auth::Credentials::from_env()?;
    println!("1. Open this URL and log in to Schwab:\n\n{}\n", creds.authorize_url());
    println!("2. After approving, your browser is redirected to your callback URL");
    println!("   (the page may fail to load; that's fine). Paste the full URL here:");
    print!("> ");
    use std::io::Write;
    std::io::stdout().flush()?;
    let mut line = String::new();
    BufReader::new(tokio::io::stdin()).read_line(&mut line).await?;
    let code = auth::extract_code(line.trim())?;
    let tokens = auth::exchange_code(&reqwest::Client::new(), &creds, &code).await?;
    if let Some(dir) = token_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    auth::save_tokens(token_path, &tokens)?;
    println!("Saved tokens to {}", token_path.display());
    Ok(())
}


#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "run".into());
    let cfg = Config::from_env()?;
    match cmd.as_str() {
        "run" => daemon(cfg).await,
        "once" => run_all(&cfg).await,
        "auth" => interactive_auth(&cfg.token_path).await,
        other => bail!("unknown command {other:?}; use run | once | auth"),
    }
}
