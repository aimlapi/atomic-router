# Surfaces, wire formats, and realtime

> Scope: user-facing surfaces and wire formats — chat, embeddings, audio, decisions, images, realtime, SSE, and surface-specific rules.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D11. Decision models: System One judges, and a surface

*2026-12-21*

**Decision.** "Decision model" means what it means in aimlapi: a System One-style model that
answers typed questions with calibrated probabilities — `state` + `questions` (a `choice`
over options) in, `choice` + `confidence` (0–1) + `probabilities` out — served at
`/v1/decisions`. It is both a client-callable surface and the judge `routing` asks when a
policy names one: one choice question whose options are the policy's buckets (`name`,
`when`); the request runs on the first model of the chosen bucket that can take it; low
confidence or a failed judgement falls back to the default bucket (aimlapi's Dynamic Router
pattern, Q2 = C).

**Why.** It is the domain meaning already in production (research:
[aimlapi-surface-map](./research/2026-12-21-aimlapi-surface-map.md)). One primitive — a
choice among described options with a calibrated confidence — serves spam filters,
classification ladders and model tiering with no new machinery.

**Cost.** A judgement sits before every judged request: it needs a deadline, a breaker and a
measured confidence floor per decision model. A chat model is not a decision model.

*Amended by D17:* decision models are a surface only — the router never asks them to route.

---

### D12. Surface semantics come from aimlapi

*2026-12-21*

**Decision.** The five surfaces keep aimlapi's shapes. **Tools** are a catalog + run surface:
a manifest (`id`, function-callable `name`, `description`, JSON-Schema `input_schema`,
`execution: sync|async`, `pricing`), definitions rendered per function-calling dialect, sync
runs or async runs with stop/feedback. **Media** are the image / video / audio / speech /
embedding / OCR endpoint families, sync or submit → retrieve. **Realtime** is WebSocket
sessions relayed in the provider's own protocol at SDK-derived paths (OpenAI Realtime,
GPT-Live, Gemini Live) — no unified protocol in v1.

**Why.** "Everything an agent needs" is aimlapi's list, and its shapes are proven in
production; clients reuse the same SDKs and mental model (research:
[aimlapi-surface-map](./research/2026-12-21-aimlapi-surface-map.md)).

**Cost.** We inherit aimlapi's quirks — per-protocol realtime relaying, many media endpoint
families — and must keep up as they change.

*Amended by D26/D27:* the surfaces keep these meanings, but the exposure changes —
standardised surfaces are first-class APIs; media and tools are opaque MCP tools (single in,
single out).

---

### D17. Decision models are a surface, not a judge inside the router

*2026-12-21*

**Decision.** atomic-router never calls a decision model to route. A decision model is just
another model exposed through the decisions API (`/v1/decisions`): a client calls it when it
wants a judgement. `routing` does not ask one, there is no router-owned route table of
buckets, no `decision_model` field, and no judged-routing flow. (Q27; amends D11; closes Q24,
Q28 as moot.)

**Why.** The router routes and is transparent (D16); it holds no policy that spends on the
caller's behalf. A client that wants a judgement calls the decisions surface itself — the
aimlapi Dynamic Router pattern becomes a client-side loop, not router machinery.

**Cost.** No buckets, confidence floor or default-bucket fallback out of the box; a client
implements them. How `routing` picks among providers serving the same model stays plain and is
still open — Q29.

---

### D36. Embeddings are configurable; embeddings and `/v1/models` are standardised API surfaces

*2026-12-21*

**Decision.** Embeddings for the semantic tool search (D28) are configurable (Q47): either a
small **local embedding model, downloaded lazily** — never packed into the binary — or a
**provider module's embedding model**. A provider module that serves embeddings exposes them a
standard way so there is a compatible API to call them. Embedding models are a
**standardised API surface** (OpenAI embeddings API), not only MCP. And every model name —
LLMs and embedding models — is exposed through an **OpenAI `/v1/models`-compatible listing**
(or the equivalent standard), so an agent pointed at the router fetches the model list
itself.

**Why.** An agent should discover what the router has without being told (D15). Embeddings
should be an ordinary model surface. A lazy local model means search works with no provider
configured; a provider's model means better quality when it exists.

**Cost.** A lazy download is a first-run network dependency to explain (Q57). The index's
place and rebuild policy are still open — Q58.

---

### D38. Realtime is the OpenAI Realtime standard plus provider-native families, not a unified protocol

*2026-12-21*

**Decision.** Realtime follows aimlapi (Q45; research:
[realtime-in-aimlapi](./research/2026-12-21-realtime-in-aimlapi.md)): the standard is **OpenAI
Realtime** (`openai-realtime`, `GET /v1/realtime?model=` — xAI's voice models speak it too);
`openai-live` (GPT-Live, `GET /v1/live/sessions`) and `gemini-live` (the Gemini
`BidiGenerateContent` path) keep their own protocols at their SDK-derived paths. No unified
realtime protocol is invented in v1: each family is relayed in its own protocol, so a client
switches by changing only the base URL.

**Why.** Every family already has an SDK-derived path and a wire protocol; a common one
would be a fourth format to translate. OpenAI Realtime is the de-facto standard for the
others to look like.

**Cost.** Per-family policy and frame handling (aimlapi's per-family lock, limits, close
codes). How a provider module serves a session — Q60 — is still open.

*Reopened (Q61):* Switchyard has no realtime support, but the de-facto standard is OpenAI
Realtime (xAI and Inworld speak it; LiteLLM adapts Gemini Live into it — research:
[realtime-translation](./research/2026-12-21-realtime-translation.md)). *Superseded by D42:*
realtime unifies on OpenAI Realtime from day 0.

---

### D42. Realtime unifies on OpenAI Realtime from day 0

*2026-12-21*

**Decision.** The one client-facing realtime API is **OpenAI Realtime** (the WebSocket
`/v1/realtime` protocol) — from day 0 (Q61 = 2). Other families — Gemini Live, GPT-Live —
are adapted into the OpenAI Realtime surface behind the scenes (by the provider module and/or
the translator), exactly the "asymmetric adaptation" pattern LiteLLM uses for Gemini Live.
Supersedes D38's per-family native paths.

**Why.** OpenAI Realtime is the de-facto standard — xAI and Inworld speak it directly, and
every SDK already targets it. A client switches providers by changing the base URL; the
router owns the translation.

**Cost.** A translation adapter per non-OpenAI family (event names, turn lifecycle, VAD
knobs, 24 kHz ↔ 16 kHz audio, thinking config). How a provider module serves a session is
still open — Q60.

---

### D44. Realtime sessions are module-side adaptation

*2026-12-21*

**Decision.** The provider module holds the realtime adaptation (Q60 = A). The router opens a
session and hands the module the OpenAI Realtime session request plus a stream of OpenAI
Realtime client events; the module speaks its provider's native realtime protocol (Gemini
Live, GPT-Live) inside and returns OpenAI Realtime events. The router stays format-agnostic.
Flow: `spec/L3-flows/realtime-session.md`.

