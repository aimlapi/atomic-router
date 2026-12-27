# 3D generation APIs — research (item 6)

Date: 2026-12-27

## Question

Is there a 3D generation standard API — an OpenAI-chat-completions-like wire spec for
text→3D / image→3D? If there is, design implementing it in atomic-router end-to-end. If
not, say so clearly with evidence, give the closest de-facto shape, and a concrete
recommendation.

## Sources (all accessed 2026-12-27)

1. OpenRouter, *3D Generation (Alpha)* — https://openrouter.ai/docs/guides/overview/multimodal/3d-generation (raw markdown: https://openrouter.ai/docs/guides/overview/multimodal/3d-generation.md)
2. OpenRouter, live 3D schema guide (`GET /api/alpha/3d/setup`; JSON Schemas for models, submit, poll, content) — https://openrouter.ai/api/alpha/3d/setup and https://openrouter.ai/api/alpha/3d
3. OpenRouter, *Video Generation* (the same async envelope) — https://openrouter.ai/docs/guides/overview/multimodal/video-generation
4. OpenRouter model catalog (`GET /api/v1/models`: 493 models, no 3D output modality) — https://openrouter.ai/api/v1/models
5. Meshy, *Text to 3D API (v2)* — https://docs.meshy.ai/en/api/v2/text-to-3d
6. Meshy, *Image to 3D API (v2)* — https://docs.meshy.ai/en/api/v2/image-to-3d
7. Tripo, *Text to 3D Model — H Series* — https://developers.tripo3d.ai/en/docs/generation-text-to-model/standard
8. Tripo, *Task Query* — https://developers.tripo3d.ai/en/docs/task-query
9. Hyper3D, *Rodin Quick Start* — https://docs.hyper3d.ai/en/get-started/quick-start
10. Hyper3D, *Rodin Gen-2.5 OpenAPI 3.2 reference* — https://docs.hyper3d.ai/en/api-specification/rodin-gen2-5
11. fal.ai, *Queue API* — https://docs.fal.ai/model-endpoints/queue
12. fal.ai public model API — https://api.fal.ai/v1/models?category=image-to-3d (56 endpoints, `has_more:false`), https://api.fal.ai/v1/models?category=text-to-3d (21 endpoints, `has_more:false`); endpoint page https://fal.ai/models/fal-ai/meshy/v6/image-to-3d/api
13. Replicate, *HTTP API* — https://replicate.com/docs/reference/http
14. AI/ML API, *Meshy 6 Image to 3D* — https://docs.aimlapi.com/api-references/3d-generating-models/meshy/meshy-6-image-to-3d.md
15. AI/ML API, *magic/image-to-3d* — https://docs.aimlapi.com/api-references/3d-generating-models/magic/image-to-3d.md
16. AI/ML API public model catalog — https://api.aimlapi.com/v1/models?include=pricing
17. OpenAI, *API models* (zero 3D mentions) — https://developers.openai.com/api/docs/models
18. Stability AI docs index (`llms.txt`: current platform API is Stable Audio only) — https://docs.stability.ai/llms.txt
19. Runware, *Task Polling* — https://runware.ai/docs/models-api/task-polling and *Meshy-6 3D guide* — https://runware.ai/docs/models/meshy-6/guides/generating-3d
20. Khronos, *glTF — Runtime 3D Asset Delivery* — https://www.khronos.org/gltf/ ; Alliance for OpenUSD — https://aousd.org/
21. Local, read-only (`~/Documents/projects/aimlapi/aimlapi`): `backend/libs/core/v1/src/api/connections/models/falai/meshy.model.ts`, `.../falai/dtos/meshy/image-to-3d.dto.ts`, `.../magic/image-to-3d.model.ts`, `.../magic/dtos/generate-image/index.ts`, `.../falai.ts` (model alias registry), `backend/apps/mcp/gateway/src/tools/generation.tools.ts` (image_generate + 3D artifact fields), `backend/libs/core/v1/src/api/endpoints/middlewares/vendors/falai/subscribe/output.ts` (mesh output handling), `backend/libs/core/v1/src/api/endpoints/index.const.ts` (ENDPOINT_PATH_MAP; no 3D endpoint type)
22. Local repo, read-only: `wit/provider.wit`, `crates/shared/src/surface.rs`, `crates/shared/src/media.rs`, `crates/ingress/src/images.rs`, `crates/ingress/src/routes.rs`, `crates/ingress/src/models.rs`, `crates/provider-aimlapi/src/{lib.rs,opaque.rs,catalog.rs}`, `crates/provider-fal/src/{lib.rs,opaque.rs}`, `crates/provider-openrouter/src/lib.rs`, `crates/provider-host/src/{bindings.rs,invoke.rs}`, `crates/config/src/schema.rs`, `crates/test-plugin/src/lib.rs`, `crates/control/src/records.rs`, `ui/src/lib/{analytics.ts,status.ts}`, `ui/src/pages/Records.tsx`, `docs/usage.md`, `spec/provider-contract.md`, `spec/data-shapes.md`, `spec/glossary.md`

