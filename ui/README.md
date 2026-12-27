# atomic-router admin UI

SolidJS + Vite + TypeScript + Tailwind v4 SPA for the atomic-router admin REST API
(`/api/v1/admin/*`). Rebuilt on an isolated, transferable port of the aimlapi-front UI kit so
the admin looks like aimlapi (same tokens, shell, controls and recipes).

## UI kit (`src/uikit/`)

Provenance — copied/ported from the local `aimlapi-front` checkout
(`/Users/sashavtyurin/Documents/projects/aimlapi-front`; Nuxt 4 / Vue 3 / Tailwind 4):

| Kit source (aimlapi-front) | Solid port (`ui/src/uikit/`) |
| --- | --- |
| `app/assets/css/tokens.css` | `tokens.css` — **byte-identical** copy (single source of truth; check with `diff`) |
| `app/assets/css/main.css` | `main.css` — `@theme inline` mapping, base layer, `focus-*`/`font-inter`/`pb-safe` utilities, `@font-face` for bundled Inter, kit keyframes/shimmer |
| `app/components/ui/Button.vue` + `button-variants.ts` | `components/Button.tsx` (8 variants × 10 sizes, `btnRound`, link/`to`) |
| `app/components/ui/{Input,input-variants}.vue` | `components/Input.tsx` |
| `app/components/ui/Label.vue` | `components/Label.tsx` |
| `app/components/ui/Dialog*.vue` | `components/Dialog.tsx` (layer `z-[10000]` for both variants, `bg-background rounded-xl p-6`, Kobalte-free focus trap) |
| `app/components/ui/DropdownMenu*.vue` | `components/DropdownMenu.tsx` (`DropdownMenu`, `DropdownMenuItem`, `DropdownMenuButton`) |
| `app/components/kit/badges/Badge.vue` | `components/Badge.tsx` (`tv`; kit colors + token aliases `brand`/`amber`/`red`) |
| `app/components/kit/buttons/Copy.vue` | `components/Copy.tsx` |
| `app/components/kit/dividers/Divider.vue` | `components/Divider.tsx` |
| `app/components/kit/inputs/Input.vue` | `components/kit/Input.tsx` (`KitInput`: contained/outlined, sm/md/auth, prefix/suffix/error/info) |
| `app/components/kit/inputs/Select.vue` | `components/Select.tsx` (Kobalte Select/Listbox, same trigger/panel/option recipes) |
| `app/components/kit/inputs/Toggle.vue` | `components/Toggle.tsx` (h-6 w-11, `bg-input` → `bg-primary`) |
| `app/components/kit/inputs/{Switch,SwitchItem}.vue` | `components/SegmentedSwitch.tsx` (`items` prop API) |
| `app/components/kit/inputs/Checkbox.vue` | `components/Checkbox.tsx` |
| `app/components/kit/tabs/Tabs.vue` | `components/Tabs.tsx` (sliding indicator + edge fades + arrow keys, `id`/`aria-controls` tab↔panel wiring) |
| `app/components/kit/tooltips/FloatingTooltip.vue` | `components/FloatingTooltip.tsx` (`@floating-ui/dom`) |

| `app/components/kit/modals/Modal.vue` | `components/Modal.tsx` (`bg-card border shadow-lg`, layer `z-[10000]`) |
| `app/components/kit/spinners/Skeleton.vue`, `base/BasePlaceLoad.vue` | `components/Skeleton.tsx`, `SkeletonLine` |
| `app/components/common/Spinner.vue` | `components/Spinner.tsx` |
| `app/components/common/Toast.vue` | `components/Toast.tsx` (kit markup, top-right layer `z-[11000]`) |
| `app/components/common/Pagination.vue` | `components/Pagination.tsx` |
| `app/components/base/BaseTable*.vue` | `components/DataTable.tsx` + `components/Table.tsx` (Column model, status/date/money/token cells, shimmer rows, actions, optional footer row) |
| `app/components/layouts/theme/ThemeToggle.vue` | `components/ThemeToggle.tsx` |
| `app/components/layouts/sidebar/SidebarLink.vue` | `components/SidebarLink.tsx` |
| `app/components/icon/AppLogoMark.vue` | `components/AppLogoMark.tsx` |
| `app/components/layouts/cabinets/CabinetMetricCard.vue` | `components/MetricCard.tsx` |
| `--chart-1..6` / `--chart-others` tokens | `components/Chart.tsx` — hand-rolled Solid SVG stacked bars (no chart library) |

Compositions (no new visual element; built only from kit primitives): `Card*` tile chrome,
`EmptyState`, `ErrorState`, `MetricCard` (kit pattern), `DataTable` (BaseTable port), `Chart`.
No DatePicker/DateRange was ported (Analytics uses range presets + the kit `Input`).

