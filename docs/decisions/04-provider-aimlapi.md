# Provider: AI/ML API

> Scope: the AI/ML API provider plugin — models, descriptors, pricing, and its behaviour.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D117. AI/ML API provider module (`crates/provider-aimlapi`, Phase C1)

*2026-12-23*

**Decision.** Add a real guest wasm provider module, package
`atomic-router-provider-aimlapi` (workspace member 17, `cdylib`, `wasm32-wasip2`, plain
cargo like D112; built wasm `target/wasm32-wasip2/release/atomic_router_provider_aimlapi.wasm`).
It targets AI/ML API's OpenAI-compatible API at `https://api.aimlapi.com/v1`:

- **Settings**: `api_key` (secret, required, no default); `base_url` (url, default
  `https://api.aimlapi.com/v1`). **Hosts**: `["api.aimlapi.com"]`. Descriptor models:
  chat `deepseek/deepseek-v4.1-flash` (`streaming`, `tools`, `reasoning`),
  `deepseek/deepseek-chat` (`streaming`, `tools`),
  `aimlapi/deepseek-v4.1-flash-1214-uncensored` (`streaming`, `tools`, `reasoning`),
  `openai/gpt-4o-mini` (`streaming`, `tools`, `vision`), and embedding
  `openai/text-embedding-3-small`. Prices are plugin-owned lean defaults per 1M tokens
  (`input`/`cached`/`output`: 0.15/0.015/0.60 for flash, 0.27/0.07/1.10 for
  `deepseek-chat`, 0.15/0.075/0.60 for `gpt-4o-mini`, 0.02 input for the embedding);
  they are plausible list-price placeholders, not verified against aimlapi billing — the
  operator overrides them with `admin_models_set_price`. The WIT `model` record has no
  context-window/max-output fields, so those are not declared (1M ctx for the flash
  variants, 128k/8k for `deepseek-chat`, 128k/16k for `gpt-4o-mini` as operational
  knowledge).
- **`describe()`** needs no settings/network and returns the descriptor (no `/v1/models`
  call). **`install()`** validates present settings only: absent `api_key` is tolerated
  (D87 — logs a warning and succeeds), a present empty/whitespace `api_key` or a
  non-http(s) `base_url` is `provider_error{400, invalid_setting}`.
- **`invoke()`** on `chat`: requires `api_key` (else `provider_error{400, missing_setting,
  "api_key"}`), maps `chat.request/v1` to `POST {base_url}/chat/completions`
  (`Authorization: Bearer`, normalized messages → OpenAI messages incl. tool_calls /
  tool results / image data-URI parts, `tools` → function tools, named `tool_choice` →
  `{type:function, function:{name}}`, sampling fields verbatim, `stream_options.
  include_usage` when streaming; `extensions` keys are forwarded top-level and omitted on
  collision). Streaming parses upstream SSE (and a plain JSON body fallback) into
  `chat.event/v1`: `text_delta`, `reasoning_delta` (from `reasoning_content`/`reasoning`),
  assembled `tool_call_start`/`tool_call_delta`, one `usage` event before `finish`
  (`input_tokens = prompt_tokens − cached`, `cached_input_tokens` from
  `prompt_tokens_details.cached_tokens` / `cached_tokens` / `prompt_cache_hit_tokens`),
  and a final `finish` with the mapped reason or `reason=error` + error object for
  in-stream errors. Non-streaming maps the OpenAI completion JSON to
  `chat.response/v1` (text/tool_call blocks, finish_reason, usage). Non-2xx upstreams map
  to `provider_error{status, code, message}` preserving the upstream error code/message
  where present. No retries; malformed bodies never panic.
- **`invoke()`** on `embedding`: maps `embedding.request/v1` to
  `POST {base_url}/embeddings` and returns `embedding.response/v1` with usage normalized
  (`input_tokens` = prompt tokens, `output_tokens` 0, `cached_input_tokens` 0); other
  surfaces return `provider_error{400, unsupported_surface}`.
- Workspace wiring: root `Cargo.toml` member; `workspace_deps` allowlist gains the crate
  (17 members); `AGENTS.md`, `README.md` and `spec/implementation-plan.md` verification
  commands/manifest list the new guest crate.

**Why.** Phase C1 needs a real provider module to exercise atomic-router end to end (chat
streaming, tool calls, settings, models) without a test double.

**Cost.** The descriptor carries no plugin-name field (`aimlapi` is the package/wasm
stem, not a descriptor value) and no context-window/max-output metadata; `hosts` is fixed
to `api.aimlapi.com`, so a `base_url` override on another host (e.g. a local stub) is
rejected by the host allowlist unless the descriptor is extended.

---

### D119. aimlapi descriptor: add `deepseek/deepseek-v4.1-flash-1214`; descriptor models are static

*2026-12-23*

**Decision.**