## Findings

### A. Verdict: there is **no** formal 3D generation standard

- No standards body and no major model vendor publishes a 3D generation HTTP API. OpenAI's
  API model catalog has zero 3D models or endpoints [17] (Shap-E was research, never an
  API). Gemini/Veo is image/video only. Stability's current platform API docs cover Stable
  Audio only [18].
- Khronos glTF/GLB and AOUSD (USD/USDZ) standardise the **output file format**, not the
  call [20]. Every vendor returns GLB (plus fbx/obj/usdz/stl) — the artifact is standard,
  the API is not.
- Every vendor's API is bespoke: different paths, different request fields, different task
  state names, different result JSON (table B). None of them is used as another's wire
  format.
- Two things come close, and must not be confused with a standard:
  1. a **de-facto convention** shared by all vendors: asynchronous job (submit → id → poll
     → signed GLB URL(s)), forced by 1–8 minute generation times;
  2. one **aggregator-published unified schema**: **OpenRouter 3D Generation (Alpha)** at
     `https://openrouter.ai/api/alpha/3d` — a real wire spec with published JSON Schemas
     [1][2], but explicitly alpha ("schemas, parameters, models and pricing may change
     without notice"), with a single model (`tencent/hy-3d-3.6`), under `/api/alpha/3d`
     (not `/api/v1`), absent from OpenRouter's main `/api/v1/models` catalog [4], and
     first listed 2026-12-21 (`created: 1797818299`). It is a modality clone of
     OpenRouter's own video envelope (`polling_url`, `unsigned_urls`, `status`,
     `usage.cost`, `…/content` 302, `*.generation.completed` callbacks) [1][3].

### B. Vendor-by-vendor wire shapes (the evidence that there is no shared wire)

| Vendor | Submit | Poll | States | Result |
| --- | --- | --- | --- | --- |
| **OpenRouter 3D (alpha)** | `POST https://openrouter.ai/api/alpha/3d` `{model, prompt XOR image_url, images?, output_format?, enable_pbr?, face_count?, seed?, provider?, callback_url?}` → `202 {id, generation_id, polling_url}` | `GET /api/alpha/3d/{id}` (the `polling_url`) | `queued`(`submitting`\|`queued_at_provider`) · `in_progress`(`generating`\|`finalizing`) · `completed` · `failed` · `expired`; 30-min deadline, 4–8 min typical | completed body: `unsigned_urls[1]` (authenticated content URL), `expires_at`, `expires_at_unix`, `usage:{cost,is_byok:false}`; `GET /api/alpha/3d/{id}/content` → `302 Location:<signed URL>`; errors 400/401/402/403/404/410/413/429; discovery `GET /api/alpha/3d/models` → `input_modalities:[text,image]`, `output_modalities:[{type:"3d",format:"glb"}]`, `pricing:{request, image_request}`, `supported_parameters:{output_format:{enum},face_count:{range},enable_pbr:{boolean},images:{boolean}}` |
| **Meshy** | `POST https://api.meshy.ai/openapi/v2/text-to-3d` or `/openapi/v2/image-to-3d` → task `{result: task_id}` | `GET /openapi/v2/tasks/{id}` (one task route for every task type) | `PENDING` · `IN_PROGRESS` · `SUCCEEDED` · `FAILED`; `progress` | `model_urls:{glb,fbx,obj,usdz,stl,…}`, `expires_at` (signed URLs, ~3 days), `consumed_credits`, `task_error`, `thumbnail_url`; request fields per model (`ai_model`, `should_texture`, `texture_model`, `target_polycount`, `topology`, `image_url`) |
| **Tripo** | `POST https://openapi.tripo3d.ai/v3/generation/text-to-model` (or `/image-to-model`) `{model:"v3.5-20261108", prompt, …}` → `{code, data:{task_id}}` | `GET /v3/tasks/{task_id}` | `queued` · `running` · `success` · `failed` · `cancelled`; `progress` | `output:{model_url, rendered_image_url, pbr_model, …}`, `credits_consumed`, `error_code/error_message`; assets retained 7 days (`files_expired`) |
| **Hyper3D Rodin** | `POST https://api.hyper3d.com/api/v2/rodin` **multipart** (`images` ×1–5 or `prompt`, `tier`, `mesh_mode`, `quality`, `seed`) → `{uuid, jobs:{uuids, subscription_key}, consumed}` | `POST /api/v2/status {"subscription_key"}`; then `POST /api/v2/download {"task_uuid"}` | per-job `status` (`Done`/`Failed`/…) | signed download URLs; vendor publishes an OpenAPI 3.2 spec for its own API only [10] |
| **fal.ai** | `POST https://queue.fal.run/{endpoint_id}` (body = endpoint JSON input) → `{request_id, status_url, response_url}` | `GET status_url` | `IN_QUEUE` · `IN_PROGRESS` · `COMPLETED` (+ `error`) | `GET response_url` → endpoint-specific JSON (`model_glb`/`model_urls` for Meshy, `model_mesh` for Hunyuan/Trellis, …); 56 image-to-3d + 21 text-to-3d endpoints on the public catalog, one transport, per-endpoint input JSON Schema [12] |
| **Replicate** | `POST /v1/predictions` (model/version-specific `input`) → `{id, status}` | `GET /v1/predictions/{id}` | `starting` · `processing` · `succeeded` · `failed` · `canceled` | model-specific `output` [13] |
| **Runware** | JSON array `[{taskType, taskUUID, …}]` on `POST https://api.runware.ai/v1` | task polling / webhooks | per-task status | per-model output [19] |
| **aimlapi** | no 3D endpoint type: the 3 models are `openai/image-generations` rows on **synchronous** `POST https://api.aimlapi.com/v1/images/generations`; model-specific body | none (blocking) | none | model-specific: Meshy `model_glb:{url,…}`, `model_urls:{glb,fbx,obj,usdz,stl,blend}`, `texture_urls[]`, `meta.usage.{credits_used,usd_spent}` (no `data[]`); Magic `model_mesh:{url,file_name}`, `data[?]`, `meta.usage.credits_used` |