**Isolation rule:** `src/uikit/**` must not import app pages or app lib. It may only import
`solid-js`, `@solidjs/router`, `@kobalte/core`, `@floating-ui/dom`, `clsx`, `tailwind-merge`,
`tailwind-variants`, and `~icons/*` (unplugin-icons). All deviations from aimlapi-front live
inside `uikit/` (see `research/ui/report.md` for the list).

Kit styles live in `src/uikit/tokens.css` + `src/uikit/main.css`; atomic-router-only extras
(source scanning, `::selection`, favicon page basics, `fade-in`) live in `src/styles/app.css`,
which imports Tailwind + the kit CSS.

**Sync recipe:**
1. `cp ../aimlapi-front/app/assets/css/tokens.css ui/src/uikit/tokens.css` (then `diff` must be empty).
2. Re-port the changed component diff from `aimlapi-front/app/components/...` into the matching
   file under `ui/src/uikit/` using the mapping above; keep the kit classes/variants verbatim and
   keep app imports out of `uikit/`.
3. If a new icon name is used, add it to `ui/src/uikit/lib/icons.tsx` (`~icons/ph/*` / `~icons/lucide/*`).
4. Rebuild (`npm run build`) and commit `ui/dist` with the source.

**Icons:** `unplugin-icons` compiles `~icons/ph/*` (Phosphor, primary) and `~icons/lucide/*` to
Solid components at build time; there is no runtime icon CDN or icon font.

**Font:** Inter (OFL) is bundled locally as woff2 in `ui/public/fonts/` (Latin subset, weights
400/500/600/700 from `@fontsource/inter@5.2.8`) and declared via `@font-face` in
`uikit/main.css`. Attribution/license: `docs/assets/fonts/Inter-OFL.txt` (copy also shipped at
`ui/public/fonts/Inter-OFL.txt`).

## Build

```sh
cd ui
npm ci          # installs from the committed package-lock.json
npm run build   # writes ui/dist (committed)
```

Dependencies added for the kit: `tailwind-variants`, `@kobalte/core`, `@floating-ui/dom`
(runtime); `unplugin-icons`, `@iconify-json/ph`, `@iconify-json/lucide` (dev). Existing
`@solidjs/router`, `solid-js`, `clsx`, `tailwind-merge`, `class-variance-authority`, Tailwind v4,
Vite and TypeScript versions are unchanged.

`ui/dist` is committed and embedded into the `atomic-router` binary at compile time by
`crates/admin-ui` (`include_dir!`). Rust builds and tests do **not** need Node — rebuild the
UI only when `ui/src` changes and commit the new `ui/dist` together with the source.

```sh
npm run typecheck   # tsc --noEmit
npm run test        # Vitest unit + jsdom component tests (src/**/*.test.{ts,tsx})
npm run dev         # Vite dev server; proxies /api to the admin listener at 127.0.0.1:8789
npm run preview     # preview the built dist
```

CI runs `npm run build`, `npm run typecheck`, `npm run test` and a `ui/dist` freshness check.

## Overlay layer scale (D276)

Floating UI rule: every popover/menu/select/tooltip renders through a `Portal` to
`document.body`, positions with `strategy: 'fixed'` via `uikit/lib/floating.ts`
(`offset` → `flip` → `shift` → `size` → `hide`), and uses one of these layer values —
never `position: absolute` inside a scrolling/overflow container:

| Layer | Class | Where |
| --- | --- | --- |
| tooltip | `z-[9000]` | `FloatingTooltip.tsx` |
| dialog / modal | `z-[10000]` | `Dialog.tsx` (both variants), `Modal.tsx` |
| popover / menu / select | `z-[10100]` | `DropdownMenu.tsx` panel, `Select.tsx` content (Kobalte portal) |
| toast | `z-[11000]` | `Toast.tsx` |
| mobile sidebar overlay | `z-[1200]` / `z-[1250]` | `Layout.tsx` (unchanged, below modals) |

`DropdownMenu` can close on outside pointerdown vs trigger **and** menu, Escape/Tab, restores
focus to the trigger, exposes `aria-haspopup`/`aria-expanded`/`aria-controls`, and opens
first/last on ArrowDown/ArrowUp. The legacy in-flow `Tooltip.tsx` was removed.

## Navigation, docs links and tests (D275, D277)

Sidebar groups: **Overview** · **SET UP** (Connect, Plugins, Models, Tools & media, Aliases) ·
**OBSERVE** (Records, Analytics) · **ROUTER** (Settings, Docs ↗ external). `/settings` is
instance-only (Update card, read-only Access & auth from `admin_connect_info`, Docs & help);
plugin settings live only on `/plugins/:id?tab=settings` (default tab `settings` when a
required setting is missing, tab mirrored in `?tab=`, Reveal secrets toggle, OAuth control,
`<details>` Technical details). `/connect` has one tab per client (`?client=` deep link) with
snippet builders in `src/lib/connect.ts`.