- `crates/provider-aimlapi` declares `deepseek/deepseek-v4.1-flash-1214` (surface chat,
  capabilities `streaming`, `tools`, `reasoning`; prices the same as the flash-1214 family:
  0.15 / 0.015 / 0.60 per 1M input / cached / output; 1 048 576-token context and 393 216
  max output as operational metadata — the WIT `model` record has no context fields). The
  descriptor now has 6 models (5 chat + 1 embedding); the embedding stays
  `openai/text-embedding-3-small` (aimlapi `/v1/models` type `openai/embeddings`, 8 000
  context).
- **Descriptor models are static** (recorded in `spec/provider-contract.md`): a module
  declares them in `describe()`; v1 never calls the provider's `/v1/models` and does not
  consult an account allowlist at ingestion. A key's allowlist may be narrower — a declared
  model the key cannot use stays listed in `/v1/models` and surfaces as the upstream error
  on the request and its record; operator aliases rename canonical names, never hide a
  declared model.

**Why.** Phase C2 F2/F3: the supplied key rejected `deepseek/deepseek-v4.1-flash` (403
`model_not_allowed`) but allows `deepseek/deepseek-v4.1-flash-1214` (direct 200), which the
descriptor omitted. The key's `GET /v1/key` `allowed_models` is exactly
`deepseek/deepseek-v4.1-flash-1214` and `aimlapi/deepseek-v4.1-flash-1214-uncensored`; it
has `model:embeddings` scope but **no embedding model is allowed** — every one of the 15
aimlapi `openai/embeddings` models returns 403 `model_not_allowed` (14 probed directly in
C3, `openai/text-embedding-3-small` already 403 in C2 and again through the router), so no
embedding model "the key allows" exists to declare. The other declared chat models
(`deepseek/deepseek-v4.1-flash`, `deepseek/deepseek-chat`, `openai/gpt-4o-mini`) are not
allowed by this key either; the module is key-agnostic and keeps them declared.

**Cost.** One more catalog row; with this key 2 of the 6 declared models are usable and a
successful (200) embedding through aimlapi stays unverifiable (route, error envelope and
record are verified; a 200 embedding through the router is covered with the test plugin).

---

### D121. aimlapi provider: every surface + eight opaque tool/media entries

*2026-12-23*

**Decision.** `crates/provider-aimlapi` grows from chat + embeddings to the full aimlapi
API surface (Phase D2), staying static and contract-exact. New files:
`src/decision.rs`, `src/audio.rs`, `src/realtime.rs`, `src/opaque.rs` (plus shared helpers
in `src/lib.rs`).

- **Models (12 declared; prices are aimlapi catalogue list prices from
  `/v1/models?include=pricing`, D119 static).** Chat 5 with corrected prices:
  `deepseek/deepseek-v4.1-flash` 0.0675 / 0.00135 / 0.27 per 1M input / cached / output;
  `deepseek/deepseek-chat` 0.15 / 0.003 / 0.6; `deepseek/deepseek-v4.1-flash-1214`
  0.0675 / 0.00135 / 0.27; `aimlapi/deepseek-v4.1-flash-1214-uncensored` 0.1 / 0.01 / 1.0;
  `openai/gpt-4o-mini` 0.15 / 0.075 / 0.6. Embedding unchanged
  (`openai/text-embedding-3-small`, 0.02 per 1M input tokens). Decision `liquid/d1.2`
  (`requests` 0.000001 per call — approximates $0.02/M input tokens at ~50 tokens per
  question; no token rule, so the required `measures.requests = 1` is single-counted)
  and free alt `scaledown/classify` (`requests` 0). Audio TTS `alibaba/qwen3-tts-flash`
  (`seconds` 0.00006 — ~6 text tokens/s at $0.01/1000) and `openai/tts-1` (`seconds`
  0.00009 — same conversion at $0.015/1000). Audio STT `deepgram/whisper-tiny`
  (`seconds` 0.000055). Realtime `openai/gpt-realtime-2.1-mini` (`seconds` 0.001 ≈
  $0.06/min, blended approximation of the text/audio token prices). TTS and realtime
  per-second prices are approximations of token-billed list prices; operator prices
  override them.
- **Settings / hosts.** Add optional `tools_base_url` (url, default
  `https://tools.aimlapi.com`; validated at install like `base_url`). Host allowlist is
  `api.aimlapi.com` + `tools.aimlapi.com` (WS uses the same allowlist); the realtime WS
  URL derives `wss://` from `base_url` + `/realtime?model=<percent-encoded id>`.
- **Decision** (`decision.rs`): normalized `decision.request/v1` `state` + `questions`
  array → `POST {base_url}/decisions` body `{model, state?, questions: {<id>: {type:
  "choice", instructions: prompt, criteria: {<option value>: <description ?? null>}}}}`;
  choice-only (a `type` other than `choice`, no options, no id/prompt → 400
  `invalid_request`). Response `answers` map → array `{question_id, type: "choice",
  choice, confidence, probabilities}`; usage is the normalized upstream tokens plus
  `measures.requests = 1`; non-choice answer → 502 `upstream_error`.
