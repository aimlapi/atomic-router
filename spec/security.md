# Security — threat model and posture (D69, D135, D136, D199, D211, D215–D230, D242, D245, D247, D248, D250, D251, D255, D256, D257, D261, D263–D274, D278, D280, D281)

Local, single-developer machine (D10). Trust boundary: the loopback interface by default;
a deliberate off-loopback bind is allowed and warned about (D136). Everything below is the
v1 posture, with what is accepted explicitly.

## Assets

1. **Provider keys** (secret settings in the SQLite database) and the spend they authorise.
2. **Local data** the router and its plugins can reach (the database, the managed directory).
3. **Availability** of the router on the workstation.
4. **The admin token** (`<managed_dir>/admin.token`) that gates the REST admin plane.

## Adversaries and mitigations

| Adversary | Path | Mitigation |
| --- | --- | --- |
| Malicious web page in a browser | Cross-origin requests / DNS rebinding to `127.0.0.1` ports | All listeners bind `127.0.0.1` by default (a non-loopback bind logs a WARN). No CORS headers by default; `[cors] allowed_origins` (opt-in) matches `*` or exact origins and adds `Access-Control-Allow-Origin`/`Vary`, with a 204 `OPTIONS` preflight; the same origin handling and `[limits] rate_limit_rpm` apply to `/mcp` too (D226). The MCP plane checks the `Host` header: loopback always, the bound IP when specific, any IP literal on a wildcard bind, and `[mcp] allowed_hosts` entries (D135) — anything else 403. Admin API requires a bearer token (`<managed_dir>/admin.token`, mode 0600, 32 random bytes hex, minimum 32 ASCII graphic chars, constant-time compare, generated at first boot; `atomic-router rotate-admin-token` rotates it live). POST/PUT on the data plane and admin REST require `application/json` (multipart only on `/v1/audio/transcriptions`) — wrong content type → 415 `unsupported_media_type` — and request bodies are capped at `body_limit_bytes` → 413 `payload_too_large` (D115). Data/MCP accept any key by design (D15) unless `[auth] data_tokens` is set; `[mcp] require_token = true` (with `[auth] data_tokens`) gates `/mcp` too (D211), though a web page can still spend on the data plane; accepted. |
| Malicious plugin (third-party wasm) | Runs in-process next to keys and the database | Default-deny WASI: clocks, random and filesystem with one preopen `/data` (its own directory) (world imports `wasi:clocks`, `wasi:random`, `wasi:filesystem`, D85), no env, no stdio, no sockets. Outbound HTTP/WS only through host calls (`http-fetch`, `ws-connect`), host must match the descriptor's `hosts` allowlist: an entry is `host[:port]` (any of `http`/`https`/`ws`/`wss`, any port) or a scheme-qualified `http://`/`https://`/`ws://`/`wss://` `host[:port]` that requires that scheme (D225; no port = any port on that host); redirects are re-checked against the same allowlist and `http-fetch` response bodies are capped at 64 MiB while streaming; `ws-connect`/`ws-handle.send` carry a 30 s host timeout; guest `log` messages are capped at 8 KiB with control characters replaced (D223). `call-plugin` reaches only declared dependencies, after the host checks the dependency is installed and the entry/model exists in its catalog, in the dependency's own sandbox, depth ≤ 8, with the dependency's deadline capped by the outer one (D148); a nested invocation runs under the outer invocation's pool permit instead of taking a second one, so nested calls cannot double-hold or starve the pool (D217). `cpu_budget_ms` 120 s is cumulative per invocation (absolute epoch count, never refilled per streamed item or realtime event; D224, D297), guest linear memory is capped at `memory_mib` (512 MiB) with explicit table/instance limits (`table_elements = memory_mib × 1024`, instances 16, tables 16, memories 8, trap on grow failure; D223), and every call has a deadline: `describe_ms`/`install_ms`/`sync_ms`/the surface deadline (D82, D147). Host-side caps (outside `StoreLimits`, D223): stream pipe channels hold 64 chunks with backpressure (not an unbounded queue), a nested `call-plugin` stream is collected only up to 64 MiB and then fails `provider_error {502, stream_overflow}`, and each `http-fetch` response body is capped at 64 MiB while reading; `max_instances` (64) instances can therefore add at most 64 × 64 MiB of in-flight HTTP response buffers plus bounded stream buffers — the 512 MiB cap is linear memory only, not an aggregate RSS cap. `get-setting` returns only the calling plugin's settings (a dependency's settings are not readable by the caller). Modules never touch SQLite or the managed directory outside `/data`; a dynamic plugin's snapshot is a JSON file in its own `/data` (D147). The Wasmtime precompiled cache lives under `<managed_dir>/cache/wasmtime` (inside the 0700 managed tree; its serialized bytes are executable code trusted because only our process writes them from a verified module sha256; D267), and the in-memory wasm/component LRU caps bound the host-side aggregate RSS to the configured byte/count budgets (D267, D269). |
| Dynamic catalog content | A compromised/changed provider list injects entries or prices | Catalogs go through the same descriptor validation (`shared::validate`: caps 8192 models/entries, 16 KiB entry schema, 16 tags × 64 chars, 64 MiB descriptor, reserved names, `mcp_name` uniqueness; D293, D297); operator price edits survive refresh; a sync failure keeps the previous snapshot; `describe()`/`sync()` run in the plugin sandbox with its hosts allowlist (D147). |
| Private repository token | `ATOMIC_ROUTER_GITHUB_TOKEN` sent to GitHub on install/fetch | Sent only to the configured GitHub base origin (`Authorization: Bearer`), dropped by reqwest on the cross-host redirect to the signed asset URL; never logged; error messages name the env var, not its value (D152). |
| Supply chain | Wrong or swapped release asset | GitHub id pins `<org>/<repo>:<tag>:<asset>`; the wasm's sha256 is recorded at install and shown by `admin_plugins_get`; **no signature in v1** — trust anchor is the tag and the operator's choice (D31). Updating is naming a new tag. |
| Supply chain: plugin registries and plugin updates | A malicious or tampered registry index/asset offers code; a registry owner turns hostile | Index fetched only over HTTPS from `{github base}/<owner>/<repo>/raw/HEAD/registry.json` (the `github.com` origin, or `raw.githubusercontent.com`; `ATOMIC_ROUTER_GITHUB_TOKEN` sent only to those origins, never to a foreign redirect host), body capped at 1 MiB and validated strictly (schema 1, ≤ 256 plugins, id/asset/sha256/dependency rules); every install/update verifies the index entry's `sha256` (and `size_bytes` when present) over the downloaded bytes before `describe`/install, and the exact provider contract `0.4.0` plus `min_router_version <= current` gate every install and update offer; the installed key is derived from the registry repo (`github:<owner>/<repo>:<asset>`) so `replace` can only migrate a different short name; trust is the GitHub owner + the sha256 in the index (no minisign on the index in v1, Q89); a registry sync failure keeps the last good cached index; `[update] enabled = false` disables plugin update checks and applies; updates are manual-apply only (ops 28–29) and preserve settings/prices/`/data` only after success (D261, D263, D265, D266). |
| Supply chain: plugin registry publishing | A registry repo's own release | `registry-gen` derives the index from the built wasms (sha256 + size); the release workflow uploads the `.wasm` assets first, regenerates `registry.json` from the uploaded files and commits it to the default branch; tags are immutable; the plugins repo pins the router WIT with a CI drift diff (D262). |
| Supply chain: the router binary update | Tampered release asset, replayed old release, swapped `SHA256SUMS` | The self-updater verifies an Ed25519 minisign signature over `SHA256SUMS` with the built-in public key and requires the trusted comment `atomic-router <tag>` (binds the tag — no downgrade/replay), then the asset SHA-256 from `SHA256SUMS`, the GitHub asset `digest` when present, and runs the staged binary `--version` before replacing anything; fails closed (D247, below). |
| Anonymous telemetry (planned, D255) | Data leaking user content or identity to the collector | v0.5.0 sends nothing (design-only). When shipped: allowlist-only fixed snapshot (≤ 2 KiB), random install id, no prompts/keys/model names/paths; first-party collector `https://api.aimlapi.com/v1/oss/telemetry` (fallback Cloudflare Worker) with a public write-only token, 8 KiB body cap and rate limit; opt-out (`DO_NOT_TRACK`, D250/D255, below). |
| Other local processes / users | Loopback ports are reachable on the machine; shared hosts / NAS | Same-user trust accepted: data and MCP accept any key (D15) unless `[auth] data_tokens` requires `Authorization: Bearer <token>` or `x-api-key: <token>` (constant-time; per-token `[limits] rate_limit_rpm` optional) — any local process can otherwise spend. REST admin needs the token file (0600) to read settings or change configuration; the MCP admin tools are any-key by default (D79), so a process that can reach the MCP plane can read settings (secrets masked; `reveal=true` returns plaintext only with the admin bearer on the MCP request or `[mcp] reveal_secrets = true`, D135) and change configuration too — `[mcp] require_token = true` (D211) makes every `/mcp` request present a configured `[auth] data_tokens` token (401 otherwise, `initialize` included). The router sets `umask(0o077)` at startup and keeps the whole managed tree private (D199): `managed_dir`, `plugins/`, every `plugins/<slug>/` and its `data/`, `models/` and `logs/` are mode 0700; `router.sqlite3` and its `-wal`/`-shm` sidecars, `admin.token`, `config.toml`, `run.json`, each `module.wasm`, plugin `/data` files (e.g. jobs profile/resume/applications) and service logs are mode 0600 (existing files/dirs are tightened at boot). Group/other users on the host cannot read keys or plugin PII (permissions are POSIX mode bits; no encryption at rest). `run.json` holds only pid, timestamp, bound listener addresses and version (no secrets; 0600); `Admin` responses, `/api/v1/admin/connect` and `connect` expose `admin_token_path` only, never the token. |
| Malicious upstream | Response content | Not interpreted beyond translation; no prompt or response content is stored in records (D25, D68), except extracted media output URLs/metadata (`media_output`, up to 8 items, URL ≤ 2,048 chars) on media invocations (D143). Those URLs are untrusted provider-controlled data: the admin UI renders them only as links and image/video/audio previews in the record detail (admin listener, bearer-gated SPA); they are never interpreted by the router. Upstream/provider error messages become `error_message`: before they are stored/returned they are sanitized — control characters and newlines become spaces, whitespace collapses, and the text is capped at 200 characters (D227) — but the text is still provider-supplied, so it may carry whatever the upstream echoes in its error message (including prompt content, or a key if the upstream reflects a request header). |
| Key leakage through output | Admin responses, records, errors, logs | Secret settings are masked `"••••"` in `admin_settings_list` unless `reveal=true` (REST, bearer-gated) or `reveal=true` over MCP with the admin bearer or `[mcp] reveal_secrets = true` (D135); keys never appear in request records, error messages or `tracing` logs, and `/metrics` carries aggregate counters only. |

