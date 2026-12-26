# Admin API, admin operations, and the Admin UI

> Scope: the admin REST API, admin operations (REST/MCP parity), and the embedded Admin UI.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D19. The control plane is a local admin HTTP API, no CLI

*2026-12-21*

**Decision.** The operator drives atomic-router through a local admin HTTP API on the
control-plane listener. No CLI ships. Every operator action — providers, keys, aliases,
catalog, records — is an HTTP call. (Q5 = B, without the CLI.)

**Why.** One surface to document, script and call from anywhere — including agents. Nothing
extra to build or keep in sync.

**Cost.** A script has to curl it; no shell ergonomics out of the box. The API's shape,
port and auth are still open — Q31.

*Extended by D27:* the same operations are also MCP admin tools with feature parity.

---

### D34. The admin API is REST resources under a prefix, with room for a web UI

*2026-12-21*

**Decision.** The admin HTTP API is REST resources over the state, under a path prefix
(`/<prefix>/plugins`, `/<prefix>/settings`, `/<prefix>/aliases`, `/<prefix>/models`,
`/<prefix>/tools`, `/<prefix>/records`): install a plugin by id, list/remove plugins, get and
run through settings, aliases, catalog, records. The prefix leaves room to serve a web UI
alongside it later (Q31 = A).

**Why.** One resource per thing the operator thinks about; a prefix means a future UI can live
on the same surface without a second server. Scriptable with curl, and the MCP admin tools
(D27) mirror the same resources.

**Cost.** A prefix name to pick; whether the admin API has its own listener and port is still
open — Q55.

---

### D37. Admin operations are Rust functions; one macro generates the REST route and the MCP tool

*2026-12-21*

**Decision.** Admin operations are written once as Rust functions annotated with a macro that
generates **both** the admin REST route (under `/api/v1/admin`) and the admin MCP tool. The
two surfaces are on par structurally — parity by construction (Q44). The operations include:
install / remove a provider, search tools, see the logs, edit the fallback chains and model
tables, settings, aliases, records — the router's whole administration.

**Why.** "Feature parity with the HTTP API" is only credible if it is not a checklist: one
annotation, two faces. The MCP surface is how an agent edits the router's settings.

**Cost.** The macro has to understand argument and result types well enough to emit both a
REST schema and an MCP input schema. The complete operation list is still open — Q59.

---

### D63. Admin operations: 19 operations, canonical resources, REST and MCP from one function

*2026-12-23*

**Decision.** Canonical resources: plugins, settings, aliases, models, tools, records. The
complete operation set — REST under `/api/v1/admin`, one MCP admin tool each (shapes in
[`spec/data-shapes.md`](../spec/data-shapes.md)):

| resource | operations (MCP tool names; REST paths in data-shapes) |
| --- | --- |
| plugins | `admin_plugins_list`, `admin_plugins_get`, `admin_plugins_install`, `admin_plugins_remove`, `admin_plugins_refresh` |
| settings | `admin_settings_list`, `admin_settings_set` |
| aliases | `admin_aliases_list`, `admin_aliases_set`, `admin_aliases_remove` |
| models | `admin_models_list`, `admin_models_set_price`, `admin_models_reset_price` |
| tools | `admin_tools_list`, `admin_tools_search`, `admin_tools_set_price`, `admin_tools_reset_price` |
| records | `admin_records_list`, `admin_records_get` |

Both faces stay: scripts and people curl REST; agents use the MCP admin tools (D37). The
`#[admin_op]` macro in `crates/control-macros` generates the axum route and the MCP tool
registration (name, description, input schema from the argument struct with `schemars`,
result as MCP text JSON) from one annotated async function.

**Why.** Three resource lists disagreed and the operation set was open (Q59).

**Cost.** The macro constrains argument types (serde + schemars); secret values are masked
unless `reveal=true` (D69).

---

### D93. Admin operation shapes: path keys, flat MCP arguments, one list wrapper, error details

*2026-12-23*

