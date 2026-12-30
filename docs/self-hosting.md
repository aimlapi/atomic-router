# Self-hosting atomic-router

atomic-router is a single binary plus one SQLite database and a managed directory. This
page covers running it as a service, exposing it beyond loopback, backups, token rotation
and scraping — the operational complement to [`spec/security.md`](../spec/security.md).

## Install and private forks

`install.sh` downloads the release binary and `SHA256SUMS`, verifies the checksum and
installs to `$HOME/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
# or the release asset:
# https://github.com/aimlapi/atomic-router/releases/latest/download/install.sh
```

- `ATOMIC_ROUTER_VERSION` — release tag to install (default: latest).
- `ATOMIC_ROUTER_INSTALL_DIR` — install directory (default: `$HOME/.local/bin`).
- `ATOMIC_ROUTER_GITHUB_TOKEN` — GitHub token for private repos/forks; sent only to the
  GitHub base origin (`https://github.com`). A tokenless 404 from `install.sh` suggests it.
- `ATOMIC_ROUTER_START_TIMEOUT` — seconds to wait for `run.json` after `service install`
  (default `30`, positive integer).
- `ATOMIC_ROUTER_NO_SERVICE=1` — skip the service install step.

The router process uses the same token for plugin asset fetches and latest-tag lookups; a
key-form cross-repo dependency (`github:<org>/<repo>:<asset>`) resolves to that
repository's latest release via `/releases/latest`.

Like any `curl | sh` installer, pin `ATOMIC_ROUTER_VERSION` or download and read
`install.sh` first if you want to inspect what runs. A pipeline hides curl failures: if
`curl` cannot reach GitHub, `sh` receives an empty script and exits 0. Download first
(`curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh -o
/tmp/install.sh && sh /tmp/install.sh`) or run `set -o pipefail` in bash/zsh. `install.sh`
requires `HOME` (config, `run.json` and the login service live under `$HOME`);
`ATOMIC_ROUTER_START_TIMEOUT` (seconds, default `30`, a positive integer) bounds the wait
for the service's `run.json`. The script verifies the downloaded binary against the
release `SHA256SUMS` and exits nonzero on mismatch or when the service fails to start.

The installer prints step lines (`Downloading`, `Verifying checksum`, `Installing`,
`Starting service`) and uses `curl --progress-bar` when stderr is a terminal. After
installing the binary it runs `atomic-router service install` by default so the router
starts now and runs on every login; `ATOMIC_ROUTER_NO_SERVICE=1` skips that step (for
containers without launchd or systemd, or when you manage the process yourself) and
prints how to start or install the service later.

## Service mode

`atomic-router service install|uninstall|status|start|stop|restart` manages a login
service running `atomic-router --config <absolute config path>` (the default config path
when omitted). `install` first bootstraps the config (writing the embedded default if
missing) and starts the service; `start`, `stop` and `restart` are idempotent and require
the installed unit; `uninstall` removes the unit (including a pre-D197 legacy job) and
leaves config and data in place.

