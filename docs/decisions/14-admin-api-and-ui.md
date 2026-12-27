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

---

### D264. Actionable admin/MCP error envelope: `details.hint`, `details.example`, `details.docs`

*2026-12-27*

**Decision.** Admin REST and MCP tool-error JSON (`admin_envelope`) gain three optional
string keys inside the existing `details` object: `details.hint` (one imperative fix
sentence), `details.example` (one copy-pasteable corrected value when one exists),
`details.docs` (absolute `https://github.com/aimlapi/atomic-router/blob/main/docs/...`
anchor). Data-plane envelopes (OpenAI/Anthropic/Decisions) are untouched and fold the fix
into `message`. `RouterError` gains merging builder helpers (`with_hint`, `with_example`,
`with_docs`, `invalid_field`, `invalid_field_with`, `install_failed_hint`, `DOCS_INSTALL`,
`DOCS_USAGE`); `with_field`/`with_details` merge rather than replace. `hint` is required for
every `invalid_request` with `field = "source"` and every `install_failed {stage:"fetch"}`
(test-enforced), advisory elsewhere. The 24-row sweep of the worst user-facing messages
(source parse, local read, `max_plugin_bytes`, GitHub status/fetch, remove dependents,
slug/MCP-name conflicts, ambiguous refs, not-found candidates, settings value expectation,
data-plane missing setting, invalid admin arguments, invalid JSON, alias target, router
update, version_error, media missing fields, config stderr `fix: edit <path>`) is applied
with cause + fix wording. UI `ErrorState` renders hint + example (copy) with raw details
behind a disclosure; toasts append the hint.

**Why.** “What went wrong and how to fix it” in one envelope, matching AIP-193/Stripe
`doc_url`/rustc `help`; MCP agents read the same `details` automatically.

**Cost.** Every `field=source`/fetch error must carry hint/example/docs; some existing
message-substring tests change; `details` stays out of data-plane clients.

**Refs.** `crates/shared/src/error.rs`, `crates/control/src/{plugins,settings,aliases,models,tools,records,analytics,router,update}.rs`,
`crates/ingress/src/attempts.rs`, `ui/src/uikit/components/ErrorState.tsx`,
`spec/data-shapes.md` §4, `docs/plugins.md`.

**Tests.** error builder merge unit; `parse_source` failure table asserts hint/example/docs;
`p1_install`, `p19_admin_rest_errors`, `p6_lifecycle`, `p17_ops` updated; UI helper test.

---

### D266. Plugin update wire + admin ops 26–29: `Plugin.update`, `PluginUpdates`, update-all outcomes

*2026-12-27*

**Decision.** Append to `spec/data-shapes.md` §6: `PluginUpdate`, `PluginsUpdates`,
`PluginUpdateOutcome`, `PluginUpdateAllResult`; the `Plugin` JSON gains
`update: PluginUpdate | null` (list/get/install/refresh). Four ops (REST + MCP):
**26** `admin_plugins_updates` `GET /plugins/updates` (cached DB, no network),
**27** `admin_plugins_updates_check` `POST /plugins/updates/check` (single-flight;
`enabled=false` returns cached `enabled:false` with zero network),
**28** `admin_plugins_update` `POST /plugins/{plugin_id}/update`
(409 `details.reason ∈ no_update|incompatible|update_in_progress|update_disabled` with
`requires_contract`/`requires_router`; 502 `install_failed` with stage),
**29** `admin_plugins_update_all` `POST /plugins/update-all` (`PluginUpdateAllResult`,
409 `update_all_in_progress|update_disabled`, incompatible skipped). Static routes
`/plugins/updates` and `/plugins/update-all` take priority over `/plugins/{plugin_id}`.
`items` ordered by `plugin_key`; `available_count`/`incompatible_count` counts.

**Why.** The UI and agents need one batch read plus explicit apply; per-plugin outcomes
make a partial update-all honest; reasons as `details.reason` match existing admin error
conventions.

**Cost.** Op table 25 → 29 before the registry/OAuth ops (final 39); `plugin_json` callers
pass the update row; UI `Plugin` type changes.

**Refs.** `crates/control/src/{plugin_updates,router}.rs`,
`crates/mcp/src/server.rs`, `spec/data-shapes.md` §6/§7, D265.

