---
name: atomic-router
description: Use the local atomic-router for LLM chat, realtime, decisions, audio, embeddings and MCP tools; find models and tools, call the admin API, and discover router skills.
---

# atomic-router

A local router on `127.0.0.1` with three listeners (defaults): data plane `:8787`,
MCP Streamable HTTP `:8788/mcp`, admin REST `:8789/api/v1/admin`. No API key is
required on the data or MCP plane; the admin REST plane needs
`Authorization: Bearer <token>` from `<managed_dir>/admin.token` (default
`~/.atomic-router/admin.token`).

## Models (standardized APIs)

1. `GET /v1/models` lists the canonical model names of every standardized surface
   (chat, realtime, decision, audio, embedding) — OpenAI shape, or Anthropic shape when
   `anthropic-version` or `x-api-key` is present.
2. Pick a model name and call its surface:
   - chat: `POST /v1/chat/completions` (OpenAI Chat), `POST /v1/responses` (OpenAI
     Responses), `POST /v1/messages` (Anthropic Messages)
   - embeddings: `POST /v1/embeddings`
   - audio: `POST /v1/audio/speech` (TTS), `POST /v1/audio/transcriptions` (STT, multipart)
   - decisions: `POST /v1/decisions`
   - realtime: `GET /v1/realtime?model=<name>` (WebSocket, OpenAI Realtime events)
   The router picks the cheapest matching provider, fails over before the first response
   event, and returns every response with an `X-Request-Id` header.

## Tools and media (MCP)

Opaque tools and media entries are MCP tools, not `/v1/models` rows:
- `search_tool` with `{"query": "..."}` (optional `limit`, 1..50) searches the catalog;
  `results[].name` is the registered tool name to pass to `tools/call`.
- `tools/call` with `{"name": "<registered name>", "arguments": {...}}` runs the entry.
- `tools/list` lists all catalog tools plus `search_tool` and the 19 `admin_*` tools.

## Skills

The router serves Agent Skills over the MCP Skills extension: `skills/list` lists every
skill as `skill://<owner>/<skill>/SKILL.md`, `skills/get` takes that URI and returns the
manifest, and `resources/read` on the same URI returns the file text. Provider plugins
bring their own skills under `skill://<plugin-slug>/<skill>/SKILL.md`.

Read `add-a-plugin` when you need to build or install a provider module.

## Admin

There are 19 admin operations, available both as REST under `/api/v1/admin` (bearer
token) and as MCP `admin_*` tools (no token) with the same JSON bodies and responses:
`admin_plugins_list`, `admin_plugins_get`, `admin_plugins_install`,
`admin_plugins_remove`, `admin_plugins_refresh`; `admin_settings_list`,
`admin_settings_set`; `admin_aliases_list`, `admin_aliases_set`, `admin_aliases_remove`;
`admin_models_list`, `admin_models_set_price`, `admin_models_reset_price`;
`admin_tools_list`, `admin_tools_search`, `admin_tools_set_price`,
`admin_tools_reset_price`; `admin_records_list`, `admin_records_get`. Lists are
`{"items": [...]}`; errors are `{"error": {"code", "message", "details"?}}`; secret
setting values are masked unless `reveal=true`.
