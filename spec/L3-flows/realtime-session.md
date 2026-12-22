# Flow — Realtime session (OpenAI Realtime face, module-side adaptation)

- **Trigger.** A client opens an OpenAI Realtime WebSocket (`GET /v1/realtime?model=…`, the
  path the OpenAI SDK derives) to the router.
- **Preconditions.** The model resolves to a provider module that serves realtime.

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant R as routing
    participant H as provider_host
    participant P as provider module
    participant U as Upstream realtime API

    C->>I: WebSocket upgrade — OpenAI Realtime, model=…
    I->>R: target (model name)
    R-->>I: provider module
    I-->>C: 101 Switching Protocols
    I->>H: open realtime session
    H->>P: invoke(realtime, model, session)
    P->>U: provider's native realtime protocol
    par client to model
        C->>I: OpenAI Realtime client events
        I->>H: events
        H->>P: events
        P->>U: provider-native events — module-side adaptation (D44)
    and model to client
        U-->>P: provider-native events
        P-->>H: OpenAI Realtime events
        H-->>I: events
        I-->>C: OpenAI Realtime server events
    end
```

## Open

- Session limits, close codes, flow control — not yet specified for the router.
- How the module opens the upstream WebSocket — Q52.
