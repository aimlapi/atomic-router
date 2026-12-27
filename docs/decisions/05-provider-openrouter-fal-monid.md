# Providers: OpenRouter, fal, Monid

> Scope: the OpenRouter, fal, and Monid provider plugins — descriptors, catalogs, pricing, and provider-specific quirks.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D125. OpenRouter provider module (`crates/provider-openrouter`)

*2026-12-24*

**Decision.** Add a second real guest wasm provider module, package
`atomic-router-provider-openrouter` (workspace member 18, `cdylib`, `wasm32-wasip2`, plain
cargo like D112; built wasm
`target/wasm32-wasip2/release/atomic_router_provider_openrouter.wasm`). It targets
OpenRouter's OpenAI-compatible API at `https://openrouter.ai/api/v1`.

- **Surfaces**: `chat` (non-streaming + SSE streaming, client tools + `tool_choice`,
  `extensions` forwarded top-level verbatim exactly as provider-aimlapi — e.g.
  `reasoning_effort` / `reasoning` reasoning controls, mapped fields win on collision,
  tool/image/tool-result message mapping, usage/cost, finish reasons, upstream error
  mapping) and `embedding` (`POST /embeddings`). Decision, audio, realtime and opaque
  entries are not declared; other surfaces return `provider_error{400,
  unsupported_surface}`. `describe()` is static (D119): no `/v1/models` call at
  describe, install or request time.
- **Models — 16 static**: 4 cheapest paid chat, 8 strong popular chat across vendors, 2
  free `:free` chat, 2 cheap embeddings. Prices and context lengths are a live snapshot
  of `GET https://openrouter.ai/api/v1/models` (489 models) and `GET
  https://openrouter.ai/api/v1/embeddings/models` (43 models) taken 2026-12-24, converted
  from per-token USD to per-1M-token rules (`prompt` → `input_tokens`, `completion` →
  `output_tokens`, `input_cache_read` → `cached_input_tokens`). A model whose catalogue
  record has no `input_cache_read` ships no cached rule (the measure then costs 0 by the
  `data-shapes.md` §3 rule; listed `—` below). The WIT `model` record has no context
  field, so context lengths are recorded here (`context_length` from the live record;
  `top_provider.context_length` can be lower, e.g. `qwen/qwen4-35b-a3b` 500,000 vs
  1,048,576); upstream tiered long-context overrides are not represented in the flat
  descriptor (base rate below; `openai/gpt-5.5` doubles ≥272k prompt tokens and
  `x-ai/grok-4.7` doubles ≥200k). Live `usage.cost` can differ from descriptor-rate
  multiplication (observed ~4.3× on `deepseek/deepseek-v4.1-flash-1214`) and is carried
  as `measures.usd`.

| declared_name | surface | capabilities | ctx | in / cached / out ($/1M) |
| --- | --- | --- | --- | --- |
| `deepseek/deepseek-v4.1-flash-1214` | chat | streaming, tools, vision, reasoning | 1,048,576 | 0.02 / 0.018 / 0.10 |
| `qwen/qwen4-35b-a3b` | chat | streaming, tools, vision, reasoning | 1,048,576 | 0.02 / — / 0.15 |
| `nvidia/nemotron-3.5-lightning` | chat | streaming, tools, reasoning | 262,144 | 0.025 / 0.005 / 0.10 |
| `mistralai/mistral-nemo` | chat | streaming, tools | 131,072 | 0.029 / — / 0.03 |
| `anthropic/claude-sonnet-4.6` | chat | streaming, tools, vision, reasoning | 1,000,000 | 3.0 / 0.30 / 15.0 |
| `openai/gpt-5.5` | chat | streaming, tools, vision, reasoning | 1,050,000 | 5.0 / 0.50 / 30.0 |
| `google/gemini-3.5-flash` | chat | streaming, tools, vision, reasoning, audio_in | 1,048,576 | 1.5 / 0.15 / 9.0 |
| `deepseek/deepseek-v3.2` | chat | streaming, tools, reasoning | 163,840 | 0.26 / 0.13 / 0.38 |
| `meta-llama/llama-4-maverick` | chat | streaming, tools, vision | 524,288 | 0.35 / 0.17 / 1.0 |
| `qwen/qwen3.8-max-0902` | chat | streaming, tools, vision, reasoning | 1,000,000 | 2.0 / 0.25 / 6.0 |
| `x-ai/grok-4.7` | chat | streaming, tools, vision, reasoning | 500,000 | 2.0 / 0.50 / 6.0 |
| `mistralai/mistral-large-4-0` | chat | streaming, tools, vision, reasoning | 1,048,576 | 0.70 / 0.07 / 2.10 |
| `z-ai/glm-5.3:free` | chat | streaming, tools, reasoning | 1,048,576 | 0 / — / 0 |
| `google/gemma-4-31b-it:free` | chat | streaming, tools, vision, reasoning | 262,144 | 0 / — / 0 |
| `perplexity/pplx-embed-v1-0.6b` | embedding | — | 32,000 | 0.004 (input only) |
| `openai/text-embedding-3-small` | embedding | — | 8,192 | 0.02 (input only) |

- **Settings**: `api_key` (secret, required, no default), `base_url` (url, default
  `https://openrouter.ai/api/v1`), plus optional `http_referer` (string) and `title`
  (string) — sent as `HTTP-Referer` and `X-Title` attribution headers when non-empty.
  **Hosts**: `["openrouter.ai"]`. `install()` validates present settings only: absent
  `api_key` is tolerated with a warning (D87), a present empty `api_key`, a non-http(s)
  `base_url`, or a control character in `http_referer`/`title` is `provider_error{400,
  invalid_setting}`.
- **Usage/cost**: `usage` normalizes as in provider-aimlapi (uncached `input_tokens`,
  `cached_input_tokens`, `output_tokens`; `prompt_tokens_details.cached_tokens`,
  `cached_tokens`, `prompt_cache_hit/miss_tokens`); OpenRouter's numeric `usage.cost`
  (also on the final streaming chunk via `stream_options.include_usage`) is carried as
  `measures.usd`. Chat/embedding price rules are token-based and carry no `usd` rule, so
  `request_attempts.cost_usd` / `requests.cost_usd` stay the descriptor-rate estimate
  (`data-shapes.md` §3) while the upstream-reported USD is preserved on the attempt
  `usage.measures.usd` (record-only; matching the D121/D122 entry pattern would need a
  `usd` price rule and a double-count-free `compute_cost`). Error mapping preserves an
  upstream `error.code` string or numeric code as a string plus the message, otherwise
  `upstream_error`; the provider-error `status` is the upstream HTTP status.
- **Tests/wiring**: 17 provider-crate unit tests (descriptor/data-shapes validity,
  settings validation, attribution headers, chat/embedding request translation,
  extensions passthrough, SSE text/reasoning/tools/usage/cost/finish, stream errors, plain
  JSON fallback, non-stream response, error mapping, embedding response). Workspace
  wiring: root `Cargo.toml` member; `workspace_deps` allowlist gains the crate (18
  members); `AGENTS.md`, `README.md` and `spec/implementation-plan.md` verification
  commands list the build, the `cargo test -p atomic-router-provider-openrouter --lib`
  unit-test line and the new exclusions.

**Why.** Second real provider module exercising the same contract against a
multi-vendor catalogue; needed for real chat/embeddings traffic through the router.

**Cost.** `hosts` is fixed to `openrouter.ai`, so a `base_url` override on another host
(e.g. a local stub) is rejected by the host allowlist unless the descriptor is extended
(as D117). Catalogue prices are a dated static snapshot and can drift; operators override
via `admin_models_set_price`. No entries/skills, no decision/audio/realtime.

---

### D126. fal.ai provider module (`crates/provider-fal`)

*2026-12-24*

**Decision.** Add a third real guest wasm provider module, package
`atomic-router-provider-fal` (workspace member 19, `cdylib`, `wasm32-wasip2`, plain cargo
like D112; built wasm
`target/wasm32-wasip2/release/atomic_router_provider_fal.wasm`). It targets the fal.ai
Queue API at `https://queue.fal.run`.

- **Surfaces**: media entries only (kind `media`, invoked as `surface = media` through the
  existing opaque envelope). Eight entries: seven queue entries and one free read.
  Other surfaces return `provider_error{400, unsupported_surface}`. `describe()` is
  static (D119): no fal API call at describe, install or request time.
- **Entries, endpoints, schemas, prices** (all prices USD, static per-call estimates from
  `GET https://api.fal.ai/v1/models/pricing` and `POST
  https://api.fal.ai/v1/models/pricing/estimate`, snapshot 2026-12-24; input/output JSON
  Schemas extracted verbatim from the per-model OpenAPI
  `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<id>` the same day, `$ref`s
  inlined, top-level `type: object` + `additionalProperties: true` added, `required`
  exact; embedded in `src/schemas.rs`):

