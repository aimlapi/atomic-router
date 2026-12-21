# aimlapi as the domain source: what the five surfaces mean

*2026-12-21*

## Question

The brief lists "LLMs, tools, media models, real-time models, decision models". What are
these, concretely? The person pointed at the aimlapi repo
(`~/Documents/projects/aimlapi/aimlapi`) — the model of the world is already there in
production.

## Findings

### Decision models — System One judges

- A decision model answers **typed questions** about a `state` with calibrated probabilities.
  Wire: `state` (JSON object) + `questions` → an answer with `type: "choice"`, `choice` (an
  option key), `confidence` (0–1), `probabilities`. Served at `POST /v1/decisions` (aliases
  `/decisions`, `/v1/systemone`, `/systemone`; endpoint `internal/decisions`).
- **Routers judge with them** (ADR 0014, `aimlapi/dynamic-router`): the caller builds the route
  table in the request — `router.decision_model`, `router.buckets` (1–10 × `{name, when,
  models}`), `default_bucket`, `min_confidence`, `force_bucket`, `ladder`. The decision model
  is asked one `choice` question whose options are the buckets (by name, described by
  `when`); the request runs on the first model of the chosen bucket that can take it.
  `models: []` ends the request at the decision (`routed: false`, the answer itself is
  returned). Presets of the same engine: `typesafe/jev-router`, `liquid/d1-router`.
- Per decision model: a **measured deadline** (Jev 1.5 s, 3 s with images; d1.x 3 s), a
  **breaker** per model, image limits. The judgement is charged at the decision model's card
  price with `client` = the router. Receipt `meta.router`: `{id, routed, bucket,
  spilled_from?, reason, decision_model?, choice?, confidence?, judgement?}`.
- Served by `typesafe` (Jev), `liquid` (d1.1, d1-ultra, d1.2, d1.2-ultra), `openrouter`,
  `scaledown`, and OpenAI's Decisions shape for `openai/gpt-6-luna` — a different wire, never
  a System One judge.
- The same `router` object routes media: `openai/image-generations`, `openai/image-editing`,
  `internal/video-generations/submit`.

### Tools — Agent Tools: catalog + run

- Its own service (`backend/apps/tools/gateway`, own DB).
- Routes: `GET /v1/tools`, `POST /v1/tools/search`, `GET /v1/tools/:id`,
  `GET /v1/tools/:id/definition`; `POST /v1/tools/run`, `GET /v1/tools/runs`,
  `GET /v1/tools/runs/:id`, `POST /v1/tools/runs/:id/stop`, `POST /v1/tools/runs/:id/feedback`.
- Manifest (ADR 0010): `id`, `name` (function-calling name: `[a-z0-9_]`, ≤ 64, unique),
  `description`, `input_schema` (one flat JSON Schema 2020-12), `output_schema?`,
  `annotations` (MCP hints), `execution {mode: sync|async, stoppable, typical_ms?}`,
  `pricing`, `trust`. Definitions are exported per function-calling dialect (OpenAI Chat,
  OpenAI Responses, Anthropic, Gemini, MCP).
- ADR 0013 (2026-10-01): the integration path — tools as a service beside models vs inside
  the model call (server loop model → tool → model) — was **not chosen** yet.

### Realtime — live models on WebSockets

- ADRs 0017–0019: its own `realtime` bounded context. **No unified protocol in v1**: each
  family is relayed in its own protocol at the path its official SDK derives — OpenAI Realtime
  (`GET /v1/realtime?model=`), GPT-Live (`GET /v1/live/sessions`), Gemini Live
  (`/ws/google.ai.generativelanguage.{v1beta,v1alpha}.GenerativeService.BidiGenerateContent`).
- `GET /v1/realtime/models`, `POST /v1/realtime/client_secrets`; admission before the 101;
  per-session key, credit holds, leases.

### Media — endpoint families, sync or async

From `ENDPOINT_PATH_MAP` (`backend/libs/core/v1/src/api/endpoints/index.const.ts`):

| Surface | Paths |
| --- | --- |
| images | `POST /v1/images/generations` (+ `GET /v1/images/generations/:id`), `POST /v1/images/edits` |
| video | `POST /v2/video/generations` submit → `GET /v2/video/generations?id=` retrieve; `POST /v2/video/masks` |
| audio | `POST /v2/generate/audio` (+ retrieve, preprocess) |
| speech | `POST /v1/tts` / `POST /v1/audio/speech`; `POST /v1/stt/create` → `GET /v1/stt/:id` |
| other | `POST /v1/embeddings`, `POST /v1/ocr`, `POST /v1/batches`, `POST /v1/completions` |

### LLM chat formats (for completeness)

`POST /v1/chat/completions`, `POST /v1/responses` (+ `GET /v1/responses/:id`),
`POST /v1/messages`; model ids are `<vendor>/<slug>` (`openai/gpt-6-luna`,
`aimlapi/dynamic-router`, `typesafe/jev`).

## What it means for atomic-router

- **Decision models** are both a client surface (`/v1/decisions`) and the judge of routing
  (D11): a System One choice question over the policy's buckets; confidence floor and default
  bucket on low confidence or failure. *(D17: in atomic-router they are a surface only — the
  router does not use them to route.)*
- **Tools** are a catalog + run surface with a manifest (D12); whether atomic-router hosts
  runs the way aimlapi's tools service does is still open (Q23).
- **Media** are endpoint families with sync or submit → retrieve shapes (D12); **realtime**
  is provider-native WebSocket relay at SDK-derived paths (D12).
- Every surface is a route family with a wire shape and a sync/async contract — the router is
  not a chat proxy with extras.

## Sources

- `~/Documents/projects/aimlapi/aimlapi/docs/architecture/decisions/0012-synthetic-models-jev-router.md`
- `.../0014-dynamic-router.md` (buckets, decision routing, media, receipts)
- `.../0010-tool-manifest-and-run-result.md`, `0013-tools-pilot-owner-decisions.md` (tools)
- `.../0017-realtime-service-boundary.md`, `0019-realtime-surfaces-and-session-policy.md`
- `.../backend/libs/core/v1/src/api/endpoints/index.const.ts` (endpoint path map)
- `.../.claude/skills/add-decision-model/SKILL.md`
