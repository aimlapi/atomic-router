# Flow — Admin operations: MCP admin tools and admin REST (D37, D63)

- **Trigger.** An agent calls one of the 19 `admin_*` MCP tools, or an operator/script calls
  the matching route under `/api/v1/admin`.
- **Preconditions.** Router running; for REST, `Authorization: Bearer <token>` from
  `<managed_dir>/admin.token` (D69).

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent (MCP) or Operator (REST)
    participant M as mcp
    participant Ctl as control
    participant S as store
    participant H as provider_host
    participant Cat as catalog

    A->>M: tools/call(admin_<resource>_<verb>, args)
    M->>Ctl: same annotated function as the REST handler (D37)
    Ctl->>S: write via store (SQLite transaction)
    Ctl->>H: describe · install · configure modules
    Ctl->>Cat: refresh catalog / FTS
    S-->>Ctl: ok
    Ctl-->>M: result (JSON)
    M-->>A: CallToolResult (text JSON)

    Note over A,Ctl: REST twin: POST/GET/PUT/DELETE /api/v1/admin/<resource>… with Bearer token
```

## Notes

- **Parity by construction** (D37, D63): 19 functions, each annotated `#[admin_op]`, generate
  the axum route and the MCP tool (name, description, JSON input schema, text-JSON result).
  The list, REST paths and MCP names are the table in
  [`data-shapes.md`](../data-shapes.md) §6.
- REST auth: bearer token checked by `control`; missing/wrong → 401 `unauthorized` envelope.
  MCP admin tools ride the any-key MCP plane (D15, D69).
- Resource nouns are canonical: **plugins, settings, aliases, models, tools, records**
  (D54). Settings of kind `secret` are masked unless `reveal=true`.
- Admin operations are not written to `requests` (D68).