- **Audio TTS** (`audio.rs`): `POST {base_url}/audio/speech` OpenAI speech body
  `{model, input, voice, response_format: format, speed}` (defaults `alloy` / `mp3` /
  1.0) + forwarded extensions; raw bytes → `audio_tts.response/v1` `{audio_base64, mime,
  usage}`; `mime` from an `audio/*` Content-Type else from the requested format;
  `measures.seconds` derived by the duration rule below.
- **Audio STT** (`audio.rs`): `POST {base_url}/stt/create` JSON `{model, url:
  "data:<mime>;base64,…", language?, prompt?}` (+ extensions) → `generation_id` → poll
  `GET {base_url}/stt/{id}` (500 ms, ×1.5, 2 s cap, 240 s budget) until
  `completed`/`error`; transcript = `result.text` else Deepgram
  `results.channels[0].alternatives[0].transcript` else a string result; seconds =
  Deepgram `metadata.duration` (top-level or under `results`) if present, else derived
  from the input audio; async error → 502 `generation_error`, budget → 504 `timeout`.
- **Duration rule (`audio_seconds`).** WAV: RIFF `fmt ` byte rate + `data` chunk size →
  exact; else MPEG Layer III frame scan (ID3v2 skip, 1152/576 samples per frame,
  144/72·bitrate/sample-rate length) → exact; else nominal-bitrate estimate from byte
  length (mp3/aac 16 kB/s = 128 kbps, ogg/opus 6 kB/s, flac 125 kB/s, wav/pcm 48 kB/s,
  default 16 kB/s), rounded to 1 µs. STT prefers `metadata.duration`; TTS always
  derives from the returned audio (aimlapi returns credits/USD only).
- **Realtime** (`realtime.rs`): `invoke` with `surface = realtime` and payload
  `realtime.session/v1` opens a WS to the derived URL with `authorization: Bearer <key>`
  and relays OpenAI Realtime JSON events verbatim both ways (inbound → `ws.send`,
  `ws.recv` → outbound stream), same pattern as `test-plugin`; no usage block; connect
  failure → 502 `upstream_error`. OpenAI Realtime family only (one declared model).
- **Eight opaque entries** (`opaque.rs`; request `opaque.request/v1` `{arguments}`,
  response `opaque.response/v1` with JSON text content — the whole upstream response —
  plus `image` blocks for `b64_json` / OCR `image_base64`, `measures.calls = 1`,
  `measures.usd` from `meta.usage.usd_spent` or `cost.actual_usd`):
  - `media`: `image_generate` (POST `/v1/images/generations`, default model `flux/schnell`);
    `image_edit` (POST `/v1/images/edits`, default `x-ai/grok-imagine-image`, `image`
    string or non-empty array of URLs); `video_generate` (POST
    `/v2/video/generations`, default `minimax/h3-lite`, poll `GET ?id=`); `video_get`
    (GET `/v2/video/generations?id=`); `audio_generate` (POST `/v2/generate/audio`,
    default `stable-audio`, poll `GET ?id=`); `ocr` (POST `/v1/ocr`, default
    `mistral/mistral-ocr-2512`; a string `document` maps to `{type: "document_url",
    document_url}`).
  - `tool`: `tools_search` (query → POST `/v1/tools/search` `{query, limit?}`; no query →
    GET `/v1/tools[?provider=]`), `tools_run` (POST `/v1/tools/run`; 200 is terminal, 202
    polls `GET /v1/tools/runs/{id}` respecting `Retry-After` 1–5 s until
    completed/failed/stopped/timed_out).
  - `base_url` is the `/v1` base; `/v2/...` endpoints (video, audio generation) use the
    API root (`base_url` with a trailing `/v1` stripped).
  - Entry prices: `calls` 0 + `usd` 1 per 1 (cost = reported USD, finite `sort_price`).
    All inputs are JSON objects with `additionalProperties: true` where model-specific
    fields pass through. Responses take upstream errors verbatim (non-2xx preserved;
    2xx `error` → 502); job `status:"error"` → 502 `generation_error` from
    `error.message`; tool run `failed`/`timed_out`/`stopped`/`is_error` → `is_error:true`
    content (not a transport error); poll budgets are 240 s for media and 55 s for tool
    runs (inside the host `media_ms` 300 s / `tool_run_ms` 60 s defaults), timeout → 504
    `timeout` with the job id in the message.
- **Extensions.** Decision, `audio_tts`, `audio_stt` (like chat and embedding) forward
  `extensions` keys top-level to the upstream body unless the mapped field exists.

