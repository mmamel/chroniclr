//! Schwab OAuth2 (authorization-code flow). Adapted from daytradr-2.
//!
//! One-time: `chroniclr auth`, log in in a browser, paste the redirected URL.
//! Access tokens (~30 min) are refreshed automatically. The refresh token
//! expires after 7 days, after which `auth` must be re-run.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::env;
use std::path::Path;

const AUTHORIZE_URL: &str = "https://api.schwabapi.com/v1/oauth/authorize";
const TOKEN_URL: &str = "https://api.schwabapi.com/v1/oauth/token";

fn secret(name: &str) -> Result<String> {
    if let Ok(path) = env::var(format!("{name}_FILE")) {
        let v = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {name}_FILE at {path}"))?;
        return Ok(v.trim().to_string());
    }
    env::var(name).with_context(|| format!("missing env var {name} (or {name}_FILE)"))
}

#[derive(Clone)]
pub struct Credentials {
    pub app_key: String,
    pub app_secret: String,
    pub callback_url: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials").field("app_key", &self.app_key).finish_non_exhaustive()
    }
}

impl Credentials {
    /// Each setting is read from `NAME`, or, if `NAME_FILE` is set, from the
    /// file it points to (e.g. a Docker secret at /run/secrets/...).
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            app_key: secret("SCHWAB_APP_KEY")?,
            app_secret: secret("SCHWAB_APP_SECRET")?,
            callback_url: secret("SCHWAB_CALLBACK_URL")?,
        })
    }

    pub fn authorize_url(&self) -> String {
        format!(
            "{AUTHORIZE_URL}?client_id={}&redirect_uri={}",
            self.app_key,
            urlencoding::encode(&self.callback_url)
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds when the access token expires.
    pub access_expires_at: i64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
}

pub fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn load_tokens(path: &Path) -> Result<Tokens> {
    let raw = std::fs::read_to_string(path).with_context(|| {
        format!("reading {} (run `chroniclr auth` first)", path.display())
    })?;
    Ok(serde_json::from_str(&raw)?)
}

pub fn save_tokens(path: &Path, tokens: &Tokens) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(tokens)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Pull the `code` query parameter out of the URL the browser was redirected to.
pub fn extract_code(redirected_url: &str) -> Result<String> {
    let query = redirected_url
        .split_once('?')
        .map(|(_, q)| q)
        .context("no query string in pasted URL")?;
    for pair in query.split('&') {
        if let Some(v) = pair.strip_prefix("code=") {
            // Schwab codes end in `%40` ("@"); decode before use.
            return Ok(urlencoding::decode(v)?.into_owned());
        }
    }
    bail!("no `code` parameter in pasted URL")
}

async fn token_request(
    http: &reqwest::Client,
    creds: &Credentials,
    form: &[(&str, &str)],
) -> Result<Tokens> {
    let resp = http
        .post(TOKEN_URL)
        .basic_auth(&creds.app_key, Some(&creds.app_secret))
        .form(form)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        bail!("token endpoint returned {status}: {}", resp.text().await?);
    }
    let t: TokenResponse = resp.json().await?;
    Ok(Tokens {
        access_token: t.access_token,
        refresh_token: t.refresh_token,
        access_expires_at: now_secs() + t.expires_in,
    })
}

pub async fn exchange_code(
    http: &reqwest::Client,
    creds: &Credentials,
    code: &str,
) -> Result<Tokens> {
    token_request(
        http,
        creds,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", creds.callback_url.as_str()),
        ],
    )
    .await
}

pub async fn refresh(
    http: &reqwest::Client,
    creds: &Credentials,
    refresh_token: &str,
) -> Result<Tokens> {
    token_request(
        http,
        creds,
        &[("grant_type", "refresh_token"), ("refresh_token", refresh_token)],
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_decodes_code() {
        assert_eq!(
            extract_code("https://127.0.0.1/?code=abc%40&session=xyz").unwrap(),
            "abc@"
        );
    }

    #[test]
    fn missing_code_is_error() {
        assert!(extract_code("https://127.0.0.1/?foo=bar").is_err());
    }
}
