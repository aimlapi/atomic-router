# Flow — Catalog discovery (an agent picks up all models and tools)

- **Trigger.** An agent pointed at the router asks what it offers: a models list request
  (`GET /v1/models`), a tool catalog request, or tool definitions for a request.
- **Preconditions.** At least one provider module registered.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent
    participant I as ingress
    participant Cat as catalog

    A->>I: list models (any key — D15)
    I->>Cat: all models
    Cat-->>I: every model by name · providers serving it · capabilities
    I-->>A: ALL accumulated models
    A->>I: list tools (any key — D15)
    I->>Cat: all tools
    Cat-->>I: every tool manifest
    I-->>A: ALL accumulated tools
```

## Open

- Exact listing routes and wire shapes — the client's wire format decides the model list
  (OpenAI `/v1/models`); the tool listing shape is Q23.
- Whether models from a provider that is currently unhealthy stay listed — Q19.