**Tests.** `p28_plugin_updates` MCP parity for ops 26–29; route-priority test; op-count
assertions updated.

---

### D272. OAuth admin surface: ops 36–39, `OauthStatus`, callback route, kind-`oauth` settings

*2026-12-27*

**Decision.** Four ops (REST + MCP): **36** `admin_plugin_oauth_start`
`POST /plugins/{plugin_id}/oauth/start` (`OauthStartRequest` → `OauthStartResult`);
**37** `admin_plugin_oauth_status` `GET /plugins/{plugin_id}/oauth` → `OauthStatus` (lazy
device poll when pending; 404 unknown plugin, `configured:false` when no `oauth` block);
**38** `admin_plugin_oauth_complete` `POST /plugins/{plugin_id}/oauth/complete`
(`{redirect_url}` → `OauthStatus`; `details.reason ∈ state|iss|expired|denied|exchange_failed`);
**39** `admin_plugin_oauth_disconnect` `DELETE /plugins/{plugin_id}/oauth` →
`{removed: bool}` idempotent. Tokens never appear in any op result, log, record or
`admin_settings_list` (`kind: "oauth"` setting `value` is always `null`;
`admin_settings_set` non-null → 400 `invalid_request` `details.field="value"`). The callback
is `GET /oauth/callback` on the admin listener (no bearer, 200/400/404 HTML, never the
SPA, never token material). Optional `atomic-router auth <plugin>` CLI (`--flow`,
`--no-browser`, `--complete`, `--status`, `--disconnect`, `--timeout`) calls the same REST
ops. UI: `OauthSettingControl` on the plugin Settings tab (status badge, Connect, URL,
paste-redirect input, device code, Disconnect, 1.5 s status poll).

**Why.** One status/start/complete/disconnect quartet covers browser, SSH paste, device and
client-credentials flows without new error kinds; the settings snapshot stays the only
credential channel into a guest (D270).

**Cost.** 4 more ops (39 total); MCP callers of `start` can trigger a browser pop
(`open_browser` is explicit); step-up re-auth stays a manual Reconnect in v0.5 (Q90).

**Refs.** `crates/control/src/oauth.rs`, `crates/admin-ui/src/lib.rs`,
`crates/atomic-router/src/main.rs`, `ui/src/components/OauthSettingControl.tsx`,
`docs/usage.md` `#17-oauth-connections`, D270, D271.

**Tests.** `p29_oauth` op flows; UI `OauthSettingControl` pending → connected; CLI help/
status smoke.

---

### D275. Admin UI information architecture: grouped sidebar, instance-only Settings, Connect tabs

*2026-12-27*

**Decision.** Sidebar becomes Overview (top) · **SET UP** (Connect, Plugins, Models,
Tools & media, Aliases) · **OBSERVE** (Records, Analytics) · **ROUTER** (Settings,
Docs ↗ external to `https://github.com/aimlapi/atomic-router/tree/main/docs`). Routes stay
unchanged. `/settings` is **instance-only**: Update card (`UpdateAboutCard`), read-only
Access & auth from `admin_connect_info` (data-key mode, token count, `[mcp] require_token`,
admin token path + copy + `cat <path>` + `atomic-router rotate-admin-token`), Docs & help;
the duplicated plugin-settings table, filter, reveal toggle, edit dialog and “how to set a
key” card are removed. Plugin settings (keys + Reveal secrets toggle) live only on
`/plugins/:id?tab=settings`; PluginDetail defaults to `settings` when `missing_settings` is
non-empty and no `?tab=` is given, mirrors the tab in `?tab=`, and collapses the plugin
record into `<details>` “Technical details”. `/connect` becomes tabs per client in order
Claude Code, Codex, Cursor, OpenCode, Hermes, Pi, Freehand, OpenAI SDK, MCP client, synced
to `?client=` via search params, proposals built in `ui/src/lib/connect.ts`
(`dataKeyValue`/`mcpKeyValue` honour key modes; `<chat-model>` placeholder); the three stat
cards are dropped; “no chat model” hints link to `/plugins` (or the single plugin with
`missing_settings`). Overview’s first-run key step links to the same target. Settings/Plugins/
PluginDetail gain the registry Discover tab (default) + From source tab, update badges and
Update/Update all/Check buttons, and OAuth connect/disconnect controls; About shows a
compact “Plugin updates” line. `UpdateBanner` stays router-only. `connect_snippets()` parity
for the new clients is optional/additive.