**Why.** Phase D1 recon (plan at `~/.freehand/atomic-router-work/phaseD-1/plan.md`)
showed the full-access aimlapi key (`allowed_models: null`) can exercise every aimlapi
model and tool API; the 8 entries are the lean set covering images, video, audio music,
OCR and Agent Tools without webhook/preprocess flows, and `video_get` resumes a
`video_generate` that hit the poll budget. Excluded: the `openai/gpt-6-luna` decision
array wire, other realtime protocol families (GPT-Live, Gemini Live, Qwen TTS), token-
billed video models, audio preprocess/cover flows, Anthropic batches.

**Cost.** Four new provider source files; tests 9 → 38 in the crate; wasm 689 942 B in the
Phase D2 report (`~/.freehand/atomic-router-work/phaseD-2/report.md`).

---

### D122. aimlapi provider: free `video_get` read, `tools_search` limit 40, observed media default prices

*2026-12-23*

**Decision.** Phase D3 full-access matrix findings F3–F5 fixed in `crates/provider-aimlapi`:

- **`video_get` is a free read (amends D121).** `GET /v2/video/generations?id=…` echoes
  the generation's `meta.usage.usd_spent`; the entry now reports `measures.calls = 1` only
  (`outcome.usd = None`) so the router does not charge the generation again on a read.
  `video_generate` (and `audio_generate`, `image_generate`, `image_edit`, `ocr`) still
  charge once from `measures.usd` = upstream-reported `usd_spent`; `tools_search` reports
  no `usd`; `tools_run` reports `cost.actual_usd` once at the terminal run view. Every
  other read-style entry was checked: none echoes another operation's cost.