## Request identity and auth surfaces

- **Data plane** (`127.0.0.1:8787`): any key or none (D15) — `atomic-router-local` is the
  documented sample key; the Connect page, `atomic-router connect` and `admin_connect_info`
  report the mode and sample but never token values (D190, D192). Optional `[auth] data_tokens =
  [..]` (each ≥ 8 ASCII graphic chars): when non-empty, every route except `/healthz` and
  `/readyz` requires `Authorization: Bearer <token>` or `x-api-key: <token>` matching an
  entry (constant-time), else 401 `unauthorized`; optional `[limits] rate_limit_rpm` caps
  requests per minute per presented token (`"anonymous"` when auth is off) → 429 with code
  `rate_limited` with `Retry-After` seconds (`details.limit = "rate_limit_rpm"`, D203); optional `[limits] budget_usd` per
  `budget_period` returns 429 `budget_exceeded` on billable routes once recorded spend
  reaches the cap (D141), and the same cap rejects `tools/call` on priced catalog entries
  over MCP with a `budget_exceeded` tool error before invoking the plugin; zero-price
  entries always run (D215, D245); optional
  `[cors] allowed_origins` enables CORS headers and a 204 `OPTIONS` preflight (also on
  `/mcp`). Defaults: any key, unlimited, no cap, no CORS headers, `OPTIONS` 405
  (D136, D141).