**Why.** Set-up before observe, raw before aggregate; a single home for plugin settings
removes the contradiction where the Settings page told users to edit keys on Plugins while
editing them itself; per-client tabs replace a 457-line scroll and put Freehand last as asked.

**Cost.** Users with `/settings?plugin=` bookmarks lose the query (canonical is
`/plugins/:id?tab=settings`); copy changes across Connect/Overview/PluginHelpCard/Login;
existing UI tests for the settings table are rewritten.

**Refs.** `ui/src/components/Layout.tsx`, `ui/src/pages/{Settings,PluginDetail,Connect,Plugins,Overview,Login}.tsx`,
`ui/src/components/{UpdateAbout,PluginHelpCard}.tsx`, `ui/src/lib/connect.ts`,
`spec/L3-flows/admin-ui.md`, D276, D277.

**Tests.** UI vitest (`connect.test.ts`, page helpers), `npm run typecheck`, `arch`, `knip`,
`dup`, manual Settings/Plugins/Connect checks.

---

### D276. Floating primitives portal to `document.body` with fixed positioning and one layer scale

*2026-12-27*

**Decision.** Every popover/menu/select/tooltip renders through `Portal` to
`document.body`, positions with `@floating-ui/dom` `strategy: 'fixed'` and middleware
`offset` + `flip` + `shift` + `size` (via `uikit/lib/floating.ts`, `autoUpdate` only while
open), and uses one layer scale: tooltip `z-[9000]`, modal/dialog `z-[10000]` (both `Dialog`
variants), popover/menu/select `z-[10100]` (DropdownMenu panel, Kobalte `Select` content),
toast `z-[11000]`; the mobile sidebar overlay stays at `z-[1200]/[1250]`. `DropdownMenu`
keeps its markup/API, moves the panel into `Portal` with `fixed top-0 left-0`, sets
`aria-controls`/`id`, closes on outside `pointerdown` tested against trigger **and** panel,
returns focus on Escape/selection, opens ArrowDown-first/ArrowUp-last. The dead
`Tooltip.tsx` primitive is deleted (`FloatingTooltip` is the single tooltip). The rule is
documented in `ui/README.md`. This fixes the clipped Plugins row `⋯` menu (single-plugin
table) and the `PriceEditor` select rendering behind its dialog.

**Why.** Absolute panels inside `overflow-hidden` table/scroll containers cannot escape;
portaling + fixed + flip/shift is the standard Floating UI answer; popover above dialog is
deliberate for selects inside dialogs.

**Cost.** jsdom devDependency and a `.tsx` test setup; Kobalte and custom floating code
must share the scale; tokens.css stays byte-identical (arbitrary z classes).

**Refs.** `ui/src/uikit/components/{DropdownMenu,Select,Dialog,Toast,FloatingTooltip}.tsx`,
`ui/src/uikit/lib/floating.ts`, `ui/src/uikit/components/DropdownMenu.test.tsx`,
`ui/README.md`, `spec/L3-flows/admin-ui.md`.

**Tests.** `DropdownMenu.test.tsx` (menu parent is `document.body`, fixed, 3 items inside a
1-row clipped table, Escape/outside/select/aria/arrow keys); manual repro at 100 %/150 %
zoom and the measure-Select-above-dialog check.

---


**Implementation note (2026-12-27, review-wave).** Kobalte `Select.Portal` renders its
popper positioner with `position: absolute` (no fixed strategy prop), so the `Select`
dropdown is portaled to `document.body` but positioned `absolute`; `DropdownMenu`,
`Tooltip`, `Dialog` and `Toast` are `fixed`+portaled. The clipping bug (S7) is fixed by the
root portal; the "every menu/select/tooltip ... position: fixed" wording above is read as
"portaled to the root" for `Select`.
### D277. UI docs links: `DocsLink`/`HelpHint`, one anchor map in `ui/src/lib/docs.ts`, anchor guard test

*2026-12-27*

