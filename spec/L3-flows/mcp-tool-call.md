# Flow — MCP tool call (search, then call; opaque single in → single out)

- **Trigger.** An MCP client lists or searches the router's MCP tools and calls one. A tool here
  is anything exposed over MCP: a media model, a tool, or a standardised model (D27).
- **Preconditions.** The entry is in `catalog`; some provider module serves it.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent (MCP client)
    participant M as mcp
    participant Cat as catalog
    participant H as provider_host
    participant P as provider module
    participant U as Upstream API

    A->>M: search_tool(query) — or tools/list
    M->>Cat: hybrid search: full-text (BM25) + semantic (vector index)
    Cat-->>M: matching entries
    M-->>A: MCP tools

    A->>M: tools/call(name, input)
    M->>Cat: resolve name
    Cat-->>M: provider module + entry
    M->>H: invoke(surface, model, payload)
    H->>P: invoke — opaque payload
    P->>U: provider's own wire (one or many requests)
    U-->>P: response
    P-->>H: opaque result
    H-->>M: result
    M-->>A: tool result — single in, single out
```

## Annotations

- **Opaque** (D26, D30): the module's manifest supplies the MCP tool's name, description and
  `inputSchema`; the packet is not validated or translated; the module encapsulates every
  multi-step exchange (upload a reference, poll an id, then answer).
- A standardised model exposed as an MCP tool goes through `routing` (model choice, fallback
  chain) rather than a direct tool resolve (D27).

## Open

- The MCP revision and transport, tool naming — Q42 (search settled: D28).
- Where the embeddings come from — Q47; how the two rankings merge — Q48.
- The opaque call envelope — Q43.
