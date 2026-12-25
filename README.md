# atomic-router

**One local Rust binary that every agent talks to — and that talks to everything an agent needs. OpenAI/Anthropic-compatible LLM surfaces, MCP tools, models, media and skills, with every provider a sandboxed WebAssembly plugin and your keys and usage records staying on your machine.**

[![CI](https://github.com/aimlapi/atomic-router/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/aimlapi/atomic-router/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-orange.svg?logo=rust&logoColor=white)](rust-toolchain.toml)

atomic-router runs on loopback with three listeners — data plane `http://127.0.0.1:8787`
(OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, embeddings, audio,
decisions, images, realtime), MCP `http://127.0.0.1:8788/mcp` (Streamable HTTP) and admin
REST + embedded admin UI `http://127.0.0.1:8789/` — one SQLite database in
`~/.atomic-router/` and one Wasmtime host.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
```

Detects Linux x86_64 or macOS (x86_64/arm64), verifies `SHA256SUMS`, installs to
`$HOME/.local/bin` and sets up a login service that runs now and at every login
(`ATOMIC_ROUTER_NO_SERVICE=1` skips the service; env vars: `ATOMIC_ROUTER_VERSION`,
`ATOMIC_ROUTER_INSTALL_DIR`, `ATOMIC_ROUTER_START_TIMEOUT`, `ATOMIC_ROUTER_GITHUB_TOKEN`
for private forks). Like any
`curl | sh` installer, pin a version or download and read `install.sh` first — a pipeline
hides a failed `curl` (use `curl -fsSL … -o /tmp/install.sh && sh /tmp/install.sh` or `set
-o pipefail`); it requires `HOME` and fails closed on a checksum mismatch. First boot writes
`~/.atomic-router/{config.toml,admin.token,router.sqlite3}` and installs the eight shipped
plugins from their GitHub release ids. Service units are per-config (unique launchd label
and systemd unit name per config path, install-time `HOME`, `umask 0077`), install is idempotent, and state is
private: 0700 dirs, 0600 files (database, token, config, plugin modules/data, logs).

## 60-second quickstart

1. **Start it** — the installer already installed and started the service. Check with
   `atomic-router service status` (running comes from `run.json` + `/healthz`, and it
   prints the live addresses); logs are `~/.atomic-router/logs/` (0600). No service? Run
   `atomic-router` (foreground) or `atomic-router service install`. If a port is busy the
   router binds an OS-assigned port and logs the actual URLs; `atomic-router connect`
   reads `<managed_dir>/run.json` and prints the live URLs (or the configured ones with a
   note when no router is recorded).
2. **Open the admin UI** at `http://127.0.0.1:8789/` and paste the token from
   `~/.atomic-router/admin.token`. The **Connect** page shows the exact bound URLs, the
   client API key rule and copy-paste snippets for Freehand, Claude Code, Cursor, the
   OpenAI SDK and generic MCP.
3. **Point an agent at it** — base URL `http://127.0.0.1:8787` (Anthropic:
   `ANTHROPIC_BASE_URL=http://127.0.0.1:8787 ANTHROPIC_AUTH_TOKEN=atomic-router-local`;
   OpenAI-style base `http://127.0.0.1:8787/v1`); MCP endpoint
   `http://127.0.0.1:8788/mcp`. Any client key is accepted unless you set
   `[auth] data_tokens` — then paste one of those tokens (data-plane snippets show
   `<your data_token>` as a placeholder); `[mcp] require_token = true` requires the same
   token on every `/mcp` request (otherwise `/mcp` stays any-key — its snippets keep the
   `atomic-router-local` sample — and exposes all 20 admin tools).
4. **Add a provider key** — Admin UI → Plugins → set `api_key` (or MCP
   `admin_settings_set`); the plugin's dynamic catalog syncs in the background right away.
   Keys needed: [`docs/keys-needed.md`](./docs/keys-needed.md). `[limits] budget_usd` caps
   data-plane spend and MCP catalog tool calls; admin token file errors fail closed.

Media entries are MCP tools too — qualify an ambiguous name with the provider short name,
e.g. `curl -sS http://127.0.0.1:8787/v1/images/generations -H 'Content-Type:
application/json' -d '{"model":"fal:image_generate","prompt":"a red bicycle"}'`.

**Operations:** backups are `router.sqlite3` (SQLite `.backup`), `admin.token`,
`config.toml` and `plugins/` (including `/data`), restored while stopped; a database-only
restore re-fetches missing plugin modules from their recorded source id. See
[`docs/self-hosting.md#backup-and-restore`](./docs/self-hosting.md#backup-and-restore).

From a terminal, `atomic-router connect` prints the same URLs, key rule and snippets.

## Plugins

Every provider is one sandboxed WebAssembly component typed by
`atomic-router:provider@0.2.0` ([`wit/provider.wit`](./wit/provider.wit)) — connector,
models, tools, media, skills, prices, settings, dependencies and outbound host allowlist.
Eight ship in this repo:

- **aimlapi** — chat, embedding, decision, audio, realtime, image/video/audio tools; dynamic catalog.
- **openrouter** — chat, embedding; dynamic catalog with pricing.
- **fal** — media; eight curated entries plus the dynamic fal endpoint catalog and `fal_schema`.
- **monid** — 8 static tools + dynamic endpoint catalog and the `monid` skill.
- **hirebase** — 16 job-market tools and the `hirebase` skill.
- **atomic-mail** — the hosted Atomic Mail MCP's 14 `mail_*` tools and the `atomic-mail` skill.
- **jev** — decision (TypeSafe System One `noul`/`choice`/`score`/`box`), dynamic models.
- **jobs** — six `jobs_*` application-workflow tools + `jobs` skill (job-text-aware matching and `limit: 0` estimate totals, validated profile, preview-before-send bound to a `preview_hash`); depends on hirebase, atomic-mail and jev.

Install more (or your own) from a GitHub release asset (`github:org/repo:tag:asset`) or a
local `.wasm`. Details and caveats: [`docs/plugins.md`](./docs/plugins.md).

## Skills

Four bundled Agent Skills are served over MCP (`skills/list`, `skills/get`,
`resources/read`) and live in [`skills/`](./skills/):

- `skill://router/atomic-router/SKILL.md` — using the running router: surfaces, MCP tools, admin, connect, costs.
- `skill://router/atomic-router-plugins/SKILL.md` — plugins, dynamic catalogs, sync, dependencies.
- `skill://router/atomic-router-security/SKILL.md` — caveats, risks, secrets, what leaves the machine.
- `skill://router/add-a-plugin/SKILL.md` — build and install your own provider plugin.

Plugin-bundled skills (`jobs`, `hirebase`, `monid`, `atomic-mail`) appear in `skills/list`
too.

## Docs

- [`docs/usage.md`](./docs/usage.md) — how to do everything: surfaces, requests, models, aliases/fallback, MCP tools, media, admin UI, records/costs, caveats.
- [`docs/plugins.md`](./docs/plugins.md) — the plugins, catalogs, sync, dependencies, writing your own.
- [`docs/self-hosting.md`](./docs/self-hosting.md) — service mode, ports, connect, exposing beyond loopback, Docker, backups, logs, uninstall.
- [`docs/keys-needed.md`](./docs/keys-needed.md) — keys and credentials each workflow needs.
- [`docs/architecture.md`](./docs/architecture.md) · [`docs/vision.md`](./docs/vision.md) · [`docs/decisions.md`](./docs/decisions.md) — design and ADR log.
- [`spec/README.md`](./spec/README.md) — layered spec, provider contract, data shapes, security, implementation plan.
- [`llms.txt`](./llms.txt) — compact LLM-friendly index · [`AGENTS.md`](./AGENTS.md) — rules for coding agents · [`CONTRIBUTING.md`](./CONTRIBUTING.md) — dev setup and change flow.

## Contributing

Issues and pull requests are welcome. Questions and ideas go to
[Discussions](https://github.com/aimlapi/atomic-router/discussions); bugs use the issue
forms; report vulnerabilities privately per [`SECURITY.md`](./SECURITY.md). By
participating you agree to the [`CODE_OF_CONDUCT.md`](./CODE_OF_CONDUCT.md). Need a hand?
See [`SUPPORT.md`](./SUPPORT.md).

## License

Licensed under the [Apache License, Version 2.0](./LICENSE).
