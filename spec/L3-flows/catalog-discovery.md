# Flow — Catalog discovery (an agent picks up all models)

- **Trigger.** An agent pointed at the router asks what models it offers: a models list request
  (`GET /v1/models`, in the client's wire format).
- **Preconditions.** At least one provider module registered.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent
    participant I as ingress
    participant Cat as catalog

    A->>I: list models (any key — D15)
    I->>Cat: all models
    Cat-->>I: every model by name · fallback chain · capabilities
    I-->>A: ALL accumulated models
```

Tools are discovered over MCP: [mcp-tool-call.md](./mcp-tool-call.md).

## Open

- Exact listing routes and wire shapes — the client's wire format decides the model list
  (OpenAI `/v1/models`).
- Whether models from a provider that is currently unhealthy stay listed — Q19/D22.
