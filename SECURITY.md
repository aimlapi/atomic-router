# Security

## Reporting a vulnerability

Report vulnerabilities privately through GitHub:
[**Security → Report a vulnerability**](https://github.com/aimlapi/atomic-router/security/advisories/new).
Please do not open a public issue before the report is acknowledged.

Include what you can: the affected version or commit, the surface (data plane, MCP, admin
REST/UI, wasm host, a provider plugin), reproduction steps, and impact. You can expect an
acknowledgement within a few days and a fix or mitigation plan in the advisory.

## Supported versions

The project is at `0.4.x`; `main` is the supported line and fixes land there first.

## Security posture (brief)

atomic-router is a local, single-developer tool. The full threat model is
[`spec/security.md`](./spec/security.md); the short form:

- **Loopback by default.** All three listeners bind `127.0.0.1`; a non-loopback bind is
  allowed and logs a WARN. No TLS (put a reverse proxy in front; see
  [`docs/self-hosting.md`](./docs/self-hosting.md)). No CORS headers by default (opt-in
  `[cors] allowed_origins`; the same CORS handling and `[limits] rate_limit_rpm` apply to
  `/mcp` too, D226).
- **Auth is deliberately asymmetric by default.** The data plane (`:8787`) and MCP plane
  (`:8788/mcp`) accept any key or none (D15, D79) — **anything that can reach `/mcp` can
  call all 39 `admin_*` tools** and change configuration. Options:
  - `[auth] data_tokens = ["<token>", …]` (each ≥ 8 ASCII graphic chars) requires
    `Authorization: Bearer <token>` or `x-api-key: <token>` on the data plane, and
    switches data-plane Connect snippets to the `<your data_token>` placeholder; MCP
    snippets keep the any-key sample until `require_token = true`.
  - `[mcp] require_token = true` (requires non-empty `[auth] data_tokens`) requires the
    same token on **every** `/mcp` request, `initialize` included (401 `unauthorized`
    otherwise). `admin_connect_info.mcp_requires_token` reports it.
  - Same token list, same scope: a data token authenticates the data plane and, when
    `require_token = true`, the MCP plane — where it still grants all 39 `admin_*` tools.
  - `[limits] rate_limit_rpm` caps data-plane and `/mcp` requests per presented token
    per minute (429 `rate_limited` + `Retry-After`; over `/mcp` as a JSON-RPC envelope)
    and `[cors] allowed_origins` adds CORS headers / `OPTIONS` preflight to `/mcp`;
    `[mcp] allowed_hosts` widens the MCP `Host` allowlist (loopback, the bound IP and —
    on a wildcard bind — any IP-literal `Host` are always accepted).
  - The admin REST listener (`:8789/api/v1/admin`) always requires
    `Authorization: Bearer <token>` from `<managed_dir>/admin.token` (mode 0600, 32
    random bytes hex, minimum 32 chars, constant-time compare; rotate live with
    `atomic-router rotate-admin-token`). The token file is re-read on every request and
    fails closed (D222): a missing, empty, unreadable or malformed file yields 401 (with
    a WARN naming the file) until a valid token is written. The admin UI's static assets and `GET /healthz`,
    `/readyz`, `/metrics` need no token; the SPA sends the token from `localStorage`.
- **LAN MCP bind = admin on the LAN.** Binding MCP to `0.0.0.0:8788` exposes all 39
  admin tools to the network unless `[mcp] require_token = true` is set (or the port is
  firewalled / fronted by an authenticating proxy). The LAN sample in
  [`docs/self-hosting.md`](./docs/self-hosting.md#exposing-beyond-loopback) shows it.
- **Private state on disk.** The router sets `umask(0o077)` at startup (D199): the managed
  directory, `plugins/`, each `plugins/<slug>/` + `data/`, `models/` and `logs/` are mode
  0700; `config.toml`, `admin.token`, `run.json`, `router.sqlite3` + `-wal`/`-shm`,
  `module.wasm`, plugin `/data` files (jobs profile/resume/applications) and log files are
  mode 0600, tightened at boot. The backup set (`router.sqlite3` via SQLite `.backup`,
  `admin.token`, `config.toml`, `plugins/` including `data/`) holds keys in plaintext —
  keep it 0600 in a 0700 directory. There is no encryption at rest.
- **Wasm sandbox.** Plugins are wasm components in an in-process Wasmtime host with
  default-deny WASI (clocks, random, one private `/data` preopen; no env, no stdio, no
  sockets). Outbound HTTP/WS only through host calls matched against the descriptor's
  `hosts` allowlist — a bare `host[:port]` entry matches any scheme (`http`/`https`/
  `ws`/`wss`) and any port unless one is given, while a scheme-qualified
  `http://`/`https://`/`ws://`/`wss://host[:port]` entry requires that scheme (D225);
  both `http-fetch` and `ws-connect` are checked, redirects are re-checked and response
  bodies are capped at 64 MiB while streaming (D223, D228). `cpu_budget_ms` is
  cumulative per invocation (120 s, D224, D297), guest linear memory 512 MiB with persistent
  table/instance limits, stream channels hold 64 chunks, nested streams cap at 64 MiB
  and guest log messages at 8 KiB (D223); every call has a deadline.
- **Secrets.** Provider keys live in the local SQLite database and are masked (`"••••"`) in
  admin responses unless `reveal=true`; they never appear in request records, error
  messages or logs. Upstream/provider error text stored in `error_message` is sanitized
  (control characters/newlines become spaces, whitespace collapses, 200-char cap, D227)
  but may still contain what the upstream echoed (including prompt content or a key if
  the upstream reflects a request header). Over MCP, `admin_settings_list {"reveal": true}` returns plaintext
  only with the admin bearer token on the request or `[mcp] reveal_secrets = true`
  (default `false`); otherwise it returns the masked value. REST reveal with the admin
  bearer is unchanged.
- **External side effects.** Email sending is confirmation-bound: `jobs_send_resume`
  returns a `preview_hash` covering the exact recipient, subject, body, resume and
  attachment, and `confirm: true` must pass that hash while the preview is ≤ 30 minutes
  old (D229); the direct Atomic Mail catalog tools remain skill-advisory.
- **Trust model.** Plugins are unsigned in v1. The trust anchor is the exact GitHub tag
  the operator installs (`github:org/repo:tag:asset`) plus the recorded sha256; a combo
  plugin inherits its declared dependencies' trust and can call only them. A
  cross-repo/key-form dependency resolves to the dependent's tag in the same repo, else
  that repository's latest release via `/releases/latest`. GitHub asset fetches stream
  with a size cap instead of buffering an unbounded body (D228).

## Out of scope

- Anyone on the loopback can spend your provider keys through the data or MCP plane — that
  is the zero-setup design (D15); set `[auth] data_tokens` to require a bearer on the data
  plane and `[mcp] require_token = true` to require one on `/mcp`. By default the MCP
  plane stays any-key and can call all 39 `admin_*` tools.
- A malicious plugin you chose to install, or a compromised upstream provider.
- No encryption at rest beyond filesystem permissions.
