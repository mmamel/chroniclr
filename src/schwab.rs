//! Minimal Schwab market-data client: 1-minute price history only.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::path::PathBuf;

use crate::auth::{self, Credentials, Tokens};
use crate::csv_store::Candle;

const MARKET_DATA: &str = "https://api.schwabapi.com/marketdata/v1";

pub struct SchwabClient {
    http: reqwest::Client,
    creds: Credentials,
    tokens: Tokens,
    token_path: PathBuf,
}

#[derive(Deserialize)]
struct PriceHistory {
    #[serde(default)]
    candles: Vec<RawCandle>,
}

#[derive(Deserialize)]
struct RawCandle {
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    /// Epoch milliseconds.
    datetime: i64,
}

impl SchwabClient {
    pub fn new(creds: Credentials, token_path: PathBuf) -> Result<Self> {
        let tokens = auth::load_tokens(&token_path)?;
        Ok(Self {
            http: reqwest::Client::new(),
            creds,
            tokens,
            token_path,
        })
    }

    /// Valid access token, refreshing (and persisting) it if close to expiry.
    async fn bearer(&mut self) -> Result<String> {
        if self.tokens.access_expires_at - auth::now_secs() < 60 {
            let fresh = auth::refresh(&self.http, &self.creds, &self.tokens.refresh_token)
                .await
                .context(
                    "refreshing access token (refresh token probably expired; re-run `chroniclr auth`)",
                )?;
            auth::save_tokens(&self.token_path, &fresh)?;
            self.tokens = fresh;
        }
        Ok(self.tokens.access_token.clone())
    }

    /// Regular-hours 1-minute candles for `symbol` between `start` and `end`,
    /// oldest first. Days older than Schwab's retention (~48 days) come back empty.
    pub async fn one_minute_history(
        &mut self,
        symbol: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<Candle>> {
        let start_ms = start.timestamp_millis().to_string();
        let end_ms = end.timestamp_millis().to_string();
        let params: [(&str, &str); 7] = [
            ("symbol", symbol),
            ("periodType", "day"),
            ("frequencyType", "minute"),
            ("frequency", "1"),
            ("startDate", start_ms.as_str()),
            ("endDate", end_ms.as_str()),
            ("needExtendedHoursData", "false"),
        ];
        let resp = self
            .http
            .get(format!("{MARKET_DATA}/pricehistory"))
            .bearer_auth(self.bearer().await?)
            .query(&params)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            bail!("pricehistory returned {status}: {}", resp.text().await?);
        }
        let body: PriceHistory = resp.json().await?;
        let mut candles: Vec<Candle> = body
            .candles
            .into_iter()
            .filter_map(|c| {
                Some(Candle {
                    time: DateTime::from_timestamp_millis(c.datetime)?,
                    open: c.open,
                    high: c.high,
                    low: c.low,
                    close: c.close,
                    volume: c.volume,
                })
            })
            .collect();
        candles.sort_by_key(|c| c.time);
        Ok(candles)
    }
}