**Decision.** The UI links to docs only through `ui/src/lib/docs.ts`
(`DOCS_BASE = "https://github.com/aimlapi/atomic-router/blob/main/docs/"`,
`docsUrl(file, anchor)`, `DOCS_LINKS`) rendered by `DocsLink` (external, new tab,
`rel="noreferrer noopener"`, outbound icon + sr-only note) and `HelpHint` (one-sentence
tooltip, never the only help). Links point at verified anchors listed in the v0.5 plan
§2.10 (usage §1–§17 with per-client `###` subheads under §2; plugins `#the-plugins`,
`#install-update-remove`, `#settings-and-keys`, `#registries`, `#oauth-settings`, …;
self-hosting anchors; new `docs/registry.md` anchors). `ui/src/lib/docs.test.ts` computes
GitHub slugs from the local `docs/*.md` and fails `npm run test` when any mapped anchor is
missing, so a heading rename cannot ship a 404. The docs owner (integration) must add every
listed anchor.

**Why.** Docs help lives next to the control that needs it without writing prose in the
SPA; a generated anchor test keeps the map honest.

**Cost.** Docs heading changes become a UI test failure; the UI carries a static anchor
map that must be updated when sections move.

**Refs.** `ui/src/lib/{docs.ts,docs.test.ts}`, `ui/src/components/{DocsLink,HelpHint}.tsx`,
`docs/usage.md`, `docs/plugins.md`, `docs/registry.md`, `docs/self-hosting.md`, D275.

**Tests.** `docs.test.ts` vs `docs/*.md`; `npm run test`.

---

### D299. Admin exposure and UI at 5,000 entries: paged/summary `admin_tools_list`, `descriptor` mode on `admin_plugins_get`, paged UI tables, lazy full descriptor

*2026-12-27*

**Decision.** No new admin operation; extend the existing ops backward-compatibly and make
the admin UI use the paged paths:

- **`admin_tools_list`** (`GET /api/v1/admin/tools`, MCP `admin_tools_list`) gains query
  args: `limit` (1..=500, default 100), `cursor` (opaque keyset: last `mcp_name` of the
  previous page, reusing `list_entries_page_after`), `fields` (`summary` default | `full`),
  and `q` (optional, delegates to the same FTS search as `admin_tools_search`, limit clamp
  1..=50). Response `{"items":[ToolEntry], "next_cursor": string|null, "total": number}`;
  `summary` omits `input_schema` and `output_schema` (keeps `plugin_id`, `plugin_key`,
  `kind`, `local_name`, `mcp_name`, `description`, `tags`, `plugin_price`, `price`,
  `price_source`, `sort_price`, `refreshed_at`). `admin_tools_search` unchanged.
- **`admin_plugins_get`** (`GET /api/v1/admin/plugins/{plugin_id}`) gains query arg
  `descriptor` = `full` (default, unchanged) | `summary` | `none`; `summary` omits entries'
  `input_schema`/`output_schema` and skills' file content (keeps models, entries without
  schemas, skills metadata); `none` returns `descriptor: null`. Plugin detail UI fetches
  `summary` and requests `full` lazily when the Descriptor tab opens.
- **UI** (`ui/src/pages/Tools.tsx`, `ui/src/pages/Models.tsx`, `ui/src/pages/PluginDetail.tsx`):
  Tools fetches `limit=100` pages with next/prev (cursor stack), server search via
  `adminApi.tools.search` (limit 10/50) and the existing `q` search box; the client never
  loads 5k schemas at once. Models (≤ ~1.5k rows) keeps one list call with a 100-row page
  slice in the table state; PluginDetail's entries table slices 100 rows per page from the
  summary descriptor; the Descriptor tab fetches `descriptor=full` on first open and caches
  it. `adminApi` in `ui/src/lib/api.ts` gains the query params; UI types unchanged for
  `ToolEntry` except optional schemas.
- **`admin_models_list`** unchanged (small: 625–1,490 rows, ~1–2 MB).
- **MCP**: `tools/list` pagination (100/page, D218) and `search_tool` already bound payloads;
  chat tools merge loads schemas only for ≤ `merge_max` selected entries (D205); see D308.