| entry | fal endpoint | required | price rule `calls` (USD/call) | observed price / source |
| --- | --- | --- | --- | --- |
| `image_generate` | `fal-ai/flux/schnell` | `prompt` | 0.003 | estimate exact: `megapixels` qty 1 × $0.003 for `image_size: square` (1 MP billing minimum); list $0.003/megapixels |
| `image_edit` | `ideogram/v4.6/edit` | `prompt`, `image_url` | 0.06 | list $0.001/units; model page: per output image ≤2K very_low $0.008, low $0.03, medium $0.06 (default), high $0.22 |
| `video_generate` | `fal-ai/pixverse/v6/text-to-video` | `prompt` | 0.225 | estimate complete/exact: 5 s (default) × $0.045/s at 720p (default) without audio; list base $0.005/seconds (page: 360p $0.02/s, 540p $0.035/s, 720p $0.045/s, 1080p $0.09/s; with audio $0.025/$0.035/$0.045/$0.06/$0.09/$0.115) |
| `video_get` | (read by id) | `id` | 0.0 | free read (D122 pattern: `measures.calls = 1`, no `measures.usd`) |
| `audio_tts` | `heygen/heygen-voice/turbo` | `text` | 0.004 | list $0.004 per 1000 characters; nominal 1,000-character call |
| `audio_stt` | `fal-ai/cohere-transcribe` | `audio_url` | 0.004166667 | list $0.00006944444 per second; nominal 60-second clip (× 60) |
| `upscale` | `fal-ai/esrgan` | `image_url` | 0.000575 | list $0.000575 per compute second; nominal 1-second call |
| `background_remove` | `fal-ai/imageutils/rembg` | `image_url` | 0.000575 | list $0.000575 per compute second; nominal 1-second call |

  Each entry carries exactly one `calls` price rule at the static estimate, so `sort_price`
  equals the estimated call cost (`calls: 1 × rate / 1`). The module also reports
  `measures.usd` equal to the estimate; it has no `usd` rule and therefore costs 0 in the
  router's cost formula (no double count). Operators override with `admin_tools_set_price`.
  Output schemas are declared for the seven model endpoints (`null` for `video_get`, whose
  output is either the queue status or model output). Required string fields are also
  validated locally before submit → `provider_error{400, invalid_request}`. Other cheap
  candidates checked and not declared: `pixverse/v7/text-to-video` ($0.00444/units; page
  $0.03552/s at 480p, $0.07104/s at 720p — costlier than v6 at 720p), `bytedance/seedance-2.0/mini/text-to-video`
  ($0.007/1000 tokens), `fal-ai/index-tts-2/text-to-speech` ($0.002/s, requires `audio_url`
  + `prompt`), `fal-ai/wizper` ($0.001111/compute-second), `fal-ai/birefnet/v2` ($0.000575/compute-second).
- **Queue call pattern**: `POST {base_url}/{endpoint_id}` with `Authorization: Key <api_key>`,
  `Content-Type: application/json`, and `X-Fal-Request-Start-Timeout: <start_timeout_s>`
  (default 30 s; not the deprecated `X-Fal-Request-Timeout`). Submit accepts 200/202
  `QueueStatus`, requires `status`, `request_id`, `status_url` and `response_url`, and keeps
  `status_url`/`response_url` verbatim (fal returns owner/app-only URLs, not the full
  endpoint path; a poll's `COMPLETED` status may omit `response_url`, so the submitted URL
  is kept as the fallback). The status poll is `GET <status_url>`: HTTP 202 → pending; HTTP 200 with
  `status == "COMPLETED"` → done unless `error`/`error_type` is present (→ 502,
  `code = error_type` else `generation_error`, message from `error`); HTTP 200
  `IN_QUEUE`/`IN_PROGRESS` → pending; any other 200 status → 502 `upstream_error`; 404 →
  404 `not_found` (unknown or expired); other non-2xx → `upstream_http_error` (status and
  upstream `error_type`/`detail` preserved, 422 `detail[]` messages joined). Poll starts at
  `poll_ms` (default 1000 ms), backs off ×1.5 to a cap of `max(poll_ms, 2000)` ms, bounded
  by a 240 s budget inside the host `media_ms` default 300 s; expiry → 504 `timeout` with
  the request id and `status_url`. A done request fetches `GET <response_url>` → HTTP 200
  JSON output returned as one `text` content block (raw JSON text) with `measures.calls = 1`
  and `measures.usd = <static estimate>`. No `image` content block is emitted: fal outputs
  URLs, and an MCP image block needs base64 `data` plus the media host (e.g.
  `v3b.fal.media`) in the allowlist. 404 on the result → 404 `not_found`.
- **`video_get`** follows the aimlapi read pattern (D122): `id` (`request_id`), optional
  `status_url`, `response_url`, `endpoint_id` (default `fal-ai/pixverse/v6/text-to-video`).
  With `status_url` absent it derives `{base_url}/{owner}/{app}/requests/{id}[/status]`
  where owner/app are the first two path segments of `endpoint_id`; explicit URLs win. A
  pending status returns the queue status JSON; `COMPLETED` fetches `response_url` and
  returns the model output JSON. Read-only: `measures.calls = 1`, no `measures.usd`.
- **Settings / hosts**: `api_key` (secret, required, no default), `base_url` (url, default
  `https://queue.fal.run`), `start_timeout_s` (number, default `30`; valid > 0 and ≤ 3600),
  `poll_ms` (number, default `1000`; valid 50–10000). **Hosts**: `["queue.fal.run"]` (no
  sync `fal.run`, no Platform API; a `base_url` on another host needs the allowlist).
  `install()` validates present settings only: absent `api_key` is tolerated with a warning
  (D87); present empty `api_key`, non-http(s) `base_url`, or out-of-range numbers →
  `provider_error{400, invalid_setting}`. `invoke` with no `api_key` → 400 `missing_setting`
  `api_key`.
- **Tests/wiring**: 17 provider-crate unit tests (descriptor/settings/entries/static price
  rules and `sort_price` math, upstream schema required fields and limits, contract-limit
  descriptor validation, settings validation, header building and seconds formatting,
  submit request building and required-field rejection, submit `QueueStatus` parsing and
  missing `request_id`/URL errors, 202/IN_QUEUE/COMPLETED/error/404 status classification,
  result output and error mapping, outcome envelope `calls`/`usd`, `video_get` URL
  derivation/explicit URLs/query-stripped fallback, submitted `response_url` fallback,
  backoff/timeout error, opaque envelope/entry parsing, HTTP error shapes). Workspace
  wiring: root `Cargo.toml` member (19); `workspace_deps` allowlist gains the crate;
  `AGENTS.md`, `README.md`, `spec/implementation-plan.md` verification commands list the
  build, the `cargo test -p atomic-router-provider-fal --lib` line and the new exclusions;
  `docs/architecture.md`, `docs/vision.md`, `spec/provider-contract.md`,
  `spec/data-shapes.md`, `spec/L2-components.md`, `spec/L4-tech.md` updated. **Live smoke**
  (temp config `/tmp/ar-fal-smoke`, unique ports, local install): plugin `active`, contract
  `atomic-router:provider@0.1.0`, hosts `["queue.fal.run"]`; admin `tools` listed all 8
  media entries with `sort_price` 0 / 0.000575 / 0.000575 / 0.003 / 0.004 / 0.004166667 /
  0.06 / 0.225; MCP `tools/list` exposed all 8; MCP `tools/call`
  `local_atomic_router_provider_fal__image_generate` with
  `{"prompt":"a red fox in snow, minimal flat illustration","image_size":"square","num_images":1}`
  returned a 512×512 image URL in 2.55 s (`isError: false`); record
  `01a2a501-3e5a-7208-81d6-ea438af751d9` (`mcp_tool`, `mcp`, `ok`) `cost_usd = 0.003`,
  attempt `media`/`image_generate` `usage = {"measures":{"calls":1.0,"usd":0.003}}`,
  `cost_usd = 0.003`. Re-run on the final build after EGM fixes: 2.41 s, record
  `01a2a514-22ce-756f-bca9-9bd3c7e3f4fe`, `cost_usd = 0.003`, same attempt `usage`.
  Live spend $0.009 total across three smoke runs (budget $0.05).

**Why.** Third provider module, media-only on an async queue API; covers the cheap
well-known fal jobs (image generate/edit, video generate/get, TTS, STT, upscale, background
removal) through the existing opaque machinery without changing the contract.