- **`tools_search` `limit` maximum 40 (was 50)** in the descriptor `input_schema`, matching
  upstream `tools.aimlapi.com` (limit 41 or 50 → 400 `invalid_input` "limit: Number must
  be less than or equal to 40"; limit 40 → 200). The router still passes tool arguments
  through unvalidated (D66, mcp-tool-call flow); the upstream 400 maps through
  `upstream_http_error` to provider status 400, code `invalid_input`, message unchanged.
  Other entry schemas checked against the upstream docs-json/plan limits and already
  match: `video_generate.duration` 4..15, `audio_generate` `seconds_start`/`seconds_total`
  1..47 and `steps` 1..1000, `image_generate.num_images` 1..4, `image_edit.n` 1..10,
  `tools_search.query` maxLength 500, `tools_run.wait_ms` 0..120000, `max_cost_usd` ≥ 0.
  `image_edit.image` stays the generic 1..16 array (the grok docs-json says up to 5; a
  model-specific upstream cap, not clamped).
- **Observed media default prices** (descriptor entry/`model` descriptions now state
  both; no numeric change to entry pricing — entries stay priced `calls` 0 + `usd` 1, i.e.
  cost = upstream-reported `usd_spent`, and opaque entries declare no model prices):
  `flux/schnell` catalogue list `$0.003` per megapixel, observed billing **flat $0.003 per
  image** (256×256, credits 6000); `stable-audio` catalogue list `$0.00125/s`, observed
  billing **$0.0175 for a 1 s clip** (credits 35000, ≈14 s minimum). All 12 declared
  standardized model prices were re-checked against `/v1/models?include=pricing`
  (`phaseD-1/models-priced.json`): they agree (the list entry for `openai/gpt-4o-mini`
  carries only the 0.6/M output unit while the descriptor declares the OpenAI list input
  0.15 / cached 0.075 / output 0.6; TTS, realtime and decision keep their D121 documented
  per-second/per-request approximations).

**Why.** Phase D3 F3 (router-recorded $0.1868 vs actual key spend $0.1168 — the whole gap
was `video_get` re-reporting $0.07), F4 (live tool-loop attempt failed with 400 because
the model followed the descriptor's 50), F5 (plan estimates used per-MP / list rates the
upstream does not bill at 1 s).

**Cost.** One `read_outcome` path in `opaque.rs`; descriptor strings and one schema
maximum; tests 38 → 41 in the crate.

---

### D158. `provider-aimlapi` dynamic catalog: models/tools mapping, pricing derivation and snapshot (Stream 2b of D147)

*2026-12-24*

**Decision.** Implements D147 for `provider-aimlapi`: `catalog_ttl_s = 86_400`; `sync()`
fetches `GET {base_url}/models?include=pricing` and `GET {tools_base_url}/v1/tools` and
writes `/data/catalog.json` atomically (temp file in `/data` + rename, `schema_version: 1`);
`describe()` returns the existing static baseline plus the last snapshot (missing or
malformed snapshot → static baseline, never an error). A missing/blank `api_key` makes
`sync()` a no-op `ok` without network, leaving the snapshot unchanged; both upstream
requests must succeed before the snapshot is replaced.

- **Models.** Live measurement 2026-12-24: 1,511 rows / 793 unique ids. Row `type` maps to
  the standardized model surfaces: `openai/chat-completions`, `anthropic/messages`,
  `openai/responses/submit`, `anthropic/batches*` → `chat`; `openai/embeddings` →
  `embedding`; `internal/decisions` → `decision`; `internal/text-to-speech` → `audio_tts`;
  `internal/speech-to-text/submit` → `audio_stt`; `realtime/*` → `realtime`. Media-only
  rows (image/video/audio-generation/OCR; 346 ids) have no standardized model surface and
  stay covered by the six static media entries (each accepts a `model` argument), so the
  catalog exposes **448 models over 447 ids** (one id has both `chat` and `decision` rows;
  the 12 static baseline models are all present live and win the `(surface, declared_name)`
  dedupe). The row-type table is `row_surface`; representative row order per id prefers
  `openai/chat-completions`, `anthropic/messages`, `openai/responses/submit`.
- **Prices.**
  - `chat`: `input_tokens` (token, `provided`/`user`/`inference`), `cached_input_tokens`
    (`cached`), `output_tokens` (`generated`/`inference`, else any `generated`), each at
    the upstream `price`/`per` verbatim (per 1M).
  - `embedding`: `input_tokens` from the provided token rate.
  - `decision`: `requests` = input token rate × 50 tokens, matching the static baseline's
    `liquid/d1.2` ($0.02/M → $0.000001/request); `scaledown/classify` $0 stays 0.
  - `audio_tts`: `seconds` from a `second` unit, else the input token rate × 6 text tokens
    per audio second (static `openai/tts-1` $0.015/1k → $0.00009/s).
  - `audio_stt`: `seconds` from a `second` unit, else the input token rate × 6 (the three
    token-priced STT rows).
  - `realtime`: `seconds` from a `second` unit (per 60), else (highest provided + highest
    generated token rate) × 30 tokens/s as a blended estimate.
  - No matching rate → `{"currency":"USD","rules":[]}` (D147 unknown price).
- **Capabilities (chat only).** `streaming` always; `tools` when the description mentions
  tool calls/function calling/tools; `vision` when it mentions vision/image input/image
  understanding; `reasoning` when it mentions reasoning/thinking.
- **Agent Tools.** 979 tools → `aimlapi_tools_<slug>` `tool` entries (slug = tool `id`
  lowercased with non-alphanumerics → `_`); description keeps the tool text (capped) plus
  the Agent Tools id and price text (`$0.013 per call`, `from $… (tiered)`, or pricing
  passthrough); tags `aimlapi`/`tools`/`agent-tools` plus provider and capabilities;
  price `calls` 0 + `usd` 1 (same as `tools_run`). Schema is the `tools_run` schema minus
  `tool` (`required: ["input"]`); `invoke` resolves the `tool_id` from the snapshot and
  forces it into the POST `/v1/tools/run` body, so the entry pins the tool.
  Entries = 8 static + 979 dynamic = **987**.
- **Hosts/settings unchanged** (`api.aimlapi.com`, `tools.aimlapi.com`; `api_key`,
  `base_url`, `tools_base_url`). All existing surfaces/mappings/behavior stay.
- **Measurements (live smoke via `admin_plugins_install` + `admin_settings_set` +
  `admin_plugins_refresh`, 2026-12-24, $0 listing calls).** Keyless descriptor = static
  baseline (12 models / 8 entries). Keyed refresh: 2.84–3.53 s (sync ~2.4 s; sync budget
  180 s); 448 models / 987 entries after; descriptor 0.93 MiB (cap 16 MiB); snapshot
  453,468 bytes; keyless refresh with snapshot 0.43 s (two describes + two ingests, so
  describe ≈0.15 s, well under `describe_ms` 5 s). Removing one snapshot entry and
  refreshing (keyless) drops it from `admin_tools_list` (987 → 986); a keyed refresh
  restores it.

**Why.** The static 12-model table and 8 opaque entries covered a sliver of aimlapi's live
catalog; the snapshot is the D147 rule and needs no host change.

**Cost.** Snapshot ~0.45 MB per plugin data dir; descriptor ~0.93 MiB on every
describe/refresh; decisions use an approximate per-request conversion and realtime a
blended tokens/s estimate; media-only model ids are advertised through the static media
entries' `model` arguments rather than as model rows.

**Refs.** D117, D121, D122, D147, D155; `crates/provider-aimlapi/src/{lib,catalog,opaque}.rs`;
`README.md`; `docs/architecture.md`; `skills/atomic-router-plugins/SKILL.md`;
`spec/implementation-plan.md`.

**Tests.** `crates/provider-aimlapi/src/catalog.rs`: row→surface/price mapping (chat caps,
embedding, decision, tts, stt, realtime, media-only skip), tool→`aimlapi_tools_*` entry
mapping and schema, snapshot round-trip + atomic writer + absent/malformed fallback,
keyless no-op sync; `opaque.rs` dynamic entry acceptance and `tools_run_body` tool
override; existing descriptor contract-limit test (448 models / 987 entries ≤ 8192 via
live smoke); conformance kit on the wasm (generous budgets, keyless static baseline).

---

### D278. 3D generation: no formal standard — `provider-aimlapi` `mesh_generate` media entry only

*2026-12-27*

**Decision.** There is no formal 3D generation standard (OpenRouter 3D is an aggregator
alpha, not a standard), so v0.5 adds **no** `Surface::ThreeD` and no WIT change. The only
code change is `provider-aimlapi`'s `mesh_generate` media entry (`EntryKind::Media`, tags
`["3d","media"]`, `timeout_ms: Some(1_800_000)`, default `meshy/meshy-6-image-to-3d`,
supports `magic/image-to-3d`): `POST {base_url}/images/generations` with the requested
fields, `face_count` → `target_polycount`, `image_url` → `front_image_url` for
`magic/image-to-3d`, `output_format` must be `glb`; outcome extracts the GLB from
`model_glb` → `model_urls.glb` → `model_mesh` → `data[0].url`, emits the upstream JSON as
text, `measures.usd` from `usd_spent` else a static table (`meshy/*` 0.80,
`magic/image-to-3d` 0.50), `measures.calls = 1`. `crates/shared/src/media.rs::scan_json`
also picks `model_glb`, `model_mesh`, `model_urls` (prefer `glb`), `pbr_model`, `thumbnail`
as `kind: "file"`. Dated research note `docs/research/2026-12-27-3d-generation-api.md`.
The `/v1/3d/generations` shim (OpenRouter 3D alpha shape over media entries) is deferred
and recorded as Q88; fal/openrouter 3D entries are a plugins-repo follow-up note only.