**Why.** Same rule as everywhere else (D26): the module is the connector; the router knows no
provider wire format. No per-family adapter code in the router.

**Cost.** Every realtime module repeats the OpenAI Realtime adaptation; how it opens the
upstream WebSocket inside the sandbox is still open (Q52).

---

### D50. The embedding model is configurable; the default is a small open model from Hugging Face, fetched at first need

*2026-12-21*

**Decision.** Which embedding model the semantic tool search uses is **configurable** in the
boot config — model and source (Q57 = C). The default choice is a **small open embedding
model, fetched from Hugging Face at first need** and cached in the managed directory — never
packed into the binary (D36).

**Why.** The operator can point at a better or self-hosted model; out of the box a small
default works with no provider configured, downloaded only when a search first needs it.

**Cost.** The first search in a fresh install waits for a download. The default model's name
and size are to be picked when the code lands.

---

### D58. Realtime crosses the wasm boundary as OpenAI Realtime event JSON (exception to invariant 4)

*2026-12-23*

**Decision.** For `surface = realtime` the payload is OpenAI Realtime JSON chosen by the
client: `invoke` receives `{"schema":"atomic-router.realtime.session/v1","model":"<declared>","session":<json>?}`
and returns a `session-handle` whose inbound and outbound streams carry **OpenAI Realtime
JSON events verbatim** (one JSON object per stream item). The module adapts its provider's
native protocol (Gemini Live, GPT-Live) inside and emits OpenAI Realtime events (D44). This
is the one deliberate exception to "no wire format crosses the wasm boundary"; invariant 4
is restated accordingly.

**Why.** D44 already handed the module OpenAI Realtime events; pretending no wire format
crosses was a contradiction.

**Cost.** Realtime modules must know the OpenAI Realtime event schema; the host relays
events without interpreting them.

---

### D60. Transparency: parse only what routing and translation need; `extensions` preserve unknown fields

*2026-12-23*

**Decision.** "The router is transparent" (D16) means no policy validation and no
rewriting: it returns the provider's success or error, translated into the client's wire
format. It does parse what it must: the JSON envelope to read `model` (required string;
bad JSON or no model → 400 `invalid_request`), the fields the surface's codec decodes, and —
for chat — tool calls when tool resolution runs (D61). Unknown top-level client fields are
captured in the normalized request's `extensions` object and re-emitted verbatim when
encoding back to the **same** wire format; **crossing formats** emits only the normalized
fields. A JSON body that cannot be decoded into the surface's normalized request is 400
`invalid_request`. Nothing else is validated — field types and ranges, unknown tool names
and provider-specific parameters are the provider's business.

**Why.** "Rewrites nothing" could not coexist with a typed decode/re-encode without a
preservation rule.

**Cost.** Same-format round trips keep unknown fields; cross-format ones keep only the
normalized model.

---

### D67. One router error model and one envelope per listener

*2026-12-23*