**Decision.** `spec/data-shapes.md` §6 is normative for all 19 operations. Rules: all admin
JSON is snake_case; every list returns `{"items":[...]}` (including `admin_tools_search`);
`search_tool` keeps its `{"results":[...]}` shape. Every path parameter is percent-encoded.
`{plugin_id}` in a path accepts `plugins.id` **or** `plugins.plugin_key` (resolved by id
then key); model price routes address the row's full primary key
`/models/{plugin_id}/{surface}/{declared_name}/price`; tool price routes address
`/tools/{plugin_id}/{kind}/{local_name}/price`. An MCP admin tool takes one flat JSON
argument object whose properties are the union of the operation's path, query and body
fields (same names); it returns the same JSON as the REST body as MCP text content, and a
`RouterError` as `CallToolResult{isError:true}` with the same error JSON text (D81).
Admin REST error envelope: `{"error":{"code","message","details"?}}`; extraction failures
are 400 `invalid_request`. Response item shapes (`Plugin`, `Descriptor`, `Setting`,
`Alias`, `Model`, `ToolEntry`, `Record`, `Attempt`) are defined in data-shapes §6 with
field types and optionality.

**Why.** The 19 operations were names and prose; price routes could not address a row and
list/search wrappers disagreed.

**Cost.** A larger §6; every field is explicit once.

---

### D114. Error `details` live on `RouterError`; data-plane envelopes carry no `details`

*2026-12-23*

**Decision.** `RouterError.details` keeps every documented shape (D81, D105, D109), but it
is serialized only in the **admin REST** envelope and the **MCP** tool-error JSON text. The
data-plane envelopes (OpenAI, Anthropic, Decisions) have no `details` field: a data-plane
client sees `code`/`type` and `message` (the message names the deadline, setting or limit
where relevant), and the request record carries `error_code` / `error_message`. No
data-plane shape is added. Amends D81/D105 wording where it implied details on the data
plane.

**Why.** P2/P5 implementation deviation: the mandated OpenAI/Anthropic/Decisions envelopes
cannot carry `details` (e.g. `overloaded` sets `details.limit` on `RouterError` but the
OpenAI envelope drops it).

**Cost.** Data-plane clients get message text only; records and admin/MCP keep details.

---

### D115. Admin REST request validation: `application/json` (415) and `body_limit_bytes` (413)

*2026-12-23*

**Decision.** Admin REST POST/PUT require `Content-Type: application/json` (media type
before `;`, case-insensitive; missing or wrong → 415 `unsupported_media_type`) and read the
body capped at the configured `limits.body_limit_bytes` (over → 413 `payload_too_large`,
not a hard-coded 1 MiB 400). `Control` carries `body_limit_bytes`, passed from the
composition root; `control::router::extract_args` performs both checks. Everything else in
admin REST (bearer auth, 404/405, argument extraction, 19 ops) is unchanged. Completes the
D69 posture ("POST/PUT require `application/json`") on the admin listener; test
`p4_admin_rest_validation`.

**Why.** The admin listener was the only POST/PUT surface skipping the documented
content-type check and using the wrong body cap.

**Cost.** Two `Control` arguments/checks; no new admin op or shape.

---

### D131. Admin UI: a SolidJS + Tailwind v4 SPA embedded into the binary

The admin surface gets a browser UI packed into the same `atomic-router` binary (user
request 2026-12-24: "the admin functions need UI … solidjs SPA with tailwind styled after
aimlapi's frontend"). A single-page app lives under `ui/` and its build output is embedded
at compile time.

- **Stack**: `solid-js` 1.9.21, `@solidjs/router` 0.15.4, `vite` 7.3.8,
  `vite-plugin-solid` 2.11.17, `typescript` 5.9.3, `tailwindcss` 4.3.5 +
  `@tailwindcss/vite` 4.3.5, `class-variance-authority` 0.7.1, `clsx` 2.1.1,
  `tailwind-merge` 3.7.3; `ui/package-lock.json` is committed. No component library and no
  icon runtime.
- **Look**: D63's admin surface styled as a sibling of aimlapi.com's app.
  `ui/src/styles/tokens.css` is aimlapi-front's `app/assets/css/tokens.css` verbatim (HSL
  variable palette, light + dark, brand blue, success/warning/danger) and
  `ui/src/styles/main.css` copies its `@theme inline` mapping (same radius tokens, Inter
  font stack, focus ring utilities); `ui/src/components/ui` ports aimlapi-front's
  `app/components/ui` recipes (Button + button-variants, Input + input-variants, Label,
  Dialog, DropdownMenu, Tabs, Badge) from Vue to Solid with the same Tailwind classes.
  Light/dark toggle in the sidebar (`localStorage` `atomic-router.theme`, default
  `prefers-color-scheme`).
