# Flow — Admin operations: MCP admin tools and admin REST (D37, D63)

- **Trigger.** An agent calls one of the 39 `admin_*` MCP tools, or an operator/script calls
  the matching route under `/api/v1/admin`.
- **Preconditions.** Router running; for REST, `Authorization: Bearer <token>` from
  `<managed_dir>/admin.token` (D69, D79; constant-time, rotatable live). The MCP admin
  tools are any-key by default (D79) unless `[mcp] require_token = true` (then every `/mcp`
  request carries a configured `[auth] data_tokens` token, D211) and the MCP plane checks
  the `Host` allowlist (D135); anything reaching `/mcp` can call all `admin_*` tools.
- **REST request rules (D203).** `Content-Type: application/json` is required only when
  the request has a body; empty-body POST/PUT/DELETE needs no Content-Type. Plugin
  references in `admin_plugins_get` and the settings routes accept the unique short name /
  slug next to the full id, and a miss lists `details.candidates`. Alias path parameters
  percent-encode `/` as `%2F` (D200).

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

- **Parity by construction** (D37, D63): 39 functions, each annotated `#[admin_op]`, generate
  the axum route and the MCP tool (name, description from the function's doc comment, JSON
  input schema, text-JSON result; D105).
  The list, REST paths and MCP names are the table in
  [`data-shapes.md`](../data-shapes.md) §6.
- REST auth: bearer token checked by `control` on every REST request (constant-time,
  re-read from `admin.token` per request, D136); missing/wrong → 401 `unauthorized`
  envelope. MCP admin tools ride the MCP plane (D15, D79) — any-key by default, or gated by
  `[mcp] require_token = true` + `[auth] data_tokens` (D211); they need no admin token
  and may read settings and change configuration. `admin_settings_list {"reveal": true}` over
  MCP returns plaintext secrets only with the admin bearer on the MCP request or `[mcp]
  reveal_secrets = true`; otherwise it is masked like `reveal=false` (D135). Every admin op
  logs one INFO `admin op` line (`op`, `surface`, `ok`, `error_code`, D136).
- Shapes, path keys, list wrapper (`{"items":[...]}`), flat MCP arguments and error
  `details`: `data-shapes.md` §6 (D93). `admin_records_list` adds filter-wide counts
  (`by_model`, `by_alias`, `by_plugin`) and budget status to its JSON response, accepts
  `alias?`/`plugin?` filters, and its REST route also exports CSV (`?format=csv` or
  `Accept: text/csv`; all matching rows up to 10,000, pagination ignored; D141, D142). A `RouterError` over REST is the admin envelope with
  its HTTP status; over MCP it is `CallToolResult{isError:true}` with the same error JSON
  text (D81). Lifecycle failures: `invalid_descriptor`, `invalid_skill`, `install_failed`,
  `conflict` 409; an admin refresh whose describe traps/times out returns the `Plugin` with
  `status = error` (200, D109); a wrong-contract install returns the `incompatible` plugin
  record (D84).
- Resource nouns are canonical: **plugins, settings, aliases, models, tools, records**
  (D54). Settings of kind `secret` are masked `"••••"` unless `reveal=true` (REST,
  bearer-gated; over MCP gated by the admin bearer or `[mcp] reveal_secrets`, D135).
- Admin REST POST/PUT/DELETE require `Content-Type: application/json` when the body is
  non-empty (wrong or missing → 415 `unsupported_media_type`); an empty body needs no
  header. Bodies over `body_limit_bytes` → 413 `payload_too_large` (D115, D203).
- Admin operations are not written to `requests` (D68).

## Admin UI on the same listener (D131, D132)

The admin listener also serves the embedded SolidJS SPA (`ui/dist`, crate
`atomic-router-admin-ui`) on every non-API `GET`/`HEAD` path (`/`, client routes,
`/assets/*`); the SPA calls the same 39 REST routes with the same bearer token from
`<managed_dir>/admin.token`, stored in the browser's `localStorage`. `/api/v1/admin/*`
behavior is unchanged and unknown `/api/...` paths stay JSON 404. Flow:
[`admin-ui.md`](./admin-ui.md).
- **v0.5.0 operations (D261–D266, D272).** 26–29 plugin updates (`admin_plugins_updates`,
  `admin_plugins_updates_check`, `admin_plugins_update`, `admin_plugins_update_all`),
  30–35 registries (`admin_registries_list|get|add|remove|sync|plugins`) and 36–39 OAuth
  (`admin_plugin_oauth_start|status|complete|disconnect`). Every admin error may carry
  `details.hint`, `details.example` and `details.docs` (D264). `Plugin` JSON carries
  `update: PluginUpdate | null`; `admin_plugins_install` accepts `replace`. The callback
  `GET /oauth/callback` is served on the admin listener without a bearer token (state
  bound, HTML only). Shapes: [`data-shapes.md`](../data-shapes.md) §6.