**Why.** Measured: `admin_tools_list` returns one 20–40 MB JSON (all 5k × 4 KB schemas,
`list_entries` parses every schema), the UI renders all rows in one table (50k DOM nodes,
freeze), `admin_plugins_get` rebuilds the same 20–40 MB descriptor on every page load.

**Cost.** `admin_tools_list` callers that depended on the full unpaged response now get 100
summary rows by default (documented in `docs/usage.md` §8, `spec/data-shapes.md` §6); pass
`limit=500&fields=full&cursor=…` to page everything.

**Refs.** D63, D93, D105, D131, D218, D252, D275; `crates/control/src/{tools,plugins,models}.rs`,
`crates/store/src/catalog.rs`, `ui/src/pages/{Tools,Models,PluginDetail}.tsx`,
`ui/src/lib/api.ts`; `spec/data-shapes.md` §6; `docs/usage.md` §8.

**Tests.** Control tests: default page 100 summary + `next_cursor`/`total`, `fields=full`
returns schemas, keyset paging covers all entries without duplicates, `q` delegates to
search, `limit` clamped 1..=500; `admin_plugins_get` `descriptor=summary|none|full`.
UI: `npm run test` (Tools paging/search, Models slice, PluginDetail summary + lazy full
descriptor), `npm run build`, `npm run check:arch`.

---

### D307. OAuth Settings flicker fix: name-keyed cards, edge-triggered `onChanged`, loading badge, in-flight status dedupe

*2026-12-27*

**Decision.** The Settings OAuth card loop (106k `admin_plugin_oauth_status` log lines;
`disconnected`↔`connected` flashing at HTTP speed) is fixed in the UI only; API shapes
unchanged:

1. `ui/src/pages/PluginDetail.tsx`: key the OAuth cards on the setting **name** (primitive),
   not the setting object: `const oauthSettingNames = createMemo(() => settingRows()
   .filter(s => s.kind === 'oauth').map(s => s.name))`; `<For each={oauthSettingNames()}>
   {(name) => { const setting = () => settingRows().find(s => s.name === name)!; … }}</For>`.
   A refetch that returns fresh setting objects no longer disposes/recreates
   `<OauthSettingControl>` (which restarted its `createResource` and badge).
2. `ui/src/components/OauthSettingControl.tsx`: replace `connectedNotified` with a
   previous-state edge detector: ignore the initial load; call `props.onChanged()` only on a
   real transition `previous !== undefined && previous !== 'connected' && next ===
   'connected'`; track `previous = next`. Remove the extra `props.onChanged?.()` calls in
   `start()`/`complete()` that would double-fire; keep the call in `disconnect()`.
3. Loading badge: while `status.loading && !current()` render `<Badge color="gray">
   checking…</Badge>` instead of `oauthStateLabel(undefined)` = `disconnected`; do not
   change `oauthStateLabel(undefined) === 'disconnected'` (tested in
   `ui/src/lib/oauth.test.ts`).
4. `ui/src/lib/api.ts` `oauth.status(id)`: coalesce concurrent in-flight requests per plugin
   id (promise map) as a guard against poll bursts (no behavior change).
5. Tests: `OauthSettingControl.test.tsx` — initial `connected` on mount does **not** call
   `onChanged`; `pending` → `connected` calls it exactly once and a re-render with
   `connected` does not; unresolved status shows `checking…` not `disconnected`. New
   `ui/src/pages/PluginDetail.test.tsx` — mocks returning new setting objects each call:
   after load `oauth.status` and `settings.list` are called once (no refetch cycle), card
   persists across a parent refresh; Refresh still refetches once.

**Why.** `createResource` returns a fresh `{settingRows}` array on every `refetch()`;
`<For each={oauthSettings()}>` keys by object identity → recreated child → new status fetch
→ `connected` → `onChanged()` → `refetch()` → loop.

**Cost.** None in API; UI tests grow by the two files above; `ui/dist` rebuild (D131).

**Refs.** D131, D272, D275; `ui/src/pages/PluginDetail.tsx`,
`ui/src/components/OauthSettingControl.tsx`, `ui/src/lib/{api,oauth}.ts`;
`ui/src/lib/oauth.test.ts`.

**Tests.** `cd ui && npm run test && npm run build && npm run typecheck && npm run
arch && npm run knip && npm run dup`; live: the D300 B4 step 5 log-count check (status log
lines flat while the page is open, single `pending`→`connected` transition).