aimlapi specifics (primary source [16] + repo [21] + docs [14][15]):

- Live `/v1/models?include=pricing` returns **exactly three 3D model ids**, all
  `type: openai/image-generations`: `meshy/meshy-6-image-to-3d` and its alias
  `meshy/v6/image-to-3d` — **$0.80 per generation**; `magic/image-to-3d` — **$0.50 per
  generation**. No text-to-3D model exists on aimlapi.
- Requests: Meshy takes `image_url` (required) + `model_type` (`standard|lowpoly|smart-topology`),
  `topology`, `target_polycount` (100–300 000), `symmetry_mode`, `should_remesh`,
  `should_texture`, `enable_pbr`, `pose_mode`, `texture_prompt`; Magic takes
  `front_image_url` (required) + `left_image_url`/`back_image_url`/`right_image_url`.
  **Neither requires `prompt`** [14][15][21].
- Docs warn: long synchronous call — observed **5 min 24 s**, set client timeout ≥ 15 min,
  billed even if the client gives up [14].
- aimlapi's own MCP gateway exposes 3D through `image_generate` with a `params` escape
  hatch and notes that 3D models answer with their own artifact fields and **no `data[]`**
  [21] (`generation.tools.ts:63,156`).

OpenRouter 3D specifics [1][2]:

- Request schema is `anyOf`: `{model, prompt, …}` or `{model, image_url, images?, …}`
  (`additionalProperties:false`); `output_format` ∈ `glb|obj|fbx|usdz|stl|usd|3mf`;
  `face_count` 1 000–3 500 000 (model range 3 000–1 500 000); `images` ≤ 5 `{url, role}`
  with roles `back_view|left_view|right_view|top_view|bottom_view`; `seed`; `provider`
  routing preferences; `callback_url` (events `3d.generation.completed` /
  `3d.generation.failed`).
- Pricing: `pricing.request` = USD for the default text route, `pricing.image_request` for
  the image route; surcharges: STL +25 %, PBR / face_count / extra view +50 % each.
  `usage.cost` on the completed poll body is the committed charge.
- `unsigned_urls` = `[https://openrouter.ai/api/alpha/3d/{id}/content]`; `GET` it with the
  API key → `302` to a short-lived signed URL; fetch that without the key.

### C. What atomic-router has today (exact, grounded)