**Why.** The provider already declares aimlapi 3D models but the opaque `mesh_outcome`
dropped `model_glb`/`model_urls`, so results were unusable; a media entry fixes that with
no wire surface invented before a standard exists.

**Cost.** Clients must call 3D through MCP `tools/call` / media entries (no `/v1/3d`
route yet); a future standard means a new surface or route.

**Refs.** `crates/provider-aimlapi/src/{lib,opaque}.rs`, `crates/shared/src/media.rs`,
`docs/research/2026-12-27-3d-generation-api.md`, `spec/open-questions.md` Q88.

**Tests.** provider-aimlapi unit (`mesh_generate` request translation, GLB extraction from
each shape, usd fallback); `scan_json` mesh-field unit tests.

---

### D303. `provider-aimlapi` full catalog: 448 models, 371 per-model media entries, 968 per-tool entries, corrected pricing and flows

*2026-12-27*

**Decision.** Implements D290–D296 for `crates/provider-aimlapi` (supersedes the 12 static
model rows and 9-entry-only catalog of D121/D158; the static table and generic entries stay
as no-snapshot fallback, D291):

- **Sync**: `GET /v1/models?include=pricing,modalities,capabilities` (3.08 MB) →
  `GET https://tools.aimlapi.com/v1/tools` (968, 452 KB) → 371
  `GET /v1/docs-json?model=<id>&endpoint=<type>` (sequential, warm 0.19 s / cold 0.82 s; on
  429 retry with `Retry-After`/exponential backoff, cap 3 tries; 429 bursts only happen
  parallel, sync is sequential) → 968 `POST /v1/tools/inspect {"tool": id}` with
  `Authorization: Bearer <api_key>` (sequential ≈ 424 s). Total ≈ 500–730 s < `sync_ms`
  45 min (D297). Missing key: public lists/docs still fetched, tool inspect skipped (generic
  tool schema + tag `schema_unavailable`); a list failure keeps the previous snapshot
  (D292). Snapshot `schema_version: 2`.
- **Models (448)**: D290 mapping. Pricing per D294: chat adds `cache_write_tokens`,
  `cache_write_1h_tokens`, `reasoning_tokens`, content-specific input rates
  (`audio_input_tokens`) and server-tool `call_<tag>` rules; decision switches from the
  fixed 50-token `requests` estimate to actual `input_tokens`/`output_tokens` rules (the
  `requests` rule only when a request unit is priced); embedding unchanged; tts/stt/realtime
  per D294 (fixes the 6 empty STT rows: deepgram `nova-3*` variants default 7.1667e-5/s and
  the 3 generated-token rows via `usd` + seconds estimate; `openai/gpt-4o-mini-tts`
  generated-audio token is documented); `normalize_usage` emits the new `measures`
  (`cache_write_tokens`, `cache_write_1h_tokens`, `reasoning_tokens`, `audio_input_tokens`,
  `call_<slug>`), and realtime keeps the documented 30 tokens/s blend for the 5 token-priced
  rows. Thresholds (70 rows), batch (75) and content-specific TTS remain approximations in
  descriptions; the 3 router ids keep empty rules.