### D339. `admin_tools_list` server-side filters, exact-name lookup and paged FTS with a real total

*2026-12-27*

**Decision.** `admin_tools_list` (op 14) gains query args `kind` (`tool|media`), `plugin`
(plugin id/key/slug/short ref), `price_source` (`plugin|operator`), `name` (exact
`mcp_name` lookup) and makes `q` a fully paged FTS search: `total` is always the real
filtered match count; without `q` paging stays keyset on `(sort_price, mcp_name)`; with
`q` results are ranked like `search_tool` and paged by a numeric offset `cursor`
(`next_cursor` is the next offset), with `limit` clamped 1..=500. The store adds
`EntryFilter`, `count_entries_filtered`,
`list_entries_page_filtered_after_price`, `count_entries_fts_filtered` and
`search_entries_fts_filtered_page`. The UI Tools page sends kind/plugin/search to the
server, has one debounced search box, pages with the real total and loads a detail row by
exact `name` (not FTS `q`); its operator-price count is a server-side
`price_source=operator&limit=1` query. Overview's Tools & media KPI reads `total` and the
operator count from the same server-side filter.

**Why.** At monid/fal scale (5.3k/1.5k entries) the old page-local kind filter filtered
one 100-row page, `q` capped at 50 with `total = items.len()` and no paging, the Overview
KPI showed `items.length` (100), and the detail dialog's FTS lookup could miss the row when
many entries shared name tokens (m1/m3, rev-user 2–3).

**Refs.** D105, D299; `crates/control/src/tools.rs`, `crates/store/src/catalog.rs`,
`ui/src/pages/{Tools,Overview}.tsx`, `ui/src/lib/api.ts`; `spec/data-shapes.md` §6 op 14,
`docs/usage.md` §6.

**Tests.** `control::tools::tests` (q real total + offset cursor walk + no 50 cap + bad
cursor; kind/plugin/price_source filters; exact name; filtered q); `ui/src/pages/Tools.test.tsx`
(server filters, paged search total, exact-name full fetch); UI status/overview tests.

### D341. Admin UI treats OAuth settings as connection state; plugin help and sync text match v0.6

*2026-12-27*

**Decision.** `ui/src/lib/status.ts` adds `CatalogOauth`, `oauthSettingNames`,
`oauthCatalog`, `splitMissingSettings`; `catalogState(plugin, oauth)` and
`needsSettingsMessage(plugin, oauth)` classify missing OAuth settings as connection state
(connected, or a pending reconnect over a valid grant → counts show; disconnected/pending
→ "OAuth account not connected"/"OAuth authorization pending", never "Needs oauth — set
oauth"). `Plugins.tsx` loads settings kinds + `oauth.status` per OAuth plugin and shows
counts for connected OAuth; `PluginDetail.tsx` takes the live status via
`OauthSettingControl.onStatus` and shows OAuth-specific required-setting wording (no
"static baseline"); `Overview.tsx` counts only non-oauth required unset keys plus
unconnected OAuth settings, and uses connection wording in the onboarding step. Plugin
help (`pluginHelp.ts`) and the sync-timing note match v0.6 catalog sizes and timings
(openrouter 625 models/6 surfaces + 133 entries; fal 1,499 entries with schema/price
exceptions; monid 5,300 entries + 9 embeddings; aimlapi ~10 min, fal ~17 min cold, monid
~43 min budget-sliced).

**Why.** `Plugin.missing_settings` keeps `oauth` for onboarding (D300), which made a
connected OAuth plugin look permanently unconfigured (rev-user must-fix 1, 5, 6).

**Refs.** D300, D186; `ui/src/lib/{status,pluginHelp}.ts`,
`ui/src/pages/{Plugins,PluginDetail,Overview}.tsx`,
`ui/src/components/OauthSettingControl.tsx`.

**Tests.** New `ui/src/lib/status.test.ts` (catalogState/needsSettingsMessage OAuth cases,
splitMissingSettings, oauthCatalog); `PluginDetail.test.tsx` (connected hides the warning;
disconnected/pending use OAuth wording); `OauthSettingControl.test.tsx`.
