# Providers: Atomic Mail and Jev

> Scope: the Atomic Mail and Jev provider plugins — tools, hosted MCP, decision kinds, and their fixtures.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D149. `provider-atomic-mail`: the hosted Atomic Mail MCP as a dynamic tool plugin

*2026-12-24*

**Decision.** New guest crate `crates/provider-atomic-mail` (asset
`atomic_router_provider_atomic_mail.wasm`, package `atomic-router-provider-atomic-mail`,
contract 0.2.0) wraps Atomic Mail's hosted Streamable-HTTP MCP server as MCP `tool`
entries. Verified live 2026-12-24 with an inbox API key: `https://mcp.atomicmail.ai/mcp`,
`Authorization: Bearer <inbox-api-key>`, stateless JSON responses (no session header),
`initialize` protocol `2025-06-18`, `tools/list` returns 14 tools: `read_inbox`,
`read_message`, `search_messages`, `send_email`, `reply_to_message`, `list_agents`,
`search`, `fetch`, `send_invite`, `update_invite`, `cancel_invite`, `list_invites`,
`respond_to_invite`, `help`.

- **Settings / hosts.** `api_key` (secret, required), `base_url` (url, default
  `https://mcp.atomicmail.ai/mcp`); hosts `["mcp.atomicmail.ai"]`; no models.
- **MCP client over `host-api.http-fetch`.** Every call POSTs JSON-RPC 2.0 with
  `Authorization: Bearer <api_key>`, `Content-Type: application/json` and
  `Accept: application/json, text/event-stream`. Sequence: `initialize` (protocolVersion
  `2025-06-18`, capabilities `{}`, clientInfo `{name: "atomic-router-provider-atomic-mail",
  version}`) then `tools/list` or `tools/call`. No `mcp-session-id` is sent or required
  (stateless; one request per operation). Responses are read as `application/json` (one
  JSON-RPC object) or `text/event-stream` (concatenate `data:` lines, take the JSON-RPC
  object whose `id` matches; comments/keep-alives ignored; bounded by the host's 64 MiB
  response cap). A JSON-RPC `error` → `provider-error{502, "upstream_error", message}`
  (bounded); an HTTP failure maps like the other modules (upstream status and bounded
  body); an MCP result with `isError: true` is an opaque response `is_error: true`
  (content blocks verbatim).
- **Dynamic catalog.** `catalog_ttl_s = 86400`; `sync()` calls `initialize` +
  paginated `tools/list` (cursor, ≤ 10 pages), writes the tool list to
  `/data/catalog.json` atomically; with `api_key` unset it returns `ok` and leaves the
  snapshot (so a keyless default install succeeds). `describe()` returns one `tool` entry
  per snapshotted MCP tool: local name `mail_<tool>` (e.g. `mail_send_email`,
  `mail_read_inbox`), description and `input_schema` from the MCP tool (`inputSchema`
  object; non-object → `{"type":"object","additionalProperties":true}`), tags
  `["mail","email","atomic-mail"]`, price `{"calls": 0.0}` (free per call; upstream quota
  limits apply), `output_schema` from the MCP tool's `outputSchema` when it is an object
  (else none). Snapshot entries are ordered with `mail_help`
  first so the conformance kit's first-entry opaque call is a free read; with no snapshot
  the descriptor has no entries. Setting `api_key` after install makes entries appear on
  the next background sync tick (≤ `catalog_check_interval_s`) or `admin_plugins_refresh`.
- **Invoke.** `surface = tool`, `entry = mail_<tool>` → `tools/call` with the dependency
  MCP tool's original name and the opaque request's `arguments` object verbatim; result
  `content` blocks → opaque `content`, `isError` → `is_error`, usage
  `{"measures":{"calls":1}}` (no per-call USD). Missing `api_key` → 400
  `configuration_error` (like the other modules). Unknown `entry` → 400
  `invalid_request`.