- **Media entries (371)**: D291 naming (`aimlapi_<flow>_<slug>`), D293 schemas from
  `docs-json` minus `model`, D295 flows/timeouts, D294 listed+`usd` pricing:
  image_generate 128 (3 `3d` ids use `mesh_outcome`, 600,000 ms), image_edit 11 (URL or
  data-URI string inputs, multipart for data URIs), video_generate 198 (submit+poll,
  1,800,000 ms), audio_generate 22 (submit+poll, 900,000 ms), audio_preprocess 3 (sync,
  no `usd`), ocr 8 (sync, `usd`), video_mask 1 (sync, no `usd`). `opaque.rs` poll budget
  derives from the entry `timeout_ms` − 15 s (not `MEDIA_POLL_BUDGET_MS`), backoff 2→10 s;
  timeout 504 carries the job id; generic `video_get` resumes. Every media outcome reports
  `calls: 1` + `usd` (where upstream has `meta.usage.usd_spent`).
- **Tool entries (968)**: `aimlapi_tools_<slug>` (frozen) with each tool's own compacted
  `input_schema` from `/v1/tools/inspect` + runtime controls and the 5 collision tools'
  nested envelope (D296); price `[calls listed, usd 1/1]` (per_call amount, per_unit
  unit price, tiered min, passthrough 0); `POST /v1/tools/run`, poll `/v1/tools/runs/{id}`
  on 202, measures `calls: 1` + `usd = cost.actual_usd`; `max_cost_usd` default 0.25 in
  descriptions for the 199 `requires_max_cost` tools. `tools_search`/`tools_run` stay.
- **Static baseline**: 12 models + 9 generic entries, used only without a v2 snapshot;
  snapshot rows win the `(surface, declared_name)` dedupe (fixes `merged_models`).
- **Descriptor**: ~2.3–2.7 MB (limit 64 MiB), 448 models, 1,348 entries.

**Why.** The aimlapi catalog is the router's default plugin; today it exposes 12 static
chat rows (live prices shadowed by baseline), 9 generic media entries and 968 schema-less
`calls:0` tools. Full exposure + corrected pricing is the person requirement and D290–D296.

**Cost.** Sync is ~8–12 min sequential on a cold sync (was ~4 s); 1,348 entries in the
admin UI/MCP; descriptions carry the non-expressible pricing details.

**Refs.** D121, D122, D147, D158, D278; research `v06/research/aimlapi.md`;
`crates/provider-aimlapi/src/{lib,catalog,opaque,audio,decision,realtime}.rs`,
`crates/telemetry/src/cost.rs`, `crates/shared/src/{validate,price,media}.rs`;
`spec/data-shapes.md`, `docs/plugins.md`, `docs/usage.md`, `docs/keys-needed.md`.

**Tests + verification.** Offline unit tests (mock transport): counts 448/371/968/9,
capability mapping from catalog fields, pricing fixtures (cache_write/reasoning/server-tool/
decision/stt variants/empty rows/tools/media), schema compaction (no `model`, `anyOf` kept,
image-edit string adaptation), tool runtime split + 5 collision tools, poll budget from
timeout, snapshot v2 round-trip + v1 fallback + baseline precedence, atomic write, 429
retry. Live (CLI prod key from `~/.aimlapi/credentials`; dev-vault key is rejected by
authenticated endpoints — 401 Invalid JWT — note in the report): assert counts/descriptor
bytes/describe time/sync time; spot-check schemas; free `akta/v1-filters-list` run; cheap
paid probes ≤ $0.05: `accuweather/list-cities` (per_call), one media probe via sandbox
(image edit + video submit/poll or sandbox header), one OCR/TTS; per-entry analytics rows;
timeout path carries job id and `video_get` resumes. Budget ≤ $0.05.

---

### D310. `provider-aimlapi` snapshot v2 per-item schema cache: fingerprint reuse + bounded refresh

*2026-12-27*

**Decision.** The aimlapi v2 snapshot stores per-entry schema-cache metadata next to each
entry (`cache_key`, `fingerprint`, `refreshed_ms`, `schema_unavailable`) and reuses the
cached `input_schema`/`output_schema` on a later sync when the entry's upstream list
fingerprint (sha256 of the models row for media; sha256 of the tools list item for tools)
is unchanged. Cached unchanged entries refresh only in a bounded round-robin window — 24
media docsJson and 32 tool inspects per sync, oldest `refreshed_ms` first — and the window
is skipped when the whole unchanged set fits inside it. Entries whose schema fetch failed
(`schema_unavailable`) are not cached and are refetched next sync. With a missing key,
unchanged cached tool schemas are reused and missing ones get the generic schema; without
a key no inspect is issued. Invocation metadata (`flow`, pinned `model_id`/`tool_id`,
`nested`, `requires_max_cost`, `timeout_ms`) lives in the same snapshot entries.

