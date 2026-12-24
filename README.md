# atomic-router

A local router for everything an agent needs — LLMs, tools, media models, realtime models,
decision models — in one Rust binary, with WebAssembly providers and Switchyard for every API
format.

**Status: implemented (P0–P6).** The 22-crate workspace ships the boot binary
(`atomic-router`), provider host with the wasm guest SDK and test plugin, translation
(Switchyard), routing, catalog, ingress (chat, decisions, embeddings, audio, realtime), MCP
server (`rmcp`), admin REST/MCP (19 operations), the embedded admin UI SPA (SolidJS +
Tailwind v4, `ui/`), telemetry, retention prune and the conformance kit ([`spec/implementation-plan.md`](./spec/implementation-plan.md)).

```sh
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-aimlapi
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-openrouter
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-fal
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-monid
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-hirebase
cargo run -p atomic-router -- --config ~/.atomic-router/config.toml
```

`--config` is optional (default `~/.atomic-router/config.toml`); the first boot writes the
default config and creates `admin.token` in the managed directory. The full verification
order is in [`AGENTS.md`](./AGENTS.md). The gap ledger
[`spec/open-questions.md`](./spec/open-questions.md) is closed (Q1–Q80 answered); new gaps
there get the next number.

## Plugins

| Plugin | Crate | Surfaces |
| --- | --- | --- |
| aimlapi | `crates/provider-aimlapi` | chat, embedding, decision, audio, realtime, tools/media |
| openrouter | `crates/provider-openrouter` | chat, embedding |
| fal | `crates/provider-fal` | media (8 entries) |
| monid | `crates/provider-monid` | tools (8 entries) + `monid` skill |
| hirebase | `crates/provider-hirebase` | tools (14 entries) + `jobs` skill |

## Hirebase and the Jobs API

`crates/provider-hirebase` (`atomic-router-provider-hirebase`) wraps Hirebase
(`https://api.hirebase.org`, `x-api-key`): fourteen `tool` entries — `hirebase_estimate`,
`hirebase_search_jobs`, `hirebase_neural_search`, `hirebase_get_job`,
`hirebase_lookup_jobs`, `hirebase_insights`, `hirebase_salary_benchmark`,
`hirebase_task_status`, `hirebase_search_companies`, `hirebase_get_company`,
`hirebase_company_jobs`, `hirebase_embed_resume`, `hirebase_job_categories`,
`hirebase_industries` — and a bundled `jobs` skill (`skill://<owner>/jobs/SKILL.md`, D130)
that is the Jobs API workflow: interview → profile → truthful resume → estimate → search →
details → salary/insights → tailor → assemble the application package. Settings: `api_key`
(secret, required) and `base_url` (default `https://api.hirebase.org`); host
`api.hirebase.org`. Hirebase bills per result ($0.005/job, $0.01/company, $0.01/insights,
$0.25/salary benchmark, $0.002/resume embed; estimate, task reads and reference data are
free); every tool reports `measures.usd`. No submission channel exists yet, so the skill
hands the application package to the agent/user to submit; the keys still needed for real
submission are listed in [`docs/keys-needed.md`](./docs/keys-needed.md).

## Admin UI

The binary serves a SolidJS + Tailwind v4 admin SPA on the admin listener
(`http://127.0.0.1:8789/`) next to the REST API — all 19 admin operations as pages:
overview, plugins (list/install/detail/refresh/remove), models (operator prices), tools &
media (FTS search, prices), settings (masked secrets, reveal), aliases, records
(filters, cursor, detail with attempts). It is styled after aimlapi-front (design tokens
and UI-kit recipes ported to Solid; light/dark toggle).

Static assets need no auth; the SPA signs in with the token from
`<managed_dir>/admin.token` (default `~/.atomic-router/admin.token`), stores it in
`localStorage` and sends `Authorization: Bearer <token>` to the same-origin
`/api/v1/admin/...` API; a 401 returns to the login screen. `/api/v1/admin/*` behavior and
the JSON 404/405 envelopes are unchanged (unknown `/api/...` paths are never swallowed by
the SPA fallback).

The SPA source is `ui/` ([`ui/README.md`](./ui/README.md)). Its build output `ui/dist` is
committed and embedded into the binary at compile time (`crates/admin-ui`, `include_dir!`,
D131) — Rust builds and tests need no Node. Rebuild after UI changes and commit source and
dist together:

```sh
cd ui
npm ci
npm run build      # writes ui/dist
npm run typecheck
```

Serving and auth: D132, [`spec/L3-flows/admin-ui.md`](./spec/L3-flows/admin-ui.md),
[`spec/data-shapes.md`](./spec/data-shapes.md) §6, [`spec/security.md`](./spec/security.md).

## System-prompt injection

Every chat request (`/v1/chat/completions`, `/v1/responses`, `/v1/messages`) gets a short
router instruction prepended as the first system message (`[system_prompt]` in
`config.toml`, enabled by default, D129): it names the router's MCP endpoint
(`http://<host>:<port>/mcp` derived from the bound `[listen].mcp` listener — wildcard
hosts map to loopback, port `0` to its bound port) and tells the agent to read the
`atomic-router` skill (`skill://router/atomic-router/SKILL.md`) and use `search_tool`.
`enabled = false` disables it, `text` overrides the instruction, `mcp_url` overrides the
endpoint URL. It is idempotent (a request that already starts with it gets no second
copy), appears once in every tool-loop round, and is not added to embeddings, decisions,
audio or realtime requests.

## Read in this order

1. [`docs/vision.md`](./docs/vision.md) — the target picture and why it exists.
2. [`docs/architecture.md`](./docs/architecture.md) — the consolidated architecture.
3. [`docs/decisions.md`](./docs/decisions.md) — the ADR log.
4. [`docs/research/`](./docs/research/README.md) — dated research notes.
5. [`spec/README.md`](./spec/README.md) — the layered spec and diagrams (best-effort, kept up to date), with the contract and data shapes: [`spec/provider-contract.md`](./spec/provider-contract.md), [`spec/data-shapes.md`](./spec/data-shapes.md), [`spec/implementation-plan.md`](./spec/implementation-plan.md).

## How changes work

Docs live with the code: decisions go to the ADR log, unknowns go to the gap ledger, and the
docs and diagrams are kept true as the work happens. See [`AGENTS.md`](./AGENTS.md).
