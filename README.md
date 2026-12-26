<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner/banner-readme.dark.png">
    <img src="docs/assets/banner/banner-readme.light.png" alt="atomic-router — one local router for every agent" width="1280" height="360">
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

OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, embeddings, audio, decisions, images and realtime — plus one MCP endpoint with tools, media, admin ops and skills. Every provider is served by a sandboxed WebAssembly plugin; keys and usage records stay on your machine.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
```

Detects Linux x86_64 or macOS (x86_64/arm64), verifies `SHA256SUMS`, installs to `~/.local/bin` and sets up a per-config login service that runs now and at every login. First boot writes `~/.atomic-router/{config.toml,admin.token,router.sqlite3}` and installs the `aimlapi` provider plugin. Install flags, private forks, service units and the `curl | sh` caveat → [`docs/self-hosting.md`](docs/self-hosting.md#install-and-private-forks).

## 60-second quickstart

1. **Check it is running** — `atomic-router service status` prints the live URLs (or run `atomic-router` in the foreground).
2. **Open the admin UI** at `http://127.0.0.1:8789/` and paste the token from `~/.atomic-router/admin.token` — the Connect page shows copy-paste snippets for Freehand, Claude Code, Cursor, the OpenAI SDK and MCP.
3. **Point a client at it** — base URL `http://127.0.0.1:8787` (`/v1` for OpenAI-style clients, `ANTHROPIC_BASE_URL=http://127.0.0.1:8787` for Anthropic), MCP `http://127.0.0.1:8788/mcp`; any key is accepted unless you set `[auth] data_tokens`.
4. **Add a provider key** — Admin UI → Plugins → set `api_key`; the dynamic catalog syncs in the background. Keys needed: [`docs/keys-needed.md`](docs/keys-needed.md).

```sh
# after step 4 — one real request (an aimlapi chat model)
curl -sS http://127.0.0.1:8787/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"deepseek/deepseek-v4.1-flash","messages":[{"role":"user","content":"Say hi in three words"}],"max_tokens":16}'
```