- **Skill.** Bundled `atomic-mail` skill: the 14 tools, the send rule ("never call
  `send_email`/`reply_to_message`/`send_invite` without showing the user the exact
  recipient, subject, body and attachment and getting explicit confirmation"), the free
  inbox limits (100 messages/day, 50 recipients/message, 1 MB attachment, 100 MB storage),
  and that the mailbox may be a custom-domain key.
- **Security / caveats.** Sending is an external side effect the router cannot verify;
  confirmation is a skill/workflow rule (the `jobs` combo enforces it with `confirm:true`,
  D151). Mail content leaves the machine to Atomic Mail; the key is an inbox API key
  (treat as a secret setting); `help` is the discovery tool when a tool description is
  unclear.
- **Why not JMAP directly.** The issued credential is an Atomic Mail inbox API key for the
  hosted MCP server; JMAP needs account credentials/a JWT the key does not carry. The
  hosted MCP is the supported API, and `tools/list` makes the plugin's tool catalog dynamic
  for free; a future JMAP plugin would be a separate module.

**Why.** Gives the router a real email channel (the missing piece for application
submission in D130's `jobs` workflow) with zero custom protocol work: one small HTTP
JSON-RPC client over the existing `http-fetch`, the existing opaque envelopes, and the D147
dynamic-catalog path.

**Cost.** 14 more catalog entries (trivial); one extra `initialize` request per call
(stateless); a new external data flow (email content) and a send side effect documented
in the skill; no push/subscription (sync is TTL-based).

**Refs.** D147, D66, D90, D151, D135, D69; `spec/provider-contract.md`;
`spec/data-shapes.md` §§9; `spec/security.md`; `crates/provider-atomic-mail/*`;
`skills/atomic-mail/SKILL.md`; `docs/keys-needed.md`.

**Tests.** Unit: JSON-RPC build/parse (JSON and SSE responses, id matching, JSON-RPC
error → provider error, isError mapping, paginated tools/list, missing key → sync no-op,
snapshot round-trip, entry naming, schema fallback). Live smoke (never in CI): with
`ATOMIC_MAIL_API_KEY`, refresh the plugin and assert 14 `mail_*` entries, call
`mail_read_inbox` (free) and one self-send `mail_send_email` to the same mailbox.

---

### D150. `provider-jev`: TypeSafe System One on the decision surface

*2026-12-24*

**Decision.** New guest crate `crates/provider-jev` (asset `atomic_router_provider_jev.wasm`,
package `atomic-router-provider-jev`, contract 0.2.0) exposes TypeSafe's Jev decision model
(`POST https://api.typesafe.ai/v1/systemone`, `Authorization: Bearer <token>`,
`GET /v1/models`, OpenAPI at `https://api.typesafe.ai/openapi.json`) on the existing
`decision` surface. No new surface and no second payload shape: the decision envelopes are
extended additively.

- **Decision envelope extension (still `atomic-router.decision.request/v1` /
  `.response/v1`).** Request questions gain an optional `"type"`: `"choice"` (default when
  omitted — the existing shape), `"noul"`, `"score"`, `"box"`. `prompt` is the Jev
  `instructions`. Optional per-question `criteria`: `{"true"?, "false"?}` for `noul`
  (strings or JSON values, passed through), an ordered array (1–10 items) for `score`;
  `choice` keeps `options: [{value, description?}]` (mapped to Jev `criteria`);
  `box` takes no extra field (the image is in `state`/`assets`). The request gains an
  optional top-level `"assets": {"<placeholder>": {"mime": "image/png"|"image/jpeg",
  "data_base64": "…"}}`; placeholders appear inside `state`/`prompt`/criteria strings.
  Responses keep `question_id`, `type` and `confidence` where the type has one, and add the
  type's answer fields: `noul` (0–1 probability), `choice`/`probabilities` (existing),
  `score`/`legend`/`probabilities`, `box` (`{top,bottom,left,right}` fractions 0–1). The
  `/v1/decisions` wire passes `questions` through verbatim already; `assets` joins the
  top-level whitelist (`translation::decisions::DECISION_TOP_LEVEL`) and the normalized
  envelope; responses pass through. aimlapi's decision module keeps accepting default
  choice questions and rejects the new types with `invalid_request`.
- **Mapping to Jev.** Request: `questions[id] = {type, instructions: prompt, criteria?}`
  — `choice`: `{value: description ?? null}`; `noul`: Jev `criteria {true, false}` when
  present; `score`: ordered `criteria` array; `box`: no criteria. `state` is passed
  through (string/object/array). `assets` map to Jev `assets[placeholder] = {type:
  "image", format: png|jpg|jpeg, data_base64}` (mime mapped); when any asset is present the
  request sends the header `TypeSafe-Danger-Zone-Images: true` as the OpenAPI requires.
  Unknown question type or malformed question → 400 `invalid_request`.
  Response: answers mapped by type into the response envelope above; `usage` →
  `{input_tokens, output_tokens, cached_input_tokens: 0, measures: {"requests": 1}}`
  (`requests` is the required decision measure, D85).
- **Models / dynamic sync.** Static baseline models `jev-1.16.0`, `jev-1.14.0`,
  `jev-1.13.0` (documented versioned ids) plus `/v1/models` results merged by `sync()`
  (`catalog_ttl_s = 86400`; snapshot `/data/catalog.json`; today `/v1/models` returns the
  aliases `jev-latest`, `jev-preview`); all on `surface = decision`. Capabilities:
  `["vision"]` for `jev-1.16.0`, `jev-1.14.0`, `jev-latest`, `jev-preview` (text + PNG/JPEG,
  and box in ≥ 1.14); `[]` for `jev-1.13.0`.
- **Pricing.** Rules `[{"measure":"input_tokens","rate":0.042,"per":1000000},
  {"measure":"output_tokens","rate":0.0,"per":1000000},{"measure":"requests","rate":0.0,
  "per":1}]`: input $0.042/Mtok (intro 50% off through 2026-12-31 = $0.021/Mtok, noted in
  docs; the router keeps the list price — an operator can override with
  `admin_models_set_price`), output free. The zero `requests` rule gives `sort_price` 0
  (decision canonical usage is `{requests: 1}`); real cost comes from `input_tokens`.
  Limits: 64k context/request, 32k/question.
- **Settings / hosts / errors.** `api_key` (secret, required), `base_url` (url, default
  `https://api.typesafe.ai`); hosts `["api.typesafe.ai"]`. Error mapping: HTTP 400/422 →
  `provider-error{400, "invalid_request", detail}`; 401/403 → `{401, "unauthorized"}`;
  429 → `{429, "rate_limited"}`; other non-2xx → `{502, "upstream_error", bounded body}`;
  transport failure → `{502, "upstream_error"}`; missing key → 400 `configuration_error`.
  `sync()` with no key returns `ok` and keeps the snapshot.

**Why.** Jev is a decision-native model (`noul` probability, `choice`, `score`, `box`) that
the router's decision surface already models (D11, D17, D92); extending that envelope is
smaller than adding a surface or a tool wrapper, and it lets the `jobs` combo score
resumes against jobs through `call-plugin` (D151). The `noul`/`score` fields also make
the decision surface useful beyond Jev.

**Cost.** Four new question types and an `assets` field in the decision envelope (all
optional; existing clients and modules unaffected); `jev` exposes aliases and versioned
ids side by side (aliases may drift with `/v1/models`); decision `sort_price` is 0 because
pricing is token-metered; box/image requests need base64 payloads in `assets` and the
Danger-Zone header.

**Refs.** D11, D17, D85, D92, D147, D148, D151; `spec/provider-contract.md`;
`spec/data-shapes.md` §5; `crates/provider-jev/*`; `crates/translation/src/decisions.rs`;
`crates/provider-aimlapi/src/decision.rs`; `docs/keys-needed.md`.

**Tests.** Unit: choice mapping equals aimlapi's for default questions; noul/score/box
request and answer mapping; assets + Danger-Zone header; error mapping; sync merge of
`/v1/models` names with the static baseline; pricing rules. Live smoke (cheap, free read
plus one call): `GET /v1/models`, one `noul` decision on a short state (≈ a few hundred
input tokens, < $0.0001).

---

### D165. `provider-atomic-mail` MCP client, snapshot and invoke details (Stream 4 of D149)

*2026-12-24*

**Decision.** Details left open by D149, fixed during implementation of
`crates/provider-atomic-mail`.

- **Client seam and request sequence.** The MCP JSON-RPC 2.0 client is a `Transport` trait
  with one production impl over `host-api.http-fetch` and a scripted mock in unit tests;
  every RPC is a stateless `POST` with `authorization: Bearer <api_key>`,
  `content-type: application/json`, `accept: application/json, text/event-stream` (no
  `mcp-session-id`). A sequence numbers its JSON-RPC `id`s from 1: `initialize` (params
  `protocolVersion` `2025-06-18`, `capabilities: {}`, `clientInfo` name
  `atomic-router-provider-atomic-mail` + crate version) is `id = 1`; `tools/list` pages
  and `tools/call` continue from 2. Response parsing selects by `content-type`:
  `application/json` (one JSON-RPC object, or a batch array holding the matching id) or
  `text/event-stream` (per-event `data:` lines joined with `\n`, comments/keep-alives
  ignored, the object whose `id` matches wins; number or string id accepted). A missing
  or mismatched id is `provider-error{502, "upstream_error"}`; a JSON-RPC `error` maps to
  `{502, "upstream_error", "MCP error <code>: <message>"}`; `error.string`/unstructured
  uses its text. Non-2xx HTTP responses keep the upstream status, take `code` from
  `error.code`/`error` string/`code` (else `default_error_code(status)`) and the message
  from `error.message`/`message`/`detail` (else the body); transport errors map
  `timeout` → `{504, "timeout"}`, else `{502, "upstream_error"}`. Messages are truncated
  at 2048 chars (`…`).
- **`tools/list` pagination.** `cursor` (`nextCursor`, non-empty string) pages up to 10
  pages; when a cursor remains after page 10 the partial list is returned and a WARN is
  logged. Tools without a non-empty `name` are skipped; duplicate names keep the first.
  `inputSchema` is kept only when it is an object (else
  `{"type":"object","additionalProperties":true}`); `outputSchema` is kept only when it
  is an object.
- **Snapshot.** `/data/catalog.json` is `{"version": 1, "tools": [ToolRecord]}` with the
  normalized fields `name`, `description`, `input_schema`, `output_schema`; write is
  temp (`catalog.json.tmp`) + rename and a write failure fails `sync()` (500 `internal`),
  so the host keeps the previous snapshot and records `sync_error`. A missing, malformed
  or foreign-version snapshot yields the empty catalog (`describe()` has no entries).
  `sync()` with `api_key` unset returns `ok` with no network and leaves the snapshot; a
  keyed sync with an empty tool list still writes the empty snapshot (replacing gone
  entries).
- **Invoke.** Missing `api_key` returns `provider-error{400, "missing_setting",
  "api_key"}` — the same module-side code as the other provider modules, which the
  router maps to `configuration_error` 400. Unknown entry checks: the entry must be
  `mail_<tool>` with a non-empty tool name; when a non-empty snapshot is present the tool
  must be in it (a keyless/no-snapshot invocation checks the format only) — otherwise
  `{400, "invalid_request"}`. Non-`tool` surfaces → `{400, "unsupported_surface"}`; a
  payload without `schema = atomic-router.opaque.request/v1` or with non-object
  `arguments` → `{400, "invalid_request"}`; absent/null `arguments` is `{}`. The
  `tools/call` result `content` is passed verbatim (absent/null → `[]`, non-array →
  `{502, "upstream_error"}`), `isError` is `false` when absent, and usage is always
  `{"measures": {"calls": 1}}` with no `usd`.
- **Skill path.** The bundled skill lives at `skills/atomic-mail/SKILL.md` (repo-root
  `skills/`, D149 refs) and is embedded with `include_str!`; the implementation-plan
  manifest line is corrected accordingly.

**Refs.** D147, D149, D67, D81, D90; `crates/provider-atomic-mail/{src/{lib,mcp,catalog}.rs}`;
`skills/atomic-mail/SKILL.md`; `spec/provider-contract.md` §§tool/media, validation.

**Tests.** `cargo test -p atomic-router-provider-atomic-mail --lib` — JSON-RPC
build/parse (JSON + SSE, id matching, JSON-RPC error → provider error, HTTP error
mapping and truncation), paginated `tools/list` + 10-page cap, schema fallback, snapshot
round-trip/atomicity/tolerance, keyless sync no-op, keyed sync write, sync failure keeps
the snapshot, `isError` → `is_error`, entry naming/ordering/tags/price, opaque invoke
mapping and rejections, descriptor and skill contents.

---

### D166. `provider-atomic-mail` live smoke record (Stream 4 of D149)

*2026-12-24*

**Result.** Live smoke against `https://mcp.atomicmail.ai/mcp` with the dev-vault
`ATOMIC_MAIL_API_KEY` (never committed), on a temporary `atomic-router` instance (fresh
temp managed dir/database, ephemeral loopback ports, `plugins.default = []`,
`catalog_check_interval_s = 0`), with the locally built `atomic_router_provider_atomic_mail.wasm`:

- `POST /api/v1/admin/plugins` (local wasm, `settings.api_key`) → 200 `active`,
  `catalog_ttl_s = 86400`, install-time `sync()` populated the snapshot
  (`/data/catalog.json` version 1, 14 tools), `sync_error = null`; admin `tools` listed
  14 `mail_*` entries (all `kind = tool`, price `calls` 0.0 USD per 1).
  `POST …/plugins/local%3Aatomic_router_provider_atomic_mail/refresh` → 200 `active`,
  `sync_error = null`.
- MCP `tools/call` `mail_help` → ok (overview text); `mail_list_agents` → `test-agent@atomicmail.ai`;
  `mail_read_inbox` → ok (1 welcome message, free); `mail_read_message` → ok (free).
- One self-send: `mail_send_email` to `test-agent@atomicmail.ai` (subject
  "atomic-router provider-atomic-mail smoke test") → `{"status":"sent",
  "message_id":"Mfca3455c9102cac4a6bd431e"}` (`isError: false`); the inbox then held 2
  messages (self-send copy `M23933c7ac2127f4d0a0d3d30`).
- Records: all six attempts `status = ok`, `usage = {"measures":{"calls":1}}`,
  `cost_usd = 0.0` — total cost **$0.00** (free per call; uses 1 of the 100 messages/day
  inbox quota).
- Conformance kit on the keyless wasm: `golden_fixtures`, `describe`, `contract`,
  `descriptor`, `sync` (3 ms, budget 180000 ms), `install`, `budgets` ok;
  `chat_stream`/`opaque_tool_call`/`error_return` skipped (no entries without a key —
  the kit's empty-catalog behaviour). The keyed catalog path is covered by the live smoke
  and the crate's unit tests.

**Refs.** D149, D147, D165; `crates/provider-atomic-mail/*`;
`target/wasm32-wasip2/release/atomic_router_provider_atomic_mail.wasm`.

---

### D167. `provider-jev` implementation: System One request/response mapping, assets, errors, catalog and pricing (Stream 5, D150)

*2026-12-24*

**Decision.** `crates/provider-jev` implements D150 against
`https://api.typesafe.ai` (`POST /v1/systemone`, `GET /v1/models`; `base_url` is the
origin, default `https://api.typesafe.ai`).

- **Request mapping.** Questions become `questions[id] = {type, instructions: prompt,
  criteria?}`: `choice` (default when `type` is omitted or null) maps
  `options[{value, description?}]` to `criteria[value] = description ?? null` — the same
  mapping as aimlapi's decision module for the pre-D150 shape; `noul` passes an optional
  `criteria` object with only `true`/`false` keys (string/JSON values) and omits it when
  absent/null; `score` requires an ordered `criteria` array of 1–10 string/JSON values;
  `box` sends `{type, instructions}` only. `state` (string/object/array) passes through,
  omitted when null; duplicate question ids, missing ids/prompts/options, unknown types,
  bad criteria and bad state/asset shapes are 400 `invalid_request`.
- **Assets and the Danger-Zone header.** Top-level `assets[placeholder] = {mime:
  "image/png"|"image/jpeg", data_base64}` maps to `assets[placeholder] = {type: "image",
  format: "png"|"jpg", data_base64}`; unknown mime/missing data → 400 `invalid_request`.
  Whenever the request carries any asset the module sends `TypeSafe-Danger-Zone-Images:
  true` (the OpenAPI requires it for assets **and** box questions), and it also sends it
  for a box question without assets. Unknown top-level client fields in
  `normalized.extensions` are forwarded to the upstream body; mapped fields win (D103).
- **Response mapping.** `answers[id]` maps by `type`: `choice` → `choice`,
  `confidence`, `probabilities` (defaults null/0.0/{} like aimlapi); `noul` → `noul`;
  `score` → `score`, `confidence`, `legend`, `probabilities`; `box` → `box`,
  `confidence` (nullable, as the OpenAPI returns it). Missing `answers`, missing/unknown
  answer type or malformed answers are 502 `upstream_error`. `usage` is exactly
  `{input_tokens, output_tokens, cached_input_tokens: 0, measures: {requests: 1}}`.
- **Errors.** HTTP 400/422 → `provider-error{400, "invalid_request", detail}` (string
  `detail`; FastAPI validation arrays as `loc: msg; …`; object serialized); 401/403 →
  `{401, "unauthorized"}`; 429 → `{429, "rate_limited"}`; other non-2xx →
  `{502, "upstream_error", bounded body}` (500 chars); transport failure →
  `{502, "upstream_error"}`; missing/blank key → `provider-error{400, "missing_setting",
  "api_key"}` (the router's `configuration_error`, data-shapes §4). `install()` validates
  `api_key` non-empty when set and `base_url` as an http(s) URL, and warns when the key is
  unset. `invoke()` rejects surfaces other than `decision` with 400 `invalid_request`.
- **Catalog and sync.** `describe()` returns the static baseline `jev-1.16.0`,
  `jev-1.14.0`, `jev-1.13.0` followed by the `/data/catalog.json` snapshot's live names
  (deduplicated, sorted) — keyless/no-snapshot describe never uses the network.
  `catalog_ttl_s = 86400`; the snapshot is JSON
  `{"schema":"atomic-router.jev.catalog/v1","models":[{name, description, release_date}]}`,
  written atomically (temp + rename). `sync()` fetches `GET /v1/models`, writes the
  snapshot, and returns `ok` without network/without touching the snapshot when the key is
  unset. Live rows without a valid name (non-empty, ≤ 128 chars) are skipped and the live
  list is capped so the merged descriptor stays ≤ 8192 models; a malformed snapshot falls
  back to the static baseline. Capabilities: `["vision"]` on `jev-1.16.0`, `jev-1.14.0`
  and aliases (`jev-latest`, `jev-preview`), `[]` on `jev-1.13.0`; for any other name,
  versioned `jev-<major>.<minor>.*` gets vision from minor 14, aliases/unversioned names
  get vision.
- **Pricing.** Every model's rules are `input_tokens` 0.042/1M, `output_tokens` 0.0/1M,
  `requests` 0.0/1 (`sort_price` 0 for the decision canonical usage `{requests: 1}`); the
  list price is used (the 50% intro through 2026-12-31 is noted in `docs/keys-needed.md`;
  an operator can override with `admin_models_set_price`).
- **Tests and live smoke.** Unit tests: choice parity fixture with aimlapi, noul/score/box
  request and answer mapping, assets + header, error mapping, snapshot merge/fallback,
  pricing/capabilities, descriptor limits, keyless sync no-op, settings validation.
  Conformance on the built wasm: `describe`, `contract`, `descriptor`, `sync`, `install`
  pass (the kit currently has no decision-surface or chat check for a decision-only
  plugin; `error_return` is skipped for lack of chat/opaque entries). Live smoke
  (dev-vault `JEV_API_KEY`, 2026-12-24): install + set key + refresh → 5 model names
  (`jev-1.16.0`, `jev-1.14.0`, `jev-1.13.0`, `jev-latest`, `jev-preview`) written to
  `/data/catalog.json`; `POST /v1/decisions` with `jev-latest` noul (`billing`: 0.99;
  315 input / 20 output tokens, $0.00001323); `POST /v1/decisions` with `jev-1.16.0`
  default choice (`tone`: `calm`, confidence 1.0; 349 input / 42 output tokens,
  $0.000014658); total $0.000027888 (< $0.001).

**Refs.** D147, D150, D155; `crates/provider-jev/*`; `spec/provider-contract.md`;
`spec/data-shapes.md` §§3, 5; `spec/L3-flows/standardized-surfaces.md`;
`docs/keys-needed.md`.

**Tests.** `cargo test -p atomic-router-provider-jev --lib` (19 tests);
`cargo build --release --target wasm32-wasip2 -p atomic-router-provider-jev`;
conformance on `target/wasm32-wasip2/release/atomic_router_provider_jev.wasm`.

---

### D208. Atomic Mail skill matches verbatim JMAP responses; `Record.entry` names the `mcp_tool` in records

*2026-12-25*

**Decision.** `skills/atomic-mail/SKILL.md` states that the plugin forwards the hosted
Atomic Mail MCP response content verbatim and that several read/search tools answer raw
JMAP-shaped JSON (`{"methodResponses":[["Email/query", {...}, "c0"], ...]}`) rather than a
flat object; the tool bullets were adjusted to describe where the fields live instead of
promising flattened shapes. The provider code is unchanged (no shape rewriting) and its
skill test now asserts the drift note. `admin_records_list` and `admin_records_get`
add `Record.entry`: for `kind = "mcp_tool"` rows it is the first non-null attempt `entry`
(the plugin-local tool name, e.g. `jobs_send_resume`), and `null` for every other kind or
when no attempt has an entry; `spec/data-shapes.md` documents `Record.entry`. CSV columns
are unchanged.

**Why.** The tryout saw raw JMAP `methodResponses` from mail tools despite the skill's
friendly shapes, and records list rows for `mcp_tool` had no tool name (`model:null`,
entry only in record detail).

**Refs.** D149, D151, D105, D141; `skills/atomic-mail/SKILL.md`;
`crates/provider-atomic-mail/src/lib.rs`; `crates/control/src/records.rs`;
`spec/data-shapes.md`; `crates/atomic-router/tests/p4_mcp_admin.rs`.

**Tests.** `cargo test -p atomic-router-provider-atomic-mail --lib` (skill mentions
verbatim outputs and `methodResponses`); `cargo test -p atomic-router --test p4_mcp_admin`
(records list/get expose `entry` for `mcp_tool` rows and `null` for chat/embedding rows).

---

### D301. Remove API-key `atomic-mail`; `atomic-mail-agentic` is the only Atomic Mail plugin; `jobs` depends on it

*2026-12-27*

**Decision.** The API-key `atomic-mail` plugin is removed; the OAuth `atomic-mail-agentic`
plugin (D273) is the only Atomic Mail plugin. Changes in the plugins repo
(`aimlapi/atomic-router-plugins`):

- Delete `crates/provider-atomic-mail/**`; remove `"crates/provider-atomic-mail"` from
  `[workspace].members` in `Cargo.toml` (keep `provider-atomic-mail-agentic`).
- `crates/provider-jobs/Cargo.toml` `[package.metadata.atomic-router].dependencies`:
  `["hirebase", "atomic_mail", "jev"]` → `["hirebase", "atomic_mail_agentic", "jev"]`;
  `crates/provider-jobs/src/lib.rs` dependency asset id
  `atomic_router_provider_atomic_mail.wasm` → `atomic_router_provider_atomic_mail_agentic.wasm`;
  the `atomic-mail` skill name/tag stays (only the dependency asset changes).
- `registry.json`: remove the `atomic_mail` entry, change `jobs.dependencies` to
  `atomic_mail_agentic`; regenerate with `crates/registry-gen` (update its sample/test
  references at `main.rs` :9, :715, :718, :839-861; keep the `atomic-mail-agentic` suffix
  test). `atomic_mail_agentic` stays.
- `README.md` (drop the `atomic_mail` row/API-key paragraph; `jobs` deps), `AGENTS.md`
  build loop (8 → 7 wasms: drop `atomic-mail`); `provider-atomic-mail-agentic` wording only.
- Plugin versions: plugins repo bumps to **v0.2.0** (D302).

Router repo (docs/spec/UI in the same release):

- `docs/plugins.md`, `docs/usage.md`, `docs/keys-needed.md` (remove the
  `ATOMIC_MAIL_API_KEY` row; `jobs_send_resume` uses the OAuth connection), `docs/self-hosting.md`,
  `docs/architecture.md`, `docs/vision.md`, `README.md`: drop `atomic-mail` from provider
  lists; `jobs` deps → `atomic-mail-agentic`; registry plugins count 8 → 7.
- `spec/provider-contract.md` (registry deps example `atomic_mail_agentic`),
  `spec/glossary.md` (Atomic Mail plugin = agentic; Jobs deps), `spec/data-shapes.md`,
  `spec/L2-components.md`, `spec/L4-tech.md`, `spec/implementation-plan.md`,
  `spec/security.md`, `spec/open-questions.md` (Q91 answered).
- `skills/atomic-router-plugins/SKILL.md` (provider list, jobs deps),
  `skills/atomic-router-security/SKILL.md` (atomic-mail-agentic only), `ui/src/lib/pluginHelp.ts`
  (`atomic_mail` help → `atomic_mail_agentic`; jobs keyHelp points at OAuth).
- Existing installs of `atomic_mail` are not auto-migrated: users remove `atomic_mail` and
  install/connect `atomic-mail-agentic` (documented in `docs/plugins.md`); `[plugins] default`
  stays aimlapi only.

**Why.** The person requirement: only the OAuth version of the Atomic Mail plugin; the
API-key duplicate had the same 14 `mail_*` tools over the same hosted MCP.

**Cost.** `atomic_mail` users reconfigure OAuth (one connect); one fewer wasm in release
assets; `atomic_mail` registry id disappears (registry `jobs.dependencies` updated in the
same release).

**Refs.** D149, D151, D165, D166, D260, D273; plugins repo
`crates/provider-{atomic-mail,jobs,registry-gen}/**`, `Cargo.toml`, `registry.json`,
`README.md`, `AGENTS.md`; router `docs/*`, `spec/*`, `skills/*`,
`ui/src/lib/pluginHelp.ts`, `spec/open-questions.md` Q91.

**Tests.** Plugins repo full verification (AGENTS.md) with 7 wasm builds, registry-gen
`--check-metadata`/`--validate`, `scripts/validate_registry.py --require-jsonschema`;
`jobs` unit tests assert the `atomic_mail_agentic` dependency asset/id and dependency
resolution; `cargo test -p atomic-router --test workspace_deps`; `ui` tests for
`pluginHelp`; docs claim checks (`grep -rn atomic-mail docs spec skills README.md` shows
only agentic/legacy-migration mentions).