- `Surface` has 8 variants — `chat, realtime, decision, audio_tts, audio_stt, embedding,
  tool, media` — no 3D (`crates/shared/src/surface.rs:57-66`, `wit/provider.wit` `enum
  surface`); `EntryKind` is `tool|media` only. `RequestKind` =
  `chat|realtime|decision|audio_tts|audio_stt|embedding|image|mcp_tool`; `WireFormat` ends
  `openai_images|mcp` (`surface.rs`).
- **The images shim (D143)** `crates/ingress/src/images.rs` is already the exact pattern
  "HTTP route → catalog media entry": `POST /v1/images/generations` resolves `model` via
  `resolve_tool` (registered `mcp_name`, `<short>:<local_name>`, or a unique declared
  name; one lazy refresh on miss), requires a `media` entry, maps `prompt`, `n`, `size` to
  the entry's opaque arguments (`entry_arguments`), returns `{created, data:[{url}]}`,
  records `RequestKind::Image` + `WireFormat::OpenaiImages` and `media_output`.
  **It drops every other request field** and requires `prompt` — so the image-to-3D models
  (which take an image URL and no prompt) cannot be reached through it.
- `provider-aimlapi` (`crates/provider-aimlapi/src/lib.rs`, `opaque.rs`): 8 static opaque
  entries (`image_generate`, `image_edit`, `video_generate`, `video_get`, `audio_generate`,
  `ocr`, `tools_search`, `tools_run`) + synced Agent Tools. `image_generate`
  (`opaque.rs:218-243`) requires `prompt`, posts `{...args, model}` to
  `{base_url}/images/generations`, and `image_outcome` **requires a `data[]` array** — so a
  Meshy 3D response (no `data`) fails with **502 "image response has no data"**. Magic's
  payload has the file in `model_mesh` (and an empty `data`), which `extract_media_outputs`
  does not scan either.
- `provider-fal` (`crates/provider-fal/src/lib.rs`, `opaque.rs`): 8 curated media entries
  + a dynamic catalog synced from `api.fal.ai/v1/models` (≈1 500 endpoints, `MAX_ENTRIES`
  8192, curated skipped) as `fal_<endpoint>` media entries — the 3D endpoints are in it
  (`fal-ai/meshy/v6/image-to-3d`, `fal-ai/hyper3d/rodin/v2.5`, `tripo3d/h3.5/text-to-3d`,
  `hunyuan-3d/v3.6/text-to-3d`, …) and callable today via MCP `tools/call`. **But** the
  queue poll budget is a constant `MEDIA_POLL_BUDGET_MS = 240_000`
  (`opaque.rs:27`, enforced at `:543-546`) and dynamic entries carry no `timeout_ms`
  (`map_endpoint`), while `[timeouts] media_ms` defaults to `300_000`
  (`crates/config/src/schema.rs`) — 3D jobs run 1–8 min and time out.
- `provider-openrouter` (`crates/provider-openrouter/src/lib.rs`): chat + embedding only,
  base `https://openrouter.ai/api/v1`, hosts `["openrouter.ai"]`, catalog sync from
  `/api/v1/models` + `/api/v1/embeddings/models` — **no 3D rows** (verified: 493 models,
  none with a 3d modality) [4]; OpenRouter's 3D models live only under `/api/alpha/3d`.
- `extract_media_outputs` / `scan_json` (`crates/shared/src/media.rs`) scan `images[]`,
  `image`, `video`, `audio`, `data[]`, `files[]` and recurse — they do **not** match
  `model_glb`, `model_mesh`, `model_urls.<fmt>`, `pbr_model`, so 3D URLs are never stored
  in `media_output` (nor returned by `/v1/images/generations`).
- Per-entry `timeout_ms` already exists (D248; `manifest.timeout-ms` in WIT, `0` = none,
  clamped ≤ 30 days) and the docs **already use a 3D render as its motivating example**
  (`docs/usage.md:546`, `spec/data-shapes.md:667`: "a 3D render: 86400000").
- Records: `requests.id` is a UUIDv7 equal to `X-Request-Id`; the row keeps `kind`,
  `wire_format`, `model`, `status`, `http_status`, `cost_usd`, `media_output`,
  `error_code`; `admin_records_get` reads one by id (`crates/control/src/records.rs:387`);
  `admin_tools_set_price` overrides an entry price. There is **no** jobs table; `requests.status`
  is `ok|error|cancelled`. UI kind lists live in `ui/src/lib/analytics.ts:13`,
  `ui/src/pages/Records.tsx:10` and `ui/src/lib/status.ts:109`.

## Recommendation for atomic-router