Ports and fallback, `atomic-router connect`, auth rules, MCP tokens and CORS → [`docs/usage.md`](docs/usage.md) · [`docs/self-hosting.md`](docs/self-hosting.md#ports-fallback-and-the-readiness-line).

## Admin UI

![atomic-router admin UI](docs/assets/admin-ui.png)

Admin UI at `http://127.0.0.1:8789/` — listeners, plugins, models, usage and records.

## What you get

| Surface | What |
| --- | --- |
| [LLM APIs](docs/usage.md#3-models-and-standardized-surfaces) | OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, embeddings, audio, decisions, images, realtime — one base URL; streaming keepalives and configurable timeouts |
| [MCP](docs/usage.md#5-tools-and-media-over-mcp) | Streamable HTTP `/mcp`: catalog tools and media, `search_tool`, admin tools (plugins, models, records, update, analytics), 4 bundled skills + plugin skills |
| [Wasm providers](docs/plugins.md) | 8 shipped — `aimlapi` installed by default, 7 more installed on demand; dynamic catalogs, dependencies, install from a GitHub release or a local `.wasm`; typed by [`wit/provider.wit`](wit/provider.wit) |
| [Routing & spend](docs/usage.md#4-fallback-aliases-and-failover) | aliases, cross-family failover before the first content event, `[limits] budget_usd` caps, rate limits, price sort, per-attempt records |
| [Local data](docs/usage.md#9-records-costs-and-budgets) | SQLite in `~/.atomic-router/` — usage, costs, latency, hourly analytics rollups; admin UI records, charts and CSV export; backup = copy 4 paths |
| [Operations](docs/self-hosting.md) | per-config login service (launchd/systemd user), busy-port fallback, `connect`, logs, token rotation, signed auto-update |

## Why atomic-router

- **One binary, no runtime.** Rust + SQLite + one Wasmtime host — no Python venv, no Node, no Docker.
- **Provider modules (plugins) are sandboxed wasm components.** A WIT-typed contract ([`wit/provider.wit`](wit/provider.wit)); write your own in any `wasm32-wasip2` language.
- **Standard APIs first, MCP for everything else.** Chat, Responses, Messages, audio, decisions and realtime keep their own shape; tools, media and skills arrive over MCP with search and prices.
- **Local-first by construction.** Loopback listeners, a 0700 state dir with 0600 files, and prompts that go only to the provider being called.
- **Spend you can see.** Budget caps, rate limits, aliases and failover — every attempt recorded with its cost.

## Plugins

| Plugin | Surfaces | Skill | Install |
| --- | --- | --- | --- |
| aimlapi | chat, embedding, decision, audio, realtime, image/video/audio tools | — | installed by default |
| openrouter | chat, embedding | — | add via UI, API, MCP or config |
| fal | media + dynamic endpoint catalog | — | add via UI, API, MCP or config |
| monid | tools + dynamic endpoint catalog | `monid` | add via UI, API, MCP or config |
| hirebase | 16 job-market tools | `hirebase` | add via UI, API, MCP or config |
| atomic-mail | 14 `mail_*` tools | `atomic-mail` | add via UI, API, MCP or config |
| jev | decision | — | add via UI, API, MCP or config |
| jobs | 6 job-workflow tools; depends on hirebase, atomic-mail, jev | `jobs` | add via UI, API, MCP or config |

All eight ship in this repo; only `aimlapi` is installed at first boot. Install any other, or your own, from a GitHub release asset (`github:org/repo:tag:asset`) or a local `.wasm` — see [`docs/plugins.md`](docs/plugins.md).

## Skills

Four bundled Agent Skills are served over MCP (`skills/list`, `skills/get`, `resources/read`) and live in [`skills/`](skills/):

- `skill://router/atomic-router/SKILL.md` — using the running router: surfaces, MCP tools, admin, connect, costs.
- `skill://router/atomic-router-plugins/SKILL.md` — plugins, dynamic catalogs, sync, dependencies.
- `skill://router/atomic-router-security/SKILL.md` — caveats, risks, secrets, what leaves the machine.
- `skill://router/add-a-plugin/SKILL.md` — build and install your own provider plugin.

Plugin-bundled skills (`monid`, `hirebase`, `atomic-mail`, `jobs`) appear in `skills/list` too.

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
| [`docs/plugins.md`](docs/plugins.md) | The eight plugins, catalogs, sync, dependencies, writing your own |
| [`docs/self-hosting.md`](docs/self-hosting.md) | Install flags, service mode, ports, connect, exposure, Docker, backups, logs, uninstall |
| [`docs/keys-needed.md`](docs/keys-needed.md) | Keys and credentials each workflow needs |
| [`docs/privacy.md`](docs/privacy.md) | Anonymous usage telemetry: design, planned payload, opt-out (nothing is sent in v0.4.0) |
| [`docs/architecture.md`](docs/architecture.md) · [`docs/vision.md`](docs/vision.md) · [`docs/decisions.md`](docs/decisions.md) · [`docs/decisions/`](docs/decisions/) | Design, target picture, generated ADR index and cluster files |
| [`spec/README.md`](spec/README.md) | Layered spec, provider contract, data shapes, security, implementation plan |
| [`llms.txt`](llms.txt) · [`AGENTS.md`](AGENTS.md) · [`CONTRIBUTING.md`](CONTRIBUTING.md) | LLM index, coding-agent rules, dev setup |

**No telemetry is sent in v0.4.0.** Anonymous usage telemetry is design-only this release; the planned daily snapshot and its opt-out (`DO_NOT_TRACK=1`) are in [`docs/privacy.md`](docs/privacy.md).

## Community

Questions and ideas go to [Discussions](https://github.com/aimlapi/atomic-router/discussions); bugs use the [issue forms](https://github.com/aimlapi/atomic-router/issues/new/choose); good starting points carry [`good first issue`](https://github.com/aimlapi/atomic-router/labels/good%20first%20issue). Report vulnerabilities privately per [`SECURITY.md`](SECURITY.md); participation follows the [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md); help is in [`SUPPORT.md`](SUPPORT.md).

If atomic-router saves you a config file or two, a star helps others find it.

## License

[Apache License 2.0](LICENSE) · made by [AI/ML API](https://aimlapi.com).
