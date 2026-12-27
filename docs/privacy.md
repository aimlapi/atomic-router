# Privacy and anonymous usage telemetry

## The promise

**v0.5.0 sends nothing.** Anonymous usage telemetry is design-only in this release (D255):
there is no telemetry client, no default endpoint, no token, no state file and no admin
op, so running v0.5.0 makes no outbound telemetry request of any kind. The planned
design, its exact payload and its opt-out are documented here so the release that turns
it on can be judged in advance.

When it ships, the promise is: **one anonymous snapshot per install per 24 hours** — a
version number, your OS, and counts of what the router did — sent to a company-owned
first-party collector. It never sends your prompts, responses, API keys, model names,
plugin names or any user identifier, and it never sends anything during a request.

What is planned with no client code and no personal data is the GitHub-native
baseline described below — **planned, not yet shipped**: no snapshot file, workflow,
discussion template or installer ping exists in the v0.5.0 repository or installer.

## Planned endpoint and token (D255)

- **Transport**: HTTPS `POST` JSON, `Content-Type: application/json`, `User-Agent:
  atomic-router/<version>`, `Authorization: Bearer <public write token>`, `X-Atomic-Router-Event-Id:
  <uuidv7>` (idempotent retries); reply `202 Accepted`, empty body.
- **Endpoint (first choice)**: `https://api.aimlapi.com/v1/oss/telemetry` — a route in
  AI/ML API's existing backend. **Fallback, same contract**: `https://telemetry.aimlapi.com/v1/ping`
  (a Cloudflare Worker on the aimlapi.com zone). The client does not care which lands;
  the baked default is one string set at release.
- **Controller**: AI/ML API (legitimate interest: product improvement only — no ads, no
  sale, no cross-site tracking). The fallback Worker adds Cloudflare as processor under
  its DPA. Privacy contact: privacy@aimlapi.com.
- **Public write token** (`arw_…`): a public, write-only token, **not a secret** — it
  lives in the source/binary, can only write, is rotatable server-side and can be
  overridden with `[telemetry] key` or an env var. No token exists today and none is
  baked in v0.5.0.
- **Server limits**: 8 KiB body cap, closed-schema allowlist parse, Event-Id dedupe for
  24 h, Cloudflare rate limit on the path, 202 empty body, 400-day retention. The source
  IP is seen by Cloudflare and the collector (as on any HTTPS request); it is discarded
  after abuse checks or stored only as a salted daily hash.

## Planned payload

Schema `atomic_router.usage/1`, event `atomic_router.daily` — one flat neutral document
(zero counters are omitted, only non-zero counters are sent, the whole document is capped
at 2 KiB, drop order `errors_by_code` extras → `requests_by_kind` extras → `features` →
`surfaces`):

```json
{
  "schema": "atomic_router.usage/1",
  "event": "atomic_router.daily",
  "snapshot_at": "2026-12-27T09:15:00Z",
  "install_id": "3f9a2c1d-7b4e-4a6f-9c2d-5e8f1a3b7c4d",
  "app_version": "0.5.0",
  "os": "macos",
  "os_major": "26",
  "arch": "aarch64",
  "run_mode": "service",
  "ci": false,
  "install_age_days": 12,
  "window_h": 24,
  "uptime_h": 23,
  "requests": 143,
  "requests_ok": 138,
  "requests_error": 5,
  "requests_by_kind": { "chat": 120, "embedding": 3, "mcp_tool": 20 },
  "errors_by_code": { "timeout": 3, "upstream_http_429": 2 },
  "attempts": 150,
  "plugins_installed": 8,
  "plugins_used": 2,
  "providers_configured": 2,
  "surfaces": { "data": true, "mcp": true, "admin_rest": true, "admin_ui": true },
  "features": { "tools_merge": true, "budget": false, "realtime": false, "mcp_admin": true, "skills": 3 },
  "records": 4120
}
```

| field | why it is collected |
| --- | --- |
| `install_id` | a random UUIDv4 created on first boot (`<managed_dir>/telemetry.json`, mode 0600) so two snapshots from one install can be told apart; not derived from any machine id and rotatable at any time |
| `app_version` | which router version is running (release adoption) |
| `os`, `os_major`, `arch`, `ci` | platform support (macOS/Linux, x86_64/arm64, CI hosts separately) |
| `run_mode` | `service`, `foreground` or `cli` — how the router is run |
| `install_age_days`, `window_h`, `uptime_h` | how long the install has existed and how much of the last 24 h the router was up |
| `requests`, `requests_ok`, `requests_error`, `attempts` | usage volume and health |
| `requests_by_kind` | which surfaces are used (`chat`, `embedding`, `mcp_tool`, …) |
| `errors_by_code` | top 8 error codes by count, the rest as `other` (closed error vocabulary) |
| `plugins_installed`, `plugins_used`, `providers_configured` | how many plugins are installed / were used in the window / have a key |
| `surfaces` | which listeners answered (`data`, `mcp`, `admin_rest`, `admin_ui`) |
| `features` | which features were on (`tools_merge`, `budget`, `realtime`, `mcp_admin`, `skills` count) |
| `records` | how many request records are retained (30-day window by default) |

On a first snapshot `window_h` is the number of hours since the install (capped at 24)
and the snapshot is sent at least 5 minutes after first boot. All counters describe the
last window only.