**Cost.** Prices are a dated static snapshot and several per-call estimates use nominal
quantities (1,000 chars TTS, 60 s STT, 1 compute-second upscale/rembg) — operators override
via `admin_tools_set_price`. No sync API, webhooks, cancel or `audio_generate` entry; the
`video_get` derived URL assumes the first two endpoint path segments are owner/app (explicit
`status_url`/`response_url` avoid the assumption).

---

### D127. Monid tool provider module (`crates/provider-monid`)

*2026-12-24*

**Decision.** Add a fourth real guest wasm provider module, package
`atomic-router-provider-monid` (workspace member 20, `cdylib`, `wasm32-wasip2`, plain cargo
like D112; built wasm `target/wasm32-wasip2/release/atomic_router_provider_monid.wasm`). It
wraps the Monid tool gateway ("OpenRouter for agent tools") at `https://api.monid.ai`.

- **Surfaces**: opaque `tool` entries only (kind `tool`, invoked as `surface = tool`
  through the existing opaque envelope). Eight entries; no models, no chat / embedding /
  decision / media surface (`invoke` on any other surface → `provider_error{400,
  unsupported_surface}`). `describe()` is static (D119): no Monid call at describe, install
  or request time.
- **Entries, paths, inputs** (all paths relative to `base_url`, default
  `https://api.monid.ai`; OpenAPI snapshot 2026-12-23/24):

  | entry | upstream call | arguments → upstream |
  | --- | --- | --- |
  | `monid_discover` | `POST /v1/discover/endpoints` | `q` (required), `limit`, `category`, `min_score` → `minScore`, `readonly`, `tags`, `exclude_tags` → `excludeTags`, `include_unavailable` → `includeUnavailable`, `supports_x402` → `supportsX402`, `flatten` |
  | `monid_inspect` | `POST /v1/inspect` | `provider`, `endpoint` (both required) |
  | `monid_run` | `POST /v1/run` | `provider`, `endpoint` (required), `input` (`{body?, queryParams?, pathParams?}` validated as objects, unknown keys rejected), `max_cost_usd` → `maxCost` (default: the `max_cost_usd` setting), `tag` (default: the `tag` setting), `wait_ms` (0–55000, default 55000) |
  | `monid_run_get` | `GET /v1/runs/{runId}` | `run_id` (required, percent-encoded), `output` (`inline\|omit\|slice\|link`), `output_offset` → `outputOffset`, `output_max_bytes` → `outputMaxBytes` (both require `output=slice`) |
  | `monid_run_stop` | `POST /v1/runs/{runId}/stop` | `run_id` (required) |
  | `monid_balance` | `GET /v1/wallet/balance` | none |
  | `monid_catalog` | `GET /public/v1/endpoints` | `q`, `category`, `provider`, `limit`, `cursor`, `readonly`, `supports_x402` → `supportsX402`, `x402_network` → `x402Network`, `effects`, `tags`, `exclude_tags` → `excludeTags` |
  | `monid_whoami` | `GET /v1/auth/whoami` | none |

  All entries are kind `tool`, tags `["monid", …, "tools"]`, `output_schema: null`, and
  priced `[{"measure":"calls","rate":0,"per":1},{"measure":"usd","rate":1,"per":1}]`
  (aimlapi opaque pattern, D121): `sort_price` is `1 × 0 / 1 = 0`; actual cost is reported
  as `measures.usd` and the router computes `cost_usd = usd × 1.0 / 1.0`.
