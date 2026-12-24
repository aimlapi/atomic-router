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

The router process uses the same token for plugin asset fetches and latest-tag lookups.

## What is exposed by default

- Three loopback listeners: data plane `127.0.0.1:8787`, MCP `127.0.0.1:8788/mcp`, admin
  `127.0.0.1:8789` (REST `/api/v1/admin/*`, admin UI, `/healthz`, `/readyz`, `/metrics`).
- The data plane and MCP plane accept any key or none (D15); **anything that can reach
  `/mcp` can call all `admin_*` tools**, including `admin_settings_list` with
  `reveal=true` when the request carries the admin bearer token or `[mcp]
  reveal_secrets = true`. Admin REST requires `Authorization: Bearer <token>` from
  `<managed_dir>/admin.token` (mode 0600).
- The state files `router.sqlite3`, `router.sqlite3-wal`, `router.sqlite3-shm` and
  `admin.token` are mode 0600; the process must run as the user that owns
  `<managed_dir>`.
- Every listener bound off-loopback logs a WARN naming that plane's exposure; the MCP
  `Host` allowlist is logged at boot.
- No TLS: terminate TLS in a reverse proxy in front of the router.

## Running as a systemd service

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
mcp   = "0.0.0.0:8788"
admin = "127.0.0.1:8789"    # keep admin on loopback or behind the proxy

[mcp]
allowed_hosts = ["router.lan", "router.example:8788"]   # hostnames; IP literals work on a wildcard bind
reveal_secrets = false                                  # true = MCP reveal=true returns keys without the bearer

[auth]
data_tokens = ["<long-random-token>"]   # Bearer or x-api-key required on the data plane

[limits]
rate_limit_rpm = 120                    # per presented token, fixed 60 s window
budget_usd = 50.0                       # spend cap in USD per budget_period (0 = unlimited)
budget_period = "month"                 # "day" | "month" (UTC) | "total" (retained records)

[tools]
merge = "matching"                      # catalog tool merge: "all" (default) | "matching" | "off"

[cors]
allowed_origins = ["https://app.example"]   # "*" or exact scheme://host[:port]; browser clients only
```

- A reverse proxy (Caddy/nginx) in front of the loopback listeners terminates TLS.
  Forward the client `Host` header for `/mcp` and list that hostname in `[mcp]
  allowed_hosts`, or rewrite `Host` to `127.0.0.1:8788` (allowed by loopback).
- `/healthz`, `/readyz` (all listeners) and `/metrics` (admin listener) need no token and
  return only status/aggregate counters (`atomic_router_budget_*` gauges included). Scrape
  `/metrics` on the admin listener; do not publish it on an untrusted network unless the
  aggregate request/cost counts are fine to share. A 429 `budget_exceeded` on the data
  plane means `[limits] budget_usd` is reached; `GET /api/v1/admin/records` carries the
  current `budget` object (`spent_usd`, `remaining_usd`).
- Audit: every admin op logs one INFO `admin op` line (REST and MCP) on stderr; request
  records stay in SQLite (retention `[telemetry] retention_days`).

## Admin token rotation

```sh
sudo -u atomic atomic-router rotate-admin-token --config /home/atomic/.atomic-router/config.toml
# rotated admin token: /home/atomic/.atomic-router/admin.token
```

Run the command as the service user (or as root: the existing file's owner/group is
preserved on the replacement). The command writes a fresh 32-byte hex token atomically to
`<managed_dir>/admin.token` (mode 0600). A running router re-reads the file on every request, so the old token is
rejected with 401 immediately — no restart. A token shorter than 32 ASCII graphic
characters fails boot; use the command to regenerate.

## Backup and restore

SQLite runs in WAL mode; use SQLite's online backup (safe while the router is running):

```sh
umask 077
sudo install -d -m 0700 /var/backups/atomic-router
sqlite3 /home/atomic/.atomic-router/router.sqlite3 \
  ".backup '/var/backups/atomic-router/router-$(date +%F).sqlite3'"
chmod 600 /var/backups/atomic-router/router-*.sqlite3
sudo -u atomic cat /home/atomic/.atomic-router/admin.token \
  > /var/backups/atomic-router/admin.token && chmod 600 /var/backups/atomic-router/admin.token
```

The backup contains the provider keys in plaintext and `config.toml` can contain `[auth]
data_tokens`: keep both mode 0600 in a 0700 directory.

Restore: stop the service, replace `router.sqlite3` (remove stale `-wal`/`-shm`), restore
`admin.token` (0600) if you want the old token, start the service. Do not copy only the
`router.sqlite3` file while the router is running — the `-wal` holds committed data.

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