- **Pages — the whole admin surface (19 ops)**: Login; Overview (router status + quick
  stats from live data); Plugins list + install (source, optional pre-hook settings) +
  detail (record, descriptor models/tools/skills, settings, refresh, remove);
  Models (catalog, capabilities, operator price editor + reset); Tools & media (catalog,
  FTS search, schemas, operator price editor + reset); Settings (masked secrets, reveal,
  edit/clear per kind); Aliases (create/edit/delete); Records (kind/status/model/limit
  filters, `before` cursor Load more) + detail with attempts. All wired to
  `/api/v1/admin`, snake_case shapes exactly as `data-shapes.md` §6, error envelopes
  rendered as-is; no fake data.
- **Embedding**: crate `crates/admin-ui` (package `atomic-router-admin-ui`) embeds the
  committed build output `ui/dist` with `include_dir` 0.7.4
  (`include_dir!("$CARGO_MANIFEST_DIR/../../ui/dist")`). `ui/dist` (index.html + hashed
  `assets/*` + `favicon.svg`) is committed, so Rust builds and tests need no Node.
  `include_dir = "=0.7.4"` and `tower = "=0.5.3"` (`util`; `Router::oneshot` for the
  API/SPA dispatch) are added to `[workspace.dependencies]`. The crate depends only on
  `atomic-router-control`; `atomic-router` calls
  `atomic_router_admin_ui::admin_listener(control)` instead of
  `atomic_router_control::router(control)`; workspace member 22, allowlist updated.
- **Build pipeline**: `cd ui && npm ci && npm run build` (Vite → `ui/dist`, emptyOutDir);
  commit `ui/src` and `ui/dist` together. `npm run typecheck` (`tsc --noEmit`);
  `npm run dev` proxies `/api` to the admin listener at `127.0.0.1:8789`. The Rust
  verification sequence does not run Node (the committed dist is what gets embedded).

**Trade-off.** The committed hashed bundle (index.html 984 B, favicon.svg 397 B, JS
182,206 B, CSS 43,226 B — 226,813 B raw; release binary 47,835,040 → 48,299,616 B,
+464,576 B) sits in git and in the binary; in exchange the binary is self-contained and
the Rust build stays Node-free. Rebuilding the UI is a manual step when `ui/src` changes;
`crates/admin-ui/build.rs` emits `cargo:rerun-if-changed=../../ui/dist` so a rebuilt dist
actually recompiles the embedding crate, and `p7_admin_ui` pins `ui/dist` on disk to the
embedded copy. `ui/src/styles/main.css` imports Tailwind with `source(none)` and scans
only `ui/src` + `ui/index.html`, so the committed `ui/dist` never feeds the CSS scan and
the build is reproducible from source.

**Refs.** D51, D63, D75, D79, D93, D132; `ui/README.md`; `crates/admin-ui/src/lib.rs`;
`spec/L2-components.md`; `spec/L3-flows/admin-ui.md`; `spec/L4-tech.md`;
`spec/implementation-plan.md`; `crates/atomic-router/tests/p7_admin_ui.rs`.

---

### D132. Admin listener serving and the SPA auth model

The admin listener (`[listen] admin`, default `127.0.0.1:8789`) serves the embedded SPA
next to the existing admin REST API; `/api/v1/admin/*` stays exactly as it was.

- **Dispatch**: paths equal to `/api/v1/admin` or starting with `/api/v1/admin/` go to
  `atomic_router_control::router(control)` unchanged (bearer on every request, 19 ops,
  admin JSON 404/405 envelopes). Everything else goes to the SPA router. No new API
  endpoint is added.