**Decision.** `RouterError {kind, status, code, message, details?}` with kinds and HTTP
statuses: `invalid_request` 400 (bad body, missing/invalid model, bad arguments),
`payload_too_large` 413, `unsupported_media_type` 415, `unauthorized` 401 (admin token),
`unknown_model` 404, `not_found` 404, `method_not_allowed` 405, `configuration_error` 400
(`missing_setting` with details), `conflict` 409, `chain_exhausted` 502, `timeout` 504,
`wasm_trap` 502, `provider_error` (the provider's status; D16), `internal` 500, `cancelled`
499 (recorded only). Envelopes:

- **OpenAI** (Chat, Responses, Embeddings, Audio): `{"error":{"message":…,"type":code,"param":null,"code":code}}`.
- **Anthropic Messages**: `{"type":"error","error":{"type":…,"message":…}}`, type mapped from
  status (400 `invalid_request_error`, 401 `authentication_error`, 403 `permission_error`,
  404 `not_found_error`, 429 `rate_limit_error`, 5xx/other `api_error`).
- **Decisions**: `{"error":{"code":code,"message":message}}`.
- **MCP**: protocol errors as JSON-RPC errors (`-32602` unknown tool / bad params, `-32603`
  internal); a tool execution failure is `CallToolResult{isError:true,content:[{type:"text",text:"{\"error\":{\"code\",\"message\"}}"}]}`.
- **Admin REST**: `{"error":{"code":code,"message":message,"details":…?}}`.
- **Mid-stream, after commit** (D56): OpenAI Chat SSE `data: {"error":{…}}\n\n` then close;
  OpenAI Responses `event: error\ndata: {"type":"error","code","message","param":null}\n\n`;
  Anthropic `event: error\ndata: {"type":"error","error":{"type":"api_error","message"}}\n\n`;
  Realtime server event `{"type":"error","error":{"type":"server_error","code","message"}}`
  then WebSocket close 1011.

Provider errors cross the wasm boundary as `provider-error{status, code, message}` and the
listener maps them to the envelope above; D16's "as it is" means the provider's message is
not rewritten, not that a foreign envelope is returned.

**Why.** Router-originated errors (unknown model, exhausted chain, trap, timeout) had no
envelope; D16 covered only provider answers.

**Cost.** `translation` owns one error mapping table per wire format.

---

### D76. Data-plane routes and wire-format detection; three chat formats; Bedrock deferred

*2026-12-23*

**Decision.** Listeners: data `127.0.0.1:8787`, MCP `127.0.0.1:8788` (endpoint `/mcp`),
admin `127.0.0.1:8789` (`/api/v1/admin/*`). Data-plane routes:

| method | path | surface | wire format |
| --- | --- | --- | --- |
| POST | `/v1/chat/completions` | chat | OpenAI Chat Completions |
| POST | `/v1/responses` | chat | OpenAI Responses |
| POST | `/v1/messages` | chat | Anthropic Messages |
| POST | `/v1/embeddings` | embedding | OpenAI embeddings |
| POST | `/v1/audio/speech` | audio-tts | OpenAI audio |
| POST | `/v1/audio/transcriptions` | audio-stt | OpenAI audio (multipart) |
| POST | `/v1/decisions` | decision | Decisions API |
| GET | `/v1/models` | models listing | OpenAI shape; Anthropic shape when `anthropic-version` or `x-api-key` is present |
| GET | `/v1/realtime?model=<name>` | realtime | OpenAI Realtime (WebSocket upgrade) |

Anything else → 404 `not_found` in the OpenAI envelope; wrong method → 405. Chat bodies are
`application/json` (415 otherwise); `model` is required (400 `invalid_request`). Amazon
Bedrock Converse stays a Switchyard format but is **not** exposed as a client route in v1
(deferred; needs a SigV4 path). `/v1/models` lists canonical names of all
standardized-surface models (chat, realtime, decision, audio, embedding) — not opaque
entries.

**Why.** The route table and detection rule were missing; Bedrock was listed then dropped
without a word.

**Cost.** Bedrock clients wait for a future route; `/v1/models` shape is header-sniffed.

---

### D83. Realtime: usage and cost, rejects before upgrade, pre-commit failure outcome

*2026-12-23*

**Decision.** `GET /v1/realtime` rejects before the upgrade, in the OpenAI error envelope
(realtime is an OpenAI wire format): missing/empty `model` → 400 `invalid_request`; unknown
model (after alias + lazy refresh) → 404 `unknown_model`; `max_realtime_sessions` reached →
503 `overloaded`. After `101 Switching Protocols`, the attempt loop runs until the first
server event (commit point); if every target fails before it, the router sends one OpenAI
Realtime server event `{"type":"error","error":{"type":"server_error","code":"<code>",
"message":"…"}}` and closes 1011 (same shape as a post-commit error). Each attempt is
bounded by `first_event_ms`; a committed session by `realtime_idle_s` / `realtime_max_s`.
**Usage and cost:** `provider_host` owns the realtime usage: it measures committed session
duration in whole seconds → `measures {"seconds": N}`; the ingress realtime handler sums
`usage` blocks of OpenAI Realtime `response.done` events (`input_tokens`,
`output_tokens`, `input_token_details.cached_tokens`) into the token columns (0 when
absent). One `requests` row (kind `realtime`, latency = session duration) plus one
`request_attempts` row (kind `model`, status ok|error|timeout, latency = duration, tokens,
`usage {"measures":{"seconds":N}}`, cost) per session; `telemetry` computes cost from the
effective price (D62). Realtime modules report no usage block (events are verbatim, D58).

**Why.** Realtime was priced in seconds with no usage channel, no attempt row, and its
failure paths around the 101 upgrade were undefined.

**Cost.** Realtime cost is duration-based plus whatever `response.done` reports; a provider
that omits usage is charged for seconds only.

---

### D88. Transparency qualified; `extensions` everywhere; catalog tools offered to chat models

*2026-12-23*

**Decision.** The transparency promise (D16, D60) is qualified: **top-level** unknown client
fields are preserved in the normalized request's `extensions` object and re-emitted
verbatim only on a **same wire format** round trip; nested unknown fields (e.g. Anthropic
`cache_control`) are dropped; crossing formats emits normalized fields only. Every
normalized request envelope (chat, decision, embedding, audio_tts, audio_stt) carries an
optional `extensions` object (omitted when empty); realtime passes the session object and
events verbatim. To make tool resolution reachable, after decoding a chat request
`ingress` merges catalog entries into the normalized `tools` array: every catalog entry
(kind `tool` or `media`) whose registered `mcp_name` is not already present among the
client's declared tools becomes `{name: mcp_name, description, parameters: <parsed
input_schema>}`, in `mcp_name` ascending order, no cap in v1; client-declared tools are
never altered and a same-name client tool shadows the catalog entry (D35). This merge is
the one addition the router makes to a request body; nothing else is rewritten.

**Why.** "Unknown fields survive" promised nested fields it never kept and only chat had
the object; tool resolution presupposed the model could name catalog tools, which nothing
told it.

**Cost.** Extra tool definitions ride every chat request; clients that declare their own
same-name tool keep control.

---

### D92. `/v1/decisions` wire request and response carry `model`

*2026-12-23*

**Decision.** The Decisions API (router-defined, D11/D17) is the normalized envelope modulo
`schema` and the request's `model`:

- Request `POST /v1/decisions`: `{"model":"<canonical name>","state":<any JSON>,"questions":[{"id":"...","prompt":"...","options":[{"value":"...","description"?:"..."}]}]}`; missing/empty `model` → 400 `invalid_request`; unknown model for surface `decision` → 404 `unknown_model`. `model` is routing, not payload.
- Module payload: `atomic-router.decision.request/v1` = `{schema, state, questions, extensions?}` (no `model`).
- Response wire: `{"answers":[{"question_id","type":"choice","choice","confidence","probabilities"}],"usage":{"input_tokens","output_tokens","cached_input_tokens"}}` — the normalized `atomic-router.decision.response/v1` with `schema` stripped.
- Errors: Decisions envelope (D67).

**Why.** `/v1/decisions` had no model selector, so it could not be routed or validated.

**Cost.** The decisions wire is one field away from the module payload; `translation`
strips/adds it.

---

### D95. Surface spelling and JSON naming convention

*2026-12-23*

**Decision.** The canonical surface tokens are `chat`, `realtime`, `decision`,
`audio_tts`, `audio_stt`, `embedding`, `tool`, `media` — in the database, JSON, schema
strings (`atomic-router.audio_tts.request/v1`, `atomic-router.audio_stt.request/v1`),
docs and glossary. In WIT source the enum variants are kebab-case (`audio-tts`,
`audio-stt`) because WIT identifiers are kebab-case; the standard WIT→JSON mapping is
kebab→snake, and **every JSON surface is snake_case** (`declared-name` → `declared_name`,
`input-schema` → `input_schema`). No other spelling is used in prose or code.

**Why.** `audio-tts` (WIT, glossary) and `audio_tts` (DDL, pricing) named the same surface
two ways, and the JSON naming convention was never stated.

**Cost.** WIT syntax stays kebab; one mechanical mapping documented once.

---

### D100. Realtime amendments: attempt rows per target, open deadline, token convention, session payload

*2026-12-23*

**Decision.** Amends D83/D82/D58:

- **One `request_attempts` row per attempted target** during the realtime open, in
  occurrence order (`attempt_index` 0-based); the winning attempt carries committed
  duration, `usage {"measures":{"seconds":N}}`, tokens and cost; failed open attempts
  carry their status, latency and error. One `requests` row per session (kind `realtime`,
  latency = session duration).
- **`first_event_ms` for a realtime open starts at the `invoke` call and includes
  pool-queue wait** (the open can wait behind a full instance pool). `total_ms`/`idle_ms`
  still do not apply to realtime; after open the session is bounded by
  `realtime_idle_s`/`realtime_max_s`. Boot config requires
  `max_realtime_sessions <= max_instances` (D101).
- **`response.done` usage obeys the D85 convention**: OpenAI Realtime `input_tokens` is
  the total prompt incl. cached, so the handler records
  `tokens_in = input_tokens − input_token_details.cached_tokens` (clamp 0),
  `cached_tokens_in = input_token_details.cached_tokens`, `tokens_out = output_tokens`
  (summed over `response.done` events).
- **The realtime request payload has no `session` object in v1**:
  `{"schema":"atomic-router.realtime.session/v1","model":"<declared>"}`; the client
  configures the session with a `session.update` client event after open.
- `docs/architecture.md` §7 states the realtime usage/cost channel (the D83 rule and this
  ADR's fix).

**Why.** Review #3 M-2, M-3, M-4, M-5, M-22: a failover before the first server event
produced two invocations under one attempt row; a queued open had no deadline; cached
input was double-counted; the `session` object had no producer; and §7 never carried D83.

**Cost.** A failed open target leaves an attempt row; realtime `tokens_in` differs from
the raw OpenAI field by the cached amount.

---

### D103. `extensions` are re-emitted on the response of the route that carried them

*2026-12-23*

**Decision.** Amends D60/D88: the router always encodes the response back into the
client's own wire format, so there is no cross-format response path. Unknown **top-level**
client fields are captured in the normalized request's `extensions` object and re-emitted
on the response to that request (same-format round trip is the only case); nested unknowns
are dropped. Realtime passes session JSON verbatim and the opaque envelope carries only
`arguments` — neither carries `extensions`; the five translated surfaces (chat, decision,
embedding, audio_tts, audio_stt) do. The `p3_extensions` test asserts the top-level field
is kept and nested unknowns are dropped (the cross-format branch is removed).

**Why.** Review #3 M-15: the normalized boundary has no module-side wire format, so a
"cross-format round trip" could never be arranged or observed.

**Cost.** One branch removed; the promise is simpler and testable.

---

### D118. Model reasoning controls travel in `extensions` (`reasoning_effort` passthrough)

*2026-12-23*

**Decision.** The normalized chat payload (`atomic-router.chat.request/v1`) covers
cross-format fields only; model-specific reasoning controls are pass-through `extensions`
(D60, D88, D103). `translation` no longer lists `reasoning_effort` (OpenAI Chat),
`reasoning` (OpenAI Responses) or `thinking` (Anthropic Messages) in its known-top-level
tables (`crates/translation/src/extensions.rs`): each is captured verbatim in the
normalized request's `extensions` object, re-emitted on the response of the same route
(D103), and a provider module that understands it forwards the key top-level to its
upstream unchanged — `provider-aimlapi` forwards every extension key top-level, mapped
fields win on collision. No normalized reasoning field is added. Tests:
`translation::chat::tests::model_reasoning_controls_land_in_extensions` (all three
formats), `provider-aimlapi` `tests::forwards_reasoning_effort_extension_top_level`;
`spec/provider-contract.md` states the rule.

**Why.** Phase C2 F1: `reasoning_effort` was listed as a known OpenAI Chat top-level field,
so translation dropped it while no normalized field carried it and provider-aimlapi never
forwarded it (direct upstream `reasoning_effort:"none"` stopped reasoning; through the
router it did not). The same silent drop applied to Responses `reasoning` and Anthropic
`thinking` — also known top-level, also not in the normalized schema.

**Alternatives.** Add a normalized `reasoning_effort` field to `chat.request/v1` and map it
per wire format/provider — rejected: the three formats' reasoning controls have different
shapes (a string enum vs `{effort}` vs `{type, budget_tokens}`), so one normalized field
would be Chat-shaped and every module would have to translate it; the contract calls the
normalized schema cross-format. Special-case only `reasoning_effort` in provider-aimlapi —
rejected: `translation` already drops it before the module, and every module would repeat
the special case.

**Cost.** A client's reasoning knob is forwarded verbatim in its own wire-format shape (a
module whose upstream has no equivalent ignores it), and is re-emitted on the response
top-level like any extension.

---

### D120. Spec clarifications: MCP 2026-07-28 headers/`_meta`; `/v1/models` shape trigger

*2026-12-23*

**Decision.** Docs only; code already did this and the spec now says it exactly:

- `spec/data-shapes.md` §7 records the 2026-07-28 Streamable-HTTP request signals that
  `rmcp` 3.17 enforces: `MCP-Protocol-Version: 2026-07-28` requests carry `Mcp-Method`
  (= the JSON-RPC `method`; `initialize` may omit it but a supplied one must match),
  `Mcp-Name` (= `params.name` for `tools/call`, `params.uri` for `resources/read`; rmcp
  also for `prompts/get`, `resources/subscribe`/`unsubscribe`), `Mcp-Param-*` only for
  `x-mcp-header`-annotated tool arguments (none of ours), and `params._meta` with
  `io.modelcontextprotocol/protocolVersion` (equal to the header) and
  `io.modelcontextprotocol/clientCapabilities`; missing/mismatched headers → HTTP 400
  JSON-RPC `-32020`, missing/malformed `_meta` → HTTP 400 `-32602`; `initialize` is the
  legacy handshake and needs neither; `stateless_protocol_metadata_required` stays false
  and the router adds no validation of its own.
- The `/v1/models` Anthropic-shape trigger is stated exactly as
  `crates/ingress/src/models.rs` implements it, everywhere it is described (data-shapes
  §5, L0, L3 catalog-discovery, L4, `docs/architecture.md`): Anthropic shape iff the
  request carries the `anthropic-version` or `x-api-key` header — presence only, any value
  (empty included), header names case-insensitive; otherwise OpenAI shape.
- C2's other ambiguity notes were already true and are unchanged: a secret setting's
  `Setting.value` is `"••••"` when set; `search_tool` is empty with a descriptor that
  declares no entries; Claude Code's empty `result` field is a client quirk.

**Why.** Phase C2 ambiguities; docs must match code (AGENTS.md rule 3).

**Cost.** Documentation only.

---

### D123. WS upgrade refusals surface the upstream status text and bounded body

*2026-12-23*

**Decision.** Phase D3 finding F2 fixed across host, module and spec:

- **Host `ws-connect` error string** (`crates/provider-host/src/host_api.rs`): on an HTTP
  upgrade refusal the error is `HTTP error: <status> <reason>: <body>` — the status line
  text (e.g. `403 Forbidden`) plus the response body, UTF-8-lossy, control characters
  replaced by spaces, trimmed, capped at **2048 bytes** (a trailing `…` marks truncation);
  an empty body omits `: <body>`. Non-HTTP connect failures keep the transport error's
  display text. This is the `ws-connect: result<_, string>` channel; `http-fetch` already
  returns status, headers and body separately.
- **provider-aimlapi realtime mapping** (`crates/provider-aimlapi/src/realtime.rs`): parse
  the refusal; when the body is a JSON object with a non-null `error`, the `provider-error`
  keeps the **upstream status, code and message** (same mapping as a non-2xx HTTP response
  — e.g. 403 `realtime_not_eligible` + its text); otherwise status is the upstream status,
  code `upstream_error`, message is the full host string (status text + bounded body);
  non-HTTP connect failures stay 502 `upstream_error` with the host string. The ingress
  OpenAI Realtime `error` event carries that code/message and the attempt row records the
  same `http_status` / `error_code` / `error_message` (the session's request row stays
  http 101).
- **Spec stated**: `spec/provider-contract.md` (host-calls bullet: `ws-connect` refusal
  string format/bounds), `spec/data-shapes.md` §4 (realtime pre-commit WS refusal mapping),
  `spec/L3-flows/realtime-session.md` (note).

**Why.** Phase D3 F1/F2: the upstream 403 refusal body
`{"error":{"code":"realtime_not_eligible","message":"Realtime sessions are available to
accounts with at least $10 of completed payments…"}}` was dropped; the event and record
said only `HTTP error: 403 Forbidden`. The rule was unstated in the spec.

**Cost.** An upgrade refusal body up to 2 KB rides the error string; wrapped in an
unparseable refusal the message carries that string verbatim.

---

### D124. Realtime relay: one long-lived session event loop; `ws-handle.recv` is `async func`

*2026-12-23*

**Decision.** Two realtime relay defects found by the Phase D7 through-router pass are fixed:

- **Provider host (`crates/provider-host/src/realtime.rs`).** A realtime session's wasm store
  is driven by one dedicated tokio task running a single `Store::run_concurrent` for the whole
  session: its closure future waits on a shutdown oneshot, poked by `send_event` through a
  channel. The ingress handler talks to the session through unbounded channels (`send_event`;
  `next_event` is a `tokio::time::timeout` on the outbound channel, returning `Pending` on the
  poll window); a driver `run_concurrent` error is kept and returned as `HostError::Trap` when
  the outbound stream closes. The per-dispatch CPU budget is armed once with a shared epoch
  counter, replenished on each emitted event and on each `send_event`. The session no longer
  calls/re-enters `run_concurrent` per `next_event` poll or drops that future on the poll
  window — wasmtime 52 traps (`wasm trap: cannot enter component instance`) when a
  `run_concurrent` future is dropped/re-entered mid-session.
- **Contract and host API (`wit/provider.wit`, `crates/provider-host/src/host_api.rs`).**
  `ws-handle.recv` becomes `async func()`; the host implements the generated
  `HostWsHandleWithStore` trait and polls the stream inside `Accessor::with` per poll. With
  `imports: { default: async }`, a sync WIT `recv` whose host implementation returns a Future
  is awaited synchronously inside the guest fiber (wasmtime `block_on`), blocking the whole
  store event loop until the socket yields, so the guest's inbound task and the inbound stream
  producer never ran. `send` and `close` stay sync. The contract string stays
  `atomic-router:provider@0.1.0` (pre-release WIT amendment, as D111/D123);
  `provider-aimlapi` and `test-plugin` await `handle.recv()` and their wasm is rebuilt.

**Why.** Phase D7 (the upstream realtime gate opened): the first through-router turn trapped
the store on the second server event (`cannot enter component instance`, record
`01a2a464-4449-77bd-8fd0-ea3271c0a757`) and, once driven without the trap, the client→server
relay delivered no event at all (`p5_realtime_client_event_relay` timed out on HEAD too; the
P5 report already noted the inbound path was integration-untested).

**Spec stated.** `spec/provider-contract.md` (WIT block + host-calls bullet),
`spec/L3-flows/realtime-session.md` (notes), `spec/implementation-plan.md` (P5 test list adds
`p5_realtime_client_event_relay`), header decision ranges in architecture/vision/data-shapes/
implementation-plan to D124.

**Cost.** One wasm store + driver task per session (unchanged), one extra `poke` channel and
one `shutdown` oneshot; WIT ABI change for `ws-handle.recv` (all in-repo plugins rebuilt).

---

### D143. Wire-format validation, media search prices, `/v1/images/generations`, media output persistence (issues #18, #17)

*2026-12-24*

**Decision.**

- **Local required-field validation (issue #18).** `translation::decode_chat_request`
  checks each chat wire format's obvious required fields before Switchyard decoding,
  conservatively (presence/type only): `/v1/chat/completions` requires a non-empty
  `messages` array; `/v1/responses` requires `input` as a non-empty string or non-empty
  array — when `input` is missing and `messages` is present → 400 `invalid_request`
  `` `input` is required for /v1/responses (did you mean /v1/chat/completions?) ``
  (`details.field = "input"`); `/v1/messages` requires a non-empty `messages` array and
  `max_tokens`. Unknown top-level fields still survive in `extensions` (D88, D103); valid
  bodies decode unchanged. Translation tests cover `/v1/responses` with `input` as a string
  and as an array.
- **Prices in catalog search (issue #17).** `SearchItem`/`SearchRow` gain `price` (the
  effective `Price`) and `sort_price`; the FTS query selects `entries.price` and
  `entries.sort_price`; MCP `search_tool` results and admin `admin_tools_search` both
  return `{name, description, plugin_id, score, price, sort_price}`; the admin UI search
  result shows the sort price.
- **`POST /v1/images/generations` (issue #17).** OpenAI Images request
  `{"model","prompt","n"?,"size"?,"response_format"?}` mapped onto a catalog `media` entry
  (`image_generate` on fal/aimlapi). `model` resolves like `tools/call` (D137: registered
  `mcp_name`, else a unique declared entry name; one lazy refresh on a miss) and must be a
  `media` entry; unknown → 404 `unknown_model`, a tool entry / ambiguity / bad field → 400
  `invalid_request`. The entry's `input_schema` decides the mapping names: `prompt` →
  `prompt`; `n` → `n` when the schema declares `n`, else `num_images` when it declares
  `num_images`, else `n` (bounded by the property's schema `maximum` when present, else
  10 for `n` / 4 for `num_images`); `size` (`<width>x<height>`, each 1..14142) →
  `image_size: {width, height}`;
  `response_format` only `"url"`. The entry runs on the media invoke path (`surface =
  media`, `entry = manifest.name`, `media_ms`, opaque request/response envelopes, one
  attempt row kind `media`, cost from the entry's effective price) and returns
  `{"created": <unix seconds>, "data": [{"url": ...}]}`. Opaque `is_error` → 502
  `provider_error` with the entry's code/message; no image URL → 502 `chain_exhausted`.
  New `RequestKind::Image` (`"image"`) and `WireFormat::OpenaiImages` (`"openai_images"`);
  the route is billable for the spend budget (D141).
- **Media output on records (issue #17).** Migration `0003_media_output.sql` adds
  `requests.media_output TEXT`: a JSON array of `{url, kind, content_type?, width?,
  height?}` extracted by `shared::media` from opaque content blocks (JSON text
  `images[].url`, `image`/`video`/`audio`.url, `data[].url`, `files[].url`; image blocks as
  `data:` URIs), deduplicated, at most 8 items, URLs ≤ 2,048 chars for persistence. It is
  written only when the invoked catalog entry is kind `media` (MCP `tools/call` on a media
  entry, `/v1/images/generations`, media entries invoked by the chat tool loop; non-media
  tool records stay `null`); `record_json` (`admin_records_get`/`admin_records_list`)
  returns `media_output`, and the admin UI record detail previews images/video/audio and
  links the URL. Prompts and other response content are still not stored; CSV columns are
  unchanged (no `media_output`).
- **Docs.** README: "Media and creative" (8 fal entries + prices, the images endpoint,
  `media_output`), MCP `Accept: application/json, text/event-stream` requirement (missing →
  HTTP 406 `Not Acceptable: Client must accept both application/json and text/event-stream`),
  and one curl example per chat wire format; `skills/atomic-router/SKILL.md` the same;
  `docs/keys-needed.md` fal row (`FAL_KEY`/`api_key`, header `Authorization: Key <key>`);
  `spec/data-shapes.md` §1/§5/§6/§7/§8; `spec/L3-flows/llm-chat-request.md`,
  `standardized-surfaces.md` and the new `media-images.md`; glossary; architecture.

**Why.** A chat-shaped body sent to `/v1/responses` failed upstream with an opaque 400
(`Input must have at least 1 token.`) and the endpoint had no request example (issue #18).
Agents could not compare media prices over MCP, had no OpenAI-style images path, and the
returned media URL was lost after the call (issue #17).

**Cost.** A body missing a wire format's required field now gets a local 400 instead of
the provider's error; `/v1/images/generations` supports only media entries and
`response_format=url` (no `b64_json`, no fallback chain across entries); `media_output`
keeps URLs/metadata, not bytes, and drops data URIs longer than 2,048 chars from records;
records now store media URL metadata (privacy wording updated); the images route is a
single-entry invoke, not a routing plan.

**Refs.** `crates/translation/src/chat.rs`; `crates/store/src/{rows,catalog,records,db}.rs`;
`crates/store/migrations/0003_media_output.sql`; `crates/catalog/src/{lib,search}.rs`;
`crates/shared/src/{media,surface}.rs`; `crates/ingress/src/{images,routes,tool_loop,lib}.rs`;
`crates/mcp/src/{server,tools}.rs`; `crates/control/src/{records,tools}.rs`;
`crates/telemetry/src/writer.rs`; `ui/src/{lib/types.ts,pages/RecordDetail.tsx,pages/Tools.tsx}`;
`README.md`; `skills/atomic-router/SKILL.md`; `docs/keys-needed.md`; `spec/data-shapes.md`;
`spec/L3-flows/{llm-chat-request,standardized-surfaces,media-images}.md`;
`spec/glossary.md`; `docs/architecture.md`.

**Tests.** Translation unit tests `responses_input_accepts_string_and_array`,
`chat_shaped_body_to_responses_is_local_invalid_request`,
`required_fields_are_validated_for_chat_and_anthropic`; shared media extraction tests;
ingress images unit tests; integration `p10_wire_media` (chat-shaped `/v1/responses`,
`/v1/messages` `max_tokens`, images happy path, mapping payload, record `media_output`,
admin record detail, validation/failure paths, chat tool-loop media entry records
`media_output`); `p4_mcp_admin` (search prices, media record `media_output`, non-media tool
stays `null`); `p0_boot` (v2 → v3 migration keeps rows and adds `media_output`).

---

### D168. Decision envelope `assets` in `translation::decisions` (Stream 5, D150)

*2026-12-24*

**Decision.** `translation::decisions::DECISION_TOP_LEVEL` includes `assets` alongside
`model`, `state` and `questions`, so `assets` is no longer treated as an unknown client
extension. `decode_decision_request` copies a non-null, non-empty `assets` object into
the normalized `atomic-router.decision.request/v1` envelope verbatim (omitted when absent,
null or `{}`), matching the "optional and omitted when empty" rule of
`spec/provider-contract.md`; typed questions (`noul`/`score`/`box` and their `criteria`)
already pass through `questions` verbatim. Responses stay pass-through (encoded with
`schema` stripped and the request's top-level extensions re-emitted). aimlapi's decision
module keeps accepting default choice questions and rejects new types with 400
`invalid_request` unchanged (it is not edited by this stream).

**Refs.** D88, D92, D103, D150; `crates/translation/src/decisions.rs`;
`spec/provider-contract.md`; `spec/data-shapes.md` §5;
`spec/L3-flows/standardized-surfaces.md`.

**Tests.** `cargo test -p atomic-router-translation --lib` (assets normalized and not an
extension; empty/absent assets omitted; typed questions preserved verbatim).

---

### D202. `/v1/models?surface=` filter

*2026-12-25*

**Context.** `/v1/models` listed all 459 standardized-surface models with no surface
filter; Freehand's model picker showed `audio_stt` models first, which 404 on chat.
`?surface=chat` was ignored.

**Decision.** `GET /v1/models` accepts `?surface=chat|realtime|decision|audio_tts|audio_stt|embedding`,
repeatable and comma-separated (`?surface=chat,embedding`, `?surface=chat&surface=embedding`).
A canonical name is kept when at least one of its model rows is on a requested surface
(deduplicated, `id` ascending); `?include=pricing,aliases` combine unchanged, and the
Anthropic shape honors the filter. An unknown surface value → 400 `invalid_request`
(message names the six valid values; data-plane envelopes carry no `details`); an empty
value is ignored.

**Why.** OpenAI-compatible clients need a usable chat-model list without inspecting
`pricing.surface`.

**Refs.** D141, D142; `crates/ingress/src/models.rs`.

**Tests.** `p18_models_surface_filter`, unit `models::tests::surface_filter_parsing`.

---

### D295. Per-model media entry invocation: pinned target, sync vs submit+poll, poll budget from `timeout_ms`

*2026-12-27*

**Decision.** A per-model media entry is an ordinary `Entry` (`kind: media`,
`manifest.input_schema` = the model's compacted request schema, D293) invoked through the
existing opaque `atomic-router.opaque.request/v1` envelope / MCP `tools/call` / media route.
The pinned target is never an argument: the plugin adds `model`/`endpoint_id`/`provider` +
`endpoint` from its snapshot. Per provider:

- **aimlapi media** (all bodies `application/json` except image-editing):
  - `image_generate`: sync `POST /v1/images/generations` (model + args); response
    `data[].url|b64_json` and `meta.usage.usd_spent`; the 3 3D ids use the existing
    `mesh_outcome` GLB extraction (`timeout_ms` 600,000; tag `3d`).
  - `image_edit`: sync `POST /v1/images/edits`; the entry schema accepts a URL or data-URI
    `string` (or array) for `image`/`mask`/`markup`; the plugin decodes data URIs to
    multipart file parts, and sends http(s) URLs as JSON fields (gateway passthrough). A
    live sandbox probe confirms one editing model end to end before release; if the JSON URL
    path fails for a model, the plugin returns `invalid_request` pointing at generic
    `image_edit`.
  - `video_generate`: async submit `POST /v2/video/generations` → poll
    `GET /v2/video/generations?id=<id>` until `completed`/`error`; return `video.url` and the
    final `meta.usage.usd_spent`; `timeout_ms` 1,800,000.
  - `audio_generate`: async submit `POST /v2/generate/audio` → poll
    `GET /v2/generate/audio?id=<id>` (`audio_file.url`, final `meta.usage.usd_spent`);
    `timeout_ms` 900,000.
  - `audio_preprocess`: sync `POST /v2/generate/audio/preprocess`
    (`cover_feature_id`/`upload_id`; no `meta.usage`); `timeout_ms` 300,000.
  - `ocr`: sync `POST /v1/ocr` (`pages[]`, `meta.usage.usd_spent`); `timeout_ms` 300,000.
  - `video_mask`: sync `POST /v2/video/masks`; no `meta.usage`; `timeout_ms` 300,000.
- **fal**: all entries use the existing queue flow `POST https://queue.fal.run/{endpoint_id}`
  → poll `status_url` → `GET response_url`; no submit-only mode. `timeout_ms` by kind: tool
  60,000 (default), image/edit/audio/TTS/STT 120,000–180,000 (image/edit 180,000, TTS/STT
  120,000, audio gen 180,000), 3D/audio-video/lip-sync 300,000, video 900,000, training
  900,000, no-POST realtime 120,000. On timeout, the 504 message names `request_id`,
  `status_url`, `response_url`; `fal_request_get` resumes. `fal` per-model `measures` =
  `calls: 1` + unit measures when known (`images`, `megapixels`, `seconds`, `characters`,
  `tokens`, `compute_seconds`) + `usd` (`output.usage.cost` or listed estimate).
- **openrouter**: image `POST /api/v1/images` (`images` from output count, `usd =
  usage.cost`), `timeout_ms` 300,000 (600,000 when the model has a 4k variant);
  video `POST /videos` → poll `GET /videos/{id}` → `GET /videos/{id}/content`, `timeout_ms`
  1,800,000; 3D `POST /api/alpha/3d` → poll → GLB URL, `timeout_ms` 1,800,000. On timeout the
  504 names the job id; `or_video_get` reads status/content.
- **monid**: pinned `provider`/`endpoint` entries run the existing `POST /v1/run` flow; a
  pending 202 is polled up to `wait_ms` (default 290,000 for media entries, 55,000 for tool
  entries, max 290,000); media `timeout_ms` 300,000, tools default (60,000). Media responses
  normalise Monid `download_link` artifacts to `{url, content_type}` so host
  `media_output` extraction works; the full run JSON stays in text content. Terminal
  `measures.usd` comes from `run.cost`/`billing.reportedCost` on whichever call first sees
  it (D306).

**Common rules.** Poll backoff 2 s → 10 s (×1.5, capped 10 s). Poll budget is derived from
the entry's effective deadline (`timeout_ms`, or the surface default when absent) minus a
15 s (aimlapi) / 30 s (fal) safety margin, never the fixed 240 s constant; a timeout returns
`upstream_timeout` (504) carrying the job/request id and the generic resume path. `calls: 1`
is always reported; `usd` only when upstream reports it (D294). Generic entries stay the
ad-hoc / no-snapshot fallback and the resume path (`video_get`, `fal_request_get`,
`or_video_get`, `monid_run_get`). Entry `timeout_ms` overrides the surface deadline through
the existing D248 host path (`ingress/src/surfaces.rs`, `tool_loop.rs`,
`provider-host/src/lib.rs`), no WIT change.

**Why.** Media generation is one tool call per artifact (submit + poll inside `invoke`);
video jobs can outlive the 300 s media default so per-entry `timeout_ms` and a resume helper
are required; the poll budget must follow the entry deadline or long entries still time out
at 240 s.

**Cost.** Long video entries can hold an invocation for 15–30 min; failed/timeout calls
return a resumable id.

**Refs.** D66, D121, D122, D143, D248, D278; `spec/data-shapes.md` §2, §6;
`crates/provider-{aimlapi,fal,openrouter,monid}/src/*`; `crates/shared/src/media.rs`.

**Tests.** Per provider offline tests: pinned target injected and `model`/`endpoint` absent
from schema; submit+poll sequence from a mock transport; poll budget derives from entry
`timeout_ms`; timeout error carries the id/URLs; measures (`calls`, `usd`, unit measures);
media output extraction for aimlapi URLs, fal `response_url` output, openrouter image URL,
monid normalized `url`. Live: one cheap probe per modality (D303–D306 verification plans),
total per stream ≤ the D309 budget.

---

### D296. Per-tool entry invocation: flattened tool schema + runtime controls, collisions, actual `usd`

*2026-12-27*

**Decision.** A per-tool entry exposes the tool's own `input_schema` properties directly
(D293) plus fixed runtime controls; the plugin splits them before calling upstream:

- **aimlapi Agent Tools** (`aimlapi_tools_*`, kind `tool`): arguments are the tool's own
  properties at the top level + `max_cost_usd` (199 tools require it; schema description
  adds a default `0.25`), `idempotency_key`, `wait_ms`, `store_output`, `prefer` (if the
  tool declares it). The plugin sends `POST https://tools.aimlapi.com/v1/tools/run`
  `{tool: <id>, input: <own fields>, max_cost_usd?…}` and polls `GET /v1/tools/runs/{id}` on
  202 within the tool deadline (`tools_run` behaviour, 55 s poll window; slow tools return
  the run id in the timeout error and resume via `tools_run`). `max_cost_usd` is omitted for
  tools that do not require it unless supplied. The 5 tools whose own property collides with
  a runtime name (`input` ×4: `apify/axesso-data-amazon-reviews-scraper`,
  `apify/axesso-data-amazon-search-scraper`, `context-dev/web-naics`, `context-dev/web-sic`;
  `prefer` ×1: `serpapi/google-maps-directions`) keep the nested envelope schema
  `{input: {<tool schema>}, max_cost_usd?, idempotency_key?, wait_ms?, store_output?,
  prefer?}`. Measures: `calls: 1`, `usd = cost.actual_usd` (0 on failed runs); price
  `[calls listed, usd 1/1]` (D294). `tools_search` (discovery, summaries only) and
  `tools_run` (generic fallback) stay.
- **monid pinned endpoints** (`monid_<provider>_<slug>`): arguments = flattened inspect
  schema (or composite `{body, queryParams, pathParams}` when >1 location) + optional
  `max_cost_usd`, `tag`, `wait_ms`; plugin builds `{provider, endpoint, input, maxCost,
  tag}` for `POST /v1/run`; `maxCost` defaults to the plugin setting `max_cost_usd` 0.5.
  Measures `calls: 1` + `usd` from `run.cost`/`billing.reportedCost` (0 for free); pending
  returns `{runId,status}` and `monid_run_get` reports the terminal `usd` exactly once
  (D306). Non-2xx provider HTTP / `FAILED`/`TIMED_OUT`/`STOPPED` is an error result;
  `BLOCKED` → 402 `blocked`.
- **openrouter**: rerank entries `{query, documents[], top_n?, return_documents?}` → `POST
  /api/v1/rerank`, text JSON result, measures `calls: 1` + `usd = usage.cost`; server tool
  entries (`or_tool_<name>`) arguments = the tool's `input_schema` + optional `model`
  (default cheapest tool-capable model, e.g. `meta-llama/llama-3.1-8b-instruct`) →
  `POST /api/v1/responses` with `tools: [{type: "openrouter:<name>", parameters: args}]`,
  text answer, measures `calls: 1`, `web_search` count when applicable, `usd = usage.cost`
  (the tool's engine pricing is listed in `price` for sorting).
- **fal text models** (the 62 `tool` entries): model input schema, queue POST + poll as in
  D295, measures `calls: 1` + `tokens`/`usd` when present, timeout 60,000.

**Common.** Per-tool entry name is unique (`aimlapi_tools_accuweather_list_cities`,
`monid_…`, `or_tool_web_search`), so records/analytics aggregate per tool; no entry carries
an `endpoint`/`provider`/`tool` id argument. Aimlapi/OpenRouter/monid tool entries keep
`calls` + `usd` price rules and bill actual USD.

**Why.** Agents and chat tool-merge must see the tool's real parameters (the "flow") instead
of one composite `{input:{body,queryParams,pathParams}}`; runtime controls must not collide
with tool fields; actual USD is the only honest cost for per-result/unit/matrix/passthrough
tools.

**Cost.** Five aimlapi tools use the nested envelope; `max_cost_usd` default 0.25 is an
explicit opt-out cost cap (a 400 MAX_COST_EXCEEDED is free).

**Refs.** D30, D66, D90, D121, D122, D148, D159; `crates/provider-aimlapi/src/{catalog,opaque}.rs`,
`crates/provider-monid/src/{catalog,opaque}.rs`, `crates/provider-openrouter/src/lib.rs`,
`crates/provider-fal/src/lib.rs`; `crates/ingress/src/tool_loop.rs`.

**Tests.** Offline: flattened schema + controls, runtime-name collision tools use nested
schema, `max_cost_usd` omitted when not required, plugin request body split, measures
`calls=1` + `usd` actual (0 on failure), pending -> `run_get` usd exactly once; openrouter
rerank/server tool request shapes; fal tool timeout 60 s. Live: one free/near-free tool call
per provider (D303–D306) asserting distinct per-entry analytics row and `cost == usd`.

### D338. Timeout error code is `upstream_timeout`; the host also classifies legacy `timeout`

*2026-12-27*

**Decision.** D295's canonical timeout code `upstream_timeout` (504) is emitted by
`provider-aimlapi` for job polls, tool runs and audio timeouts (was `timeout`).
`provider_error_status` in `provider-host` accepts both `upstream_timeout` and the legacy
`timeout` on a 504 as `AttemptStatus::Timeout` (no `http_status`), so existing
plugins-repo builds keep classifying correctly until they emit the canonical code.
Fal/openrouter/monid follow-up lives in the plugins repo (fal still sends `timeout`;
openrouter/monid already send `upstream_timeout`).

**Why.** The adversarial review found the host only treated `504 + "timeout"` as a timeout
while D295 and half the plugins used `upstream_timeout`; a timed-out openrouter/monid
dependency call was recorded as `AttemptStatus::Error` (`http_status 504`) instead of
`Timeout`.

**Refs.** D295; `crates/provider-host/src/invoke.rs`,
`crates/provider-aimlapi/src/{opaque,audio}.rs`; `spec/data-shapes.md`.

**Tests.** `provider-host::invoke::tests::timeout_errors_are_classified_for_both_canonical_and_legacy_codes`;
`provider-aimlapi` `poll_budget_derives_from_entry_timeout_and_timeout_error_carries_the_job_id`.