- **Run / poll semantics** (`monid_run`): a run body (JSON object with non-empty string
  `runId` and string `status`) is accepted on any HTTP status — a synchronous `/v1/run`
  mirrors the provider's own HTTP status, so a `COMPLETED` run with a non-2xx provider
  response arrives as 4xx/5xx with the run body. `COMPLETED` returns the run JSON as one
  text content block (`is_error = true` when `providerResponse.httpStatus` is outside
  200–299); `FAILED`, `TIMED_OUT`, `STOPPED` return the run JSON with `is_error = true`;
  `BLOCKED` (HTTP 200) is `provider_error{402, "blocked", reason}`. A `202` `RunAccepted`
  or a pending body (`READY`, `RUNNING`, `STOPPING`) is polled with `GET /v1/runs/{runId}`
  at 1 s backing off ×1.5 to 2 s, bounded by `wait_ms` (default 55000 ms, inside the host
  `tool_run_ms` 60 s deadline); a poll body that reaches `BLOCKED` is the same 402 error
  and a terminal poll returns its outcome. If the budget ends while pending the last run
  body (`runId`, `status`, …) is returned as a non-error text block with no `measures.usd`,
  so the agent can call `monid_run_get`; `wait_ms: 0` returns the accepted body
  immediately. `monid_run_get` returns the run JSON with the same `is_error` rule as a free
  read: `measures.calls = 1` only, no `measures.usd` (aimlapi `video_get` pattern, D122 —
  the run's cost is in the returned JSON and is reported once by `monid_run`).
  `monid_run_stop` returns the 202 `{runId,status:"STOPPING",message}` JSON (409 maps to a
  provider error); `monid_discover`, `monid_inspect`, `monid_balance`, `monid_catalog` and
  `monid_whoami` return the upstream JSON as text (`calls = 1`, no `usd`). No response
  retries; no request `Idempotency-Key` is generated.
- **Cost mapping**: `measures.usd` on `monid_run` reads the terminal run's `cost.value`
  (USD, finite, ≥ 0), else `billing.reportedCost` (`MICRO_DOLLAR` → `/1e6`, `USD` →
  value), else `0` when the declared `price.amount.value` is 0; absent when the run is
  pending or carries no cost. A live sync run reported `cost.value = 0.00015` and
  `billing.reportedCost = {value: 150, unit: "MICRO_DOLLAR"}` (same $0.00015).
- **Errors**: Monid error envelope `{code, message, errorCode, hints?}` → `provider_error
  {status: code (fallback HTTP status), code: errorCode (fallback "upstream_error"),
  message}` (message truncated at 500 chars); non-JSON non-2xx → `{status, "upstream_error",
  body or "Monid returned HTTP <status>"}`; 200 invalid JSON → 502 `upstream_error`; a
  `host http-fetch` transport failure → 502 `upstream_error`. `BLOCKED` → 402 `blocked`
  with `reason`; `400 MAX_COST_EXCEEDED`, `404 NOT_FOUND`, `410 ENDPOINT_RETIRED` (the 410
  body carries `deprecation`), `429 RATE_LIMITED` pass through with status + `errorCode`.
- **Settings / hosts**: `api_key` (secret, required, no default), `base_url` (url, default
  `https://api.monid.ai`), `max_cost_usd` (number, default `0.5`, valid 0–1000, rounded to
  at most 6 decimals as `maxCost`; a per-call `max_cost_usd` overrides it), `tag` (string,
  optional, default none; valid 1–128 printable ASCII, no `#`, no leading/trailing space,
  trimmed; a per-call `tag` overrides it). **Hosts**: `["api.monid.ai"]` (the public
  registry `/public/v1/endpoints` is on the same host; a `base_url` on another host needs
  the allowlist). `install()` validates present settings only: absent `api_key` tolerated
  with a WARN (D87); present empty `api_key`, non-http(s) `base_url`, out-of-range
  `max_cost_usd` or invalid `tag` → `provider_error{400, invalid_setting}`. `invoke` with
  no `api_key` → 400 `missing_setting`. Bearer auth `Authorization: Bearer <api_key>`,
  `Accept: application/json`, `Content-Type: application/json` on POST; the configured key
  is never logged or returned.
- **Bundled skill**: the descriptor carries one skill `monid` (owner = the plugin slug,
  served as `skill://<owner>/monid/SKILL.md`; `crates/provider-monid/SKILL.md`, frontmatter
  `name: monid` + description) covering the discover → inspect → run loop, `maxCost` budget
  rules (`max_cost_usd`, show the inspected price before expensive runs), run status /
  `monid_run_get` / `monid_run_stop`, `monid_balance` / `monid_catalog` / `monid_whoami`,
  and error handling. This is the first provider module with a bundled skill. The MCP
  `initialize` instructions now state that installed plugins may declare skills listed by
  `skills/list` under `skill://<owner>/<skill>/SKILL.md` (the static instructions cannot
  enumerate plugin skills).
- **Tests/wiring**: 30 provider-crate unit tests (entry set/lookup, kind `tool` only,
  `calls 0` + `usd 1.0/1.0` price rules and `sort_price` 0, input schemas and required
  fields, contract-limit descriptor validation incl. skill frontmatter, settings validation
  and tag/max-cost helpers, request shapes for all eight entries, discover/run/catalog
  argument validation, cost parsing `cost` → `billing.reportedCost` → free price, run
  outcome `is_error` rules, BLOCKED 402, status classification, HTTP 200/202/4xx run-body
  vs error-envelope handling, poll-response run-body precedence, envelope fallbacks,
  free-read no-`usd`, pending outcome `{runId,status}`, backoff constants, opaque
  envelope/entry parsing). Workspace wiring:
  root `Cargo.toml` member (20); `workspace_deps` allowlist gains the crate and 20
  members; `AGENTS.md`, `README.md`, `spec/implementation-plan.md` verification commands
  list the build, the `cargo test -p atomic-router-provider-monid --lib` line and the new
  exclusions; `docs/architecture.md`, `docs/vision.md`, `spec/provider-contract.md`,
  `spec/data-shapes.md`, `spec/L2-components.md`, `spec/L4-tech.md` updated. **Live
  smoke** (temp config `/tmp/ar-monid-smoke`, port-0 listeners, local install, budget
  $0.02): plugin `local:atomic_router_provider_monid` (`slug
  local_atomic_router_provider_monid`) `active`, contract `atomic-router:provider@0.1.0`,
  hosts `["api.monid.ai"]`; admin `tools` listed all 8 `tool` entries with `sort_price` 0;
  MCP `tools/list` exposed all 8 `local_atomic_router_provider_monid__monid_*` tools;
  `skills/list` and `resources/list` listed
  `skill://local_atomic_router_provider_monid/monid/SKILL.md` and `resources/read` returned
  SKILL.md (4,121 bytes / 4,067 characters); `monid_discover` (free) returned `litescrape
  /greenhouse/jobs` at $0.00015; `monid_inspect` (free) returned `method: GET`, required
  `["board"]`, price $0.00015; `monid_balance` returned the wallet balance / held;
  `monid_run` with `{"provider":"litescrape","endpoint":"/greenhouse/jobs","input":{"queryParams":{"board":"cloudflare","limit":3}},"max_cost_usd":0.00015}`
  returned `COMPLETED`, 3 jobs, `providerResponse.httpStatus` 200, `cost.value = 0.00015`,
  `billing.reportedCost = {value: 150, unit: "MICRO_DOLLAR"}` (`isError: false`); record
  (`mcp_tool`, `mcp`, `ok`) `cost_usd = 0.00015`, attempt `tool`/`monid_run` `usage =
  {"measures":{"calls":1.0,"usd":0.00015}}`, `cost_usd = 0.00015`; `monid_run_get`
  returned the same completed run and its record reported `calls: 1.0` only, `cost_usd =
  0`. Re-run on the final build after EGM fixes (poll clock before POST, poll run-body
  precedence): discover 1.32 s, inspect 0.40 s, balance $65.64211 / held $0.07433, run 6.05
  s, runId `01MAJJHMVKKGY4AMWQQ8EXWKPX`, record
  `01a2a528-d20e-7352-867a-fa5042b21171` `cost_usd = 0.00015`, same attempt usage; run_get
  0.44 s, record `01a2a528-e9b3-74b3-85b2-cea05d463450` `cost_usd = 0`. Live spend $0.00015
  per smoke pass ($0.00045 across three passes, budget $0.02). **EGM**: fresh-context
  review found 1×P2 (poll budget started after the POST) and 3×P3 (poll run-body
  precedence, ADR byte count, `spec/data-shapes.md` `instructions` bullet) — all fixed;
  30 unit tests.

**Why.** Fourth provider module and the first `tool`-only one: Monid is a discovery +
pay-per-call gateway, so the plugin exposes the generic discover → inspect → run loop
rather than fixed endpoints, with a bundled skill teaching the loop and the cost cap.

**Cost.** `monid_run` can return a pending run when an async endpoint outlives the 55 s
poll budget; its cost is then visible only in the `monid_run_get` JSON, not as a router
`measures.usd` (D122 read pattern). `maxCost` is an estimate gate, not a hard ceiling for
metered/per-result endpoints. Prices are per-endpoint upstream data, not in the catalog
(`sort_price` 0, cost comes from `measures.usd`); operators can override with
`admin_tools_set_price`.

---

### D156. `provider-openrouter` dynamic catalog: 489 chat + 43 embedding models, public listing, capability/price mapping (Stream 2a)

*2026-12-24*

**Decision.** Implements the D147 best practice for `crates/provider-openrouter` while
keeping the D125 chat/embedding behavior and settings unchanged.

- **Sync and listing.** `sync()` reads the `base_url` (default
  `https://openrouter.ai/api/v1`), the optional attribution settings, and calls
  `GET {base_url}/models` then `GET {base_url}/embeddings/models`. The listing requests
  are sent **without `Authorization`**: `GET /api/v1/models` is public and the
  authenticated response is account-filtered (measured 2026-12-24: 489 public chat models
  vs 457 with the dev key); `HTTP-Referer`/`X-Title` are forwarded when set. A missing
  required `api_key` is still a no-op `ok` without network (D147); the key is used by
  `invoke()`, not by catalog listing. Every 2xx `data` array is required; a non-2xx or
  missing `data` is a sync failure (previous snapshot kept). Hosts stay `["openrouter.ai"]`
  and there are no new settings.
- **Mapping.** Chat items (`surface = chat`) map per-token USD strings (`prompt`,
  `input_cache_read`, `completion`) to per-1M-token rules rounded to 1e-9 per 1M
  (`input_tokens`, `cached_input_tokens`, `output_tokens`); a missing, negative (`-1`,
  variable router models) or non-finite value omits that rule, so a model with no fixed
  price is `{"currency":"USD","rules":[]}` (D147, 9 models today). Free models keep
  zero-rate rules. Capabilities are derived into the closed set: `streaming` always;
  `tools` when `supported_parameters` contains `tools`; `vision` when
  `architecture.input_modalities` (or the modality input half) contains `image`;
  `reasoning` when `supported_parameters` contains `reasoning`/`include_reasoning`/
  `reasoning_effort` or the `reasoning` object is non-null; `audio_in`/`audio_out` from
  the input/output modalities. Embedding items (`surface = embedding`) map `prompt` to
  `input_tokens` only and carry no capabilities (matching D125's baseline). Items with an
  empty or > 128-char `id` are skipped; `(surface, declared_name)` is deduped, sorted by
  surface then name, and capped at `MAX_MODELS = 8192` (measured 489 + 43 = 532).
- **Snapshot and describe.** Snapshot `/data/catalog.json`,
  `{"schema_version":1,"models":[{declared_name,surface,capabilities,price{rules}}]}`,
  written atomically (`.tmp` + rename), `catalog_ttl_s = 86400`. `describe()` returns the
  snapshot's models when a valid non-empty snapshot exists (the live list is
  authoritative, so removed models vanish) and falls back to D125's 16 static baseline
  models on a missing, malformed, wrong-version or empty snapshot; the static descriptor
  keeps settings, hosts and entries unchanged.
- **Tests and smoke.** Unit tests cover snapshot round-trip, capability/price mapping
  (vision/tools/reasoning/audio, free, `-1` empty rules, embedding), malformed/absent
  snapshot fallback, 8192 caps, public listing headers and keyless no-op. Live read-only
  smoke through `admin_plugins_install` (keyless: 16 baseline models) +
  `admin_settings_set` + `admin_plugins_refresh`: 0.84 s → 532 models (489 chat, 43
  embedding), `/v1/models` 532 entries, snapshot 157,643 bytes, `openrouter/auto` pricing
  `rules: []` with `null` token rates. Cost $0 (listing only). Conformance kit passes on
  the wasm.

**Refs.** D125, D147, D154, D155; `crates/provider-openrouter/src/lib.rs`.

---

### D157. `provider-fal` dynamic catalog: 1,493 dynamic media entries + 8 curated + `fal_schema`, pricing prose, catalog base-URL settings (Stream 2a)

*2026-12-24*

**Decision.** Implements the D147 best practice for `crates/provider-fal`, keeping the
eight curated media entries and their static estimates and the Queue opaque behavior.

- **Sync and listing.** `sync()` walks all `GET {api_base_url}/v1/models?limit=100` cursor
  pages (`has_more`/`next_cursor`, cursor percent-encoded, repeated cursor/page-limit
  guards) — measured 2026-12-24: 15 pages, 1,500 unique endpoints, ~11.7 s. The endpoint
  accepts unauthenticated listing but rate-limits after the first page (HTTP 429
  measured), so with the required `api_key` present the listing sends
  `Authorization: Key <key>`; a missing `api_key` is a no-op `ok` without network (D147).
  The seven curated endpoint ids (unique across the eight curated entries: flux/schnell,
  ideogram/v4.6/edit, pixverse/v6/text-to-video, heygen-voice/turbo, cohere-transcribe,
  esrgan, imageutils/rembg) are skipped from the dynamic set. The static `fal_schema`
  tool entry is added alongside the eight curated entries; dynamic entries are capped to
  `8192 - 9 = 8183` so the total descriptor entries stay ≤ 8192.
- **Pricing prose merge (best effort).** After the listing, `sync()` fetches
  `{fal_base_url}/api/models?page=N` (37 pages of 40, ~26 s; 1,449 items, 918 with
  `pricingInfoOverride`/`billingMessage`) and appends the prose as `Pricing: …` to the
  matching dynamic entry's description (newlines flattened, description bounded to 2,400
  chars). Pricing failures log WARN and keep the listing; the endpoint's price stays
  `{"currency":"USD","rules":[]}` (D147 unknown price). Total measured refresh ~38 s
  (inside `sync_ms = 180000`).