**No formal standard exists → do not mint a `Surface::ThreeD` variant now.** Implement the
one published unified 3D wire — **OpenRouter 3D Generation (alpha)** — as a **route shim
over opaque `mesh` media entries**, exactly as `/v1/images/generations` is a shim over
media entries (D143). The provider contract stays at `atomic-router:provider@0.4.0` (no
WIT change, no guest rebuild). Revisit a `Surface` variant when a real cross-vendor
standard lands or two providers need `/v1/models` + price-sorted fallback chains for 3D.

Why the OpenRouter shape and not a router-invented one: it is the only unified 3D spec in
existence, it is JSON-Schema-published, and its fields (`prompt`, `image_url`,
`output_format`, `enable_pbr`, `face_count`, `seed`) are the natural vocabulary for any 3D
provider. Isolate all of it in one module (`crates/ingress/src/mesh.rs`) so an alpha churn
is a one-file fix.

### Step 1 — 3D media entries (1–1.5 days; fixes real breakage today)

1. **`provider-aimlapi`: new `mesh_generate` media entry** (`EntryKind::Media`, tags
   `["3d","media"]`, `timeout_ms: Some(1_800_000)`), `input_schema` accepting the docs
   fields (`model`, `prompt`, `image_url`, `front_image_url`, `left/back/right_image_url`,
   `model_type`, `topology`, `target_polycount`, `symmetry_mode`, `should_remesh`,
   `should_texture`, `enable_pbr`, `pose_mode`, `texture_prompt`, `output_format`,
   `face_count`, `seed`; `additionalProperties:true`; required: `model` plus one of
   `prompt|image_url|front_image_url`). Behaviour in `opaque.rs`:
   - default model `meshy/meshy-6-image-to-3d`; body = `{...args, model}` to
     `POST {base_url}/images/generations`; translate OpenRouter names → aimlapi names:
     `face_count` → `target_polycount`; for `magic/image-to-3d` `image_url` →
     `front_image_url`; `output_format` must be `glb` (aimlapi returns all formats) else
     400 `invalid_request`.
   - `mesh_outcome`: do **not** require `data[]`; extract the GLB from
     `model_glb.url` → `model_urls.glb.url` → `model_mesh.url` → `data[0].url`; emit the
     whole upstream JSON as the `text` block (plus a `resource` block for the GLB if
     wanted); `measures.usd` from `usd_of` (Meshy returns `meta.usage.usd_spent`) with a
     static fallback table by model (`meshy/*` 0.80, `magic/image-to-3d` 0.50) when the
     upstream reports only `credits_used` (Magic); `measures.calls = 1`.
2. **`provider-fal`: raise the 3D budget.** Make the poll budget per entry instead of the
   global `MEDIA_POLL_BUDGET_MS` constant: e.g. `generate(..., budget_ms)` where curated
   entries pass `min(timeout_ms, 3_600_000)` and dynamic entries use a setting
   `poll_budget_ms` (default 240 000) or `1_800_000`; add a curated `mesh_generate`
   (`fal-ai/meshy/v6/image-to-3d`, `timeout_ms: Some(1_800_000)`, estimate $0.80, input
   schema = the endpoint schema) and let dynamic `fal_*` 3D entries declare a `timeout_ms`
   (e.g. `map_endpoint` sets `Some(1_800_000)` when the endpoint category/tag is
   `image-to-3d|text-to-3d`). Result: `fal:mesh_generate` and every `fal:fal-ai_…` 3D entry
   work within one `media_ms`-independent timeout.
3. **`provider-openrouter`: `mesh_generate` + `mesh_get` media entries** on
   `https://openrouter.ai/api/alpha/3d` (derive the alpha base from the origin of
   `base_url` — strip `/api/v1` — or add a setting `alpha_3d_base_url`, default
   `https://openrouter.ai/api/alpha/3d`; host `openrouter.ai` is already allowed).
   - `mesh_generate` (default `model: "tencent/hy-3d-3.6"`, `timeout_ms: Some(1_800_000)`):
     `POST {alpha_base}` with the OpenRouter fields verbatim → 202 `{id, generation_id,
     polling_url}` → poll `GET polling_url` (or `{alpha_base}/{id}`) every ~5 s with
     backoff until `completed|failed|expired` (inside the entry deadline) → return the
     completed poll body as text; `measures.usd` = `usage.cost`; `measures.calls = 1`.
   - `mesh_get` `{id, polling_url?}`: free read (GET polling URL, return the poll body,
     `measures.calls = 1`, no `usd` — mirrors `video_get`, D122) so a timed-out
     `mesh_generate` can be resumed without double-billing.
