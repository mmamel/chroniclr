# chroniclr

A tiny Rust worker that wakes up once a day at **14:00 Pacific** (Mon–Fri,
PST/PDT handled automatically), pulls **1-minute candles** from the Charles
Schwab API for a set of tickers, and appends them to
`data/{TICKER}_1min_candle.csv`. The rest of the day it sleeps in a timer and
uses essentially no CPU.

14:00 PT is 17:00 ET, after the regular session (including early-close days)
has finished, so each run captures complete sessions.

## CSV format

```
time,open,high,low,close,volume
2026-11-02T14:30:00Z,759.46,759.67,759.19,759.455,515305
```

* `time` is the bar's open time in UTC (RFC 3339).
* Regular trading hours only (09:30–16:00 ET, 13:00 on early-close days), the
  same as the daytradr-2 backtest cache.
* **Append-only**: each run reads just the tail of the CSV to find the last
  timestamp and fetches only newer bars. Missed days are caught up
  automatically on the next run, as long as they are within Schwab's retention.
* **Backfill**: if a ticker's CSV doesn't exist, chroniclr requests up to
  `BACKFILL_DAYS` (default 60) of history. Schwab keeps roughly 48 days of
  1-minute bars; older days simply come back empty.
* `data/SPY_1min_candle.csv` was seeded from daytradr-2's `data/SPY_1m.json`
  (2026-11-02 → 2026-12-16).

## Setup

1. Create a Schwab developer app (https://developer.schwab.com) with the
   Market Data API enabled and note the app key, secret and callback URL.
2. Configure:

   ```bash
   cp .env.example .env
   ```

   Edit `.env` and fill in the credentials (plain `KEY=value` lines, no quotes):

   ```
   SCHWAB_APP_KEY=...
   SCHWAB_APP_SECRET=...
   SCHWAB_CALLBACK_URL=https://127.0.0.1
   TICKERS=SPY
   ```

   `.env` is git-ignored and excluded from the image. Docker loads it at run
   time through `env_file`.

3. Make `data/` writable by the container user (default uid/gid `10001`;
   override with `CHRONICLR_UID`/`CHRONICLR_GID` in your shell or `.env`).
   Docker Desktop on macOS needs nothing; on Linux:

   ```bash
   sudo chown -R 10001:10001 data
   ```

   **File ownership note (Linux):** after the `chown`, the CSVs stay
   world-readable (mode 644), so your backtests can read them without `sudo`.
   But you cannot edit, delete or add files in `data/` without `sudo`, and
   `data/tokens.json` is mode 0600 owned by 10001, so reading it needs
   `sudo cat data/tokens.json`. If you'd rather own everything yourself, skip
   the `chown` and run the container as your user instead:

   ```bash
   export CHRONICLR_UID=$(id -u) CHRONICLR_GID=$(id -g)
   ```

   (Why: file owners are compared as raw numbers, and a bind mount keeps the
   host's owner, so the container's uid must match the folder's owner.)

### Windows (PowerShell + Docker Desktop)

Install [Docker Desktop](https://www.docker.com/products/docker-desktop/) with
the WSL 2 backend and make sure it is running. Then, from the project folder in
PowerShell, replace steps 2 and 3 above with:

```powershell
Copy-Item .env.example .env
# edit .env in Notepad or VS Code: SCHWAB_APP_KEY, SCHWAB_APP_SECRET,
# SCHWAB_CALLBACK_URL, TICKERS (plain KEY=value lines, no quotes)
```

* There is no `chmod` or `chown` step. Docker Desktop makes bind mounts
  writable by the container, so `data/` needs no changes.
* Don't set `CHRONICLR_UID`/`CHRONICLR_GID`; the defaults work.
* If the project lives inside a WSL distro (for example `\\wsl$\Ubuntu\...`),
  open that distro's shell and follow the Linux steps instead.

The `docker compose` commands in the next section work unchanged in
PowerShell. If you use plain `docker run` instead, `$PWD` and the line
continuation differ (a backtick, not a backslash):

```powershell
docker build -t chroniclr .
docker run --rm -it --env-file .env -v "${PWD}/data:/data" chroniclr auth
docker run -d --name chroniclr --restart unless-stopped `
  --memory 32m --cpus 0.25 --env-file .env -v "${PWD}/data:/data" chroniclr
```

## Build and start the container
## use this one

```bash
# build the image
docker compose build

# one-time (and then ~weekly) Schwab login; saves data/tokens.json
docker compose run --rm chroniclr auth

# start it in the background; it restarts automatically (also after reboots)
docker compose up -d

# watch logs / stop
docker compose logs -f
docker compose down
```

Without compose:

```bash
docker build -t chroniclr .
docker run --rm -it --env-file .env -v "$PWD/data:/data" chroniclr auth
docker run -d --name chroniclr --restart unless-stopped \
  --memory 32m --cpus 0.25 --env-file .env -v "$PWD/data:/data" chroniclr
```

To sync immediately (e.g. to test credentials or backfill a new ticker):

```bash
docker compose run --rm chroniclr once
```

## Re-authenticating (important)

Schwab refresh tokens expire **7 days** after login. Access tokens are
refreshed automatically, but once the refresh token expires runs will fail with
`re-run chroniclr auth`. Re-run `docker compose run --rm chroniclr auth` at
least weekly. A skipped week only delays the data; the next successful run
appends everything still within Schwab's retention window.

## Configuration (`.env`)

| Variable | Default | Meaning |
| --- | --- | --- |
| `SCHWAB_APP_KEY`, `SCHWAB_APP_SECRET`, `SCHWAB_CALLBACK_URL` | required | Schwab app credentials. Each also accepts a `_FILE` variant (path to a file holding the value) if you prefer Docker secrets. |
| `TICKERS` | required | Comma-separated, e.g. `SPY,QQQ,AAPL` |
| `DATA_DIR` | `/data` | Where CSVs live |
| `SCHWAB_TOKEN_FILE` | `$DATA_DIR/tokens.json` | OAuth token file (mode 0600) |
| `RUN_AT` | `14:00` | Daily run time, America/Los_Angeles |
| `BACKFILL_DAYS` | `60` | History requested when a CSV doesn't exist |
| `RUN_ON_START` | `false` | Also sync once when the container starts |

Failed runs are retried 4 times, 5 minutes apart. Market holidays just yield
no new rows.

## Why it's light

* Single static musl binary in a `FROM scratch` image (no OS, shell or certs).
* Single-threaded tokio runtime; between runs the process is blocked in a timer
  (wakes at most hourly to re-check the clock).
* CSV is never loaded into memory: the last timestamp comes from the file tail
  and new rows are appended in weekly chunks.
* HTTP client and connections are created per run and dropped afterwards.
* Compose caps it at 32 MB / 0.25 CPU; log files are rotated.

## Development

```bash
cargo test
cargo run -- once      # needs env vars and tokens (set DATA_DIR=./data)
```

## Security

* No ports are published and the binary never listens; it only makes outbound
  HTTPS calls to `api.schwabapi.com`.
* Image is `FROM scratch` (no shell or OS), runs as non-root, with a read-only
  root filesystem, all capabilities dropped, `no-new-privileges`, and a PID cap.
* `.env` is git-ignored and never copied into the image.
* `data/tokens.json` is a credential (mode 0600); keep `data/` private.
* Check dependencies periodically: `cargo install cargo-audit && cargo audit`.