- **MCP plane** (`127.0.0.1:8788`, `/mcp`): any key or none (D15), including the 39 admin
  tools — the admin token protects the REST admin listener only, not the MCP admin tools
  (D79); a local process that can reach the MCP plane can already run tools and spend.
  Unless `[mcp] require_token = true` (D211): then every `/mcp` request (`initialize`
  included, POST and GET) must carry `Authorization: Bearer <token>` or `x-api-key:
  <token>` matching one of `[auth] data_tokens` (constant-time), else 401 `unauthorized`
  in the OpenAI envelope; a matching token still grants all 39 admin tools and the data
  plane's token scope is the same list. `[limits] rate_limit_rpm` applies to `/mcp` too (keyed by the presented token or
  `anonymous`; 429 JSON-RPC envelope + `Retry-After`), and `[cors] allowed_origins` adds
  CORS headers and answers `OPTIONS` preflight before auth (D226). `[limits] budget_usd`
  applies to catalog `tools/call` entries (D215). Anything reaching `/mcp` can call all
  `admin_*` tools. `admin_settings_list {"reveal": true}` returns plaintext secrets only when the
  request carries the admin bearer token or `[mcp] reveal_secrets = true`; otherwise
  `reveal` is ignored and secrets stay masked `"••••"` (`null` when unset). The plane's
  `Host` allowlist is loopback + the bound address + `[mcp] allowed_hosts` + any IP
  literal on a wildcard bind (D135), logged at boot; other Host values 403. A LAN bind
  (`0.0.0.0:8788`) exposes the MCP admin tools to the network unless `[mcp] require_token
  = true` is set (or the listener is firewalled / behind a proxy).
