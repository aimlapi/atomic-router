<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner/banner-readme.dark.png">
    <img src="docs/assets/banner/banner-readme.light.png" alt="atomic-router — one local router for every agent" width="1200" height="320">
  </picture>
  <h1 align="center">atomic-router</h1>
  <p align="center"><strong>One local Rust binary that every agent talks to — and that talks to everything an agent needs.</strong></p>
  <p align="center">
    <a href="https://github.com/aimlapi/atomic-router/actions/workflows/ci.yml"><img src="https://github.com/aimlapi/atomic-router/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
    <a href="https://github.com/aimlapi/atomic-router/releases/latest"><img src="https://img.shields.io/github/v/release/aimlapi/atomic-router" alt="Release"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
    <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-1.100.1-orange.svg?logo=rust&logoColor=white" alt="Rust 1.100.1"></a>
    <a href="https://github.com/aimlapi/atomic-router/releases"><img src="https://img.shields.io/github/downloads/aimlapi/atomic-router/total" alt="Downloads"></a>
    <a href="https://github.com/aimlapi/atomic-router/discussions"><img src="https://img.shields.io/github/discussions/aimlapi/atomic-router" alt="Discussions"></a>
  </p>
</p>

OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, embeddings, audio, decisions, images and realtime — plus one MCP endpoint with tools, media, admin ops and skills. Every provider is served by a sandboxed WebAssembly plugin — from the plugin registry or a local file — and host-managed OAuth connects accounts without handing keys to plugins. Keys and usage records stay on your machine.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
```

Detects Linux x86_64 or macOS (x86_64/arm64), verifies `SHA256SUMS`, installs to `~/.local/bin` and sets up a per-config login service that runs now and at every login. First boot writes `~/.atomic-router/{config.toml,admin.token,router.sqlite3}`, installs the `aimlapi` provider plugin and seeds the default plugin registry `github:aimlapi/atomic-router-plugins`. Install flags, private forks, service units and the `curl | sh` caveat → [`docs/self-hosting.md`](docs/self-hosting.md#install-and-private-forks).

## 60-second quickstart

1. **Check it is running** — `atomic-router service status` prints the live URLs (or run `atomic-router` in the foreground).
2. **Open the admin UI** at `http://127.0.0.1:8789/` and paste the token from `~/.atomic-router/admin.token` — the Connect page has one tab per client (Claude Code, Codex, Cursor, OpenCode, Hermes, Pi, Freehand, OpenAI SDK, MCP client).
3. **Point a client at it** — base URL `http://127.0.0.1:8787` (`/v1` for OpenAI-style clients, `ANTHROPIC_BASE_URL=http://127.0.0.1:8787` for Anthropic), MCP `http://127.0.0.1:8788/mcp`; any key is accepted unless you set `[auth] data_tokens`.
4. **Add a provider key** — Admin UI → Plugins → the plugin → Settings → set `api_key`; the dynamic catalog syncs in the background. More providers (openrouter, fal, monid, hirebase, atomic-mail-agentic, jev, jobs) come from the registry's **Discover** tab. Keys needed: [`docs/keys-needed.md`](docs/keys-needed.md).

```sh
# after step 4 — one real request (an aimlapi chat model)
curl -sS http://127.0.0.1:8787/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"deepseek/deepseek-v4.1-flash","messages":[{"role":"user","content":"Say hi in three words"}],"max_tokens":16}'
```