- **Entries.** Dynamic entry name `fal_<slug>` where `slug` is the endpoint id lowercased
  with runs outside `[a-z0-9-]` replaced by `_` (no collisions across 1,500 endpoints;
  longest name 66 chars). Kind `media`, generic permissive `input_schema`
  `{"type":"object","properties":{},"additionalProperties":true,"description":…}`,
  `output_schema: null`, empty price rules. Description: `display_name — description`
  (falling back to the endpoint id) plus `(fal endpoint <id>; model_url: <url>)` and the
  optional pricing prose. Tags: `fal`, `media`, category and metadata tags, deduped,
  capped at 16. Invoking a dynamic media entry resolves its name back to the
  `endpoint_id` from the snapshot and submits through the generic Queue path with no
  required-field checks and no `measures.usd` (unknown price reports cost 0).
- **`fal_schema` static tool.** Kind `tool`, name `fal_schema`, price `calls = 0.0`
  (free), required `endpoint_id` in its input schema, invoked on `surface = tool` through
  the opaque envelope (no `api_key` needed): `GET
  {fal_base_url}/api/openapi/queue/openapi.json?endpoint_id=<percent-encoded>` and returns
  the raw JSON text in an opaque response with `measures.calls = 1` and no `usd`.
  Upstream non-2xx maps through `upstream_http_error`.
- **Snapshot and describe.** `/data/catalog.json`,
  `{"schema_version":1,"entries":[{name,endpoint_id,description,tags}]}`, atomic
  `.tmp` + rename, `catalog_ttl_s = 86400`; missing/malformed snapshot yields the 9
  static entries (8 curated + `fal_schema`). Valid snapshots append deduped dynamic media
  entries after the static ones; removed endpoints vanish. Measured snapshot 853,170 bytes
  for 1,493 entries.
- **Settings and hosts.** Settings add optional `api_base_url` (url, default
  `https://api.fal.ai`, model listing base) and `fal_base_url` (url, default
  `https://fal.ai`, pricing prose + OpenAPI base) after the existing four; both are
  validated as http(s) URLs when present and exist so the conformance kit (which rewrites
  every `url` setting to its loopback stub) and tests can point them at a stub. Hosts add
  `api.fal.ai` and `fal.ai` alongside `queue.fal.run`.