## What is never sent

- prompts, completions, tool arguments or results, uploaded images, files;
- API keys, the admin token, `[auth] data_tokens`, any secret or setting value;
- model names, provider names, plugin names or slugs, alias names, URL paths or hosts;
- request ids, the admin URL, file paths, the hostname, the username, the machine id;
- anything about an individual request — only counters over the 24-hour window.

## Planned scheduling and failure behaviour

- One snapshot per install per 24 h (±10 % jitter) in its own background task; never on
  the request path, never blocking boot.
- `timeout_s = 10`; at most 2 attempts in a day (one retry after 5 s); 2xx is success;
  408/429/5xx keep at most one unsent snapshot (for at most 7 days, newer replaces
  older); other 4xx are dropped; a 3xx Cloudflare Access login page is a failure
  (`access_interstitial`); DNS/TLS errors are silent. After 5 failed days it retries at
  most weekly. Any response body is ignored.
- Before the first send a one-time notice appears (stderr at first boot, `install.sh`,
  README, this page).

## Opt-out once shipped

Any one of these stops collection and sending completely. The `atomic-router telemetry`
CLI subcommands below are planned — no `telemetry` subcommand exists in v0.5.0 (the CLI
has `rotate-admin-token`, `connect`, `auth` and `service`):

- `atomic-router telemetry off` (writes `[telemetry] enabled = false` in `config.toml`,
  preserving the rest of the file), or edit `[telemetry] enabled = false`;
- `DO_NOT_TRACK=1` (the cross-tool convention) or `ATOMIC_ROUTER_NO_TELEMETRY=1` in the
  router's environment (for the login service set it in the unit's environment; see
  `docs/self-hosting.md`);
- `[telemetry] interval_s = 0`;
- block egress to the endpoint.

`atomic-router telemetry status | preview | send --dry-run` will print the exact request
(method, URL, headers, body) without sending it.

## Switchability

The payload is vendor-neutral and the wire format is one of `json` (default — this
first-party document verbatim), `otlp-json` (OTLP `resourceLogs`), `posthog-v1` and
`posthog-legacy`. A later release can point the same client at SigNoz (Cloudflare Access
Bypass + SigNoz gateway ingestion key, `format = "otlp-json"`) or PostHog EU
(`format = "posthog-v1"`, `process_person_profile: false`) by configuration — no code
change — or at your own collector:

```toml
[telemetry]
enabled  = true
endpoint = "https://api.aimlapi.com/v1/oss/telemetry"
key      = "<public write token>"
format   = "json"
```

## Planned GitHub-native baseline (not yet shipped)

No client code, no personal data, no privacy question. When shipped, the project will
read (none of this exists in the repository or installer yet):

- **release asset download counts** from GitHub's public releases API (per version and
  per OS/arch, e.g. `atomic-router-aarch64-apple-darwin.tar.gz`) and shields.io badges;
  a planned periodic Actions snapshot will commit these plus the GitHub 14-day traffic
  API (clones, views, referrers, paths; push-access token required) to
  `telemetry/github-downloads.jsonl` (planned; no `telemetry/` directory or workflow yet);
- a planned opt-in "Share your setup" GitHub Discussion
  (`.github/DISCUSSION_TEMPLATE/show-and-tell.yml`, not yet in the repo) and a reaction
  poll "Which surfaces do you use?" — self-selected and public by construction;
- a planned optional best-effort `install.sh` ping (a cursor request to the third-party
  Abacus counter, `abacus.jasoncameron.dev`, key `install-<version>-<os>-<arch>`),
  skipped with `DO_NOT_TRACK=1`, carrying no identifier; the counter operator sees the
  request IP/User-Agent and has no DPA. `install.sh` makes no ping in v0.5.0; when
  shipped it is removable with one env var and is not required by the binary.

Download counts are requests, not unique installs or people (CI, mirrors and re-downloads
inflate them); they tell us version and platform adoption, not usage or errors.

## Retention and erasure (once shipped)

The `atomic-router telemetry …` commands below are planned (no subcommand exists in
v0.5.0).

- The collector keeps snapshots for **400 days**, then deletes them.
- `atomic-router telemetry status` prints the current `install_id`; `telemetry rotate-id`
  writes a fresh UUIDv4 (the next snapshot cannot be linked to the previous history) and
  drops a pending snapshot; `telemetry reset` removes `telemetry.json`.
- To stop everything and forget the id: `telemetry off`, then delete
  `<managed_dir>/telemetry.json`.
- Erasure request for data already received: email privacy@aimlapi.com with the
  `install_id`.

## Schema changelog

| schema | change |
| --- | --- |
| `atomic_router.usage/1` | planned first version (2026-12-26): `atomic_router.daily`, fields above. Any field addition keeps the version; a removed or renamed field bumps it to `/2`. |

The request records that feed the snapshot stay on your machine; see
[`usage.md`](./usage.md#15-usage-analytics) for the user-facing Analytics page and
[`spec/data-shapes.md`](../spec/data-shapes.md) §2 (planned telemetry subsection) for the
config keys, wire formats and state file. Design: ADR D250 (neutral envelope, ethics)
and D255 (endpoint, deferral from v0.4.0).
