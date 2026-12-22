# Flow — MCP tool call (search then call; opaque single in → single out, D66)

- **Trigger.** An MCP client lists or searches the router's MCP tools and calls one — an
  opaque entry: a tool or a media model (D27, D30).
- **Preconditions.** The entry is in `catalog`; its plugin is active.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent (MCP client)
    participant M as mcp
    participant Cat as catalog
    participant H as provider_host
    participant P as provider module
    participant U as Upstream API
    participant Tel as telemetry

    A->>M: tools/list (cursor pagination, page 100) or search_tool(query, limit?)
    M->>Cat: entries + FTS5 bm25 search (D70)
    Cat-->>M: matching entries (mcp_name, description, inputSchema)
    M-->>A: MCP tools

    A->>M: tools/call(mcp_name, arguments)
    M->>M: request id (UUIDv7)
    M->>Cat: resolve mcp_name → entry + plugin
    alt unknown name
        M-->>A: JSON-RPC error -32602
    else resolved
        M->>H: invoke(surface=tool|media, entry=local name, payload {"arguments": …})
        H->>P: invoke(call)
        P->>U: provider's own wire (one or many requests inside)
        U-->>P: response
        P-->>H: complete(opaque response envelope)
        H-->>M: content[] + is_error + usage measures
        M-->>A: CallToolResult (content, isError)
        M->>Tel: request row (kind=mcp_tool) + one attempt row; cost from usage measures (D62)
    end
```

## Notes

- **Opaque** (D26, D30, D66): the manifest supplies the MCP tool's `description` and
  `inputSchema`; the arguments JSON passes through unvalidated; the module encapsulates
  every multi-step exchange. One synchronous `complete` result within `tool_run_ms` (60 s)
  or `media_ms` (300 s); no async run handle in v1.
- Registered MCP name = composite name (D64). `search_tool` is FTS5 `bm25` over name,
  description, tags and schema text, default limit 10, max 50; its result is text content
  JSON `{"results":[{"name","description","plugin_id","score"}]}`.
- A provider failure in a `tools/call` is returned as `CallToolResult{isError:true}` with a
  text JSON error (D67); no failover (an entry belongs to exactly one plugin).
- Standardized models are not MCP tools in v1 (D74).