- **Conformance stub touch (cross-stream).** Because the kit's opaque check invokes the
  first tool entry (`fal_schema`), `crates/conformance/src/matrix.rs` (Stream 3's file)
  gains three canned path-stub routes — `api/openapi/queue/openapi.json`, `api/models`,
  `v1/models` — so the kit never calls the real fal.ai/api.fal.ai. This is the only edit
  outside the two provider crates and docs.
- **Tests and smoke.** Unit tests cover snapshot round-trip, endpoint mapping (generic
  schema, empty rules, description/model_url/pricing prose, bounded description),
  curated-endpoint skip + dedupe, malformed/absent snapshot fallback, 8192 caps, optional
  URL validation, keyless no-op and hosts. Live read-only smoke through
  `admin_plugins_install` (keyless: 9 entries incl. `fal_schema`) +
  `admin_settings_set` + `admin_plugins_refresh`: 38.58 s (second 37.83 s) → 1,502 entries
  (1,493 dynamic + 8 curated + `fal_schema`), 912 dynamic entries with pricing prose,
  curated `fal-ai/flux/schnell` skipped (`fal_fal-ai_flux_schnell` absent), snapshot
  853,170 bytes; MCP `tools/call` of `fal_schema` for `fal-ai/flux/schnell` returned the
  8,366-char OpenAPI JSON. Cost $0 (listing + OpenAPI only). Conformance kit passes.

**Refs.** D126, D147, D154, D155; `crates/provider-fal/src/{lib,opaque}.rs`;
`crates/conformance/src/matrix.rs`.

---

### D159. `provider-monid` dynamic endpoint catalog, `provider-hirebase` static no-op (Stream 2b of D147)

*2026-12-24*

**Decision.** Implements D147 for `provider-monid` and finishes `provider-hirebase`.

- **Monid mapping.** `catalog_ttl_s = 86_400`; `sync()` pages
  `GET {base_url}/public/v1/endpoints?limit=50` with the returned `cursor` (50 is the API
  maximum; 5,202 endpoints = 105 pages, checked against a 500-page bound), maps every
  endpoint to a `tool` entry `monid_{provider}_{endpoint}` (provider and endpoint parts
  lowercased, non-alphanumerics → `_`; names over 128 chars become the first 119 chars +
  `_` + `sha256(name)[..8]`, 2 live names hit this), writes `/data/catalog.json` atomically
  (`schema_version: 1`), and keeps the 8 static entries (static names win any dedupe;
  entries = 8 + 5,202 = **5,210**). Each dynamic entry uses the generic `monid_run`
  composite input schema without `provider`/`endpoint` (the same `input`
  `{body, queryParams, pathParams}` plus `max_cost_usd`/`tag`/`wait_ms`), price
  `calls` 0 + `usd` 1 (actual cost in `measures.usd`), description = display name +
  display description + `(Monid <provider> <endpoint>; <price text>.)` (price text for
  PER_CALL/PER_RESULT/PER_UNIT/TIERED/PER_UNIT_MATRIX; capped at 1200 chars), tags `monid`/
  `tools`/provider + categories + endpoint tags. `invoke` resolves `(provider, endpoint)`
  from the snapshot entry and pins them into the `monid_run` request (`input` and cost
  arguments come from the caller). Missing/blank `api_key` → no-op `ok` sync; a failed page
  keeps the previous snapshot; missing/malformed snapshot → static 8 entries.
- **Measurements (live smoke 2026-12-24, $0 public listing).** Keyless descriptor = 8
  entries. Keyed refresh: **62.93 s** first run (cold, ~0.6 s/page) and **22.14 s** second
  run (~0.2 s/page), both well under `sync_ms` 180 s, so no config raise and no persisted
  cross-sync cursor are needed. Descriptor = **5,210 entries**, compact JSON **7.68 MiB**
  (cap 16 MiB), snapshot 1,909,796 bytes; keyless refresh with the snapshot took 0.73 s
  for two describes + two ingests (describe ≈0.3 s, well under `describe_ms` 5 s; host
  `admin_tools_list`/`tools/list` handle 5,210 entries, `tools/list` 53 pages). No change
  to `sync_ms`, `describe_ms` or `MAX_DESCRIPTOR_BYTES`.
- **Hirebase.** Contract 0.2.0 no-op `sync()`, 15 static tools, `catalog_ttl_s = 0` (the
  provider has no listing endpoint); descriptor unchanged; added a unit test asserting
  `sync()` returns `ok` and the descriptor stays static (15 tools, TTL 0). `SKILL.md`
  untouched (Stream 6 owns the rename).
- **Docs truth.** `README.md`, `docs/architecture.md`, `skills/atomic-router-plugins/
  SKILL.md` and `spec/implementation-plan.md` now state aimlapi's 1,511 rows / 793 ids →
  448 models + 979 Agent Tools, monid's 5,202-endpoint dynamic catalog, the static
  12-model aimlapi baseline, and the two new `catalog.rs` files.

**Why.** Monid's hand-picked 8 of 5,202 endpoints and aimlapi's curated slice were the
reason for D147; monid's structured catalog lists description and price text that fit a
generic per-endpoint tool with the existing `monid_run` semantics. Hirebase has no listing
API, so it stays static by declaration (`catalog_ttl_s = 0`).

**Cost.** Monid snapshots (~1.9 MB) and descriptors (~7.7 MiB) are the largest per-plugin
payloads; every describe re-parses the snapshot in the guest (~0.3 s) and the host stores
5,210 catalog rows; dynamic entries rely on `monid_inspect` for per-endpoint input
schemas; sync spends 22–63 s of background time per TTL expiry.

**Refs.** D127, D130, D147, D151, D155; `crates/provider-monid/src/{lib,catalog,opaque}.rs`;
`crates/provider-monid/Cargo.toml` (`sha2`);
`crates/provider-hirebase/src/lib.rs`; `README.md`; `docs/architecture.md`;
`skills/atomic-router-plugins/SKILL.md`; `spec/implementation-plan.md`.

**Tests.** `crates/provider-monid/src/catalog.rs`: entry-name normalization and >128-char
hash suffix, endpoint mapping (description/price text/tags), `monid_run` composite schema
parity, cursor page parsing, snapshot round-trip + atomic writer + malformed fallback,
keyless no-op sync; `crates/provider-hirebase/src/lib.rs`: static 15-tool descriptor,
TTL 0 and no-op `sync()`; conformance kit on both wasms (generous budgets); live smoke
counts 5,210 monid entries and 15 hirebase entries.

---

### D304. `provider-fal` full catalog: 1,499 per-model entries with own schema/pricing, curated entries retired

*2026-12-27*

**Decision.** Implements D290–D296 for `crates/provider-fal` (supersedes D157's 1,490
generic-schema zero-price entries + 8 curated entries):

- **Sync**: `GET {api_base}/v1/models?limit=100` (15 pages, 1,497 models, 9.6 s) → paged
  `expand=openapi-3.0&limit=10` crawl (150 pages, 14.5 MB, 185 s sequential; cursor is a
  base64 page position — keep sort/filter/limit fixed) → per-model `input_schema` extraction
  (D293; `$ref` inlined from `components.schemas`; 1,472 with POST schema; 18 `openapi.error`
  + 7 no-POST get the generic object schema + tag `schema_unavailable`/`realtime`) → pricing
  `GET {api_base}/v1/models/pricing?endpoint_id=…` batches of ≤50 (harsh rate limit: ~5
  burst then ~1/5.5 s; 429 honors `retry-after`; unknown id fails the whole batch with 404 →
  bisect/split to isolate; best-effort: failures keep the previous snapshot's price for that
  id, else `rules: []`; sync never fails on pricing). Total ≤ ~345 s < `sync_ms` 45 min.
  Snapshot `schema_version: 2` (stores `endpoint_id` per entry).
- **Entries**: 1,497 per-model entries (62 `tool` + 1,435 `media`, D291) named
  `fal_<slug(endpoint_id)>` (frozen slug, 0 collisions, ≤66 chars); the 7 curated
  generative entries are retired (their endpoint ids become ordinary entries); keep
  `fal_schema` (tool, raw Queue OpenAPI, calls 0) and `fal_request_get` (tool, free read,
  supersedes `video_get`) → 1,499 entries. `kind` per D291; `timeout_ms` per D295 (tool
  60,000 default; image/edit 180,000; TTS/STT 120,000; audio gen 180,000; 3D/audio-video/
  lip-sync 300,000; video & training 900,000; no-POST realtime 120,000).
- **Invocation**: existing queue flow (submit, poll with 2→10 s backoff up to entry
  timeout − 30 s, get response JSON); timeout 504 carries `request_id`/`status_url`/
  `response_url`; `fal_request_get` resumes. Measures `calls: 1` + unit measures where
  known (`images`, `megapixels`, `seconds`, `characters`, `tokens`, `compute_seconds`) +
  `usd` (`output.usage.cost` when the model returns it, else listed estimate).
- **Pricing** per D294 fal row: unit→measure mapping (`seconds`, `images`, `megapixels`,
  `compute_seconds`, `characters`, `tokens`, `calls` for bundles/opaque units `units`,
  `credits`, `""`, null → `rules: []`), `usd:1/1` on priced entries; tiered prose prices
  documented as approximations. 1,447/1,497 priced; 50 unpriced stay `rules: []`.
  `retires_at`/`replacement` tag `retiring` and name the replacement in the description.
- **Descriptor**: ~4.65 MiB (≤ 64 MiB), 1,499 entries ≤ 8,192.

**Why.** The fal catalog is machine-readable: each model's own Queue OpenAPI gives its
schema and `/v1/models/pricing` gives its unit price; the old generic schema + prose price
forced a `fal_schema` detour and cost 0 for 1,490 entries.

**Cost.** Sync jumps from ~38 s to ~6 min sequential (fits 45 min); descriptor grows from
~8.8 MB of generic entries to ~4.65 MiB with real schemas; 7 curated names disappear
(replaced by `fal_<endpoint>` entries; `video_get` → `fal_request_get`).

**Refs.** D126, D147, D157, D248; research `v06/research/fal.md`;
`crates/provider-fal/src/{lib,opaque,schemas}.rs`; `spec/data-shapes.md`, `docs/plugins.md`,
`docs/usage.md`, `docs/keys-needed.md`.

**Tests + verification.** Offline: counts 1,497/62 tool/1,435 media/1,499 total + 2
helpers, slug collision test over a generated id set, schema extraction fixture (`$ref`
inline, breadcrumb removed, ≤16 KiB fallback), pricing unit mapping table + 404 split + 429
retry + best-effort retention, snapshot v2 round-trip/v1 fallback, queue timeout carries
URLs, `fal_request_get`; live: assert pages/models/schemas/pricing counts and sync time
under `sync_ms`, descriptor bytes, describe time; paid probes ≤ $0.02 (`fal-ai/flux/schnell`
image $0.003; `fal-ai/imageutils/rembg`/`esrgan` ~$0.0006; STT `cohere-transcribe` ≤
$0.0004; TTS `index-tts-2` or heygen ~$0.002; audio gen `ace-step` ~$0.001; skip training
and 3D) asserting measures/`usd`/per-entry analytics; `fal_schema` free; total ≤ $0.02.

---

### D305. `provider-openrouter` full catalog: 625 models across six surfaces + 133 entries

*2026-12-27*

**Decision.** Implements D290–D296 for `crates/provider-openrouter` (supersedes D156's
chat+embedding-only mapper):

- **Sync** (sequential ~17 s): `/models` (496, public; unauth 496 vs key 464), `/embeddings/models`
  (42), `/models?output_modalities=transcription` (45), `/audio/speech/models` (56),
  `/models?output_modalities=decisions` (56), `/api/alpha/realtime/models` (28, Bearer),
  `/api/alpha/3d/models` (1, Bearer), `/v1/tools` (11, Bearer), `/images/models` (70),
  `/videos/models` (37), `/rerank/models` (13), plus per-model
  `/models/{author}/{slug}/endpoints` only for the 70 image models (cheapest/default
  endpoint line; 70 × ~0.15 s) and 28 realtime `/model/{author}/{slug}` price fetches.
  Alpha/auth-gated list failures omit that set for the sync (D292). Snapshot `schema_version: 2`
  persists all six model surfaces, `timeout_ms` and entries with metadata.
- **Models (625)**: `chat` 402 (`:batch` 94 skipped, Q93; `:tee`/`:free`/`~` kept),
  `embedding` 42, `audio_tts` 56, `audio_stt` 41, `decision` 56, `realtime` 28. Capabilities
  as today (`supported_parameters`/`modalities`, closed set). Pricing per D294 openrouter row
  (13 components added: cache write/1h, internal reasoning, web_search, request, image,
  image_token, image_output, audio, audio_output, input_audio_cache; STT/TTS/realtime unit
  classification; `-1` → empty rules; top-provider price documented, overrides/86 and batch
  documented approximations; `measures.usd = usage.cost` on every surface, no `usd` rule on
  model rows). Decision canonical usage per D294.
- **Invocation**: `invoke` dispatches all six surfaces + tool + media. Chat/embedding as
  today; decision `POST /api/v1/decisions` (normalized decision envelope → OpenRouter
  `state`/`questions`); TTS `POST /audio/speech` (binary; `seconds` from response
  duration/length; optional JSON/SSE mode for `usage.cost` when requested); STT
  `POST /audio/transcriptions` (multipart/JSON input audio; `seconds` + tokens + `usd`);
  realtime `wss://openrouter.ai/api/alpha/realtime?model=<id>` via host `ws_connect`
  (`CallResult::Session`), relaying OpenAI Realtime events verbatim and translating the
  native-protocol endpoints' minimal audio/transcript events (`openai_realtime` endpoints
  first-class; unsupported protocol returns a clear provider error). `measures.usd` from
  `usage.cost` where the response has usage.