4. **`crates/shared/src/media.rs`**: extend `scan_json` to also pick `model_glb`,
   `model_mesh`, `model_urls` (prefer `glb`, then the other formats), `pbr_model`,
   `thumbnail` — all as `kind: "file"` (the `MediaOutput.kind` doc string is already
   `image|video|audio|file`; no schema change). Add unit tests for the Meshy (aimlapi/fal)
   and Magic shapes. This also makes MCP `tools/call` media records carry the GLB URL.

### Step 2 — the 3D wire: `/v1/3d/generations` (2 days; blocking first, 202 async after)

Add the OpenRouter 3D routes to `crates/ingress/src/routes.rs::ROUTES` and a new module
`crates/ingress/src/mesh.rs` (copy the structure of `images.rs`):

- `POST /v1/3d/generations` — body = OpenRouter submit schema:
  `{ "model": "<catalog media entry name>", "prompt"?: string, "image_url"?: string,
  "images"?: [{"url","role"}], "output_format"?: "glb|obj|fbx|usdz|stl|usd|3mf",
  "enable_pbr"?: bool, "face_count"?: int, "seed"?: int, "provider"?: object,
  "callback_url"?: string }`.
  - `model` resolves like `images.rs` (`resolve_tool`; must be a `media` entry; one lazy
    refresh on miss): e.g. `aimlapi:mesh_generate`, `fal:mesh_generate`,
    `openrouter:mesh_generate`, or a unique declared name (`image` in tests).
    Exactly one of `prompt` / `image_url` is required (both or neither →
    400 `invalid_request`, `details.field`); bad field types → 400; unknown name → 404
    `unknown_model`; ambiguous name → 400 listing candidates; a tool (non-media) entry →
    400 (same wording as images.rs).
  - Entry arguments = the request object **minus `model`** (nulls dropped) — the entries
    translate to their own upstream names (Step 1). The route never picks an upstream
    model: the entry's default does; model-specific arguments go through MCP
    `tools/call` (same rule as `/v1/images/generations`, which also never exposes
    upstream model choice).
  - Runs the existing media invoke path (`surface = media`, `entry = manifest.name`,
    opaque envelope, one attempt row kind `media`, media_output), bounded by the entry's
    `timeout_ms` (fallback `[timeouts] media_ms`).
  - **Return (Phase 2a, blocking):** HTTP 200 with the **OpenRouter completed job object**
    (so OpenRouter-shaped clients can read it):
    ```json
    {"id":"<request uuid v7>","generation_id":"<request uuid v7>",
     "model":"<requested model>","status":"completed",
     "polling_url":"<base>/v1/3d/generations/<request uuid v7>",
     "unsigned_urls":["<base>/v1/3d/generations/<request uuid v7>/content"],
     "usage":{"cost":0.8,"is_byok":false}}
    ```
    `usage.cost` = the attempt's computed cost (entry price or `measures.usd`). Opaque
    `is_error` → 502 `provider_error` (entry code/message); no media URL in the result →
    502 `chain_exhausted`; timeout → 504 `timeout` + `details.deadline`. Error envelope =
    OpenAI (`wire_error_response(WireFormat::Openrouter3d, …)` already defaults to
    `openai_envelope()` in `crates/translation/src/errors.rs`).
    `<base>` = `http://<request Host>` (the data listener is plain HTTP; fall back to the
    bound data address when Host is missing).
  - **Phase 2b (recommended target for real OpenRouter-client parity):** make submit
    **202 immediately** — validate, check budget, insert a `mesh_jobs` row (new SQLite
    table: `id, model, plugin_id, entry, status, error, usd, media_output, created_at,
    finished_at`), spawn a tokio task running the same attempt loop (the attempt deadline
    is computed in the handler, so it still applies), write the final `requests` row and
    update the job row; `202 {id, generation_id, polling_url}`. This is needed because
    OpenRouter clients POST with a ~30 s timeout while generation is 4–8 min.
- `GET /v1/3d/generations/{id}` — poll. Phase 2a: read the `requests` row with
  `kind = mesh` (via the store getter used by `admin_records_get`) → 200 completed job
  object as above (or `status:"failed"` + `error` from `error_code`/`error_message` when
  the record is an error row); unknown id → 404 `not_found`. Phase 2b: read `mesh_jobs`
  → `queued`/`in_progress` (OpenRouter poll schema), `completed` (with `unsigned_urls`,
  `usage.cost`, `expires_at` if tracked), `failed` (`error`), or 404.
