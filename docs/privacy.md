# Privacy and anonymous usage telemetry

## The promise

atomic-router sends **one anonymous snapshot per install per 24 hours**: a version number,
your OS, and counts of what the router did. It never sends your prompts, responses, API
keys, model names, plugin names or any user identifier, and it never sends anything
during a request. Telemetry is on by default and opt-out at any time (D250).

## What is sent

`event = "atomic_router.daily"`, schema `atomic_router.usage/1` — the exact payload (zero
counters are omitted, the whole property set is capped at 2 KiB):

```json
{
  "event": "atomic_router.daily",
  "install_id": "019a1c2d-3e4f-7a5b-8c6d-7e8f9a0b1c2d",
  "timestamp": "2026-12-27T09:15:00.000Z",
  "properties": {
    "schema": "atomic_router.usage/1",
    "$lib": "atomic-router",
    "$lib_version": "0.4.0",
    "version": "0.4.0",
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
    "errors_by_code": { "upstream_http_429": 2, "timeout": 3 },
    "attempts": 150,
    "plugins_installed": 1,
    "plugins_used": 1,
    "providers_configured": 1,
    "surfaces": { "data": true, "mcp": true, "admin_rest": true, "admin_ui": true },
    "features": { "tools_merge": true, "budget": false, "realtime": false, "mcp_admin": true, "skills": 4 },
    "records": 4120
  }
}
```

| field | why it is collected |
| --- | --- |
| `install_id` | a random UUIDv4 created on first boot (`<managed_dir>/telemetry.json`, mode 0600) so two snapshots from one install can be told apart; it is not derived from any machine id and can be rotated at any time |
| `version`, `$lib_version` | which router version is running (release adoption) |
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

On a first snapshot `window_h` is the number of hours since the install (at most 24).

## What is never sent

- prompts, completions, tool arguments or results, uploaded images, files;
- API keys, the admin token, `[auth] data_tokens`, any secret or setting value;
- model names, provider names, plugin names or slugs, alias names, URL paths or hosts;
- request ids, the admin URL, file paths, the hostname, the username, the machine id;
- anything about an individual request — only counters over the 24-hour window.

## How it works

- A snapshot is built from the local SQLite request records and the in-memory counters by
  a background task **5 minutes after boot** when the install is older than 24 h (or on a
  first run), then every 24 h (±10 %). It never blocks boot or a request; a failed send
  is silent and at most one unsent snapshot is kept, for at most 7 days.
- Transport is HTTPS JSON. The **default endpoint is PostHog EU Cloud**
  (`https://eu.i.posthog.com/i/v1/analytics/events`, Frankfurt, PostHog capture v1) with
  the public, write-only project token (`phc_…`) and `process_person_profile: false`
  (an anonymous event with no person profile). PostHog is the data processor: EU
  residency, a DPA, 12-month project retention and client-IP discard. The shipped default
  config has `key = ""` today (no PostHog project yet), so builds send nothing until the
  token is set.
- The payload is vendor-neutral (`atomic_router.usage/1`): the wire format is one of
  `posthog-v1`, `posthog-legacy`, `otlp-json` (SigNoz/OTLP `resourceLogs`) or `json`.
- The first-run notice (stderr on first boot, `install.sh`, the Admin UI card and this
  page) is shown **before** the first send.

## Opt out

Any one of these stops collection and sending completely:

- `atomic-router telemetry off` (writes `[telemetry] enabled = false` in `config.toml`,
  preserving the rest of the file), or edit `[telemetry] enabled = false`;
- `DO_NOT_TRACK=1` (the cross-tool convention) or `ATOMIC_ROUTER_NO_TELEMETRY=1` in the
  router's environment (for the login service set it in the unit's environment; see
  `docs/self-hosting.md`);
- `[telemetry] interval_s = 0`;
- block egress to the endpoint (or leave `key = ""`).

Check what would be sent without sending it:

```sh
atomic-router telemetry status
atomic-router telemetry preview          # the exact request: method, URL, headers, body
atomic-router telemetry send --dry-run
```

## Send it to your own collector

```toml
[telemetry]
enabled  = true
endpoint = "https://logs.example.com/otlp/v1/logs"   # or your PostHog-compatible endpoint
key      = "<write-only ingestion key>"
format   = "otlp-json"                                # posthog-v1 | posthog-legacy | otlp-json | json
```

Env overrides: `ATOMIC_ROUTER_TELEMETRY_ENDPOINT`, `ATOMIC_ROUTER_TELEMETRY_KEY`,
`ATOMIC_ROUTER_TELEMETRY_FORMAT`. `json` posts the neutral envelope verbatim so a tiny
worker or a log sink is enough.

## Rotate or erase

- `atomic-router telemetry status` prints the current `install_id`;
- `atomic-router telemetry rotate-id` writes a fresh UUIDv4 (the next snapshot cannot be
  linked to the previous history) and drops a pending snapshot;
- `atomic-router telemetry reset` removes `telemetry.json` (a new id is created on the
  next snapshot);
- to stop everything and forget the id: `telemetry off` then delete
  `<managed_dir>/telemetry.json`;
- erasure request for data already received: email privacy@aimlapi.com with the
  `install_id`.

## Schema changelog

| schema | change |
| --- | --- |
| `atomic_router.usage/1` | first version (2026-12-26): `atomic_router.daily`, fields above. Any field addition keeps the version; a removed or renamed field bumps it to `/2`. |

The request records that feed the snapshot stay on your machine; see
[`usage.md`](./usage.md#15-usage-analytics) for the user-facing Analytics page and
[`spec/data-shapes.md`](../spec/data-shapes.md) §2 for the wire formats.