- **Entries (133)**: D291 naming (`or_image_*` 70, `or_video_*` 37, `or_3d_*` 1,
  `or_rerank_*` 13, `or_tool_*` 11, `or_video_get` 1); schemas built from declared
  parameters / fixed shapes / `/api/v1/tools` `input_schema` (D293); flows + timeouts per
  D295; pricing per D294 (image `/endpoints` cheapest line → `images`/`megapixels`/
  `image_output_tokens` or `[calls 0, usd 1/1]`; video `pricing_skus` default seconds rule
  else `[calls 0, usd 1/1]`; 3D calls 1.4/1.3 + `usd`; rerank request→`calls` or prompt→
  `input_tokens`; server tools engine rate + `usd 1/1`). `timeout_ms`: image 300,000
  (600,000 when a 4k variant exists), video/3D 1,800,000, tools 60,000.
- **Descriptor**: ~0.35 MiB, 625 models, 133 entries.

**Why.** OpenRouter carries TTS/STT/decision/realtime models, image/video/3D media, rerank
and server tools beyond chat/embedding; the old plugin exposed 538 models, no entries and
dropped 13 price components.

**Cost.** Realtime alpha protocol translation is best-effort for native protocols
(document the supported list); `:batch` rows need the batch flow later (Q93); top-provider
price can overstate the cheapest endpoint (up to 88×, documented; actual `usd` recorded).

**Refs.** D125, D147, D156; research `v06/research/openrouter.md`;
`crates/provider-openrouter/src/lib.rs`; `spec/data-shapes.md`, `docs/plugins.md`,
`docs/usage.md`, `docs/keys-needed.md`, `spec/open-questions.md` Q93.

**Tests + verification.** Offline: counts 625/133 per surface/kind, `:batch` skipped,
naming/collision tests, price mapping fixtures per component (13) + STT/TTS/realtime unit
classification + `-1` empty, schema builders for image/video/rerank/tools, realtime event
relay unit, decision/TTS/STT invoke payloads, snapshot v2 round-trip/v1 fallback. Live:
assert list counts/times and sync < `sync_ms`, descriptor bytes, describe time; free probes
(decision `langchain/raven-1:free`, STT `fish-audio/transcribe-2-pro:free`, TTS
`heygen/heygen-voice-1-turbo:free`); paid ≤ $0.025: image `recraft/recraft-v4.1-flash`
$0.007, tool `or_tool_web_search` via `/responses` $0.0071, rerank `amazon/rerank-v1`
$0.001, embeddings ~$0, chat tiny ~$0.000002 (video/3D deferred or one `tbc/mischief-1`
frame-image probe $0.015 if budget allows; state per-entry analytics + no double count).

---

### D306. `provider-monid` full catalog: 5,300 entries with per-endpoint schemas/prices, 9 embedding models, incremental schema cache

*2026-12-27*

**Decision.** Implements D290–D296 for `crates/provider-monid` (supersedes D159's
generic-schema `$0` entries; keeps its naming and 8 static control entries):

- **Sync**: `GET {base_url}/public/v1/endpoints?limit=50` cursor sweep (106 pages, 4.76 MB,
  160 s sequential) → per-endpoint `POST {base_url}/v1/inspect {provider, endpoint}`
  (free, 200/min, ~0.8–1.5 s; 5,292 ≈ 26.5 min; sequential total ≈ 29.2 min < `sync_ms`
  45 min, 1.54× margin). Snapshot `schema_version: 2` stores entries (name, provider,
  endpoint, kind, description, tags, compacted `input` schema (D293: flattened single-location
  schema + controls `max_cost_usd`, `tag`, `wait_ms`; composite `{body?, queryParams?,
  pathParams?}` when >1 location), raw price object, timeout_ms) and `schema_cache` keyed
  `provider + endpoint` with a list-item fingerprint. A sync re-inspects only missing or
  changed endpoints plus ≤200 cached refreshes (incremental steady state: list + a few dozen
  inspects). List failure keeps the previous snapshot; an inspect failure keeps the cached
  schema or generic composite + `schema_unavailable` (D292). `bodyType` is always `json`.
- **Entries (5,300)**: 5,292 pinned `monid_<provider>_<endpoint-slug>` (frozen, 0
  collisions, ≤128 via hash suffix) + 8 static control entries; generators/TTS/STT
  `kind: media` with `timeout_ms` 300,000, rest `kind: tool` (D291). Invocation per D295/
  D296: `POST /v1/run` with pinned provider/endpoint, `maxCost` from arg or setting
  `max_cost_usd` 0.5; terminal 200 returns run JSON with artifact `download_link`
  normalized to `{url, content_type}` for host `media_output`; pending 202 polled up to
  `wait_ms` (default 290,000 media / 55,000 tool, max 290,000), else returns `{runId,
  status}`; `monid_run_get` reports the terminal `usd` exactly once (fix `read_outcome`
  losing it).
- **Pricing** per D294 monid row: listed `calls` headline for every priced entry
  (PER_CALL amount; PER_RESULT amount+flatFee; PER_UNIT amount/per; MATRIX default/min
  variant; TIERED min/default; free `calls 0` only) + per-unit measure rule where the unit
  maps + `usd:1/1` actual (`run.cost` or `billing.reportedCost` USD/MICRO_DOLLAR/1e6; 0
  for free). `sort_price` now reflects the headline price (was `$0` for all 5,292).
- **Embedding models (9)**: from the 3 embedding endpoints' `model` selector variants
  (`pplx-embed-*` ×6, `octen` ×3) as `Model` rows on `surface: embedding`, `declared_name`
  = the variant model id, price `input_tokens` = amount×1000/per (per-1000-token list
  price), `capabilities: []`, `timeout_ms` NULL. `invoke(Surface::Embedding)` runs `POST
  /v1/run` with body `{input, model}` and normalizes the output to the embedding envelope;
  S4 probes one cheap live run to record the output shape; if the shape cannot satisfy the
  contract the 9 rows fall back to tool entries (decided in the stream, recorded in its
  ADR/report). Decision/TTS/STT endpoints stay entries (Q94).
- **Descriptor**: ~13.4 MiB mean / ~15.6 MiB 95% upper (< 64 MiB), 5,300 entries + 9 models
  (≤ 8,192 each); monid growth monitored (Q92).
- **SKILL.md** updated: pinned entries preferred (own schema + price), `monid_run` generic
  fallback, `usd` reported on terminal polls too, media artifact expiry/refresh, free
  endpoints.

**Why.** Monid is one key/wallet over 5,292 HTTP endpoints; one generic composite schema
and `$0` price made per-entry flow/price/sort meaningless and dropped artifact media
output. The 45-min sync budget (D297) fits the 200/min inspect rate sequentially; the
incremental cache keeps daily syncs short.

**Cost.** First monid sync ~29 min; descriptor ~13–16 MiB (largest of all plugins);
5,300 entries in the admin UI need D299 paging; 9 embedding rows add a surface translator.

**Refs.** D127, D130, D147, D159; research `v06/research/monid.md`;
`crates/provider-monid/src/{lib,catalog,opaque}.rs`, `crates/provider-monid/SKILL.md`;
`spec/data-shapes.md`, `docs/plugins.md`, `docs/usage.md`, `docs/keys-needed.md`,
`spec/open-questions.md` Q92, Q94.

**Tests + verification.** Offline: counts 5,300 entries/9 models, naming/collision,
schema flattening (single vs multi-location) + controls, price mapping per type
(PER_CALL/PER_RESULT/PER_UNIT/MATRIX/TIERED/free) + `[calls, usd]` + `sort_price`,
incremental cache (reuse/re-inspect/fingerprint), pending→`run_get` usd once, artifact
`download_link`→`url`, embedding translator fixture, snapshot v2 round-trip/v1 fallback,
sync timing budget shape. Live: assert 5,292 endpoints, 0 duplicate names, every schema
≤16 KiB and ≠ generic, descriptor bytes, describe time (< 30 s) and sync time (< 45 min);
free run `sft /free/youtube/search`; cheap paid pinned invoke `monid_litescrape_greenhouse_jobs`
or `monid_crawl4ai_indeed_jobs` ≤ $0.0002; optional heygen TTS media probe ~$0.004 and
embedding probe ≤ $0.01; assert per-entry analytics and no `calls`+`usd` double count.
Budget ≤ $0.02.

---

### D315. Provider `sync()` retry/pacing sleeps use `std::thread::sleep`, not `wit_bindgen::block_on`

*2026-12-27*

**Decision.** Provider plugins that sleep during `sync()` (rate-limit pacing and 429/5xx
retry backoff) call `std::thread::sleep` (wasm atomic wait) on `wasm32-wasip2`. The
`sync()` export is synchronous in the 0.4.0 WIT world while WASI 0.3
`monotonic_clock.wait-for` is async; driving `wait_for` inside `sync()` with
`wit_bindgen::block_on` traps in wasmtime (`wasm trap` in
`wit_bindgen::rt::async_support::block_on::<… sleep_ms>`, observed on the first fal 429).
`invoke()` stays async and keeps `wait_for` for its backoff.

