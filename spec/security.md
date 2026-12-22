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
| Malicious web page in a browser | Cross-origin requests / DNS rebinding to `127.0.0.1` ports | All listeners bind `127.0.0.1` only; no CORS headers; admin API requires a bearer token (`<managed_dir>/admin.token`, mode 0600, 32 random bytes hex, generated at first boot); POST/PUT require `application/json` (multipart only on `/v1/audio/transcriptions`). Data/MCP accept any key by design (D15) — a web page can still spend on them; accepted. |
| Malicious plugin (third-party wasm) | Runs in-process next to keys and the database | Default-deny WASI: one preopen `/data` (its own directory), clocks/random only, no env, no stdio. Outbound HTTP/WS only through host calls, host must exactly match the descriptor's `hosts` allowlist. CPU budget 5 s per invocation (epoch preemption, structured abort) and 256 MiB memory per instance. `get-setting` returns only the calling plugin's settings. Modules never touch SQLite or the managed directory outside `/data`. |
| Supply chain | Wrong or swapped release asset | GitHub id pins `<org>/<repo>:<tag>:<asset>`; the wasm's sha256 is recorded at install and shown by `admin_plugins_get`; **no signature in v1** — trust anchor is the tag and the operator's choice (D31). Updating is naming a new tag. |
| Other local processes / users | Loopback ports are reachable on the machine | Same-user trust accepted: data and MCP accept any key (D15) so any local process can spend. Admin needs the token file (0600) to read settings or change configuration. |
| Malicious upstream | Response content | Not interpreted beyond translation; no prompt or response content is stored in records (D25, D68). |
| Key leakage through output | Admin responses, records, errors, logs | Secret settings are masked `"••••"` in `admin_settings_list` unless `reveal=true`; keys never appear in request records, error messages or `tracing` logs. |

## Request identity and auth surfaces

- **Data plane** (`127.0.0.1:8787`): any key or none (D15). No per-client identity; a key is
  not an identity and no budgets/rate limits exist in v1 (D78).
- **MCP plane** (`127.0.0.1:8788`, `/mcp`): any key or none (D15), including the 19 admin
  tools — the admin token protects the REST admin listener, not the MCP admin tools; a
  local process that can reach the MCP plane can already run tools and spend.
- **Admin plane** (`127.0.0.1:8789`, `/api/v1/admin/*`): `Authorization: Bearer <token>`
  required on every request; missing/wrong → 401 `unauthorized`.
- **Request id**: `X-Request-Id` response header = `requests.id` (UUIDv7), allocated when the
  request enters `ingress` or `mcp` (D54, D68).
- **Network exposure**: none beyond loopback in v1 (`[listen]` values default to
  `127.0.0.1`; an operator may bind another address deliberately, understanding there is no
  TLS and data/MCP are any-key).

## Accepted risks

- Any local process (or web page able to send a simple request) can spend provider keys via
  data/MCP — zero-setup is the point (D15); the admin token is the only secret gate.
- Plugins are unsigned; the operator trusts the exact GitHub tag they install (D31, D69).
- No encryption at rest: the SQLite file and `admin.token` are protected by filesystem
  permissions (`admin.token` 0600).
- No audit log beyond request records (D68); admin operations are traced through `tracing`.
