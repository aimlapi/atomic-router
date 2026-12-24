# Security — threat model and posture (D69)

Local, single-developer machine (D10). Trust boundary: the loopback interface. Everything
below is the v1 posture, with what is accepted explicitly.

## Assets

1. **Provider keys** (secret settings in the SQLite database) and the spend they authorise.
2. **Local data** the router and its plugins can reach (the database, the managed directory).
3. **Availability** of the router on the workstation.

## Adversaries and mitigations

| Adversary | Path | Mitigation |
| --- | --- | --- |
| Malicious web page in a browser | Cross-origin requests / DNS rebinding to `127.0.0.1` ports | All listeners bind `127.0.0.1` only; no CORS headers; admin API requires a bearer token (`<managed_dir>/admin.token`, mode 0600, 32 random bytes hex, generated at first boot); POST/PUT on the data plane and admin REST require `application/json` (multipart only on `/v1/audio/transcriptions`) — wrong content type → 415 `unsupported_media_type` — and request bodies are capped at `body_limit_bytes` → 413 `payload_too_large` (D115). Data/MCP accept any key by design (D15) — a web page can still spend on them; accepted. |
| Malicious plugin (third-party wasm) | Runs in-process next to keys and the database | Default-deny WASI: clocks, random and filesystem with one preopen `/data` (its own directory) (world imports `wasi:clocks`, `wasi:random`, `wasi:filesystem`, D85), no env, no stdio, no sockets. Outbound HTTP/WS only through host calls (`http-fetch`, `ws-connect`), host must match the descriptor's `hosts` allowlist (no port = any port on that host). CPU budget 5 s (epoch preemption, structured abort), 256 MiB memory per instance and a deadline for every call: `describe_ms`/`install_ms`/the surface deadline (D82). `get-setting` returns only the calling plugin's settings. Modules never touch SQLite or the managed directory outside `/data`. |
| Supply chain | Wrong or swapped release asset | GitHub id pins `<org>/<repo>:<tag>:<asset>`; the wasm's sha256 is recorded at install and shown by `admin_plugins_get`; **no signature in v1** — trust anchor is the tag and the operator's choice (D31). Updating is naming a new tag. |
| Other local processes / users | Loopback ports are reachable on the machine | Same-user trust accepted: data and MCP accept any key (D15) so any local process can spend. REST admin needs the token file (0600) to read settings or change configuration; the MCP admin tools are any-key by design (D79), so a process that can reach the MCP plane can read settings (masked unless `reveal=true`) and change configuration too. |
| Malicious upstream | Response content | Not interpreted beyond translation; no prompt or response content is stored in records (D25, D68). |
| Key leakage through output | Admin responses, records, errors, logs | Secret settings are masked `"••••"` in `admin_settings_list` unless `reveal=true`; keys never appear in request records, error messages or `tracing` logs. |

## Request identity and auth surfaces

- **Data plane** (`127.0.0.1:8787`): any key or none (D15). No per-client identity; a key is
  not an identity and no budgets/rate limits exist in v1 (D78).
- **MCP plane** (`127.0.0.1:8788`, `/mcp`): any key or none (D15), including the 19 admin
  tools — the admin token protects the REST admin listener only, not the MCP admin tools
  (D79); a local process that can reach the MCP plane can already run tools and spend.
- **Admin plane** (`127.0.0.1:8789`, `/api/v1/admin/*`): `Authorization: Bearer <token>`
  required on every request; missing/wrong → 401 `unauthorized`. The same listener serves
  the embedded admin UI (the SPA's `index.html` and hashed `/assets/*`) on every non-API
  path without auth (D131, D132).
- **Request id**: `X-Request-Id` response header = `requests.id` (UUIDv7), allocated by
  `ingress` for every data-plane request and by `mcp` for every `tools/call` (it is a fresh
  id with no row for `/v1/models` and early errors; admin REST carries none) (D54, D68,
  D105).
- **Network exposure**: none beyond loopback in v1 (`[listen]` values default to
  `127.0.0.1`; an operator may bind another address deliberately, understanding there is no
  TLS and data/MCP are any-key).

## Admin UI (D131, D132)

- The embedded SPA (`ui/dist`, crate `atomic-router-admin-ui`) is served on the admin
  listener outside `/api/v1/admin`; static files carry no data and need no bearer token.
- The SPA is same-origin with the API: relative `/api/v1/admin/...` fetches, no CORS
  headers added, so a cross-origin page still cannot read responses or send the bearer.
- The admin token lives in `localStorage` (`atomic-router.admin-token`) and is sent as
  `Authorization: Bearer <token>`; any 401 clears it and returns to the login screen.
  Caveat: `localStorage` is readable by any script running on the admin origin
  (same-origin XSS, a malicious browser extension) — accepted for a loopback
  single-developer tool whose only origin scripts are the embedded bundle. No cookie is
  used, so there is no CSRF surface; no CSP in v1.
- The admin UI adds no API surface: it calls the 19 admin ops only.

## Accepted risks

- Any local process (or web page able to send a simple request) can spend provider keys via
  data/MCP — zero-setup is the point (D15); the admin token gates the REST admin listener
  only, the MCP admin tools are any-key (D79).
- Plugins are unsigned; the operator trusts the exact GitHub tag they install (D31, D69).
- The admin SPA token sits in the browser's `localStorage` for the admin origin (D132);
  clearing site data or pressing sign out forgets it.
- No encryption at rest: the SQLite file and `admin.token` are protected by filesystem
  permissions (`admin.token` 0600).
- No audit log beyond request records (D68); admin operations are traced through `tracing`.
