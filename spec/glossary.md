# Glossary — the code's names

One word, one meaning, at every layer (D54). A word in *italics* is an obsolete name seen in
early ADRs (which are append-only).

| Term | Meaning |
| --- | --- |
| **Provider** | The upstream service (OpenAI, Anthropic, a media API, a tool service). |
| **Provider module** = **plugin** | The WebAssembly component that carries one provider's connector, models, tools, skills and prices. The only extension point (D23). *Provider* is not a synonym. |
| **Surface** | A class of agent need: `chat`, `realtime`, `decision`, `audio_tts`, `audio_stt`, `embedding` (standardized) and the opaque entry kinds `tool`, `media`. Canonical token everywhere (SQLite, JSON, schema names); WIT enum variants are kebab-case (`audio-tts`, `audio-stt`) and map mechanically to snake_case (D95). |
| **Standardized surface** | A surface whose API follows an external spec exactly: OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, OpenAI Realtime, Typesafe Decisions API, OpenAI audio, OpenAI embeddings, the `/v1/images/generations` OpenAI Images shim over a media entry (D143), the `/v1/models` listing. |
| **Opaque entry** | A tool or media model with no external spec: its manifest is the MCP tool definition, its call is single-in → single-out (D26, D30, D66). |
| **Wire format** | An API shape a client speaks natively: `openai_chat`, `openai_responses`, `anthropic_messages` (chat); `openai_realtime`; `openai_audio`; `openai_embeddings`; `decisions`; `openai_images`; `mcp`. Bedrock Converse is supported by Switchyard but not routed in v1 (D76). |
| **Normalized model** | The router-owned JSON request/event/response schema that `translation` decodes a wire format into and encodes back from (`spec/provider-contract.md`). Switchyard's Rust types stay inside `translation` (D75). |
| **System-prompt injection** | The configured router instruction (`[system_prompt]`, `inject_system_prompt`, D129) that `ingress` prepends as the first `role: system` message of every normalized chat request; idempotent, chat only. |
| **Catalog tool merge** | Adding catalog entries as chat `tools` (`merge_catalog_tools_with_mode`, D88, D140): `[tools] merge = "all"` (default), `"matching"` (entry tag or plugin-local-name word matches a client message word) or `"off"` (none). |
| **Prompt breakdown** | The estimated token split stored on chat request records (`prompt_tokens_router`, `prompt_tokens_merged_tools`, `prompt_tokens_client`; `ceil(serialized JSON chars / 4)`, D140) — estimates, not upstream tokenizer counts. |
| **Spend budget** | `[limits] budget_usd` per `budget_period` (`day`/`month` UTC or `total`, 0 = unlimited; D141); enforced in `ingress` before upstream, exceeding it → 429 `budget_exceeded`. |
| **Descriptor** | What a module returns from `describe()`: models, entries, skills, settings, hosts (D57). |
| **Manifest** | An opaque entry's MCP tool definition fragment: `name` (plugin-local), `description`, `input_schema`, `output_schema?`, `tags`, `price`. Its **registered MCP name** is the composite tool name (D64). |
| **Model name** (canonical) | The bare name clients ask for (`claude-sonnet-5.5`), after aliases; `/v1/models` lists these (D14, D72). |
| **Declared name** | The model name a plugin puts in its descriptor, before aliases. |
| **Alias** | A single-step rename `alias → target` applied before catalog lookup (D72); routing metadata, listed in `/v1/models` only with `?include=aliases` (D141). |
| **Fallback chain** | The price-sorted list of targets that serve one canonical model name for a surface (`routing.plan(surface, model_name)`, D18, D56, D62, D91). |
| **Target** | One element of a chain: `(plugin_id, plugin_key, surface, declared_name, sort_price)` (D91). |
| **Commit point** | The first response event written to the client; before it, failures fail over; after it, they are in-protocol errors (D56). |
| **Request record** | One `requests` row per client operation that reaches a provider or runs a catalog tool, with `request_attempts` rows per attempt (D68); chat rows carry the prompt breakdown, budget rejections are 0-attempt 429 `budget_exceeded` rows, media invocations carry `media_output` (D140, D141, D143). |
| **Media output** | `requests.media_output`: the JSON array of media URLs/metadata returned by a media invocation (MCP `tools/call` on a media entry, `POST /v1/images/generations`, media entries in the chat tool loop; up to 8 items, URL ≤ 2,048 chars), shown in the admin UI record detail (D143). |
| **Request id** | `requests.id`, UUIDv7, also the `X-Request-Id` response header (D54, D68). |
| **Setting** | A value a module declares (`string`, `secret`, `bool`, `number`, `url`) and reads with the host `get-setting` call; secret settings are API keys (D73). |
| **Managed directory** | `~/.atomic-router` — config, database, admin token, plugin modules, plugin data dirs, reserved `models/` (empty in v1) (D71). |
| **Plugin data directory** | `plugins/<slug>/data/`, the single WASI preopen (`/data`) a module sees (D48, D57). |
| **Slug** | Directory-safe plugin key: `github_<org>_<repo>__<asset>` or `local_<stem>` (D77). |
| **Entry** (opaque) | A tool or media model row in `entries`, addressed by its registered MCP name; invoked with `entry = manifest.name` (D90). |
| **Admin operation** | One of the 19 annotated Rust functions that generate an `/api/v1/admin` route and an `admin_*` MCP tool (D37, D63). |
| **Admin UI** | The embedded SolidJS + Tailwind SPA (`ui/dist`, crate `atomic-router-admin-ui`) served on the admin listener outside `/api/v1/admin`; covers all 19 admin operations (D131, D132). |
| **Router error** | The closed `RouterError` kinds (`code` = kind, provider errors excepted) and per-listener envelopes (D67, D81). |
| **WIT** | WebAssembly Interface Types — the component-model interface definition language the provider contract is written in (D57). |
| **WASI** | WebAssembly System Interface — capability-based host APIs; default-deny, one filesystem preopen (`/data`), outbound HTTP only via the host `http-fetch` call (D31, D57, D85). |
| **FTS5 / BM25** | SQLite's full-text virtual table and its ranking function; the whole of v1 `search_tool` (D70). |
| **SEP-2640** | The MCP Skills extension (`io.modelcontextprotocol/skills`): `skills/list`, `skills/get`, `resources/read` on `skill://…` URIs (D41). |
| **Hook (`install`)** | The module export called once after install, before the plugin is active (D48, D57, D77). |
| **GPT-Live** | The realtime family (formerly *Grok Live* in D26/D38) adapted by a module into OpenAI Realtime (D42, D44, D54). |
| **Hirebase plugin** | The `hirebase` tool provider module (`crates/provider-hirebase`, D130): fifteen `hirebase_*` opaque tools over Hirebase (`https://api.hirebase.org`) plus the bundled `jobs` skill. |
| **Jobs API** | The job-hunt workflow: the bundled `jobs` skill (`skill://<owner>/jobs/SKILL.md`, D130) chaining the Hirebase tools — interview → profile → resume → estimate → search → match → tailor → application package. Supersedes the `jobs` provider module of D128. Not a standard surface, not a provider name. |
| **Catalog** | Not a resource noun: the models and tools lists derived from descriptors (D54). |
| **Keys** | Not a resource noun: settings of kind `secret` (D54). |
