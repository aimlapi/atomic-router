# Is there a Switchyard for realtime? What is the realtime standard?

*2026-12-21*

## Question

After D38 the person asked: is there something like Switchyard for the realtime API — or does
Switchyard itself translate realtime? Should atomic-router unify realtime on one protocol from
day 0, or stick with OpenAI for now?

## Findings

- **Switchyard has no realtime support.** Cloned `NVIDIA-NeMo/Switchyard` (main): its
  `WireFormat` enum is only `OpenAiChat`, `OpenAiResponses`, `AnthropicMessages`,
  `AmazonConverse`; no realtime/websocket code in the crates. So no translation for realtime
  comes free with D2.
- **The de-facto standard is OpenAI Realtime (`/v1/realtime` WebSocket).** Vendors expose
  OpenAI-compatible realtime endpoints directly — xAI's Grok Voice Agent, Inworld — and
  **LiteLLM emulates the OpenAI `/v1/realtime` API for Gemini Live** ("call Gemini's Live API
  via the OpenAI /v1/realtime API", docs + v1.70.1 release note).
- **"Asymmetric adaptation" is the pattern that won** (Zylos Research, 2026-07-19): treat the
  OpenAI Realtime event schema as the de facto standard and write a translation adapter for
  everything that doesn't speak it (Gemini Live chief among them). The wire-level differences
  an adapter must absorb: event names, turn lifecycle, VAD knobs, audio sample rates
  (24 kHz ↔ 16 kHz), thinking config, tool-call shapes.
- **aimlapi did NOT unify** (ADR 0019): three families — `openai-realtime`, `openai-live`
  (GPT-Live, its own OpenAI protocol), `gemini-live` — each relayed in its own protocol at
  its SDK-derived path, no unified protocol in v1.
- No standalone "Switchyard for realtime" library turned up.

## What it means for atomic-router

Three ways, still to choose — Q61:

1. **OpenAI Realtime only for now** — one protocol (`openai-realtime`), no adapters; other
   families later.
2. **Unify on OpenAI Realtime from day 0** — the single client-facing realtime API is the
   OpenAI Realtime WebSocket; a provider module (or the translator) adapts Gemini Live/GPT-Live
   into it (LiteLLM's shape).
3. **Per-family native paths** (aimlapi's shape) — each family in its own protocol at its
   SDK-derived path.

## Sources

- `git clone https://github.com/NVIDIA-NeMo/Switchyard` → `crates/*/src` (`WireFormat`)
- <https://docs.litellm.ai/docs/providers/google_ai_studio/realtime> and
  <https://docs.litellm.ai/release_notes/v1.70.1-stable/v1.70.1-stable>
- <https://zylos.ai/research/2026-07-19-realtime-voice-api-protocol-adaptation/>
- aimlapi `docs/architecture/decisions/0019-realtime-surfaces-and-session-policy.md`
