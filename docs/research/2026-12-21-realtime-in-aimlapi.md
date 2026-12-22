# Realtime in aimlapi — the families and the standard

*2026-12-21*

## Question

How is realtime implemented in aimlapi, and is there a standard protocol?

## Findings

- **Three families, three native protocols** (ADR 0019):
  - `openai-realtime` — the **OpenAI Realtime** protocol (also xAI's): `GET /v1/realtime?model=` —
    models `openai/gpt-realtime-2.1` (+`-mini`), `x-ai/grok-voice-think-fast-2.0`.
  - `openai-live` — GPT-Live: `GET /v1/live/sessions` — `openai/gpt-live-1`.
  - `gemini-live` — Gemini Live: `/ws/google.ai.generativelanguage.{v1beta,v1alpha}.GenerativeService.BidiGenerateContent`
    — `google/gemini-3.8-live` (Vertex).
- **No unified protocol in v1.** Each family is relayed in its own protocol, at the path its
  official SDK derives — so a customer switches by changing only the base URL. Also
  `GET /v1/realtime/models` and `POST /v1/realtime/client_secrets` (browser secrets).
- **Credentials:** a header key (browsers get single-use secrets via the subprotocol).
- **Admission before the 101**, an ordered gate: path/upgrade, auth, model, leases, spend,
  credit hold, dial the provider, then upgrade.
- **Session core:** a per-family policy lock (model, limits, denied fields) applied before the
  first client event and re-applied after every update; structured per-family frame
  validation; ping 20 s / dead at 45 s; idle and max-session clocks; close codes (1000, 1008,
  1011, 1012 reconnect, 1013, 4401–4429); backpressure on `bufferedAmount`.
- **Tools in realtime:** function calling on every model; hosted tools per family once
  metered.

## What it means for atomic-router

- Realtime is a **standardised API** (WebSocket). The standard is **OpenAI Realtime**; the
  other families keep their own protocols at their SDK-derived paths (D38). No unified
  realtime protocol is invented.
- A session is a long-lived connection — how a provider module serves it (its own WIT
  interface, or the opaque `invoke` with a bidirectional stream) is open — Q60.

## Sources

- `~/Documents/projects/aimlapi/aimlapi/docs/architecture/decisions/0017-realtime-service-boundary.md`
- `.../0018-realtime-money-path.md`, `.../0019-realtime-surfaces-and-session-policy.md`
- `.../backend/libs/realtime/v1/src/infrastructure/surfaces/openai-realtime.surface.ts`