- **Served routes**: `GET /` and every other non-API `GET`/`HEAD` path (client routes:
  `/plugins/:id`, `/records/:id`, `/settings`, …) → embedded `index.html`,
  `Content-Type: text/html; charset=utf-8`, `Cache-Control: no-cache` (revalidate, so a
  rebuilt bundle is picked up immediately). Non-GET on a client route → JSON 405.
  `GET /assets/*` → embedded hashed asset with its content type (`text/javascript;
  charset=utf-8`, `text/css; charset=utf-8`, `image/svg+xml`, …) and
  `Cache-Control: public, max-age=31536000, immutable`; missing asset → JSON 404.
  `GET /favicon.svg` (and `/favicon.ico` when present) → embedded root file,
  `max-age=3600`. Static responses carry `X-Content-Type-Options: nosniff`.
- **JSON 404 stays JSON**: unknown `/api/...` paths (including `/api` and any
  `/api/v1/admin/*` path no route matches) return the admin envelope
  `{"error":{"code":"not_found","message":"not found"}}` with `application/json`; wrong
  method under `/api/...` → JSON 405 `method_not_allowed`. The SPA fallback never swallows
  them. `/api/v1/admin/*` unknown paths remain bearer-gated (401 without a token), as
  before.
- **Auth model**: static assets and `index.html` need no bearer token. The SPA is
  same-origin with the API (relative `/api/v1/admin/...` fetches, no CORS added). The
  Login screen probes `GET /plugins` with `Authorization: Bearer <token>`, stores the
  admin token in `localStorage` (`atomic-router.admin-token`), and sends it on every
  request. Any 401 clears the token and returns to Login. The login page shows where the
  token lives: `<managed_dir>/admin.token`, default `~/.atomic-router/admin.token`.
- **Security posture**: no cookie is used (no CSRF surface; `Authorization` is not sent
  cross-origin without CORS), but `localStorage` is readable by any script running on the
  admin origin — accepted for a loopback single-developer tool whose only scripts are the
  embedded bundle; no CSP in v1. The static assets hold no data. `/api/v1/admin/*` auth is
  unchanged and the UI performs no writes beyond the 19 admin ops.

**Refs.** D69, D79, D93, D115, D131; `crates/admin-ui/src/lib.rs`; `spec/security.md`;
`spec/data-shapes.md` §6; `spec/L3-flows/admin-ui.md`; `spec/L3-flows/mcp-admin.md`;
`docs/architecture.md`.

---

### D174. Admin UI dependency and sync views (Stream 7 of D147/D148)

*2026-12-24*

**Decision.** The admin SPA (`ui/src`, committed `ui/dist`) reads the D147/D148 plugin
fields without new admin ops.

- **Client types and API.** `Plugin` gains `dependencies`, `missing_dependencies`,
  `catalog_ttl_s`, `synced_at`, `sync_error`. `adminApi.plugins.remove(id, force?)` sends
  `DELETE /plugins/{id}?force=true` only when `force` is true; `errorDependents(error)`
  extracts `details.dependents` from a 409 remove-guard envelope.
- **Plugins list.** Dependency ids render as installed (green) / missing (amber) badges
  under the plugin name (`DependencyBadges`). A Catalog column shows a `static` badge or a
  `dynamic` badge with human TTL (`formatTtl`), last sync relative time (full timestamp in
  the tooltip) or `never synced`, and a truncated `sync_error` with an alert icon. The
  refresh button tooltip states static vs dynamic (dynamic runs `sync()` and may take a
  while); the refresh toast reports a returned `sync_error`.
- **Plugin detail.** The record card adds Dependencies (badges), Catalog (dynamic + TTL in
  seconds), Last sync and Sync error rows; a warning banner shows `sync_error`; the refresh
  tooltip matches the list and a dynamic sync failure toasts `Sync failed: …`.
