# atomic-router admin UI

SolidJS + Vite + TypeScript + Tailwind v4 SPA for the atomic-router admin REST API
(`/api/v1/admin/*`). Styled after aimlapi-front: the design tokens in
`src/styles/tokens.css` and the `@theme inline` mapping in `src/styles/main.css` are copied
from `aimlapi-front/app/assets/css`, and the local UI kit in `src/components/ui` ports its
`app/components/ui` recipes (Button/Input/Label/Dialog/DropdownMenu/Tabs/Badge) to Solid.

## Build

```sh
cd ui
npm ci          # or npm install
npm run build   # writes ui/dist (committed)
```

`ui/dist` is committed and embedded into the `atomic-router` binary at compile time by
`crates/admin-ui` (`include_dir!`). Rust builds and tests do **not** need Node — rebuild the
UI only when `ui/src` changes and commit the new `ui/dist` together with the source.

```sh
npm run typecheck   # tsc --noEmit
npm run test        # Vitest unit tests for pure helpers (src/lib/*.test.ts)
npm run dev         # Vite dev server; proxies /api to the admin listener at 127.0.0.1:8789
```

CI runs `npm run build`, `npm run typecheck`, `npm run test` and a `ui/dist` freshness check.

## Pages and ops

Every page is wired to the real REST API (20 admin ops, `spec/data-shapes.md` §6):

| Page | Route | Ops |
| --- | --- | --- |
| Login | (no token) | `GET /plugins` token probe |
| Overview | `/` | plugins, models, tools, aliases, settings, records (latest 500); first-run Get started guidance |
| Connect | `/connect` | `admin_connect_info` (`GET /api/v1/admin/connect`): bound URLs with copy buttons, separate data-plane/MCP key states, per-client snippets (Freehand, Claude Code, Cursor, OpenAI SDK, generic MCP), admin token path, bundled skill URIs |
| Plugins | `/plugins` | `admin_plugins_list/install/refresh/remove` |
| Plugin detail | `/plugins/:id` | `admin_plugins_get`, `admin_plugins_refresh/remove`, `admin_settings_set` |
| Models | `/models` | `admin_models_list/set_price/reset_price` |
| Tools & media | `/tools` | `admin_tools_list/search/set_price/reset_price` |
| Settings | `/settings` | `admin_settings_list/set` (masked secrets; REST `reveal=true` returns plaintext — the UI talks to REST with the bearer) |
| Aliases | `/aliases` | `admin_aliases_list/set/remove` |
| Records | `/records` | `admin_records_list` (kind/status/model/alias/plugin/limit, `before` cursor; counts, budget, CSV export) |
| Record detail | `/records/:id` | `admin_records_get` (request + prompt breakdown + attempts) |

## Auth

The SPA is served same-origin on the admin listener (`[listen] admin`, default
`127.0.0.1:8789`). Static files need no auth. The token from `<managed_dir>/admin.token`
(default `~/.atomic-router/admin.token`) is pasted on the Login screen, kept in
`localStorage` (`atomic-router.admin-token`) and sent as `Authorization: Bearer <token>`
on every API request; any 401 clears it and returns to Login.

## Theme

Light/dark toggle in the sidebar, persisted in `localStorage` (`atomic-router.theme`),
defaulting to `prefers-color-scheme`. `src/styles/tokens.css` is the single source of truth
for the HSL variable palette (light + dark), mapped to Tailwind colors in `main.css`.
