# Flow — Admin UI: the embedded SPA on the admin listener (D131, D132)

- **Trigger.** An operator opens `http://127.0.0.1:8789/` (or any client route such as
  `/plugins/:id` or `/records/:id`) in a browser.
- **Preconditions.** Router running; `<managed_dir>/admin.token` exists (first boot
  creates it).

```mermaid
sequenceDiagram
    autonumber
    participant B as Browser (SPA)
    participant UI as admin_ui (embedded ui/dist)
    participant Ctl as control (/api/v1/admin)
    participant S as store

    B->>UI: GET / or client route (no auth)
    UI-->>B: index.html (no-cache); hashed /assets/* (immutable); other committed ui/dist files by path
    Note over B: Login screen — token from <managed_dir>/admin.token
    B->>Ctl: GET /api/v1/admin/plugins (Authorization: Bearer <token>)
    alt token ok
        Ctl->>S: read
        S-->>Ctl: data
        Ctl-->>B: 200 {"items":[...]}
        B->>Ctl: the 25 admin ops (Bearer token, same-origin fetch); Connect page calls GET /api/v1/admin/connect
        Ctl-->>B: JSON, or {"error":{code,message,details?}}
    else missing/wrong token
        Ctl-->>B: 401 {"error":{"code":"unauthorized",...}}
        Note over B: clear localStorage token, back to Login
    end
```

## Notes

- Serving and route rules: D132, D256 (any committed `ui/dist` file, e.g. `/fonts/*` and the
  Inter OFL notice, is served by its relative path before the `index.html` fallback). Shapes:
  [`data-shapes.md`](../data-shapes.md) §6.
- `GET /healthz`, `GET /readyz` and `GET /metrics` on the admin listener are explicit
  unauthenticated routes before the SPA fallback (JSON status; Prometheus text, aggregate
  counters only) — never `index.html` (D136).
- `/api/v1/admin/*` stays exactly as before (bearer auth, 25 ops, admin JSON 404/405
  envelopes); unknown `/api/...` paths stay JSON 404 and are never swallowed by the SPA
  fallback. Static assets and `index.html` need no auth.
- The SPA keeps the token in `localStorage` (`atomic-router.admin-token`) and sends
  `Authorization: Bearer <token>` on every API call; any 401 clears it and returns to
  Login. Same-origin fetch — no CORS.
- The Connect page (`ui/src/pages/Connect.tsx`, D191, D209) calls `admin_connect_info`
  (`GET /api/v1/admin/connect`) and shows the bound data/MCP/admin URLs with copy buttons,
  the data-plane key rule (`any` vs `required` from `[auth] data_tokens`) separate from the
  MCP plane (`[mcp] require_token`, D231), per-client snippets
  (Freehand as copy-paste `freehand --provider openai-chat …` and `freehand mcp add …
  commands plus a `~/.freehand/config.json` snippet, Claude Code, Cursor, OpenAI SDK,
  generic MCP), a prominent “MCP is admin” warning that the MCP endpoint exposes all 25
  `admin_*` tools without the admin token (linking the `atomic-router-security` skill),
  the admin token path with a `cat` copy command (never the token value) and the bundled
  skill URIs. In `required` mode the snippets and key field render `<your data_token>` and
  the data-plane placeholder `<your data_token>` and the configured token count instead of
  the sample key; MCP snippets keep the any-key sample unless `[mcp] require_token = true`
  (D209, D231). The Freehand sample uses a chat model from a plugin with all required
  settings configured, else `<chat-model>` (D233).
- Plugins and Settings show the shipped plugins' display names, one-line purpose, price /
  free-limit summary, key signup link and data-flow line from the static help map
  (`ui/src/lib/pluginHelp.ts`), with the wasm slug secondary and a “How to set a key”
  helper (D210). Records (`ui/src/pages/Records.tsx`) filters by kind/status/model/alias/plugin,
  shows the filter-wide counts and remaining budget from `admin_records_list`, and exports
  CSV with the same filters (REST `?format=csv`, all matching rows; D141, D142); the list
  shows `entry ?? model` under “Model / entry” for `mcp_tool` rows, and record detail shows
  the estimated `prompt_breakdown` (D140). Overview shows a three-step first-run Get
  started checklist (start/connect, set a provider key, try a tool) and Login puts the
  `cat <managed_dir>/admin.token` command and `atomic-router connect` up front (D210).
- The SPA source is `ui/` (SolidJS + Vite + TypeScript + Tailwind v4, tokens/kit ported
  from aimlapi-front); `npm run build` writes the committed `ui/dist`, embedded into the
  binary by `crates/admin-ui` with `include_dir!` (D131).
