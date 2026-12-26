# Flow — Realtime session (OpenAI Realtime face, module-side adaptation, D42/D44/D58)

- **Trigger.** A client opens an OpenAI Realtime WebSocket:
  `GET /v1/realtime?model=<name>` (the path the OpenAI SDK derives) on `ingress`.
- **Preconditions.** The model resolves (via alias + catalog) to a plugin with a `realtime`
  model; `max_realtime_sessions` (16) not exceeded — otherwise HTTP reject before upgrade
  (below).

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant R as routing
    participant Cat as catalog
    participant H as provider_host
    participant P as provider module
    participant U as Upstream realtime API
    participant Tel as telemetry

    C->>I: GET /v1/realtime?model=…
    I->>I: reject before upgrade: no model 400 · unknown model 404 · no session slot 503 overloaded
    I->>R: plan(surface=realtime, model name)
    R->>Cat: alias → canonical name, targets
    R-->>I: ordered chain
    I-->>C: 101 Switching Protocols
    loop until one opens, before the first server event (commit point; each attempt first_event_ms from the invoke call, incl. pool-queue wait, D100; the D248 chat wire/content split does not apply)
        I->>H: invoke(surface=realtime, model=target, realtime.session/v1 payload)
        H->>P: invoke(call with invocation.inbound) → session-handle {outbound}
        P->>U: provider-native realtime protocol (module-side adaptation)
    end
    par client to model — inbound
        C->>I: OpenAI Realtime client event (JSON)
        I->>H: item
        H->>P: invocation.inbound stream item (verbatim JSON, D58, D111)
        P->>U: provider-native event
    and model to client — outbound
        U-->>P: provider-native event
        P-->>H: OpenAI Realtime server event (JSON)
        H-->>I: session-handle.outbound stream item
        I-->>C: OpenAI Realtime server event
    end
    Note over C,U: session ends: client close, peer close, idle (realtime_idle_s 300) or max (realtime_max_s 3600)
    I->>Tel: one request row (kind=realtime, latency = session duration) + one attempt row per attempted target (winner: kind=model, measures.seconds, response.done tokens, cost)
```

## Notes

- **Exception to invariant 4 (D58):** the payload at the wasm boundary is OpenAI Realtime JSON
  — the `realtime.session/v1` request (no `session` object in v1; the client configures the
  session with a `session.update` event after open, D100) and verbatim event objects on the
  two streams. The host creates the client→module stream and passes it as
  `invocation.inbound`; `session-handle` carries `outbound` only (D111). The module adapts
  Gemini Live / GPT-Live into OpenAI Realtime events inside.
- **Rejects before upgrade (D83)**, OpenAI error envelope: missing/empty `model` → 400
  `invalid_request`; unknown model (after alias + lazy refresh) → 404 `unknown_model`;
  `max_realtime_sessions` reached → 503 `overloaded`.
- **Commit point** is the first server event sent to the client; an open failure before it
  moves to the next target, bounded per attempt by `first_event_ms` — which starts at the
  `invoke` call and includes pool-queue wait (D100); if every target fails before it, the
  router sends one OpenAI Realtime `error` server event and closes 1011 (same shape as a
  post-commit error, D81/D83). After it, a failure is a server `error` event then WebSocket
  close 1011 (D67).
- **Usage and cost (D83, D100)**: `provider_host` measures committed session seconds (whole
  seconds → `measures {"seconds": N}`); the realtime handler sums `response.done` usage into
  the token columns under the D85 convention — `tokens_in = input_tokens −
  input_token_details.cached_tokens` (clamp 0), `cached_tokens_in =
  input_token_details.cached_tokens`, `tokens_out = output_tokens`. One `requests` row and
  one `request_attempts` row per attempted target: the winning attempt carries the committed
  duration, usage and tokens; failed open attempts carry their status, latency and error.
  `telemetry` computes cost from them.
- **Close codes**: normal close 1000; idle/max duration 1000 with a reason; provider failure
  or trap 1011.
- **No tool resolution, no failover after commit, one request row per session and one
  attempt row per attempted target** (D61, D68, D100). After open the session is bounded by
  `realtime_idle_s`/`realtime_max_s` only (`total_ms`/`idle_ms` do not apply); each open
  attempt is bounded by `first_event_ms` from the invoke call, pool-queue wait included
  (D82, D100).
- The host drives the session's wasm store on one long-lived `run_concurrent` task for the
  whole session, talking to the ingress handler through channels (D124); the module awaits
  `ws-handle.recv` as an `async func` (D124) so a socket wait never blocks the store event
  loop.
- Upstream WebSocket: the module opens it with the host `ws-connect` call; the target host
  must be in its descriptor's `hosts` allowlist (D57). An HTTP upgrade refusal returns the
  status text and a bounded, sanitized body in the error string (D123); the module maps a
  JSON error envelope to a `provider-error` with the upstream status/code/message (else
  `upstream_error` with that string), which the client sees on the server `error` event and
  the attempt row records.
