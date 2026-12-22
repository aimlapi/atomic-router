# Flow — Realtime session (OpenAI Realtime face, module-side adaptation, D42/D44/D58)

- **Trigger.** A client opens an OpenAI Realtime WebSocket:
  `GET /v1/realtime?model=<name>` (the path the OpenAI SDK derives) on `ingress`.
- **Preconditions.** The model resolves (via alias + catalog) to a plugin with a `realtime`
  model; `max_realtime_sessions` (16) not exceeded.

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

    C->>I: GET /v1/realtime?model=… (WebSocket upgrade)
    I->>R: plan(model name)
    R->>Cat: alias → canonical name, targets
    R-->>I: ordered chain
    I-->>C: 101 Switching Protocols
    loop until one opens, before the first server event (commit point)
        I->>H: invoke(surface=realtime, model=target, session payload)
        H->>P: invoke(call) → session-handle (inbound, outbound)
        P->>U: provider-native realtime protocol (module-side adaptation)
    end
    par client to model — inbound
        C->>I: OpenAI Realtime client event (JSON)
        I->>H: item
        H->>P: inbound stream item (verbatim JSON, D58)
        P->>U: provider-native event
    and model to client — outbound
        U-->>P: provider-native event
        P-->>H: OpenAI Realtime server event (JSON)
        H-->>I: outbound stream item
        I-->>C: OpenAI Realtime server event
    end
    Note over C,U: session ends: client close, peer close, idle (300 s) or max (3600 s)
    I->>Tel: one request row (kind=realtime, latency = session duration)
```

## Notes

- **Exception to invariant 4 (D58):** the payload at the wasm boundary is OpenAI Realtime JSON
  — the session object in, event objects out/in on the two streams. The module adapts Gemini
  Live / GPT-Live into OpenAI Realtime events inside.
- **Commit point** is the first server event sent to the client; an open failure before it
  moves to the next target. After it, a failure is a server `error` event then WebSocket
  close 1011 (D67).
- **Close codes**: normal close 1000; idle/max duration 1000 with a reason; provider failure
  or trap 1011.
- **No tool resolution, no failover after commit, one telemetry row per session** (D61, D68).
- Upstream WebSocket: the module opens it with the host `ws-connect` call; the target host
  must be in its descriptor's `hosts` allowlist (D57).