- **Admin plane** (`127.0.0.1:8789`, `/api/v1/admin/*`): `Authorization: Bearer <token>`
  required on every request; missing/wrong → 401 `unauthorized`; comparison is
  constant-time and the token is re-read from `<managed_dir>/admin.token` per request so
  `atomic-router rotate-admin-token` invalidates the old token immediately (D136). The
  re-read fails closed (D222): when the file is missing, empty, unreadable or malformed
  (shorter than 32 ASCII graphic chars) every admin request is 401 and a WARN names the
  file and `atomic-router rotate-admin-token` — the stale boot token is never accepted. The
  same listener serves the embedded admin UI (the SPA's `index.html` and hashed
  `/assets/*`) on every non-API path without auth (D131, D132), and the unauthenticated
  ops endpoints `GET /healthz`, `GET /readyz`, `GET /metrics` (Prometheus text, aggregate
  counters only — no secrets) (D136).
- **Ops endpoints on every listener**: `GET /healthz` → `200 {"status":"ok"}`, `GET /readyz`
  → `200 {"status":"ready"}` or `503 {"status":"not_ready"}` (database check); no auth.
- **Request id**: `X-Request-Id` response header = `requests.id` (UUIDv7), allocated by
  `ingress` for every data-plane request and by `mcp` for every `tools/call` (it is a fresh
  id with no row for `/v1/models` and early errors; admin REST carries none) (D54, D68,
  D105).