- **Remove dialog (`RemovePluginDialog`, shared by list and detail).** Dependents are
  computed client-side from the installed plugin list using the same key-form rule as
  `shared::validate::dependency_plugin_key` (a pinned GitHub id → its key form, `local:` →
  itself) and listed with a `force = true` checkbox that unlocks the destructive action
  (the button stays disabled while dependents are listed and force is unchecked). A 409
  `details.dependents` response updates the list, shows the error envelope and keeps the
  dialog open.
- **Tests.** `p7_admin_ui.rs` adds a committed-bundle content check (dependency badges,
  dynamic-catalog metadata, force remove present in `ui/dist`) and an admin JSON check of
  the five fields on install/list/get.

**Refs.** D131, D147, D148; `ui/src/lib/{types,api,format,status}.ts`;
`ui/src/components/{DependencyBadges,RemovePluginDialog}.tsx`;
`ui/src/pages/{Plugins,PluginDetail}.tsx`; `crates/atomic-router/tests/p7_admin_ui.rs`.

**Tests.** `cd ui && npm ci && npm run build && npm run typecheck`;
`cargo test -p atomic-router --test p7_admin_ui` (5 tests).

---

### D191. Admin UI Connect page, first-run Overview guidance and Login token hint

*2026-12-25*

**Decision.** The embedded SPA gains a top-level **Connect** page (`/connect`, second in
the sidebar with brand emphasis, linked from Overview and Login) that renders
`admin_connect_info`: the OpenAI/Anthropic/MCP/admin/UI URLs with copy buttons, a
plain-language client key card (`any key accepted — paste atomic-router-local`, or the
`required` state with the key count and masked placeholders), copyable per-client
snippets (Freehand, Claude Code, Cursor, OpenAI SDK Python/Node, generic MCP JSON), the
admin token path with a `cat <path>` copy command (never the token value, D190), and the
bundled skill URIs. Overview shows a first-run **Get started** card (connect an agent,
install a plugin, add provider keys) whenever no plugin is installed or a required
setting is unset, plus a persistent "Connect a client" header action. Login keeps the
`cat ~/.atomic-router/admin.token` copy hint and points at Connect after sign-in.

**Why.** The failed connection was a discoverability failure: the first screen (Overview)
and the first action (adding a client) should answer "what URL and what key" without
reading the repository docs.

**Refs.** D131, D132, D190; `ui/src/pages/Connect.tsx`, `ui/src/pages/Overview.tsx`,
`ui/src/pages/Login.tsx`, `ui/src/components/Layout.tsx`.

**Tests.** `p7_admin_ui` bundle/route checks buffered in `p7_admin_ui.rs`;
`crates/atomic-router/tests/p16_connect.rs`.

---

### D209. Connect page: copy-pasteable Freehand commands, MCP = admin warning, required-mode placeholder

*2026-12-25*

**Decision.** The Connect page (`ui/src/pages/Connect.tsx`) renders the Freehand
integration as real commands built from `admin_connect_info`'s `snippets.freehand`
fields: `export ATOMIC_ROUTER_API_KEY=<key>`,
`freehand --provider openai-chat --api-base <data>/v1 --api-key-env ATOMIC_ROUTER_API_KEY
--model <chat model> -p "Say hi"` (the model is the first declared `chat` model from
`admin_models_list`, else `<chat model>`) and
`freehand mcp add atomic-router --url <mcp> --header "Authorization=Bearer <key>"`,
plus a `~/.freehand/config.json` snippet (`connections.atomic-router` with `provider:
"openai-chat"`, `api_base`, `auth: "api_key"`, `api_key_env`, `model`; top-level
`active_connection`/`provider`/`api_base`/`api_key_env`/`model`; `mcp_servers.atomic-router`
with the URL and `Authorization` header) — all flags verified against Freehand's CLI
(`--provider openai-chat --api-base --api-key-env --model`; `mcp add NAME --url URL
--header NAME=VALUE`). A prominent warning card states that the MCP endpoint exposes all
20 `admin_*` tools without the admin token (settings writes, plugin install/remove,
prices, aliases, records), in both any-key and `data_tokens` modes, linking the
`atomic-router-security` skill. In `client_key.mode = "required"` the UI renders
`<your data_token>` and the configured token count everywhere the sample key appeared
(including rewriting the backend snippet strings that carry
`client_key.sample = atomic-router-local`), instead of a misleading sample; the backend
`admin_connect_info` shape is unchanged here (Fix F owns it, the UI already honours new
`mode`/`sample` values).

