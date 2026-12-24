# atomic-router

**A local universal agent toolbelt: one Rust binary for inference, tools, models and skills — portable, extensible, and every provider is a WebAssembly plugin.**

[![CI](https://github.com/aimlapi/atomic-router/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/aimlapi/atomic-router/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-orange.svg?logo=rust&logoColor=white)](rust-toolchain.toml)

atomic-router is one process on your machine that every agent talks to, and that talks to
everything an agent needs. It speaks the wire formats agents already use, exposes the rest
as MCP tools, keeps your keys and usage records local, and extends by dropping in a wasm
plugin — no fork, no release, no glue service.

> **Status:** implemented (P0–P6) + contract 0.2.0 design (D147–D153) and implementation (D154–D174) — a 26-crate workspace shipping the `atomic-router`
> binary, wasm provider host and guest SDK, Switchyard translation, routing, catalog,
> ingress, MCP server, admin REST/MCP API, embedded admin UI and conformance kit
> ([`spec/implementation-plan.md`](./spec/implementation-plan.md)).

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
```

The installer detects Linux x86_64 or macOS (x86_64/arm64), downloads the release binary
and `SHA256SUMS`, verifies the checksum and installs to `$HOME/.local/bin` (override
`ATOMIC_ROUTER_INSTALL_DIR` or `ATOMIC_ROUTER_VERSION`; private forks set
`ATOMIC_ROUTER_GITHUB_TOKEN`). Then run `atomic-router`: first boot writes
`~/.atomic-router/config.toml`, `admin.token` and `router.sqlite3` and installs the eight
shipped plugins from their GitHub ids (`[plugins] default`). Build from source in the
quickstart below; user guides ship as bundled skills (read them over MCP:
`skill://router/atomic-router/SKILL.md`, `skill://router/atomic-router-plugins/SKILL.md`,
`skill://router/atomic-router-security/SKILL.md`, `skill://router/add-a-plugin/SKILL.md`).

## What is in the box

| You need | atomic-router gives you |
| --- | --- |
| **Inference** | `POST /v1/chat/completions`, `/v1/responses`, `/v1/messages` — OpenAI Chat Completions, OpenAI Responses and Anthropic Messages, translated by Switchyard — plus `/v1/embeddings`, `/v1/audio/speech`, `/v1/audio/transcriptions`, `/v1/decisions`, `/v1/images/generations` (OpenAI Images → catalog media entry), `/v1/realtime` (WebSocket) and `/v1/models` (`?include=pricing,aliases` adds effective input/output prices and alias names). Same-name models form a price-sorted fallback chain. |
| **MCP tools** | Streamable HTTP MCP at `http://127.0.0.1:8788/mcp`: opaque tools and media entries appear as MCP tools, `search_tool` discovers them over SQLite FTS5 with their `price` and `sort_price`, the 19 `admin_*` tools manage the router, and skills ride the MCP Skills extension. |
| **Models** | Chat, embedding, decision, audio, realtime and media models travel with plugins; every model and tool has operator-editable prices, cost computation and request records (list/enable `?include=pricing`). |
| **Skills** | Agent Skills (`SKILL.md`) served to agents: four bundled router skills (`atomic-router`, `atomic-router-plugins`, `atomic-router-security`, `add-a-plugin`; ≤ 40 KiB, offline), plus plugin-bundled skills (`jobs`, `hirebase`, `monid`, `atomic-mail`). |
| **Prompt injection** | Every chat request gets a short router instruction prepended as the first system message — it names the MCP endpoint, the bundled skills and `search_tool`, and is configurable or disableable under `[system_prompt]` in `config.toml` (D129). `[tools] merge = "matching"` (default since D147) merges only entries whose name/tag words match the request and caps the merge at `merge_max = 64` entries; `all` merges every entry (also capped), `off` adds none (D140, D147). Under the old uncapped `all`, 10 entries measured ~18.4 KB JSON / ~5,441 prompt tokens; with dynamic catalogs (monid 5,202 entries) the cap keeps the merge to tens of KB and `prompt_breakdown.merged_tools` reports it. |
| **Cost visibility & controls** | `[limits] budget_usd` + `budget_period` (`day`/`month`/`total`, 0 = unlimited) returns 429 `budget_exceeded` before upstream spend; `/metrics` and `admin_records_list` expose remaining budget; records filter by model, alias, plugin, kind and status, return counts grouped by model/alias/plugin and export CSV (`?format=csv` or `Accept: text/csv`); record detail shows the estimated prompt breakdown (router instruction / merged tools / client) (D140, D141). |
| **Admin UI + API** | An embedded SolidJS + Tailwind v4 SPA on `http://127.0.0.1:8789/` with all 19 admin operations as pages, the same operations as REST `/api/v1/admin` and MCP `admin_*` tools, and an MCP admin plane. |

Three loopback listeners, one SQLite database, one Wasmtime host. Data and MCP accept any
key or none; only the admin REST API needs the bearer token from
`<managed_dir>/admin.token` (default `~/.atomic-router/admin.token`; rotate it live with
`atomic-router rotate-admin-token`). Anything that can reach `/mcp` can call all
`admin_*` tools — `admin_settings_list {"reveal":true}` returns plaintext keys only with
the admin bearer on the request or `[mcp] reveal_secrets = true`. The state files
(`router.sqlite3`, `-wal`, `-shm`, `admin.token`) are mode 0600. Every listener answers
`/healthz` and `/readyz`; the admin listener serves `/metrics`. Opt-in data-plane
`[auth] data_tokens`, `[limits] rate_limit_rpm`, `[limits] budget_usd`/`budget_period`,
`[tools] merge`, `[cors] allowed_origins` and `[mcp] allowed_hosts` are in `config.toml`; see
[`docs/self-hosting.md`](./docs/self-hosting.md).

Aliases are routing metadata: `GET /v1/models` lists canonical names only unless
`?include=aliases` is passed (`aliases: [...]` per model). `GET /v1/models?include=pricing`
adds each model's effective input/output price per million tokens. A plugin instance is
keyed by its source id — reinstalling the same key with a new `api_key` replaces the old
key (settings not named in the install map are kept); two keys for one provider need two
local `.wasm` copies with distinct file names, whose same-name models join the fallback
chain and whose `plugin_id` appears on every attempt record (D141).

## Quickstart

Fast path: run the one-liner `install.sh` above, start `atomic-router`, and set plugin keys
with `admin_settings_set` or the admin UI. Building from source:

Prerequisites: [Rust via rustup](https://rustup.rs) — the repo pins `1.100.1` in
[`rust-toolchain.toml`](./rust-toolchain.toml) — and the wasm target.

```sh
rustup target add wasm32-wasip2

# 1. Build the router and a provider plugin (aimlapi covers every surface)
cargo build --release -p atomic-router
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-aimlapi

# 2. Boot it — first boot writes ~/.atomic-router/config.toml, admin.token and router.sqlite3
./target/release/atomic-router
```

In a second terminal, install the plugin and hand it your key (the response carries the
plugin `id`):

```sh
TOKEN=$(cat ~/.atomic-router/admin.token)
curl -sS -X POST http://127.0.0.1:8789/api/v1/admin/plugins \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d "{\"source\":\"$PWD/target/wasm32-wasip2/release/atomic_router_provider_aimlapi.wasm\",\"settings\":{\"api_key\":\"$AIMLAPI_API_KEY\"}}"

curl -s http://127.0.0.1:8787/v1/models
```

Point an agent at the router — nothing router-specific is required of it:

- **Anthropic clients / Claude Code**: base URL `http://127.0.0.1:8787`, e.g.
  `ANTHROPIC_BASE_URL=http://127.0.0.1:8787 ANTHROPIC_AUTH_TOKEN=local claude`.
- **OpenAI-compatible clients**: base URL `http://127.0.0.1:8787/v1`, any API key.
- **MCP clients**: add `http://127.0.0.1:8788/mcp` as a Streamable HTTP MCP server (any key
  or none). Raw HTTP clients must send `Accept: application/json, text/event-stream` on
  every `POST /mcp` (Streamable HTTP spec, enforced by `rmcp`); without both media types
  the server answers HTTP 406 `Not Acceptable: Client must accept both application/json and
  text/event-stream` (a `GET /mcp` stream needs `Accept: text/event-stream`).
- **Admin UI**: open `http://127.0.0.1:8789/` and paste the token from
  `~/.atomic-router/admin.token`.
- **Skills**: `skills/list` on the MCP plane lists the four router-bundled skills and any
  plugin-bundled skills (`jobs`, `hirebase`, `monid`, `atomic-mail`).

Ports and paths live in `~/.atomic-router/config.toml` (defaults in
[`config/default.toml`](./config/default.toml)); pass `--config <path>` to use another boot
file. `atomic-router rotate-admin-token` rewrites `admin.token` (0600) and invalidates
the old token immediately; systemd/Dockerfile/backup examples are in
[`docs/self-hosting.md`](./docs/self-hosting.md).

## Plugins

Every provider is one sandboxed WebAssembly component typed by the WIT contract
`atomic-router:provider@0.2.0` ([`wit/provider.wit`](./wit/provider.wit)). A plugin carries
its connector, models, tools, media entries, skills, prices, settings, declared dependencies
and outbound host allowlist. **Catalogs are dynamic by default** (D147): a plugin's `sync()`
pulls the provider's live list into a `/data` snapshot and `describe()` exposes it, so a new
model or tool on an existing surface needs no new plugin version. Eight ship in this repo:

| Plugin | Crate | Surfaces / catalog |
| --- | --- | --- |
| aimlapi | `crates/provider-aimlapi` | chat, embedding, decision, audio, realtime, tools/media; dynamic catalog (1,511 rows / 793 ids → 448 models + 979 Agent Tools) |
| openrouter | `crates/provider-openrouter` | chat, embedding; dynamic 489 chat + 43 embedding models with pricing |
| fal | `crates/provider-fal` | media; the whole 1,500-endpoint catalog (curated endpoints skipped) + the 8 curated entries + `fal_schema` |
| monid | `crates/provider-monid` | tools; 8 static + 5,202-endpoint dynamic catalog + `monid` skill |
| hirebase | `crates/provider-hirebase` | tools (16 static) + `hirebase` skill |
| atomic-mail | `crates/provider-atomic-mail` | the hosted Atomic Mail MCP's 14 `mail_*` tools (dynamic) + `atomic-mail` skill |
| jev | `crates/provider-jev` | decision (TypeSafe System One: `noul`/`choice`/`score`/`box`), dynamic models |
| jobs | `crates/provider-jobs` | six `jobs_*` workflow tools + `jobs` skill; depends on `hirebase`, `atomic-mail`, `jev` |

Plugins compose: a plugin lists other plugins in `descriptor.dependencies` and calls their
entries or models through the host `call-plugin` import (D148); a **combo plugin** like
`jobs` owns the workflow while its dependencies keep their own settings and keys. Install a
plugin from a local `.wasm` file (`/abs/path/module.wasm`, for developing your own) or a
GitHub release asset (`github:org/repo:tag:asset`); the default config installs the eight
shipped plugins by GitHub id at boot. Read or edit settings with `admin_settings_set` or
the install `settings` map; secrets stay in the local SQLite database and are masked in
admin responses. Keys and credentials each workflow needs are tracked in
[`docs/keys-needed.md`](./docs/keys-needed.md).

The `jobs` combo chains Hirebase job data, Atomic Mail and Jev: interview → profile →
anti-slop resume → estimate → search → match → contacts → confirmed send. Another plugin is
a dropped-in `.wasm`, not a PR to this repo.

## Media and creative

The fal plugin (`crates/provider-fal`, D126, D147) is media-only: the eight curated `media`
entries below (invoked through MCP `tools/call`, or `POST /v1/images/generations` for
images) with static per-call price estimates, plus the full 1,500-endpoint catalog synced
from `api.fal.ai/v1/models` as `fal_<endpoint>` media entries with unknown price
(`rules: []`), fal.ai pricing prose in the description when available, and a `fal_schema`
helper for per-endpoint input schemas. Settings `api_base_url` (default
`https://api.fal.ai`) and `fal_base_url` (default `https://fal.ai`) point the listing and
schema/pricing calls at overrides; hosts are `queue.fal.run`, `api.fal.ai`, `fal.ai`. The effective
`price` and `sort_price` are in `search_tool`, `admin_tools_search` and the admin UI Tools
page; operator overrides work like any entry:

| fal entry | What it does | Estimate / call |
| --- | --- | --- |
| `image_generate` | Text → image (`fal-ai/flux/schnell`), `prompt`; `image_size`, `num_images` (1..4) | $0.003 (1 MP minimum) |
| `image_edit` | Text + `image_url` → edited image (`ideogram/v4.6/edit`) | $0.06 |
| `video_generate` | Text → video, polls the queue (`fal-ai/pixverse/v6/text-to-video`); on timeout call `video_get` with the id | $0.225 (5 s, 720p, no audio) |
| `video_get` | Free read of a queued video job by `id` | free |
| `audio_tts` | Text → speech (`heygen/heygen-voice/turbo`) | $0.004 (1,000 chars) |
| `audio_stt` | Audio URL → text (`fal-ai/cohere-transcribe`) | $0.004167 (60 s clip) |
| `upscale` | Image URL → upscaled image (`fal-ai/esrgan`) | $0.000575 |
| `background_remove` | Image URL → background removed (`fal-ai/imageutils/rembg`) | $0.000575 |

`POST /v1/images/generations` accepts the OpenAI Images shape
`{"model": "image_generate", "prompt": "…", "n": 1, "size": "1024x1024", "response_format": "url"}`
and maps it onto the catalog media entry named by `model` (registered `mcp_name` or unique
declared name, e.g. `image_generate`; one lazy catalog refresh on a miss):
`n` → `n`/`num_images` (whichever the entry schema declares, bounded by its schema `maximum` when present; default 10 for `n` / 4 for `num_images`), `size` → `image_size`
`{width, height}`, `response_format` must be `url`. It returns `{"created": <unix s>,
"data": [{"url": "…"}]}` and records an `image` request (kind `image`, wire format
`openai_images`) with the same `media` attempt row and cost as a `tools/call`. An unknown
name → 404 `unknown_model`; a tool (non-media) entry or bad field → 400 `invalid_request`.
The returned media URLs/metadata (up to 8 items, URL ≤ 2,048 chars) are stored on the
request record as `media_output` for media invocations and shown with a link/preview in
the admin UI record detail; prompts and the rest of the provider response are not stored.
`/v1/models` lists standardized-surface models only, so a fal-only install returns `[]` —
discover media through `search_tool` (or the admin Tools page).

```sh
curl -sS http://127.0.0.1:8787/v1/images/generations \
  -H 'Content-Type: application/json' \
  -d '{"model":"image_generate","prompt":"a red bicycle on a white background","size":"1024x1024"}'
```

## Request examples

One curl per chat wire format (`<model>` is a canonical name from `GET /v1/models` —
`/v1/responses` takes `input`, a string or an array of input items, and never `messages`):

```sh
# OpenAI Chat Completions
curl -sS http://127.0.0.1:8787/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"<model>","messages":[{"role":"user","content":"Say hi"}],"max_tokens":16}'

# OpenAI Responses — `input` (string or array), not `messages`
curl -sS http://127.0.0.1:8787/v1/responses \
  -H 'Content-Type: application/json' \
  -d '{"model":"<model>","input":"Say hi","max_output_tokens":16}'

# Anthropic Messages
curl -sS http://127.0.0.1:8787/v1/messages \
  -H 'Content-Type: application/json' \
  -H 'anthropic-version: 2023-06-01' \
  -d '{"model":"<model>","max_tokens":16,"messages":[{"role":"user","content":"Say hi"}]}'
```

A chat-shaped body (`messages`) sent to `/v1/responses` fails locally with 400
`invalid_request` naming `input` and suggesting `/v1/chat/completions` instead of an
opaque upstream 400 (D143).

## Admin UI

![atomic-router admin UI](./docs/assets/admin-ui.png)

The binary embeds a SolidJS + Tailwind v4 SPA on the admin listener
(`http://127.0.0.1:8789/`), served next to the admin REST API. Every admin operation is a
page: overview, plugins (install, detail, refresh, remove), models and prices, tools and
media search, settings (masked secrets, reveal), aliases, records and record detail with
attempts. Static assets need no token; sign in with the token from
`<managed_dir>/admin.token` (default `~/.atomic-router/admin.token`). Unknown `/api/...`
paths stay JSON 404/405 and are never swallowed by the SPA fallback.

The SPA source is [`ui/`](./ui/README.md) (SolidJS + Vite + TypeScript + Tailwind v4); its
build output `ui/dist` is committed and embedded at compile time by `crates/admin-ui`
(`include_dir!`, D131), so Rust builds need no Node. After changing `ui/src`, rebuild and
commit source and dist together:

```sh
cd ui && npm ci && npm run build && npm run typecheck
```

## Architecture at a glance

| Listener | Default | What it serves |
| --- | --- | --- |
| data plane | `127.0.0.1:8787` | Standardized APIs: `/v1/chat/completions`, `/v1/responses`, `/v1/messages`, `/v1/embeddings`, `/v1/audio/*`, `/v1/decisions`, `/v1/images/generations`, `/v1/realtime`, `/v1/models`; `/healthz`, `/readyz`. |
| MCP plane | `127.0.0.1:8788` | Streamable HTTP at `/mcp` (revision 2026-07-28): opaque tools and media, `search_tool`, `admin_*` tools, skills, `instructions`; Host allowlist; `/healthz`, `/readyz`. |
| admin plane | `127.0.0.1:8789` | REST `/api/v1/admin/*` (bearer token) + the embedded admin UI; `/healthz`, `/readyz`, `/metrics`. |

Inside: **standardized APIs first**, and whatever has no spec is an **MCP tool**; a
**transparent pipe** (no policy rewriting, unknown top-level fields survive in
`extensions`, catalog tools merge into chat `tools`, the router instruction is prepended);
one **SQLite** store for plugins, settings, models, entries, skills, aliases, records and
the FTS5 index; one **Wasmtime** host with default-deny WASI, host allowlists, CPU budget
and memory limits. Provider keys never leave the machine except to the provider being
called; prompts and responses are not stored in records — media invocations store only
their output URLs/metadata (`media_output`, D143).

Start here: [`docs/vision.md`](./docs/vision.md) · [`docs/architecture.md`](./docs/architecture.md) ·
[`spec/README.md`](./spec/README.md) (layers L0–L4, flows and diagrams) ·
[`spec/provider-contract.md`](./spec/provider-contract.md) ·
[`spec/data-shapes.md`](./spec/data-shapes.md) ·
[`spec/security.md`](./spec/security.md) ·
[`docs/decisions.md`](./docs/decisions.md) (the ADR log, D1–D178).

## Write your own plugin

A plugin is a wasm component that implements one WIT world: `describe`, an optional
one-time `install` hook, `sync` (the dynamic-catalog pull; dynamic by default — persist a
JSON snapshot in `/data` and return it from `describe`), and one generic `invoke` covering
every surface. Its descriptor declares models, tools, media entries, skills, settings,
dependencies (other plugins callable through `call-plugin`) and the exact hosts it may
reach; HTTP and WebSocket calls go through host calls checked against that allowlist.

In Rust, depend on `atomic-router-provider-sdk` (it re-exports the bindings), implement the
guest trait and export the component — see [`crates/provider-openrouter`](./crates/provider-openrouter)
and the reference [`crates/test-plugin`](./crates/test-plugin):

```sh
cargo build --release --target wasm32-wasip2 -p my-provider
cargo run -p atomic-router-conformance -- target/wasm32-wasip2/release/my_provider.wasm
```

Do not use `cargo component build`: plain `cargo build --target wasm32-wasip2` uses rustc's
bundled `wasm-component-ld` and produces the component (D112). Install the result through
`POST /api/v1/admin/plugins` as in the quickstart. The complete walkthrough is the agent
skill [`skills/add-a-plugin/SKILL.md`](./skills/add-a-plugin/SKILL.md); the contract is
[`spec/provider-contract.md`](./spec/provider-contract.md) and [`wit/provider.wit`](./wit/provider.wit).

## Built for agents

- [`AGENTS.md`](./AGENTS.md) — always-on rules for coding agents in this repo:
  non-negotiables, map of the docs, the exact verification sequence.
- [`llms.txt`](./llms.txt) — a compact, LLM-friendly index of every document here.
- [`skills/`](./skills/) — the four router-bundled skills (`atomic-router`,
  `atomic-router-plugins`, `atomic-router-security`, `add-a-plugin`) the router also serves
  over MCP (`skill://router/<name>/SKILL.md`). `skills/list` shows canonical
  `skill://<owner>/<skill>/SKILL.md` URIs; `skill://<skill>/SKILL.md` also resolves when one
  owner has that skill, and `tools/call` accepts the registered `mcp_name` or an
  unambiguous declared tool name (D137).
- Every chat request carries the injected router instruction, and the MCP server advertises
  `instructions` plus skills so a connected agent can discover the router on its own.

## Contributing

Issues and pull requests are welcome. [`CONTRIBUTING.md`](./CONTRIBUTING.md) covers dev
setup, the verification sequence and the change flow (ADR append-only, docs and spec stay
true, gap ledger). Ideas and questions go to
[Discussions](https://github.com/aimlapi/atomic-router/discussions); bugs use the issue
forms. Report vulnerabilities privately per [`SECURITY.md`](./SECURITY.md). By
participating you agree to the [`CODE_OF_CONDUCT.md`](./CODE_OF_CONDUCT.md). Need a hand?
See [`SUPPORT.md`](./SUPPORT.md).

## License

Licensed under the [Apache License, Version 2.0](./LICENSE).