**Why.** D292 keeps the full sequential cold sync (~8–12 min within the 45-min budget) but
repeat daily syncs would pay the same 371 docsJson + 968 inspect requests; the cache keeps
steady-state syncs to the two list fetches plus at most 56 schema requests, while the
bounded refresh still picks up upstream schema drift without a hard ETag/304 dependency
(D292).

**Refs.** D290–D293, D292, D303; `crates/provider-aimlapi/src/catalog.rs`.

**Tests.** Offline mock transport: repeat sync reuses cached schemas with fingerprints
unchanged; refresh selection picks oldest unchanged entries; `schema_unavailable` entries
are refetched; a v1 snapshot refetches everything and writes v2; keyless sync reuses the
cache and skips inspect.

---

### D311. `provider-aimlapi` hosts add `files.aimlapi.com` for the `/v1/tts` audio URL

*2026-12-27*

**Decision.** The descriptor hosts list is `api.aimlapi.com`, `tools.aimlapi.com` and
`files.aimlapi.com`. `audio_tts` posts the JSON `/v1/tts` endpoint (D294) whose response
returns the generated audio as a `files.aimlapi.com` URL (`audio.url`) plus
`meta.usage.usd_spent`; the plugin fetches that URL (no authorization needed) to return
`audio_base64`, `seconds` and `measures.usd`. Without the host entry the host allowlist
rejects the fetch and TTS fails with `host "files.aimlapi.com" is not in the plugin's
allowlist` (observed live 2026-12-27).

**Why.** D294 requires reporting `usd` from JSON `/v1/tts`; the audio bytes are still
required by `audio_tts.response/v1` (`audio_base64`), and the real endpoint serves them
from `files.aimlapi.com` (sandbox serves `api.aimlapi.com/sandbox-assets/...`).

**Refs.** D121, D294, D303; `crates/provider-aimlapi/src/{lib,audio}.rs`.

**Tests.** Descriptor hosts test includes `files.aimlapi.com`; live TTS probe through
`/v1/audio/speech` returns audio with `measures.usd` and no allowlist error.

---

### D312. `provider-aimlapi` keyless sync bounds the public docsJson phase (90 s)

*2026-12-27*

**Decision.** When `api_key` is missing/blank, `sync()` still fetches the public
`/v1/models` and `/v1/tools` lists and public docsJson schemas, skips the Bearer
`/v1/tools/inspect` calls (generic tool schema + `schema_unavailable`), and stops fetching
docsJson once 90 s of wall time have elapsed — remaining media entries get the generic
schema + `schema_unavailable` and the next sync retries them (failed/unavailable schemas
are never cached). A keyed sync keeps the full 45-minute `sync_ms` budget without a schema
time cap.

**Why.** D303 requires keyless sync to fetch public lists/docs; the conformance kit calls
`sync()` directly with an empty settings snapshot and a 180 s sync budget (`matrix.rs`
`SYNC_MS`), and 371 cold docsJson requests can take ~304 s, so the keyed run budget alone
would make the conformance check time out. The 90 s cap keeps keyless sync inside that
budget while still populating whatever schemas the network returned in time; in production
the host skips keyless dynamic sync anyway (D184), so the keyed path is the live one.

**Refs.** D147, D184, D292, D303; `crates/provider-aimlapi/src/catalog.rs`.

**Tests.** Offline mock transport: keyless sync skips docs after the 90 s clock budget and
marks every entry `schema_unavailable`; a keyed sync with the same clock still fetches
docs + inspects.

### D337. aimlapi per-tool `usd` is forced to 0 only on failed runs; `schema_unavailable` reserves a tag slot

*2026-12-27*

**Decision.** `finish_tool_outcome` sets `measures.usd = 0.0` for a per-tool entry
(`force_usd`) only when `outcome.is_error` (failed/timed_out/stopped); a successful run
without an upstream `cost.actual_usd` / `meta.usage.usd_spent` leaves `usd` absent so the
entry's listed `calls` rule applies. `push_unavailable_tag` reserves a slot before pushing
`schema_unavailable` (truncating to `MAX_TAGS - 1` first when the candidate already has 16
tags) so the marker is never the truncated tag.

**Why.** Forcing `usd = 0.0` on every cost-less response made successful per-tool calls
free despite the listed `calls` floor, contradicting D294/D296 (report `usd` when upstream
reports it, 0 on failed runs). The tag push-then-truncate dropped `schema_unavailable`
whenever a candidate already carried 16 tags, so a generic schema was listed as real.

**Refs.** D294, D296, D303; `crates/provider-aimlapi/src/{opaque,catalog}.rs`.

**Tests.** `opaque::tests::tools_run_body_and_outcome` (no-cost success leaves `usd: None`,
failed run forces `0.0`, reported cost kept, non-forced untouched);
`catalog::tests::unavailable_tag_keeps_its_slot_when_the_candidate_already_has_max_tags`.