- **Network exposure**: none beyond loopback by default (`[listen]` values default to
  `127.0.0.1`); an operator may bind another address deliberately (every non-loopback
  listener logs a WARN naming the plane's exposure, D136), understanding there is no TLS
  and what each plane requires (data/MCP any-key by default; admin REST bearer; health and
  metrics open). An MCP LAN bind works out of the box with an IP-literal `Host`; a
  hostname needs `[mcp] allowed_hosts`. `docs/self-hosting.md` has a reverse-proxy/TLS and
  systemd/Dockerfile example.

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
- The admin UI adds no API surface: it calls the 39 admin ops only (the Connect page shows only URLs, a non-secret sample key, counts and the admin token path; `admin_connect_info` returns no token values).

## Audit log (D136)

Every admin op (REST and MCP) writes one INFO `admin op` line with `op`, `surface`, `ok`
and on failure `error_code`; admin REST bearer rejections log `admin auth rejected`.
Arguments, bodies and secret values are never logged. Logs go to stderr; under the login
service (`atomic-router service install`, started by `install.sh` unless
`ATOMIC_ROUTER_NO_SERVICE=1`) they are written to `~/.atomic-router/logs/` (D182, D183).

## Third-party data flows (D149–D151)

Plugins send provider data out by design; the operator sets each key and the skills state
the flow:

- **hirebase**: job search filters/query, resume text or file (`hirebase_embed_resume`,
  only with the user's consent in the `jobs` workflow), contacts tasks — to
  `api.hirebase.org`.
- **atomic-mail-agentic** (the only Atomic Mail plugin since D301): email content and attachments (≤ 1 MB) to `mcp.atomicmail.ai`;
  `send_email`/`reply_to_message`/`send_invite` are external side effects — the
  confirmation-before-send rule lives in the `atomic-mail` and `jobs` skills; the `jobs`
  combo enforces `confirm: true` bound to a `preview_hash` over the previewed
  `to`/`subject`/`body`/attachment-resume hash/`job_id`/`company` (returned by the preview
  call, stored for 30 minutes; a bare `confirm: true`, changed content or an older preview
  is rejected, D229) and a 24 h duplicate check.
- **jev**: `state` (resume + job text, or other content) and optional images to
  `api.typesafe.ai`.
- **fal / aimlapi / openrouter / monid**: prompts, inputs and uploaded images to their
  APIs; fal dynamic endpoints forward arguments to `queue.fal.run`.
- **Dynamic catalogs** fetch model/tool lists from the provider (listing endpoints may be
  unauthenticated, e.g. `api.fal.ai/v1/models` and `openrouter.ai/api/v1/models`).

The plugin's `/data` snapshot, profile/resume files and application log stay local.

## Update trust model (D247)

- **Signed checksum list.** Each release signs `SHA256SUMS` — not each asset — with
  Ed25519 minisign: `minisign -S -s <key_file> -m SHA256SUMS -t "atomic-router ${TAG}"
  -x SHA256SUMS.minisign`, uploaded as `SHA256SUMS.minisig`. The workflow pins minisign
  2.0.1; no `-E` with `-s` (2.x rejects them together) — the secret key file carries the
  Ed25519 algorithm (`.github/workflows/release.yml`). The router verifies the signature with the public key compiled
  into the binary (`crates/update/src/pubkey.rs`) and requires the trusted comment to
  equal `atomic-router <tag>`; `[update] minisign_pubkey` overrides the key for forks.
  The secret key is the GitHub secret `MINISIGN_SECRET_KEY`; a missing secret fails the
  release workflow. Missing signature, wrong key or wrong comment → fail closed
  (`last_error.kind = "signature"`), no stage, no replace.
- **Content and version checks.** Only after the signature: the asset's SHA-256 must
  equal its `SHA256SUMS` line (`"checksum"`), the GitHub API asset `digest` must agree
  when present, the tar is extracted strictly (one regular file `atomic-router`, no
  absolute or `..` paths, size caps: asset 128 MiB, binary 256 MiB, `SHA256SUMS` 1 MiB,
  signature 64 KiB) and the staged binary is run with `--version` under a 5 s timeout
  with no config, expecting exactly `atomic-router <version>` (`"version_mismatch"` on a
  wrong answer). The asset is chosen from the compile-time target triple
  (`ATOMIC_ROUTER_TARGET`), never from runtime `uname`; an unknown target is
  `unsupported_platform`.
- **Replace and rollback.** The staged binary is copied to a sibling temp in the install
  directory (0755, fsync), renamed over the executable (the running inode survives) and
  the directory fsynced; a failed copy/rename leaves the old binary untouched. The boot
  guard writes `pending {from_version, to_version, boots, backup_path}` before the
  rename; more than two failed boots restore `previous/atomic-router-<old>` and exit 75.
- **File modes.** `<managed_dir>/updates/` 0700; `state.json`, `.lock`, downloads,
  `.part` files, `SHA256SUMS`, `SHA256SUMS.minisig` 0600; staged and previous binaries
  0755; the process `umask(0o077)` applies throughout. A pid+counter lock file (`.lock`)
  prevents two processes from applying at once.
- **No token leakage.** `ATOMIC_ROUTER_GITHUB_TOKEN` is sent only to GitHub origins
  (never forwarded to the asset CDN on redirect), never logged and never returned in
  `UpdateInfo`; update errors carry a kind and a message, not headers; the update
  responses include no secrets; release notes are an external link, never rendered HTML.
- **No shell.** The updater never executes an installer script and never runs the
  downloaded binary beyond `--version`; the release asset is a tarball of one binary.

## Telemetry privacy (planned, D250/D255)

**v0.5.0 sends no telemetry.** Anonymous usage telemetry is design-only (D255): no
client, no endpoint, no state file, no admin ops. The planned design:

- **Endpoint and token.** First-party collector `https://api.aimlapi.com/v1/oss/telemetry`
  (fallback Cloudflare Worker `https://telemetry.aimlapi.com/v1/ping`), `Authorization:
  Bearer <public write token>` (`arw_…`, not a secret: write-only in the binary,
  rotatable server-side, overridable by config/env), `X-Atomic-Router-Event-Id: <uuidv7>`,
  202 empty body, server 8 KiB cap, closed-schema parse, Event-Id dedupe 24 h, rate
  limit on the path, 400-day retention.
- **Opt-out, default on once shipped**: `DO_NOT_TRACK=1`, `ATOMIC_ROUTER_NO_TELEMETRY=1`,
  `[telemetry] enabled = false`, `interval_s = 0` or `atomic-router telemetry off`; a
  first-run notice (stderr, installer, README, `docs/privacy.md`) is printed before the
  first send.
- **Allowlist only, no PII.** The snapshot (`atomic_router.usage/1`, `atomic_router.daily`)
  carries version, OS/arch, run mode, CI flag, uptime/age, request and error counters by
  kind/code, plugin and provider counts, surface/feature booleans and the retained record
  count. Never prompts, responses, API keys, model names, plugin slugs, file paths,
  hostnames or the admin token. `install_id` is a random UUIDv4 stored in
  `<managed_dir>/telemetry.json` (0600) — not derived from any machine id; `rotate-id`
  unlinks history and the user can erase the file. The source IP is seen by Cloudflare /
  the collector and is discarded or stored only as a salted daily hash.
- **Bounded and non-blocking.** Document hard-capped at 2 KiB client-side; one snapshot
  per install per 24 h from its own task with `timeout_s = 10`; at most 2 attempts a day;
  one pending snapshot kept at most 7 days; failure is silent and never blocks boot or a
  request; a 3xx Cloudflare Access interstitial is detected as `access_interstitial`.
- **Switchable.** Wire `format = "json"` (default, this first-party document) plus
  `otlp-json` (SigNoz), `posthog-v1` / `posthog-legacy` (PostHog) as future serializers;
  config-only switch. Full promise and payload: `docs/privacy.md`.


## OAuth (D271, D272)

- **PKCE S256 only**: verifier `base64url(64 random bytes)`, challenge
  `base64url(SHA256(ASCII(verifier)))`; `state` `base64url(32 random bytes)`, single-use,
  per-flow, looked up by exact match (`oauth_flows_state` unique index); a callback whose
  state is unknown/expired/not pending/for another plugin is rejected without touching any
  code; a new start deletes prior pending flows.
- **`iss` validation** (RFC 9207): the issuer from validated AS metadata is recorded on the
  flow; a present `iss` must equal it exactly (error responses included); when metadata
  advertises `authorization_response_iss_parameter_supported`, a missing `iss` is rejected
  with no token request.
- **Redirect URI**: loopback admin-listener route `http://127.0.0.1:<admin-port>/oauth/callback`
  (or `[oauth] redirect_uri`, must be https or loopback http); registration is exact-match
  friendly (DCR per redirect URI; a changed bound port re-registers on the next start).
- **Discovery / SSRF guards**: PRM/AS/endpoint URLs must be `https` (loopback `http` allowed
  for tests/dev), no redirects followed, 15 s timeout, 256 KiB body cap, PRM `resource`
  must match the requested resource, AS metadata `issuer` exact match,
  `code_challenge_methods_supported` must contain `S256`.
- **Tokens at rest**: `oauth_grants` in `router.sqlite3` (0600, dir 0700); never returned
  by any op or `admin_settings_list` (`kind oauth` row value is null), never in `connect`
  info, records, error messages or logs; `last_error` sanitized (≤ 512 chars, no newline).
  Same at-rest posture as API keys (no encryption).
- **Refresh safety**: per-`(plugin, name)` async mutex (single flight); rotated refresh
  token + new access token + `expires_at` persisted before return; `invalid_grant` /
  `invalid_client` → `status = needs_reauth` + `last_error`; network error keeps the grant
  and returns the existing token when still unexpired.
- **Per-plugin isolation**: `resolve(plugin_key)` selects grants by `plugin_key`; a guest
  only receives its own access token through its settings snapshot.
- **Callback**: unauthenticated (browsers cannot send a bearer) and state-bound; only
  accepts a pending, unexpired flow; returns HTML only, never token material. MCP-plane
  `admin_plugin_oauth_start` may open a browser on the operator's machine (`open_browser`).
- **Revocation**: best-effort RFC 7009 `POST revocation_endpoint` (`token`, `client_id`,
  `token_type_hint=refresh_token`) on disconnect, then grant + flow deletion. Step-up
  (`insufficient_scope`) is passed through as a `provider_error` from the guest and the UI
  keeps Reconnect available (no auto step-up;
  Q90).

## Plugin caches, 3D and plugin registry notes

- **Wasmtime precompiled cache (D267):** `<managed_dir>/cache/wasmtime` lives inside the
  0700 managed tree, files written by our process only, from a verified module sha256;
  backups may omit it. `[limits] wasm_bytes_cache_mib` / `component_cache_max` /
  `component_cache_bytes_mib` bound the in-memory LRUs (`0` = unlimited).
- **3D (D278): no new surface or host.** `mesh_generate` is an ordinary media entry in
  the `aimlapi` plugin (same host allowlist, same opaque media envelope, 30-minute entry
  timeout); the GLB URL is stored as `media_output` like any media result. No
  `/v1/3d/generations` route is exposed in v0.5 (Q88).
- **`atomic-mail-agentic` (D273):** OAuth-only (no API key); the token is injected as
  the `oauth` setting, sent as `Authorization: Bearer` to `https://mcp.atomicmail.ai/mcp`
  only (its declared host). A missing/expired token with no grant surfaces
  `missing_setting` / `needs_reauth` — reconnect from the UI/CLI.

## Accepted risks

- Any local process (or web page able to send a simple request) can spend provider keys via
  data/MCP — zero-setup is the point (D15); the admin token gates the REST admin listener
  only, the MCP admin tools are any-key by default (D79). Setting `[auth] data_tokens`
  closes the data plane; `[mcp] require_token = true` (with the same `data_tokens`) closes
  the MCP plane too (D211) — by default the MCP plane stays any-key (it is the agent-facing
  admin plane). A LAN MCP bind therefore exposes all 39 admin tools unless `require_token`
  is set.
- On a wildcard MCP bind any IP-literal `Host` passes the allowlist (hostnames still need
  `[mcp] allowed_hosts`); the data plane has no Host check (D136).
- Plugins are unsigned; the operator trusts the exact GitHub tag they install (D31, D69).
  A combo plugin inherits the trust of its declared dependencies (D148).
- Dynamic catalogs can be thousands of entries (monid ~5,300); `tools/list` is paginated
  and the chat `tools` merge is `matching` (stopword-filtered, D205) + `merge_max = 32` by default to bound prompt
  cost (D147).
- The admin SPA token sits in the browser's `localStorage` for the admin origin (D132);
  clearing site data or pressing sign out forgets it.
- No encryption at rest: the SQLite file, its `-wal`/`-shm` sidecars, `admin.token` and a
  first-boot `config.toml` (which can hold `[auth] data_tokens`) are protected by
  filesystem permissions (mode 0600, D135, D136).
- No audit log beyond request records (D68) and the INFO admin-op lines (D136); admin
  operations are traced through `tracing`. Logs are 0600 inside a 0700 `logs/` directory
  (D199). The backup set is `router.sqlite3` (SQLite `.backup`), `admin.token`,
  `config.toml` and `plugins/` (D198); keep the backup 0600 in a 0700 directory — it holds
  provider keys in plaintext and `config.toml` can hold `[auth] data_tokens`.
- `/metrics` and the health endpoints are unauthenticated on the admin listener
  (aggregate counts only; no secrets).