- `GET /v1/3d/generations/{id}/content` — 302 with `Location: <first media_output URL>`
  (so an OpenRouter client's `redirect: 'manual'` dance works verbatim); 404 unknown id,
  410 when the record has no URL. No expiry tracking — an expired upstream signed URL is
  the source of truth (document it).

Supporting edits (no WIT change):

- `crates/shared/src/surface.rs`: add `RequestKind::Mesh => "mesh"` and
  `WireFormat::Openrouter3d => "openrouter_3d"` (+ the token round-trip test). Do **not**
  add a `Surface` variant; `/v1/models?surface=…` is unchanged (images has no surface
  either).
- `crates/ingress/src/routes.rs`: 3 new `ROUTES` rows; `billable_route` arm
  `POST /v1/3d/generations → (RequestKind::Mesh, WireFormat::Openrouter3d)`;
  `precheck_model` arm (budget-exhausted path: resolve the entry exactly like images).
  `GET` poll/content routes: billable? no — free reads, like `admin_records_get`
  (no record; requires data auth + rate limit as other GETs).
- `spec/data-shapes.md` §5 route table + requests `kind`/`wire_format` token lists + a
  `POST /v1/3d/generations` wire section mirroring the images paragraph (§5, D143 text);
  `spec/glossary.md` add **3D generation (mesh)**, tokens `mesh` / `openrouter_3d`;
  `docs/usage.md` §3 surface list + a new §6.1 "3D generation" (aimlapi models + prices,
  fal endpoints, OpenRouter alpha, the `model = entry name` rule, the long-call/timeout
  guidance, MCP `tools/call` alternative); `docs/architecture.md` route list.
- ADR (next free number, **D259**) recording: no formal 3D standard; OpenRouter 3D alpha
  is the closest; the router speaks that wire as a route shim over `mesh` media entries;
  `Surface::ThreeD` deferred. Optionally a ledger row **Q88** ("Is there a 3D generation
  standard?") answered with the same.

Pricing:

- aimlapi: Meshy 6 Image to 3D `meshy/meshy-6-image-to-3d` / `meshy/v6/image-to-3d`
  **$0.80/generation**; `magic/image-to-3d` **$0.50/generation** (live catalog [16]);
  provider reports `measures.usd` (Meshy `meta.usage.usd_spent`; Magic static $0.50 — the
  docs schema exposes only `credits_used`). Operator overrides via
  `admin_tools_set_price`.
- fal: `fal-ai/meshy/v6/image-to-3d` **$0.80/generation** (fal model page [12]); dynamic
  3D endpoints keep unknown price (`rules: []`) unless the fal sync has a price.
- OpenRouter: `tencent/hy-3d-3.6` **$1.40 text / $1.30 image** + surcharges (STL +25 %,
  PBR/face_count/extra view +50 % each) [1][2]; `usage.cost` from the completed poll body
  is authoritative → `measures.usd`.

Tests (fixtures + harness):

- `crates/shared/src/surface.rs`: token tests for `mesh`, `openrouter_3d`.
- `crates/shared/src/media.rs`: `model_glb`, `model_urls.glb`, `model_mesh`, `pbr_model`
  extraction.
- `crates/atomic-router/tests/p23_mesh.rs` (new; uses `support::script_surface(…, "media", …)`
  and the existing test-plugin `image` media entry — no test-plugin wasm change needed):
  POST happy path (args passed = request minus model, nulls dropped; response shape; record
  `kind=mesh`, `wire_format=openrouter_3d`, `attempt.kind=media`, `media_output` GLB),
  `prompt`+`image_url` both/neither → 400, bad types → 400, tool entry → 400, unknown
  model → 404, ambiguous → 400 with candidates, upstream `is_error` → 502 with code,
  timeout → 504 `details.deadline`, 413 body limit, 429 budget before dispatch, poll
  route returns the completed object then 404 for an unknown id, content route 302
  `Location`, content 410 when no URL. Add the new kind to `ui/src/lib/analytics.ts`,
  `ui/src/pages/Records.tsx`, `ui/src/lib/status.ts`.
- `provider-aimlapi` unit tests: Meshy response without `data[]` parses (GLB from
  `model_glb`/`model_urls.glb`), Magic `model_mesh`, `image_url`→`front_image_url` for
  Magic, `face_count`→`target_polycount`, usd from `meta.usage.usd_spent` and the static
  fallback, no prompt required, `output_format`≠glb → 400.
- `provider-fal` unit tests: per-entry poll budget honored (a COMPLETED after >240 s
  scripted clock), curated `mesh_generate` timeout_ms, dynamic 3D endpoint classified
  with a `timeout_ms`.
- `provider-openrouter` unit tests: submit 202 → poll completed (usage.cost → measures.usd),
  `mesh_get` free read, alpha base URL derived from `base_url`, 429/402 mapping.
- `cargo test -p atomic-router-conformance` unchanged (no contract change).

Risks:

- OpenRouter 3D is alpha, single-model, 6 days old — the wire may change; keep the mapping
  in `mesh.rs` only.
- Blocking submit (2a) breaks OpenRouter's 30 s-POST client loop; 2b (202 + job table) is
  the parity target.
- Long generations (5–15+ min) vs defaults: every 3D entry needs `timeout_ms` (≥ 900 000;
  OpenRouter 1 800 000) and fal needs the poll-budget fix, otherwise the media attempt is
  killed by `media_ms = 300 000`.
- Cost correctness: `measures.usd` only when upstream reports it, with a static table in
  provider-aimlapi for Magic; an unknown upstream model passed via MCP `tools/call` costs 0
  — either validate `model` against the table or document it.
- No artifact-expiry tracking → `GET …/content` cannot answer 410 for an expired upstream
  signed URL; document.

Effort: Step 1 ≈ 1–1.5 d; Step 2a (blocking route + poll/content over records) ≈ 1.5–2 d;
Step 2b (jobs table + background task, true 202) ≈ +2–3 d.

### If a `Surface::ThreeD` is chosen later (not now)

Delta: `wit/provider.wit` `enum surface` + `three-d` and package → `@0.4.0`;
`crates/shared/src/surface.rs` (`Surface::ThreeD`, `RequestKind`, `WireFormat`);
`crates/provider-host/src/bindings.rs:32` `surface_token` and `invoke.rs:307-314,370,401`;
every guest provider's surface maps (`provider-aimlapi/src/catalog.rs` `surface_token`/
`parse_surface`, `provider-openrouter/src/lib.rs:272-282`, test-plugin, the other 7);
`crates/routing` `plan(Surface, …)`; `crates/ingress/src/routes.rs` (`/v1/models` surface
filter) + `models.rs:33`; conformance kit; UI surface/kind lists; docs/spec/glossary.
≈ 2–3 days including 10 guest wasm rebuilds — only worth it with a real standard or ≥2
providers needing price-sorted chains and `/v1/models` rows.

## Rejected options

- **Add `Surface::ThreeD` now** — no external spec to standardise to; bumps WIT to 0.4.0
  and touches 10 guest crates, provider-host, conformance, UI for one alpha vendor; 3D
  request/result shapes are model-specific, so a surface gains nothing over media entries.
- **Router-invented 3D wire (aimlapi-style sync `{data:[{url}]}`)** — no external consumer
  exists; OpenRouter's alpha is the only published unified schema, same cost to speak.
- **Do nothing / defer** — 3D is nominally reachable via fal dynamic entries and MCP
  `tools/call`, but `/v1/images/generations` drops `image_url`, Meshy fails `image_outcome`
  (no `data`), `media_output` misses 3D URLs, fal's 240 s poll budget kills most jobs, and
  there is no uniform call for a 3D client. Step 1 alone is cheap and fixes breakage.
- **Adopt Meshy/Tripo/Rodin task API as the router wire** — vendor-specific; already
  hidden behind provider entries; no aggregator uses them as their unified shape.
- **MCP-only 3D (no HTTP route)** — model-specific JSON per endpoint, no uniform schema;
  keep MCP tool access too, but a single HTTP shape serves non-MCP clients.
- **Wait for an OpenAI 3D API** — none exists in OpenAI's API as of 2026-12-27 [17].

## Open questions

1. **Magic cost source**: aimlapi's `magic/image-to-3d` response exposes only
   `meta.usage.credits_used` (no `usd_spent`). Confirm whether credits == USD on aimlapi
   (the catalogue price is $0.50/generation); the recommendation is the static table until
   confirmed.
2. **Blocking vs async wire for v1**: is Phase 2a (200 completed object on POST; clients
   must tolerate a multi-minute POST) enough, or is Phase 2b (202 + `mesh_jobs` table +
   background task) required from the start to match OpenRouter's published contract?
3. **`Surface::ThreeD` trigger**: what condition retires the deferral — an OpenAI/vendor
   formal spec, a second provider exposing 3D models in `/v1/models`, or OpenRouter 3D GA?
4. **Budget semantics for async jobs (2b)**: hold budget at submit (OpenRouter-style
   in-flight hold) or at completion? Does a background job get its own `requests` row at
   submit (`status=running`) or only at completion?
