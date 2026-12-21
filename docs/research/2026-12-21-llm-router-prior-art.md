# LLM router prior art

*2026-12-21*

## Question

What do existing local/hosted LLM routers do — and where is the gap atomic-router fills?

## Findings

| Project | Shape | Claim (from its README) |
| --- | --- | --- |
| **LiteLLM** — `BerriAI/litellm` | Python gateway/SDK, ~65k stars | "Open Source AI Gateway for 100+ LLMs. Self-hosted. Call any LLM in OpenAI format." All providers in-tree. |
| **OrcaRouter Lite** — `Continuum-AI-Corp/OrcaRouter-Lite`, MIT | macOS menu-bar app + self-hosted router | "Put a budget on every coding agent. See and cap what Claude Code, Codex, Gemini CLI, OpenCode and your own apps spend, across every model provider, without your prompts leaving your machine." |
| **Bifrost** — `maximhq/bifrost` | Go gateway | "Open-source, high-performance AI gateway … LLM gateway, MCP gateway and agent gateway. One OpenAI-compatible API for 10,000+ models, with failover, load balancing, semantic caching, virtual keys, budgets and MCP Code Mode." |
| **TensorZero** — `tensorzero/tensorzero` | Rust LLMOps platform | "Gateway: access every LLM provider through a unified API … Observability, Evaluation, Optimization." |
| **agentgateway** — `agentgateway/agentgateway`, Apache-2.0 | Rust proxy | "Next Generation Agentic Proxy for AI Agents and MCP servers." |

## Observations

1. **Providers are code inside the gateway.** In every one of these, adding a provider is a PR
   to the gateway and a release. Nobody ships providers as independently loadable sandboxed
   modules.
2. **Chat-centric.** All of them mediate chat completions through one canonical shape (usually
   OpenAI-compatible). Tools are MCP bolted on (Bifrost, agentgateway); media, realtime and
   decision/routing models are not first-class surfaces.
3. **Normalize-then-rebuild is the default.** Requests are parsed into a canonical schema and
   re-serialized, dropping provider-specific fields. Passthrough is not the primary path.
4. **Heavy runtimes.** LiteLLM is Python (proxy + SDK); Bifrost is Go; TensorZero a Rust
   gateway + UI stack. None is "one small local Rust binary that also hosts its extensions".
5. **The local niche is validated.** OrcaRouter Lite says it plainly: coding agents + budgets +
   prompts never leaving the machine. But its scope is spend control, not a general router for
   everything an agent needs.

## What it means for atomic-router

The gap is the conjunction: **local single binary** × **wasm provider modules** × **every API
format (Switchyard)** × **passthrough-first** × **all agent surfaces (LLM, tools, media,
realtime, decision models)**. Each element exists somewhere; no product has them together.

Take: the "one endpoint for all coding agents, prompts stay local" framing (OrcaRouter Lite),
the MCP/tool awareness (Bifrost, agentgateway), the single-Rust-binary discipline (TensorZero,
agentgateway). Avoid: provider code in-tree; canonical-rebuild-only; a heavy runtime.

## Sources

- <https://github.com/BerriAI/litellm>
- <https://github.com/Continuum-AI-Corp/OrcaRouter-Lite>
- <https://github.com/maximhq/bifrost>
- <https://github.com/tensorzero/tensorzero>
- <https://github.com/agentgateway/agentgateway>
- <https://github.com/yenanjing/awesome-model-routing>