Every docs link goes through `src/lib/docs.ts` (`DOCS_LINKS`, `docsUrl`, `linkUrl`) and the
`DocsLink`/`HelpHint` components. `src/lib/docs.test.ts` checks every anchor against the
local `docs/*.md` headings (entries marked `pending` await the integration docs pass).
`src/lib/api.test.ts`, `connect.test.ts`, `oauth.test.ts`, `update.test.ts` and the jsdom
tests (`uikit/components/DropdownMenu.test.tsx`, `ErrorState.test.tsx`,
`components/OauthSettingControl.test.tsx`) cover the v0.5 contracts.

## Pages and ops

Every page is wired to the real REST API (v0.5 consumes ops 3, 26–39 as well as the
v0.4 ops; `/telemetry` endpoints are design-only):

| Page | Route | Ops |
| --- | --- | --- |
| Login | (no token) | `GET /plugins` token probe |
| Overview | `/` | plugins, models, tools, aliases, settings, records (latest 500); first-run Get started guidance |
| Analytics | `/analytics` | `admin_analytics_query` (`GET /api/v1/admin/analytics`): KPI cards, time-series chart (bucket hour/day/week/month/none), grouped table + totals row, filters (source, range, model/plugin, kind, status, order, limit), CSV export, percentiles p50/p95 (requests source) |
| Connect | `/connect` | `admin_connect_info` (`GET /api/v1/admin/connect`): bound URLs with copy buttons, separate data-plane/MCP key states, per-client tabs (Claude Code, Codex, Cursor, OpenCode, Hermes, Pi, Freehand, OpenAI SDK, MCP client; `?client=` deep link), admin token path, bundled skill URIs |
| Plugins | `/plugins` | `admin_plugins_list/install/refresh/remove`; Add-plugin dialog Discover tab (`admin_registries_list/add/remove/sync/plugins`, install from `registry:<id>` with `replace`); plugin updates (`admin_plugins_updates`, `admin_plugins_updates_check`, `admin_plugins_update`, `admin_plugins_update_all`) |
| Plugin detail | `/plugins/:id` | `admin_plugins_get`, `admin_plugins_refresh/update/remove`, `admin_settings_list/set` (Reveal secrets), OAuth (`admin_plugin_oauth_status/start/complete/disconnect`) |
| Models | `/models` | `admin_models_list/set_price/reset_price` |
| Tools & media | `/tools` | `admin_tools_list/search/set_price/reset_price` |
| Settings | `/settings` | instance-only: `admin_update_info/check/ignore` + read-only `admin_connect_info`; plugin settings live on `/plugins/:id?tab=settings` |
| Aliases | `/aliases` | `admin_aliases_list/set/remove` |
| Records | `/records` | `admin_records_list` (kind/status/model/alias/plugin/limit, `before` cursor; counts, budget, CSV export) |
| Record detail | `/records/:id` | `admin_records_get` (request + prompt breakdown + attempts) |

Global Update UX (`src/components/UpdateBanner.tsx`, rendered in `Layout`): driven by
`GET /api/v1/admin/update` (polled ~30 s while visible). Banner states: `available`/`downloading`
(progress + Release notes + Retry), `staged` (Restart & update → confirm modal → `POST
/update/apply`, Release notes, Later session-only, Skip this version → `POST /update/ignore`),
`applying` (polls `/healthz` ~500 ms up to 45 s, then refetches `/update` and toasts “Updated to
X”; timeout message points at `atomic-router connect`), `error`/`rolled_back` (message + Retry).
No banner when idle/up to date; no auto-restart, no blocking modal.

## Auth

The SPA is served same-origin on the admin listener (`[listen] admin`, default
`127.0.0.1:8789`). Static files need no auth. The token from `<managed_dir>/admin.token`
(default `~/.atomic-router/admin.token`) is pasted on the Login screen, kept in
`localStorage` (`atomic-router.admin-token`) and sent as `Authorization: Bearer <token>`
on every API request; any 401 clears it and returns to Login.

## Theme

Light/dark toggle in the sidebar (kit `ThemeToggle` look, lucide sun/moon, “Light mode”/“Dark
mode”), persisted in `localStorage` (`atomic-router.theme`), defaulting to
`prefers-color-scheme`; the pre-paint boot script in `index.html` is preserved.
`src/uikit/tokens.css` is the single source of truth for the HSL variable palette (light + dark),
mapped to Tailwind colors in `src/uikit/main.css`.
