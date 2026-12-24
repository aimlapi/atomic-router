# atomic-router

A local router for everything an agent needs — LLMs, tools, media models, realtime models,
decision models — in one Rust binary, with WebAssembly providers and Switchyard for every API
format.

**Status: implemented (P0–P6).** The 21-crate workspace ships the boot binary
(`atomic-router`), provider host with the wasm guest SDK and test plugin, translation
(Switchyard), routing, catalog, ingress (chat, decisions, embeddings, audio, realtime), MCP
server (`rmcp`), admin REST/MCP (19 operations), telemetry, retention prune and the
conformance kit ([`spec/implementation-plan.md`](./spec/implementation-plan.md)).

```sh
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-aimlapi
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-openrouter
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-fal
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-monid
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-jobs
cargo run -p atomic-router -- --config ~/.atomic-router/config.toml
```

`--config` is optional (default `~/.atomic-router/config.toml`); the first boot writes the
default config and creates `admin.token` in the managed directory. The full verification
order is in [`AGENTS.md`](./AGENTS.md). The gap ledger
[`spec/open-questions.md`](./spec/open-questions.md) is closed (Q1–Q80 answered); new gaps
there get the next number.

## Jobs API

`crates/provider-jobs` (`atomic-router-provider-jobs`, descriptor name `jobs`; installed slug `local_atomic_router_provider_jobs`) is our own
job-hunt workflow plugin and the flagship example of a plugin being a whole workflow, not
just a provider: seven `tool` entries (`jobs_interview`, `jobs_resume`, `jobs_search`,
`jobs_match`, `jobs_salary`, `jobs_cover`, `jobs_submit`) plus a bundled `jobs` skill
(`skill://<owner>/jobs/SKILL.md`, D128). Job data comes from Monid (`litescrape
/indeed/search` or `/linkedin/jobs` at $0.00015/call; `indeed /get_salary_info` at
$0.02/call); each LLM step is one cheap OpenRouter chat call (default
`deepseek/deepseek-v4.1-flash-1214`). Settings: `monid_api_key`, `openrouter_api_key`
(secrets, required), `model`, `monid_max_cost_usd` (default 0.05 → Monid `maxCost`),
`monid_base_url`, `llm_base_url`, `llm_max_tokens`; hosts `api.monid.ai` and
`openrouter.ai`. Monid exposes no job-application submission endpoint, so `jobs_submit`
assembles the package and returns `submitted: false` with a precise `next_step`.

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