**Why.** Sync sleeps are load-bearing for every full-catalog provider (fal pricing crawl,
aimlapi 429 retries, monid inspect pacing); the block_on trap turned a normal 429 response
into a sync failure.

**Refs.** D292, D304; `crates/provider-fal/src/{lib,schemas}.rs`, aimlapi/monid sync retry
loops (plugins repo).

**Tests.** Live fal sync completed with 429 retries; provider unit tests exercise the
retry loops; the conformance/workspace sync tests call `sync()` on the same runtime.

---

### D316. `provider-fal` pricing 404 handling: batch split to 8, then single-id probes

*2026-12-27*

**Decision.** When `/v1/models/pricing` answers 404 for a whole batch, a batch larger than
8 ids is first split into chunks of 8; a still-404 chunk is narrowed by probing each id
individually. The pricing pass has a 1,800,000 ms budget; 404 is treated as "no listed
price" (entry keeps `[calls 1 + usd 1/1]`-style usable pricing only where listed, and
unpriced rows are skipped), other failures are best-effort per batch.

**Why.** D304 called for bisecting pricing 404s; recursive halving costs up to `2n−1`
requests for an all-unknown batch, and the pricing endpoint is 429-rate-limited. Chunk-8
then per-id bounds an all-unknown batch to ≤ ~1.13 × n requests while still isolating
unknown ids. Live fal sync: 1,481 priced / 16 unpriced in ~800 s (total sync 999 s).

**Refs.** D294, D304; `crates/provider-fal/src/lib.rs`.

**Tests.** Offline fixtures for whole-batch 404, partial-batch 404, 429 and the pricing
budget (plugins repo).

---

### D317. `provider-fal` category → `timeout_ms` mapping (details left implicit by D304)

*2026-12-27*

**Decision.** Per-entry `timeout_ms` for fal entries: tool 60,000; text-to-speech /
speech-to-text / speech-to-speech 120,000; no-POST realtime endpoints 120,000 (also tagged
`realtime` with `schema_unavailable` and the generic schema); text-to-image,
image-to-image, video-to-image, worlds, workflow, text-to-audio, audio-to-audio 180,000;
image-to-3d, text-to-3d, 3d-to-3d, audio-to-video 300,000; text-to-video, image-to-video,
video-to-video, video-to-audio, training 900,000. `training` is `kind: media` with tag
`training`; unknown categories are `kind: tool`.

**Why.** D304/D295 require a per-entry `timeout_ms` derived from the category but did not
name the value per category; the queue poll budget is `timeout_ms − 30 s`, so the mapping
also sets the longest job the plugin will wait for.

**Refs.** D291, D295, D304; `crates/provider-fal/src/lib.rs`.

**Tests.** Unit tests assert the per-category `timeout_ms`/`kind`/tags and the poll budget
per entry (plugins repo).

---

### D320. `provider-openrouter` TTS/STT `sort_price`: finite-rule rows, 1e30 sentinel for seconds-canonical rows

*2026-12-27*

**Decision.** D294 maps character-priced TTS to `input_characters`/1 and token-priced
TTS/STT to tokens/1M, while the canonical sort usage of `audio_tts`/`audio_stt` is
`seconds: 60`. Those rows (47 char TTS, 7 token TTS, 5 token STT) keep the `1e30`
sentinel `sort_price`; runtime cost is correct because the response measures report
`input_characters`/tokens (plus the required `seconds`). Realtime rows are seconds-priced
and sort finite. No seconds-estimate rule was added deliberately: rules sum per measure, so
an extra `seconds` rule would double count alongside the character/token rule.

**Why.** A finite `sort_price` is only meaningful if canonical usage shares the priced
measure; inventing a seconds estimate would make sort order and cost disagree or double
charge.

**Refs.** D294, D305; `crates/provider-openrouter/src/catalog.rs`.

**Tests.** Pricing unit fixtures per unit class + `sort_price` fixture for the sentinel
rows (plugins repo).

---

### D321. `provider-openrouter` realtime pricing units inferred from catalog rates + billing docs

*2026-12-27*

**Decision.** OpenRouter's realtime catalog lists rates without a unit; pricing rules are
inferred: token models use `(max input rate + max output rate) × 30 tok/s` (documented
blend); audio→text non-token models and values ≥ $0.5 (Fish Audio) are treated per
session-hour (`/3600`: Scribe 0.22, Inworld STT 0.1, Mistral 0.008); other session voice
models per minute (`/60`); Inworld TTS per character is converted to seconds at 15
chars/s. The host measures `seconds` for realtime, so only the seconds rule bills;
`usage.cost` is not available on realtime (host-measured).

**Why.** Realtime rows need a nonzero, roughly accurate `sort_price` and runtime cost;
the catalog does not carry units, so the conversion is documented and centralized.

**Refs.** D294, D305; `crates/provider-openrouter/src/catalog.rs`.

**Tests.** Unit fixtures for each inference branch; live free realtime probes record
`seconds` and cost (plugins repo).

---

### D322. `provider-openrouter` native realtime protocols are best-effort

*2026-12-27*

**Decision.** `openai_realtime` (16 models) and `inworld_tts` (4) native realtime
endpoints are translated to/from the OpenAI Realtime relay and verified live (inworld
handles the nested `{"result":{…}}` frames). `mistral_stt` (2), `elevenlabs_scribe` (2)
and `gpt_live` (2) are implemented from the OpenRouter realtime guide and unit-tested but
not live-probed (no free endpoint); `inworld_stt` (2, free) opened but sent no frames in a
15 s probe. Unknown event schemas return 400 `unsupported_protocol` with a clear message.

**Why.** The host `ws_connect` relay is verbatim OpenAI Realtime; non-OpenAI native
protocols differ in event shapes and cannot all be paid-probed within budget. A clear
`unsupported_protocol` error is preferable to silently mistranslated sessions.

**Refs.** D294, D305; `crates/provider-openrouter/src/stream.rs` (plugins repo).

**Tests.** Event-relay and translation unit tests for each protocol; live
`openai_realtime` / `inworld_tts` probes.

---

### D325. `provider-monid` first sync is budget-sliced: 43-minute inspect budget

*2026-12-27*

**Decision.** `sync()` caps the per-sync `/v1/inspect` hydration phase at
`SYNC_INSPECT_BUDGET_MS = 2_580_000` (43 min, 2 min margin under `sync_ms` 45 min). The
first sync persists the list plus the schemas hydrated within the budget (5,035 of 5,292
live) and leaves the rest with the cached/generic schema + `schema_unavailable`; the next
sync hydrates the remainder (4:42 live), steady-state syncs run 2:30–3:20 with the schema
cache (D306).

**Why.** D306 assumed the 200/min rate limit bounded the sweep, but sequential
`POST /v1/inspect` latency measured ~0.51 s from the host HTTP client (5,035 in 43 min);
`http_fetch` is synchronous in the 0.4.0 WIT contract, so the guest cannot parallelize
inspect. A full single-sync hydration needs `sync_ms` ~55–65 min for monid or a
parallel/batch fetch in a future contract; the budget keeps every sync inside the global
45-minute limit without parser/validation risk.

**Refs.** D292, D297, D306; `crates/provider-monid/src/catalog.rs`.

**Tests.** Offline fixture asserts the inspect budget cut and next-sync resume; live two
syncs hydrate all 5,292 (plugins repo).

---

### D326. `provider-monid` pending attempts bill the listed `calls` floor; terminal `monid_run_get` bills actual `usd` once

*2026-12-27*

**Decision.** A pending media call returns `calls: 1` only (no `usd`), per D294/D306 "usd
only when upstream reports it", so the host bills the listed `calls` headline price on
that attempt (heygen default variant floor $0.000015). The terminal `monid_run_get`
reports the actual upstream `usd` once (`run.cost` / `billing.reportedCost`), billed with
the `usd`-authoritative rule. Single-attempt completed calls bill actual `usd` only
(crawl4ai $0.00009, heygen sync $0.00010).

**Why.** Reporting `usd: 0.0` on pending would make the call free until the terminal poll
and conflict with D294's "usd when upstream reports it"; this keeps the listed floor as a
small hold and never double counts the actual `usd`. If pending should cost 0, the plugin
would report `usd: 0.0` on pending.

**Refs.** D294, D296, D306; `crates/provider-monid/src/opaque.rs`.

**Tests.** Offline tests assert pending measures `{calls: 1}` (no `usd`), terminal
`monid_run_get` `usd` reported exactly once, and no `calls`+`usd` double count (plugins
repo).