Ports and fallback, `atomic-router connect`, auth rules, MCP tokens and CORS → [`docs/usage.md`](docs/usage.md) · [`docs/self-hosting.md`](docs/self-hosting.md#ports-fallback-and-the-readiness-line).

## Admin UI

![atomic-router admin UI](docs/assets/admin-ui.png)

Admin UI at `http://127.0.0.1:8789/` — overview, Connect tabs, plugins (registry Discover, updates, OAuth settings), models, tools & media, aliases, records, analytics, instance settings.

## What you get

| Surface | What |
| --- | --- |
| [LLM APIs](docs/usage.md#3-models-and-standardized-surfaces) | OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, embeddings, audio, decisions, images (incl. the `mesh_generate` 3D media entry), realtime — one base URL; streaming keepalives and configurable timeouts |
| [MCP](docs/usage.md#5-tools-and-media-over-mcp) | Streamable HTTP `/mcp`: catalog tools and media, `search_tool`, 40 admin tools (plugins, registries, updates, OAuth, models, records, analytics), 4 bundled skills + plugin skills |
| [Wasm providers](docs/plugins.md) | `aimlapi` ships in this repo and installs by default; 7 more (openrouter, fal, monid, hirebase, atomic-mail-agentic, jev, jobs) live in the default registry [`aimlapi/atomic-router-plugins`](https://github.com/aimlapi/atomic-router-plugins) (contract 0.4.0); dynamic catalogs, dependencies, `registry:<id>` / GitHub release / `file:/abs/path.wasm` sources; typed by [`wit/provider.wit`](wit/provider.wit) |
| [Registries & updates](docs/registry.md) | add community registries (`admin_registries_*`), browse/install/replace from the Discover tab, sha256-verified assets, plugin update checks with manual **Update** / **Update all** ([`docs/usage.md#plugin-updates`](docs/usage.md#plugin-updates)) |
| [OAuth](docs/usage.md#17-oauth-connections) | host-managed OAuth (PKCE S256, discovery, DCR, refresh with rotation); connect `atomic-mail-agentic` from the UI or `admin_plugin_oauth_*` |
| [Routing & spend](docs/usage.md#4-fallback-aliases-and-failover) | aliases, cross-family failover before the first content event, `[limits] budget_usd` caps, rate limits, price sort, per-attempt records |
| [Scale](docs/usage.md#13-streaming-keepalive-and-timeouts) | bounded wasm/component LRU caches, Wasmtime precompiled cache, lazy boot from descriptor snapshots, due-time catalog sync — N=1000 local plugins benchmarked ([`scripts/bench-plugins.sh`](scripts/bench-plugins.sh)) |
| [Local data](docs/usage.md#9-records-costs-and-budgets) | SQLite in `~/.atomic-router/` — usage, costs, latency, hourly analytics rollups; admin UI records, charts and CSV export; backup = copy 4 paths |
| [Operations](docs/self-hosting.md) | per-config login service (launchd/systemd user), busy-port fallback, `connect`, logs, token rotation, signed auto-update, e2e smoke in CI and on release tarballs |

## Why atomic-router

- **One binary, no runtime.** Rust + SQLite + one Wasmtime host — no Python venv, no Node, no Docker.
- **Provider modules (plugins) are sandboxed wasm components.** A WIT-typed contract ([`wit/provider.wit`](wit/provider.wit), 0.4.0); write your own in any `wasm32-wasip2` language and publish it to a registry.
- **Standard APIs first, MCP for everything else.** Chat, Responses, Messages, audio, decisions and realtime keep their own shape; tools, media and skills arrive over MCP with search and prices.
- **Local-first by construction.** Loopback listeners, a 0700 state dir with 0600 files, and prompts that go only to the provider being called.
- **Spend you can see.** Budget caps, rate limits, aliases and failover — every attempt recorded with its cost.

## Plugins

| Plugin | Where | Surfaces | Credentials |
| --- | --- | --- | --- |
| aimlapi | this repo (default) | all 6 surfaces (~448 models), 371 per-model media entries, 968 per-tool entries (full catalog) | `api_key` |
| openrouter | registry | 6 surfaces (625 models) + 133 media/rerank/server-tool entries | `api_key` |
| fal | registry | 1,497 per-model entries (media + text tools, own schema/pricing) + 2 helpers | `api_key` |
| monid | registry | 5,300 entries (per-endpoint schema/pricing) + 9 embedding models | `api_key` |
| hirebase | registry | 16 job-market tools | `api_key` |
| atomic-mail-agentic | registry | 14 `mail_*` tools over the hosted MCP (OAuth; only Atomic Mail plugin) | OAuth sign-in |
| jev | registry | decision | `api_key` |
| jobs | registry | 6 job-workflow tools; depends on hirebase, atomic-mail-agentic, jev | none |

The seven registry plugins live in [`aimlapi/atomic-router-plugins`](https://github.com/aimlapi/atomic-router-plugins) per-plugin releases `<id>-v<X.Y.Z>` (D344; contract 0.4.0, `min_router_version 0.7.0`, default registry `github:aimlapi/atomic-router-plugins`); only `aimlapi` is installed at first boot. Install any other with `registry:<id>`, the Admin UI Plugins → Discover tab, or `[plugins] default`; update with **Update** / **Update all**. Writing a plugin, registries and sources: [`docs/plugins.md`](docs/plugins.md) · [`docs/registry.md`](docs/registry.md).

## Skills

Four bundled Agent Skills are served over MCP (`skills/list`, `skills/get`, `resources/read`) and live in [`skills/`](skills/):

- `skill://router/atomic-router/SKILL.md` — using the running router: surfaces, MCP tools, admin, connect, costs.
- `skill://router/atomic-router-plugins/SKILL.md` — plugins, dynamic catalogs, sync, dependencies.
- `skill://router/atomic-router-security/SKILL.md` — caveats, risks, secrets, what leaves the machine.
- `skill://router/add-a-plugin/SKILL.md` — build and install your own provider plugin.

Plugin-bundled skills (`monid`, `hirebase`, `atomic-mail`, `jobs` in the registry plugins) appear in `skills/list` too.

## Architecture

```mermaid
flowchart LR
  clients[Clients] --> data["data plane :8787<br/>Chat · Responses · Messages · media"]
  mcp["MCP :8788/mcp"] --> core[translation + routing]
  admin["admin UI + REST :8789"] --> core
  data --> core --> host[Wasmtime provider host] --> providers[wasm providers]
  core --> sqlite[(SQLite records)]
```

One Wasmtime host, one SQLite store, three loopback listeners. Design and contracts: [`docs/architecture.md`](docs/architecture.md) · [`spec/README.md`](spec/README.md).

## Docs

| Doc | What |
| --- | --- |
| [`docs/usage.md`](docs/usage.md) | Surfaces, requests, models, aliases/fallback, MCP tools, media, admin UI, records/costs, caveats |
| [`docs/plugins.md`](docs/plugins.md) | The plugins (repo + registry), install/update/remove, registries, OAuth settings, catalogs, sync, dependencies, writing your own |
| [`docs/registry.md`](docs/registry.md) | Registry index schema 1, publishing a registry, install sources, `admin_registries_*`, caching/offline/trust |
| [`docs/self-hosting.md`](docs/self-hosting.md) | Install flags, service mode, ports, connect, exposure, Docker, backups, logs, registries/updates/OAuth config, uninstall |
| [`docs/keys-needed.md`](docs/keys-needed.md) | Keys and credentials each workflow needs (OAuth needs no key) |
| [`docs/privacy.md`](docs/privacy.md) | Anonymous usage telemetry: design, planned payload, opt-out (nothing is sent in v0.7.0) |
| [`docs/architecture.md`](docs/architecture.md) · [`docs/vision.md`](docs/vision.md) · [`docs/decisions.md`](docs/decisions.md) · [`docs/decisions/`](docs/decisions/) | Design, target picture, generated ADR index and cluster files |
| [`spec/README.md`](spec/README.md) | Layered spec, provider contract, data shapes, security, implementation plan |
| [`llms.txt`](llms.txt) · [`AGENTS.md`](AGENTS.md) · [`CONTRIBUTING.md`](CONTRIBUTING.md) | LLM index, coding-agent rules, dev setup |

**No telemetry is sent in v0.7.0.** Anonymous usage telemetry is design-only this release; the planned daily snapshot and its opt-out (`DO_NOT_TRACK=1`) are in [`docs/privacy.md`](docs/privacy.md).

## Community

Questions and ideas go to [Discussions](https://github.com/aimlapi/atomic-router/discussions); bugs use the [issue forms](https://github.com/aimlapi/atomic-router/issues/new/choose); good starting points carry [`good first issue`](https://github.com/aimlapi/atomic-router/labels/good%20first%20issue). Report vulnerabilities privately per [`SECURITY.md`](SECURITY.md); participation follows the [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md); help is in [`SUPPORT.md`](SUPPORT.md).

If atomic-router saves you a config file or two, a star helps others find it.

## License

[Apache License 2.0](LICENSE) · made by [AI/ML API](https://aimlapi.com).