- macOS: LaunchAgent `~/Library/LaunchAgents/<label>.plist` where the label is unique per
  canonical config path — `com.aimlapi.atomic-router.<8 hex of SHA-256(canonical config
  path)>` (`RunAtLoad`, `KeepAlive`, `EnvironmentVariables` `HOME=<install-time HOME>`
  and `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, `Umask` 63 = 0077), loaded with `launchctl
  bootstrap gui/<uid>`. Parallel/temp-HOME installs coexist. `install` is idempotent and
  race-free: it boots out an existing job and waits until gone, bootstraps/enables,
  `kickstart -k` with backoff retries and a loaded check; a failure restores the previous
  plist and job (a fresh failure removes the plist) and returns nonzero. A pre-D197
  fixed-label job (`com.aimlapi.atomic-router`) is migrated (booted out, plist removed,
  restored on failure); `status` warns while a legacy job is loaded.
- Linux: per-config systemd **user** unit
  `~/.config/systemd/user/atomic-router-<8 hex of SHA-256(canonical config path)>.service`
  (`Restart=on-failure`, `WantedBy=default.target`, `Environment` HOME/PATH, `UMask=0077`)
  so parallel installs/HOMEs coexist, mirroring the macOS label. `install` migrates the
  pre-D234 fixed `atomic-router.service` (disabled, removed, restored on failure);
  `uninstall` removes both. After `install` the command prints the `loginctl
  enable-linger $USER` hint so the service keeps running without an active login session.
  An explicit system-wide `/etc/systemd/system/atomic-router.service` unit (see
  [Running as a systemd service](#running-as-a-systemd-service)) is unaffected.
- `status` and `install` tolerate a syntactically invalid `config.toml` (D242): they
  print a `warning: config error: …` and proceed with the default `$HOME/.atomic-router`
  managed directory instead of exiting 1 (other actions still fail on the config error).
- `status` reports `installed`/`loaded` from the unit + service manager and `running`
  only from a live `<managed_dir>/run.json` (pid alive + recorded admin `/healthz` 200),
  prints the live bound addresses when running, warns when a loaded launchd job's plist
  path (macOS) or systemd unit's `FragmentPath` (Linux) is not this install's unit, warns
  while a legacy fixed unit is still installed/loaded, and reports a
  loaded-but-unanswering (crash-looping) service as `running: no` with a note and the
  last log lines.
- Logs: `~/.atomic-router/logs/` on both platforms, directory 0700 and files 0600
  (stdout/stderr of the service; `admin op` audit lines go there, no secret values).
- Other OSes return a clear error — run `atomic-router` in the foreground instead.

`atomic-router --help` documents every subcommand, flag and default, including the client
key rule for both planes (`atomic-router-local` by default; `[auth] data_tokens` for the
data plane; `[mcp] require_token = true` for `/mcp`) and the separate admin token.

### Ports, fallback and the readiness line

The default listeners are data `127.0.0.1:8787`, MCP `127.0.0.1:8788` and admin
`127.0.0.1:8789` (`[listen]` in `config.toml`; port `0` means OS-assigned). If a
configured address cannot be bound — most often another process holds the port — the
router logs a WARN naming the listener, the configured address and the OS error, and
binds the **same host on an OS-assigned port** instead (D180); only if that also fails
does boot fail. Every self-reference follows the actual bound addresses (the injected
system-prompt MCP URL, the MCP Host allowlist, `connect`, the admin UI), so a fallback
port works without editing config. The readiness line on stderr prints the actual
addresses once boot work is done:

```
listening data=<addr> mcp=<addr> admin=<addr>
```

For one run, override any listener without editing `config.toml`:

```sh
atomic-router --data-addr 127.0.0.1:9787 --mcp-addr 127.0.0.1:9788 --admin-addr 127.0.0.1:9789
```

The flags are validated by the same rules as `[listen]` (non-empty host, port
`0..=65535`, no duplicate non-zero address) and are not written back to `config.toml`
or the service unit. At boot the router records the actual bound addresses in
`<managed_dir>/run.json` (`{pid, started_at, data, mcp, admin, version}`, 0600, removed on
clean shutdown; D196). `atomic-router connect` and `service status` read it; when it is
absent/stale they fall back to the configured addresses and say so (naming `run.json`, the
readiness line and the Connect page).

### Connect clients

- Admin UI → **Connect** (`/connect`), `atomic-router connect` in a terminal, or
  `GET /api/v1/admin/connect` (MCP `admin_connect_info`) all return the bound URLs, the
  client API key rule and one tab per client (Claude Code, Codex, Cursor, OpenCode,
  Hermes, Pi, Freehand, OpenAI SDK, MCP client; `?client=<slug>` deep links; D190–D192,
  D209, D275). The CLI reads the live addresses from
  `run.json`, probes `--admin-addr` first when it is absent/stale (D232), and falls back
  to the configured ones with a note when no router answers.
- Client key rule: the data and MCP planes accept **any key or none** (D15) unless
  `[auth] data_tokens` is non-empty, in which case a data-plane request must present one
  of those tokens (`Authorization: Bearer <token>` or `x-api-key: <token>`). When
  `data_tokens` is empty, paste the non-secret sample `atomic-router-local`; in required
  mode the data-plane snippets show the placeholder `<your data_token>` and the configured
  token count. The MCP plane stays any-key unless `[mcp] require_token = true` (D211),
  which requires the same `[auth] data_tokens` token on every `/mcp` request (`initialize`
  included; 401 `unauthorized` otherwise). `admin_connect_info.mcp_requires_token`
  reports the flag; the JSON note, the CLI `MCP auth` line and the Connect page state the
  data-plane and MCP rules separately, and MCP snippets carry the any-key sample unless
  `require_token` is on (D231).
- `admin_connect_info` never returns secret values: the admin token appears only as its
  path (plus a `cat <path>` copy command in the UI/CLI), and `[auth] data_tokens` entries
  appear only as a count.

## What is exposed by default

- Three loopback listeners: data plane `127.0.0.1:8787`, MCP `127.0.0.1:8788/mcp`, admin
  `127.0.0.1:8789` (REST `/api/v1/admin/*`, admin UI, `/healthz`, `/readyz`, `/metrics`).
- The data plane and MCP plane accept any key or none (D15); **anything that can reach
  `/mcp` can call all 40 `admin_*` tools**, including `admin_settings_list` with
  `reveal=true` when the request carries the admin bearer token or `[mcp]
  reveal_secrets = true`. `[mcp] require_token = true` (with a non-empty
  `[auth] data_tokens`) puts the data tokens in front of every `/mcp` request (401
  otherwise; `initialize` included), while one of those tokens still grants all 40 admin
  tools. Admin REST requires `Authorization: Bearer <token>` from
  `<managed_dir>/admin.token` (mode 0600).
- File permissions (D199): the process runs with `umask(0o077)`; `managed_dir`,
  `plugins/`, each `plugins/<slug>/` and its `data/`, `models/` and `logs/` are mode 0700;
  `config.toml` (it can hold `[auth] data_tokens`), `admin.token`, `run.json`,
  `router.sqlite3` + `-wal`/`-shm`, every `module.wasm`, plugin `/data` files and log
  files are mode 0600, tightened on boot. The process must run as the user that owns
  `<managed_dir>`.
- The complete backup set is `router.sqlite3` (SQLite `.backup` while running),
  `admin.token`, `config.toml` and `plugins/` (every `module.wasm` and `data/`); see
  [Backup and restore](#backup-and-restore).
- Every listener bound off-loopback logs a WARN naming that plane's exposure; the MCP
  `Host` allowlist is logged at boot.
- No TLS: terminate TLS in a reverse proxy in front of the router.

## Running as a systemd service

`atomic-router service install` already writes a systemd **user** unit (see
[Service mode](#service-mode)). Use a system unit when you want a dedicated service user
and system-wide start at boot:

`/etc/systemd/system/atomic-router.service` (system unit; a `--user` unit works the same
with `systemctl --user` and `%h` paths):

```ini
[Unit]
Description=atomic-router
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=atomic
Group=atomic
# <managed_dir> defaults to ~/.atomic-router; keep config.toml there (or pass --config).
Environment=HOME=/home/atomic
ExecStart=/usr/local/bin/atomic-router --config /home/atomic/.atomic-router/config.toml
Restart=on-failure
RestartSec=2
# State files are 0600 under the service user's home; only that directory is writable.
ReadWritePaths=/home/atomic/.atomic-router
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=read-only
PrivateTmp=true

[Install]
WantedBy=multi-user.target
```

```sh
sudo useradd --system --home /home/atomic --shell /usr/sbin/nologin atomic
sudo install -d -o atomic -g atomic -m 0700 /home/atomic/.atomic-router
sudo install -m 0755 target/release/atomic-router /usr/local/bin/atomic-router
sudo systemctl daemon-reload && sudo systemctl enable --now atomic-router
journalctl -u atomic-router -f    # logs go to stderr → journald
```

First boot writes `config.toml` (0600 — it can hold `[auth] data_tokens`), `admin.token`
and `router.sqlite3` (all under `<managed_dir>`). Read the token with `sudo -u atomic cat
/home/atomic/.atomic-router/admin.token`.

## Dockerfile example

```dockerfile
# syntax=docker/dockerfile:1
FROM rust:1.100.1-bookworm AS build
RUN rustup target add wasm32-wasip2
WORKDIR /src
COPY . .
RUN cargo build --release -p atomic-router

FROM debian:bookworm-slim
RUN useradd --system --home /data --shell /usr/sbin/nologin atomic \
    && install -d -o atomic -g atomic -m 0700 /data \
    && apt-get update && apt-get install -y --no-install-recommends ca-certificates sqlite3 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/atomic-router /usr/local/bin/atomic-router
USER atomic
ENV HOME=/data
VOLUME ["/data"]
EXPOSE 8787 8788 8789
ENTRYPOINT ["/usr/local/bin/atomic-router"]
```

The default config binds `127.0.0.1`, which is unreachable through published container
ports — either use host networking (`--network host`, Linux) or put a `config.toml` on the
volume that binds `0.0.0.0` and publish the ports explicitly:

```sh
docker volume create atomic-router-data
# First run writes /data/.atomic-router/config.toml; replace it with 0.0.0.0 binds:
docker run --rm -v atomic-router-data:/data --entrypoint sh atomic-router -c \
  'mkdir -p /data/.atomic-router && cat > /data/.atomic-router/config.toml <<TOML
[listen]
data  = "0.0.0.0:8787"
mcp   = "0.0.0.0:8788"
admin = "0.0.0.0:8789"
TOML'
docker run -d --name atomic-router \
  -v atomic-router-data:/data \
  -p 127.0.0.1:8787:8787 -p 127.0.0.1:8788:8788 -p 127.0.0.1:8789:8789 \
  atomic-router
```

On Linux `--network host` with the default loopback config also works and keeps the
listeners on the host's loopback.

Bind only what you mean to expose. On a `0.0.0.0` MCP bind, LAN IP-literal `Host`
headers work out of the box; add hostnames to `[mcp] allowed_hosts`.

## Exposing beyond loopback

```toml
[listen]
data  = "0.0.0.0:8787"
mcp   = "0.0.0.0:8788"      # WARNING: by default /mcp exposes all 40 admin_* tools with any key
admin = "127.0.0.1:8789"    # keep admin on loopback or behind the proxy

[mcp]
allowed_hosts = ["router.lan", "router.example:8788"]   # hostnames; IP literals work on a wildcard bind
reveal_secrets = false                                  # true = MCP reveal=true returns keys without the bearer
require_token = true                                    # every /mcp request (initialize included) needs a [auth] data_tokens token

[auth]
data_tokens = ["<long-random-token>"]   # Bearer or x-api-key required on the data plane and (with require_token) /mcp

[limits]
rate_limit_rpm = 120                    # per presented token, fixed 60 s window (data plane and /mcp)
budget_usd = 50.0                       # spend cap in USD per budget_period (0 = unlimited)
budget_period = "month"                 # "day" | "month" (UTC) | "total" (retained records only)
# `budget_period = "total"` sums only records still inside [telemetry] retention_days (30 by default).

[tools]
merge = "matching"                      # catalog tool merge: "matching" (default) | "all" | "off"

[system_prompt]
mcp_url = "http://router.lan:8788/mcp"  # on a LAN bind set the URL agents should use; the derived URL maps a wildcard bind to loopback

[cors]
allowed_origins = ["https://app.example"]   # "*" or exact scheme://host[:port]; data plane and /mcp (D226)
```

- **MCP on the LAN is admin access.** By default `/mcp` accepts any key and exposes all
  40 `admin_*` tools (settings writes, plugin install/remove, prices, aliases, records,
  updates, analytics).
  The sample above binds MCP on `0.0.0.0` and sets `[mcp] require_token = true` with a
  configured `[auth] data_tokens`: replace `<long-random-token>` with a long random value
  and give clients that token as `Authorization: Bearer <token>` (or `x-api-key`). Anyone
  with that token can still call all admin tools. `atomic-router connect` shows
  `<your data_token>` in required mode and notes when `require_token` is on.
- **`[system_prompt] mcp_url`.** The injected instruction derives the MCP URL from the
  bound `[listen].mcp` listener, mapping a wildcard bind (`0.0.0.0`/`::`) to loopback —
  fine for local agents, misleading for LAN clients. Set `mcp_url` to the address agents
  actually use when the router is exposed.
- **Hosts allowlist.** A plugin's `hosts` entries are bare `host[:port]` (matches any
  scheme `http`/`https`/`ws`/`wss`, and any port unless one is given) or scheme-qualified
  `http://`/`https://`/`ws://`/`wss://host[:port]` (requires that scheme, D225); the check
  applies to both `http-fetch` and `ws-connect` and to redirects, response bodies are
  capped at 64 MiB while streaming, and `http-fetch`/`ws-connect` share the host caps
  (D223/D228). Plugins can reach any path on an allowed host.

- A reverse proxy (Caddy/nginx) in front of the loopback listeners terminates TLS.
  Forward the client `Host` header for `/mcp` and list that hostname in `[mcp]
  allowed_hosts`, or rewrite `Host` to `127.0.0.1:8788` (allowed by loopback).
- `/healthz`, `/readyz` (all listeners) and `/metrics` (admin listener) need no token and
  return only status/aggregate counters (`atomic_router_budget_*` gauges included). Scrape
  `/metrics` on the admin listener; do not publish it on an untrusted network unless the
  aggregate request/cost counts are fine to share. A 429 `budget_exceeded` on the data
  plane (or `code = budget_exceeded` on an MCP catalog `tools/call`, D215) means
  `[limits] budget_usd` is reached; `GET /api/v1/admin/records` carries the current
  `budget` object (`spent_usd`, `remaining_usd`).
- Audit: every admin op logs one INFO `admin op` line (REST and MCP) on stderr (under
  the service in `~/.atomic-router/logs/`); request records stay in SQLite (retention
  `[telemetry] retention_days`).

## Admin token rotation

```sh
sudo -u atomic atomic-router rotate-admin-token --config /home/atomic/.atomic-router/config.toml
# rotated admin token: /home/atomic/.atomic-router/admin.token
```

Run the command as the service user (or as root: the existing file's owner/group is
preserved on the replacement). The command writes a fresh 32-byte hex token atomically to
`<managed_dir>/admin.token` (mode 0600). A running router re-reads the file on every request, so the old token is
rejected with 401 immediately — no restart. A token shorter than 32 ASCII graphic
characters fails boot; use the command to regenerate. If `admin.token` is missing,
unreadable, empty or malformed while the router runs, admin auth fails closed (401 with a
WARN naming the file) until the command writes a valid token (D222).

## Backup and restore

The complete backup set (D198) is:

- `router.sqlite3` — SQLite online `.backup` while the router is running (safe in WAL
  mode), or a stop-and-copy of the database; plugins, settings, keys, aliases, prices,
  records.
- `admin.token` — the admin bearer token.
- `config.toml` — listeners, `[auth] data_tokens`, `[mcp]` and other boot config.
- `plugins/` — every `plugins/<slug>/module.wasm` and `plugins/<slug>/data/` (plugin
  catalogs, jobs profile/resume/applications and other plugin state).

```sh
umask 077
sudo install -d -m 0700 /var/backups/atomic-router
BACKUP=/var/backups/atomic-router/$(date +%F)
sudo install -d -m 0700 "$BACKUP"
sqlite3 /home/atomic/.atomic-router/router.sqlite3 ".backup '$BACKUP/router.sqlite3'"
sudo -u atomic cp /home/atomic/.atomic-router/admin.token "$BACKUP/admin.token"
sudo -u atomic cp /home/atomic/.atomic-router/config.toml "$BACKUP/config.toml"
sudo -u atomic cp -a /home/atomic/.atomic-router/plugins "$BACKUP/plugins"
chmod 600 "$BACKUP"/*
```

The backup contains the provider keys in plaintext and `config.toml` can contain `[auth]
data_tokens`: keep the backup files mode 0600 in a 0700 directory (the example does).

Restore: stop the service (`atomic-router service stop` or `systemctl stop`), replace
`router.sqlite3` (remove stale `-wal`/`-shm`), restore `admin.token` (0600) if you want
the old token, restore `config.toml` and `plugins/` (keeping 0700 dirs / 0600 files), then
start the service. Do not copy only the `router.sqlite3` file while the router is running
— the `-wal` holds committed data.

A **database-only restore** (without `plugins/`) still boots: boot self-heal re-fetches
each active plugin's `module.wasm` from its recorded source id and reinstalls it (keeping
settings and operator prices; the network is required for GitHub ids). A failed
fetch/reinstall marks that plugin `status = "error"` with `status_error` and `admin op`
list/get agree (never `active` for a missing module). Local `.wasm` installs need the
file restored or reinstalled.

Uninstall: `atomic-router service uninstall` stops and removes the login service; config,
database and logs stay in `~/.atomic-router/`. Remove the directory yourself if you also
want to delete keys and records.

## Health and metrics quick check

```sh
curl -s http://127.0.0.1:8787/healthz   # {"status":"ok"}
curl -s http://127.0.0.1:8789/readyz    # {"status":"ready"}
curl -s http://127.0.0.1:8789/metrics   # Prometheus text exposition
```

Prometheus scrape example:

```yaml
scrape_configs:
  - job_name: atomic-router
    static_configs:
      - targets: ["127.0.0.1:8789"]
```

## Releases and update signing

Self-update (D247, [`usage.md#14-updates`](./usage.md#14-updates)) trusts a GitHub release
only after verifying it:

1. The release workflow builds the binaries and wasms, writes `SHA256SUMS`, then signs it
   with the repo's Ed25519 minisign key:
   `minisign -S -s <key_file> -m SHA256SUMS -t "atomic-router ${TAG}" -x SHA256SUMS.minisig`
   (`<key_file>` is a 0600 temp copy of the GitHub secret `MINISIGN_SECRET_KEY`; minisign
   2.x rejects `-E` together with `-s` because the secret key file itself carries the
   Ed25519 algorithm). The workflow verifies the signature with the built-in public key
   before uploading `SHA256SUMS.minisig` next to `SHA256SUMS` and the assets. A CI run
   without the secret fails the signing step, so no release ships unsigned.
2. The router verifies the signature over `SHA256SUMS` with its **built-in public key**
   (`crates/update/src/pubkey.rs`), requires the trusted comment to be exactly
   `atomic-router <tag>`, then checks the asset's SHA-256 from `SHA256SUMS`, the GitHub
   asset `digest` when the API path carries one, and finally runs the staged binary
   `--version` (5 s) expecting `atomic-router <version>`. Any mismatch fails closed
   (`last_error.kind = "signature" | "checksum" | "version_mismatch"`) and the running
   binary is untouched.

Forks: set `[update] repo = "<owner>/<name>"` and `minisign_pubkey` to your own Ed25519
minisign public key (the `untrusted comment:` line + `RW…` base64 line, or just the
`RW…` line); set `ATOMIC_ROUTER_GITHUB_TOKEN` for a private fork (sent only to GitHub
origins, never logged). `ATOMIC_ROUTER_GITHUB_BASE_URL` and
`ATOMIC_ROUTER_GITHUB_API_BASE_URL` are test seams for a mock GitHub.
`ATOMIC_ROUTER_TARGET` (compile-time target triple) decides the asset name; the shipped
targets are `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-apple-darwin`.

State lives in `<managed_dir>/updates/` (0700): `state.json` (0600), `<version>/` with
the asset, `SHA256SUMS`, `SHA256SUMS.minisig` and the extracted `atomic-router` (0755),
and `previous/atomic-router-<old>`. To re-run a check by hand:
`curl -sS -X POST -H "Authorization: Bearer $(cat ~/.atomic-router/admin.token)"
http://127.0.0.1:8789/api/v1/admin/update/check`. To hold updates:
`[update] enabled = false` disables background checks, downloads and manual apply, and
`check_interval_s = 0` keeps manual checks only. Skip one exact version from the banner or
`POST /update/ignore {"version":"0.5.0"}` — it sets `ignored_version` and clears that
version's stage; `POST /update/ignore {"version": null}` clears `ignored_version` again
(`ignored_version` is `null` until a version is skipped; a newer version is offered again).

## Usage telemetry (planned, D255)

**v0.7.3 sends no telemetry.** Anonymous usage telemetry is design-only: no client code,
no endpoint, no token, no `[telemetry]` usage keys, no admin ops and no `telemetry` CLI
subcommand. When it ships it will be opt-out, one snapshot per install per 24 h, to a
first-party collector
(`https://api.aimlapi.com/v1/oss/telemetry`, fallback
`https://telemetry.aimlapi.com/v1/ping`) with a public write-only token; the payload
(`atomic_router.usage/1`, ≤ 2 KiB) and the full promise are in
[`privacy.md`](./privacy.md). Reserved keys for the future implementation:
`[telemetry] enabled = true`, `endpoint`, `key`, `format = "json"` (`json` | `otlp-json` |
`posthog-v1` | `posthog-legacy`), `interval_s = 86400`, `timeout_s = 10`; env overrides
`ATOMIC_ROUTER_TELEMETRY_ENDPOINT|KEY|FORMAT`; kill switches `DO_NOT_TRACK=1` and
`ATOMIC_ROUTER_NO_TELEMETRY=1`; state `<managed_dir>/telemetry.json` (0600); planned CLI
`atomic-router telemetry status|preview|send [--dry-run]|off|on|rotate-id|reset` (no
`telemetry` subcommand exists in v0.7.3; the CLI has only `rotate-admin-token`, `connect`, `auth`
and `service`). The planned GitHub-native baseline — release asset download counts and a
periodic snapshot of the GitHub 14-day traffic API — is also not yet shipped (no client
code, no personal data).

## Usage analytics retention

The Analytics op and page read the hourly rollups (`analytics_requests_hourly`,
`analytics_attempts_hourly`) and, for percentiles and sub-hour detail, the raw records
(D251). Two independent retention settings under `[telemetry]`:

```toml
retention_days = 30             # raw requests / request_attempts (0 = keep forever)
analytics_retention_days = 400  # hourly rollups (0 = keep forever)
```

Raw prunes never touch the rollups, so a year of spend history survives the 30-day raw
window. The rollup prune runs daily and at boot; `percentiles` are limited to the raw
window. Back up `router.sqlite3` as usual — rollups live in the same database.

## Caches, lazy boot and descriptor sync (D267–D269)

Wasmtime's on-disk precompiled cache lives in `<managed_dir>/cache/wasmtime` (inside the
0700 managed tree; backups may omit it — it rebuilds automatically). `[limits]
precompiled_cache = true` enables it with soft limit `precompiled_cache_mib = 512` MiB
(`0` disables); `wasm_bytes_cache_mib`, `component_cache_max` and
`component_cache_bytes_mib` bound the in-memory module/component caches (`0` = unlimited).
Boot trusts each active plugin's persisted descriptor snapshot (`descriptor_json` /
`descriptor_hash`) when the module sha256 and contract match, so readiness compiles no
wasm; missing/stale snapshots and dynamic-catalog syncs run in the background bounded by
`catalog_sync_concurrency` (1..=64, default 4), with the descriptor sweep on
`descriptor_sweep_interval_s` (default 300, `0` = off) and the catalog sync loop on
`catalog_check_interval_s` (default 60, `0` = off). `GET /metrics` reports the cache,
compile, precompiled-hit/miss and pooled-instance gauges. `wasm_pooling` stays `false` by
default (the N=1000 benchmark decides; see `scripts/bench-plugins.sh`).

## Default plugins

First boot installs only the aimlapi provider
(`github:aimlapi/atomic-router:v0.7.3:atomic_router_provider_aimlapi.wasm`, D249) and
boot-seeds the default plugin registry `github:aimlapi/atomic-router-plugins` (D261). The
other seven plugins (openrouter, fal, monid, hirebase, atomic-mail-agentic, jev, jobs)
live in that registry (contract 0.4.0, per-plugin releases `<id>-v<X.Y.Z>` (D344), `min_router_version 0.7.0`) and are installed
from it (`registry:<id>`, the Admin UI Plugins → Discover tab, or `[plugins] default`).
A `config.toml` written by an older version keeps its own list; the updater only rewrites
`[plugins] default` for fresh installs and reinstalls default plugins from the new tag
when they are pinned to the old one (`[update] update_plugins = true`).

## Plugin registries, updates and OAuth

```toml
[registries]                               # D261
default = ["github:aimlapi/atomic-router-plugins"]  # boot-seeded; [0] is the default for registry:<id>
sync_interval_s = 21600                    # index re-check period; 0 = manual only; 3600..=604800

[timeouts]
registry_sync_ms = 15000                   # one registry index fetch; 1000..=120000

[update]
plugin_check_interval_s = 21600            # plugin update checks; 0 = manual only; 3600..=604800 (D265)

[oauth]                                    # host-managed OAuth for plugins (D271)
open_browser  = true                       # false or ATOMIC_ROUTER_NO_BROWSER=1: never launch a browser
flow_timeout_s = 600                       # pending authorization-code flow lifetime, 60..=3600
refresh_skew_s = 60                        # refresh when expires_at - now <= skew, 0..=600
redirect_uri  = ""                         # "" = http://127.0.0.1:<bound admin port>/oauth/callback
```

- **Registries.** The default registry is trusted by its GitHub owner; every entry pins
  the asset's `sha256` (and optional `size_bytes`), verified before install (the index is
  not minisign-signed in v1, Q89). Private registries read `ATOMIC_ROUTER_GITHUB_TOKEN`
  (sent to the `github.com` and `raw.githubusercontent.com` origins only). The last good
  index is cached (`ETag`/304); offline browsing and installs work from the cache until a
  first sync. Browsing, adding and syncing: `admin_registries_*` ops 30–35 and the Admin
  UI Discover tab — see [`registry.md`](./registry.md).
- **Plugin updates.** Registry-installed plugins offer newer versions from the index (one
  conditional GET per registry), `github:` plugins from the repository's
  `/releases/latest` fallback; `local:` never. `plugin_check_interval_s = 0` = manual
  only; `[update] enabled = false` disables checks and applies (`update_disabled`).
  Compatible = newer + exact contract `0.4.0` + `min_router_version <= current`; manual
  apply only (ops 26–29, Admin UI Update / Update all). Settings, operator prices and
  `/data` are preserved. Details: [`usage.md#plugin-updates`](./usage.md#plugin-updates).
- **OAuth.** Tokens live in `router.sqlite3` (0600, dir 0700) in `oauth_grants` /
  `oauth_flows`/`oauth_configs`; the loopback callback `GET /oauth/callback` is served on
  the admin listener (no bearer, state-bound) and the default redirect URI is
  `http://127.0.0.1:<bound admin port>/oauth/callback`. `redirect_uri` overrides it (must
  be `https://` or loopback `http://`); a changed redirect port re-registers via DCR on
  the next connect. `open_browser = false` or `ATOMIC_ROUTER_NO_BROWSER=1` never launches
  a browser (paste the redirect URL into the UI or `admin_plugin_oauth_complete`); the CLI
  is `atomic-router auth <plugin> [--flow …] [--no-browser] [--complete <url>] [--status]
  [--disconnect] [--timeout <s>]`. Tokens are never returned by any op, logged or shown
  in settings (`kind: "oauth"` value is `null`). Details:
  [`usage.md#17-oauth-connections`](./usage.md#17-oauth-connections).
- **Upgrading from a 0.3.0-contract plugin (v0.4.0 → v0.6.0).** Provider contract
  0.4.0 is a breaking bump: a plugin built for 0.3.0 records `status = incompatible` with
  the `expected atomic-router:provider@0.4.0` message. `[update] update_plugins = true`
  refreshes the default aimlapi plugin from the new tag automatically; the other seven
  are reinstalled from the plugins repo (`registry:<id>`, or `replace` to migrate an old
  per-provider install keeping settings and prices), or refreshed via
  `admin_plugins_refresh`. Rebuild third-party plugins against the 0.4.0 `wit/provider.wit`.

## Release smoke test

Every release ships a smoke-tested artifact (D274): the release workflow extracts each
published tarball, runs `--version`, and runs `scripts/e2e-smoke.sh` — the full 40-probe
data/MCP/admin matrix plus realtime against the Linux tarball (under `unshare -n` with a
loopback stub, zero provider traffic), and a boot profile against both macOS tarballs.
Run the same check locally from the repository root:

```sh
cargo build --release -p atomic-router
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
scripts/e2e-smoke.sh --binary target/release/atomic-router \
  --plugin-wasm target/wasm32-wasip2/release/atomic_router_test_plugin.wasm --with-realtime
```

`--profile boot` runs the boot-only subset; `--expect-version 0.5.0` asserts the binary
version; `--summary FILE` appends a Markdown table; `--out-dir DIR` keeps router logs and
the stub hit map for diagnostics. CI runs the same script in the `smoke` job.
