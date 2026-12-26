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
    M->>Cat: entries + FTS5 OR/prefix search, priced first then bm25 (D70, D204)
    Cat-->>M: matching entries (mcp_name, description, inputSchema)
    M-->>A: MCP tools

    A->>M: tools/call(name, <short>:<local_name> or declared short name, arguments)
    M->>M: request id (UUIDv7)
    M->>Cat: resolve mcp_name → <short>:<local_name> → declared short name → entry + plugin (D137, D201)
    alt ambiguous declared name
        M-->>A: JSON-RPC -32602 listing candidate registered names (priced first) + resolvable example
    else unknown name (after one lazy refresh when eligible, D99)
        M-->>A: JSON-RPC -32602 unknown tool with did-you-mean candidates
    else resolved
        M->>H: invoke(surface=entry.kind, entry=manifest.name, opaque.request/v1 envelope incl. schema)
        H->>P: invoke(call)
        P->>U: provider's own wire (one or many requests inside)
        U-->>P: response
        P-->>H: complete(opaque response envelope)
        H-->>M: content[] + is_error + usage measures
        M-->>A: CallToolResult (content, isError)
        M->>Tel: request row (kind=mcp_tool) + one attempt row (entry = manifest.name); cost from usage measures (D62)
    end
```

## Notes

- `tools/list` puts `search_tool` first, then the 25 admin tools, then catalog entries
  (D204); `search_tool` OR/prefix matching is described in `data-shapes.md` §6, and a
  zero-result response carries a `hint`.
- **Opaque** (D26, D30, D66): the manifest supplies the MCP tool's `description` and
  `inputSchema`; the arguments JSON passes through unvalidated; the module encapsulates
  every multi-step exchange. One synchronous `complete` result within `tool_run_ms` (60 s)
  or `media_ms` (300 s), unless the entry's `timeout_ms` overrides it (`0` = none, clamped
  30 days, capped by `total_ms`, D248, D256); no async run handle in v1.
- **Name resolution (D137):** `tools/call` resolves the exact/normalized registered
  `mcp_name` first, then the declared plugin-local `manifest.name` when exactly one entry
  has it; ambiguity returns `-32602` with the candidate registered names, a miss returns
  `-32602` with the closest registered names (`did you mean`). `tools/list` and
  `search_tool` keep showing registered names only.
- **Lazy refresh on a name miss (D99):** an unknown name triggers one lazy refresh when the
  plugin's `described_at` is older than `refresh_min_interval_ms` (single flight), retries
  the lookup once, then answers `-32602` if still unknown. `tools/list` and `search_tool`
  never trigger lazy refresh.
- Registered MCP name = composite name (D64). `search_tool` is FTS5 over `entries_fts`
  (mcp_name, local name, description, tags, schema text): the query is split into words,
  stopwords and 1-char tokens are dropped, an OR of prefix terms is built, and ranking is
  known-price entries first, then `bm25` ascending, then `sort_price`, then `mcp_name`
  (D204); default limit 10, clamped to 1..50; a zero-result response adds a `hint`. Its
  result is text content JSON `{"results":[{"name","description","plugin_id","score"}]}`
  where `name` is the registered `mcp_name` (data-shapes §6). `tools/list` order is
  `search_tool`, then the 25 admin tools sorted by name, then catalog entries sorted by
  `mcp_name`, page 100 (D204).
- **Addressing rule (D90):** `surface = entry.kind` (deadline `tool_run_ms` for `tool`,
  `media_ms` for `media`), `entry = manifest.name` (plugin-local), payload is the full
  `atomic-router.opaque.request/v1` envelope including `schema`; the attempt row records
  `manifest.name`.
- A provider failure in a `tools/call` is returned as `CallToolResult{isError:true}` with a
  text JSON error (D67); no failover (an entry belongs to exactly one plugin).
- Standardized models are not MCP tools in v1 (D74).


## Nested dependency calls (D148)

- When an invoked entry is a combo tool, the plugin calls `call-plugin` to a declared
  dependency's entry or model; the host validates the declaration, the dependency's
  installed state and the entry/model, runs the nested `invoke` in the dependency's
  sandbox (settings, hosts, `/data`, surface deadline capped by the outer deadline, depth ≤
  8), returns the same normalized envelope, and appends one `request_attempts` row to the
  same request (dependency `plugin_id`, entry/provider_model, usage, cost, `attempt_index`
  in occurrence order). `requests.cost_usd` and the budget include nested cost; the
  commande caller's answer decides whether a nested failure fails the tool result.
