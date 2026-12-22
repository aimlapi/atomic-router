# Flow — MCP admin tools (the router edits itself)

- **Trigger.** An agent calls one of the MCP tools that administer the router — configuration,
  fallback chains, providers, keys, aliases, records (D27).
- **Preconditions.** The router is running; the agent is an MCP client.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent (MCP client)
    participant M as mcp
    participant C as control
    participant S as store
    participant H as provider_host
    participant Cat as catalog

    A->>M: tools/call(admin tool, args)
    M->>C: the same operation as the admin HTTP API
    C->>S: write (SQLite)
    C->>H: load · unload · configure modules
    C->>Cat: refresh
    S-->>C: ok
    C-->>M: result
    M-->>A: result
```

## Annotations

- **Feature parity with the admin HTTP API** (D27): every admin operation exists as an MCP tool
  with the same effect.

## Open

- Which operations exactly, and how parity is kept — Q44.