**Why.** Tryout evidence (freehand-user 4.1/9, security-skeptic B6/§2.2, job-seeker #2):
the Freehand snippet was three `key: value` lines no CLI accepts, the MCP=admin blast
radius was invisible on Connect, and required mode printed a sample key that 401s.

**Refs.** D190–D192; `ui/src/pages/Connect.tsx`; `crates/atomic-router/tests/p7_admin_ui.rs`.

**Tests.** `cargo test -p atomic-router --test p7_admin_ui` (bundle strings);
`cd ui && npm ci && npm run build && npm run typecheck`; full AGENTS.md sequence.

---

### D210. Admin UI clarity: plugin help map, records entry name, first-run checklist, login token prominence

*2026-12-25*

**Decision.** The admin UI carries a static help map of the eight shipped plugins
(`ui/src/lib/pluginHelp.ts`: display name, one-line purpose, price/free limits, where to
get the key with signup URL where known, what leaves the machine, matched on
`provider_<token>` in `plugin_key`/`slug`). Plugins and Settings use the display name +
purpose as the primary label with the wasm slug as secondary; the plugin detail page adds
a help card (purpose, price/free limits, key source link, data flow, how to set the key);
Settings adds a “How to set a key” helper, per-row key/signup link and a non-empty empty
state linking Plugins. The Records list shows `entry ?? model` (and both when present)
under “Model / entry”, reading the optional `entry` field added to record rows; record
detail is unchanged. Overview’s Get-started card is a three-step checklist (1 start /
connect, 2 set a provider key, 3 try a tool/model) with completion ticks and a mention of
`atomic-router connect`; Login shows the `cat ~/.atomic-router/admin.token` command in a
prominent callout above the token field and mentions `atomic-router connect` for custom
managed dirs.

**Why.** Tryout evidence (job-seeker #4/#21/#53–#56, confused-newbie #1/#4/#8, freehand-user
#24): raw wasm slugs with no purpose/cost/signup, `mcp_tool` record rows all
`model: null`, a non-technical first-run path missing, and the token path hidden below
the fold.

**Refs.** D131, D132, D191; `ui/src/lib/pluginHelp.ts`; `ui/src/components/PluginHelpCard.tsx`;
`ui/src/pages/{Plugins,PluginDetail,Settings,Records,Overview,Login}.tsx`;
`ui/src/lib/types.ts`; `crates/atomic-router/tests/p7_admin_ui.rs`.

**Tests.** `cargo test -p atomic-router --test p7_admin_ui` (bundle strings);
`cd ui && npm ci && npm run build && npm run typecheck`; full AGENTS.md sequence.

---

### D237. Admin UI: friendly Overview labels, accessibility cluster, THead class merge, helper tests

*2026-12-25*

**Decision.** Overview uses `pluginLabel` (shared `pluginHelp.ts` map) instead of the
stale `pluginDisplayName` (removed). Accessibility: `Dialog` gets `aria-labelledby`/
`aria-describedby` ids, initial focus, Tab trap and focus restore; `Tabs` get
`tablist`/`tab` roles, `aria-selected`, roving tabindex and arrow/Home/End keys;
`DropdownMenu` exposes `aria-haspopup`/`aria-expanded` on its trigger and arrow-key item
navigation; `TH` defaults `scope="col"`; a shared `focusRing` class is applied to
`CopyButton`, the password/secret reveal buttons, sidebar links/theme/sign-out/menu
buttons. `THead` merges `class` via `splitProps`+`cn` (N4). Add Vitest (`npm run test`,
node environment) with pure-helper tests for `connect.ts`, `format.ts`, `status.ts` and
`pluginHelp.ts`, wired into CI and the UI docs; `ui/dist` rebuilt.

**Why.** Overview showed raw GitHub plugin ids while every other page showed friendly
names; dialog/tabs/menu/table/focus styling gaps made keyboard and screen-reader use
weak; the UI had no unit tests.

**Cost.** One dev dependency (`vitest` 4.1.12) and a ~150 ms test run in CI; bundle size
essentially unchanged.

**Refs.** D131, D132, D144, D210; `ui/src/**`, `ui/package.json`, `ui/vitest.config.ts`,
`ui/dist`, `.github/workflows/ci.yml`, `ui/README.md`, `spec/L4-tech.md`.

**Tests.** `cd ui && npm run typecheck && npm run test && npm run build` (6 helper tests);
`p7_admin_ui` bundle needles (updated for D231/D233).

---

### D252. Admin UI rebuilt on the aimlapi UI kit (isolated `ui/src/uikit/` copy), new Analytics, Updates and Telemetry surfaces

*2026-12-26*

**Decision.** The admin SPA is rebuilt on the AI/ML API UI kit (`aimlapi-front`),
porting the kit (Vue + Tailwind v4 → Solid + Tailwind v4) into an isolated copy at
`ui/src/uikit/` (tokens + components + variants + `lib/cn.ts`). `tokens.css` is already
byte-identical to aimlapi-front's, so the visual identity comes from the kit components,
not from retuned tokens. New npm deps: `tailwind-variants@3.1.1`, `@kobalte/core`,
`@floating-ui/dom@1.7.4`; dev deps `unplugin-icons`, `@iconify-json/ph`,
`@iconify-json/lucide` (icons for the ported components). The shell is rebuilt on kit
primitives (sidebar 180 px, header `h-14` with `AppLogoMark` + "AI/ML API", 13 px
links, `ThemeToggle`) and every existing page is migrated onto kit primitives with **no
new visual components** — where the kit has no equivalent the page composes the kit's
primitives. Three new surfaces are added the same way: the **Analytics** page (KPI cards,
a hand-rolled Solid SVG stacked-bar/line chart using the `--chart-1..6` tokens, no chart
library; breakdown tables; filters persisted in the URL; CSV link — reading the op 25
JSON in D251 (D255)), the **update banner/indicator** (global banner with available /
downloading / staged "Restart & update" + Release notes / Skip this version / applying
/ error states, polled every 30 s and after actions; "Check now" + "Last checked" in
Settings — D247) and the **Telemetry card** on Settings (toggle, install id, preview
payload, send test — D250). `ui/README.md` records the kit provenance, the isolation
rule (all changes live in our copy; `uikit/` must not import pages/app) and the port
notes. The dead `ui/src/components/ui/Textarea.tsx` is deleted. `ui/dist` stays committed
and is rebuilt by `npm run build`.

**Why.** The admin UI must look like the AI/ML API product and must not grow a second
design system: the audit found the token set identical already and every existing
primitive mapping to a kit equivalent (button, input, select, card, table, badge, dialog,
dropdown, tooltip, tabs, toggle, spinner, toast, theme toggle). Translating Vue to Solid
needs the Vue-specific pieces replaced by their Solid analogues (reka-ui → `@kobalte/core`,
slots/emits → props/children, `@nuxt/icon` → `unplugin-icons`, floating-ui → `@floating-ui/dom`);
`tailwind-variants` works unchanged. Keeping the copy isolated makes it transferable back
and lets dependency-cruiser enforce the boundary (D254). Research: `r6-uikit`
(§0, §5, §8).

**Cost.** A second copy of the kit to keep in sync with aimlapi-front; a one-time Vue →
Solid port; three new runtime deps and three dev deps in `ui/`; the committed `ui/dist`
must be rebuilt in the same change; the UI tests gain kit-page assertions.

**Refs.** `ui/src/uikit/**`; `ui/src/pages/{Analytics,Settings,Layout,...}.tsx`;
`ui/package.json`; `ui/README.md`; `ui/dist/**`; `crates/atomic-router/tests/p7_admin_ui.rs`;
`spec/data-shapes.md` §6 (the JSON the new pages read); research
`v04/research/r6-uikit/report.md`.

**Tests.** `cd ui && npm run build && npm run typecheck && npm run test` (vitest: chart
path builder, format helpers, update-banner state machine, telemetry card); existing
`p7_admin_ui` bundle-content assertions updated for the rebuilt SPA (kit strings, 28
admin tools, Analytics page); visual parity checked manually against aimlapi-front.

---

### D256. v0.4.0 integration decisions: Rust `r_percentile` aggregate (no SQLite flag), `#[admin_op(status = 202)]`, MCP Option deadlines + per-entry `timeout_ms`, embedded dist file serving

*2026-12-26*

**Decision.**
- **Percentiles**: implemented as a per-connection Rust aggregate `r_percentile(value, P)`
  registered on the read-only analytics reader connection (nearest-rank
  `ceil(P/100 * N)`, clamped `1..=N`, NULLs ignored). No `.cargo/config.toml`, no
  `LIBSQLITE3_FLAGS=-DSQLITE_ENABLE_PERCENTILE`, CI needs no env line. Supersedes the
  compile-flag sentence in D251 (D251's paragraph now names `r_percentile`).
- **`#[admin_op(status = 202)]`**: the macro accepts an optional success status;
  `admin_update_apply` answers 202 per data-shapes §6 (other ops stay 200). Other
  `admin_update_*` error mapping: `conflict` 409 with `details.reason` (+ `details.path`
  when a path is involved); `ApplyError::Io` is `internal` 500; `admin_update_ignore`
  missing/bad version is 400 `invalid_request` `details.field = "version"`.
- **MCP deadlines**: `McpConfig.total_ms` is `Option<u64>` (`[timeouts] total_ms = 0` →
  `None`, no 30-day `effective_total_ms` bridge); catalog `tools/call` honours the entry's
  per-entry `timeout_ms` (override wins, `0` = none, clamped 30 days; absent falls back to
  `tool_run_ms`/`media_ms`, `0` = none) through `invoke_with_deadline`.
- **Admin UI static files**: the SPA fallback serves any committed `ui/dist` file (e.g.
  `/fonts/*` and the Inter OFL notice referenced by the embedded CSS) before falling back
  to `index.html`; unknown non-API paths still return the SPA.
- **Composition**: `ControlPluginRefresher` lives in `crates/control/src/update.rs` and
  reuses `github_fetch` + `Control::install_bytes`; `Control` holds
  `Option<Arc<UpdateService>>` (`with_update`) and `update_field()`/`update_meta()` drive
  the MCP `update` object and `_meta`. `atomic-router` and `atomic-router-control` depend
  on `atomic-router-update`. Boot order: boot guard before the DB → readiness →
  `mark_ready` → update loop → analytics rollup prune (boot + daily); update restart
  drains `drain_timeout_s`, drops `run.json`, exits 75 under a service supervisor
  (`XPC_SERVICE_NAME`, `INVOCATION_ID`, `JOURNAL_STREAM`) or `execv`s the replaced binary
  with the original argv (`argv[0]` preserved).
- **No-service defaults**: update ops on a `Control` without an `UpdateService` return the
  disabled idle `UpdateInfo`; `apply` is 409 `update_not_staged`; `ignore` validates the
  version and echoes `ignored_version`.
- **Tests**: p23_update (5), p24_analytics (2), p25_defaults_and_ops (5),
  p26_mcp_update_surface (3); `p0_boot`/`p11_dynamic_catalogs` schema assertions are 6
  (0005 analytics + 0006 timeout_ms); `p15` uses `nonstream_ms` and the D248 200 + SSE
  error frame for pre-content exhaustion; p4/p18 tool counts are 28 (1 search + 25 admin +
  2 catalog) and 25 admin tools.

**Refs.** `spec/data-shapes.md` §2/§6/§7; `crates/control/src/{update.rs,lib.rs,router.rs,connect.rs}`;
`crates/control-macros/src/lib.rs`; `crates/atomic-router/src/{lib.rs,main.rs}`;
`crates/mcp/src/{server.rs,tools.rs,lib.rs}`; `crates/admin-ui/src/lib.rs`;
`crates/atomic-router/tests/p23_update.rs`…`p26_mcp_update_surface.rs`.
