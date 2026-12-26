# Plugins

Every provider is served by one sandboxed WebAssembly plugin (provider module) typed by
the WIT contract `atomic-router:provider@0.4.0`
([`wit/provider.wit`](../wit/provider.wit)). A plugin carries its connector, models, tools, media entries, skills, prices, settings, declared
dependencies and outbound host allowlist. **Catalogs are dynamic by default** (D147): a
plugin's `sync()` pulls the provider's live list into a `/data` snapshot and `describe()`
exposes it, so a new model or tool on an existing surface needs no new plugin version.
Anything non-standard is an MCP tool, not a `/v1/models` row. Plugins built for the old
`0.2.0` contract are incompatible with v0.4.0 (`status = incompatible`); reinstall or
refresh them from the v0.4.0 release assets.

## The eight shipped plugins

They live in this repository and ship as release assets, installable by GitHub release
id. **Only the aimlapi plugin is in `[plugins] default` and installed at first boot**
(D249); the other seven are installed by you — add their ids to `[plugins] default` in
`config.toml`, install them from the admin UI, or call `admin_plugins_install` with
`github:aimlapi/atomic-router:<tag>:<asset>`:

```sh
TOKEN=$(cat ~/.atomic-router/admin.token)
curl -sS -X POST http://127.0.0.1:8789/api/v1/admin/plugins \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"source":"github:aimlapi/atomic-router:<tag>:atomic_router_provider_openrouter.wasm"}'
```

| Plugin | Crate | Surfaces / catalog | Keys |
| --- | --- | --- | --- |
| aimlapi | `crates/provider-aimlapi` | chat, embedding, decision, audio, realtime, tools/media; dynamic catalog (~450 models + ~980 Agent Tools) | `api_key` |
| openrouter | `crates/provider-openrouter` | chat, embedding; dynamic models with pricing (~530 chat + ~40 embedding) | `api_key` |
| fal | `crates/provider-fal` | media; the dynamic endpoint catalog (~1,500 entries) + 8 curated entries + `fal_schema` | `api_key` |
| monid | `crates/provider-monid` | tools; 8 static + dynamic endpoint catalog (~5,300 entries) + `monid` skill | `api_key` |
| hirebase | `crates/provider-hirebase` | 16 static job-market tools + `hirebase` skill | `api_key` |
| atomic-mail | `crates/provider-atomic-mail` | the hosted Atomic Mail MCP's 14 `mail_*` tools (dynamic) + `atomic-mail` skill | `api_key` |
| jev | `crates/provider-jev` | decision (TypeSafe System One: `noul`/`choice`/`score`/`box`), dynamic models | `api_key` |
| jobs | `crates/provider-jobs` | six `jobs_*` workflow tools + `jobs` skill; depends on `hirebase`, `atomic-mail`, `jev` | none (dependencies) |

Catalog sizes drift with the upstream; the admin UI shows live counts. Keys and
credentials each workflow needs are tracked in [`keys-needed.md`](./keys-needed.md).
The `jobs` combo chains Hirebase job data, Atomic Mail and Jev: interview → profile →
anti-slop resume → estimate → search → match → contacts → confirmed send. Its tools
were hardened in D206–D208: `jobs_find_companies` accepts `estimate: true` with
`limit: 0` and returns `total_matches`; `jobs_match` scores the same job text from role
objects (`description`/`requirements` included) or `job_ids` and refetches a text-less
object with `hirebase_get_job` ($0.005, listed in `costs`/`refetched_job_ids`);
`jobs_profile set` validates `seniority`/`work_arrangement`/`salary_floor` and treats
`links` as optional (14 required fields); on a Free plan (0 resume embeds) `ingest`
parses a text resume locally (`parsed_locally: true`) or returns an actionable
`embed_failed` for a file; `jobs_send_resume` validates recipients, returns the dry-run
preview as a normal result with a `preview_hash` and a `no attachment` warning, and
requires `confirm: true` **plus that `preview_hash`** to send (content-bound, 30-minute
TTL, D229). All jobs `/data` files are 0600 in 0700 dirs.

## Install, update, remove

- **GitHub release URL (primary):**
  `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>` (paste the asset
  link from the release page). `.../releases/latest/download/<asset>` resolves the
  latest tag at install and pins it in `source_ref`. Tags are exact; a 404 hint
  suggests the latest tag without rewriting it. `github:<org>/<repo>:<tag>:<asset>`
  stays accepted as an alias (what `[plugins] default` names); the default list holds
  the aimlapi plugin only (D249).
- **Local `.wasm` (primary):** `file:/abs/path.wasm` (also `file:///abs/path.wasm`,
  `file://localhost/abs/path.wasm`; the path is literal — no `~`, no percent
  decoding). `/abs/path.wasm` stays accepted as an alias. Relative `file:` paths are
  rejected with a hint (service mode's working directory is not your shell's).
- **Registry:** `registry:<plugin-id>` (the default registry,
  `github:aimlapi/atomic-router-plugins`) or `registry:<owner>/<repo>:<plugin-id>`
  installs the index entry's pinned asset after verifying its `sha256`; see
  [docs/registry.md](registry.md). `replace` in the install body migrates an existing
  install (same short name) keeping settings, operator prices and `/data`.
- **Errors:** every source/install failure is `invalid_request` / `install_failed`
  with `details.hint`, `details.example` (when a corrected value exists) and
  `details.docs`; in the data plane the fix is inline in `message`.
- **Contract 0.3.0 (v0.4.0):** plugins built against the old `0.2.0` contract are
  incompatible with the v0.4 host — they show `status = incompatible` and must be
  reinstalled or refreshed from the v0.4.0 release assets.
- REST `POST /api/v1/admin/plugins` (bearer token from `<managed_dir>/admin.token`) or MCP
  `admin_plugins_install`; an optional `settings` map sets values in the same call, an
  optional `replace` names an installed plugin to replace on success.
- Reinstalling the same key with a new tag is the update (data dir, settings, operator
  prices survive); reinstall an old tag to roll back. One installed version per key; two
  keys for one provider need two local `.wasm` copies with distinct file names.
- `admin_plugins_remove` deletes the record, catalog rows, module and data dir; **409
  `conflict` with `details.dependents`** when another installed plugin depends on it —
  pass `force=true` to remove anyway (dependents then show `missing_dependencies` and
  their calls answer `dependency_unavailable`).
- Private forks: set `ATOMIC_ROUTER_GITHUB_TOKEN` for the router process (asset fetch and
  latest-tag lookup); a tokenless 404 names the env var.
- **Short plugin references.** Admin routes (`admin_plugins_get`,
  `admin_plugins_refresh`, `admin_plugins_remove`, `admin_settings_list?plugin_id=`,
  `admin_settings_set`) accept a unique short reference
  in place of the full id: plugin key, unique slug, unique short provider name or asset
  stem (`fal`, `atomic_router_provider_fal`); an ambiguous reference is 409 `conflict`
  with `details.candidates`, an unknown one 404 `not_found` with `details.candidates`.
- **Backup / restore (D198).** The backup set includes the whole `plugins/` directory
  (every `module.wasm` and `data/`). A database-only restore self-heals: boot re-fetches
  each active plugin's `module.wasm` from its recorded source id (GitHub ids need
  network; local `.wasm` installs need the file restored) and reinstalls it keeping
  settings and operator prices; a failed re-fetch marks the plugin `status = "error"`
  with `status_error`, and `admin_plugins_list` / `admin_plugins_get` report the same
  effective status. Files are 0600 (`module.wasm`, `/data` files) in 0700 directories
  (`plugins/`, `plugins/<slug>/`, `data/`).

## Settings and keys

Set keys with `admin_settings_set` (REST `PUT /api/v1/admin/settings/{plugin_id}/{name}`
or the MCP tool), the admin UI Settings page, or the install `settings` map. Secret
values are masked `"••••"` in admin responses (`null` when unset); `reveal=true` returns
plaintext only over REST with the bearer, or over MCP with the admin bearer on the
request or `[mcp] reveal_secrets = true`. A setting change hot-swaps for the next
invocation. Setting a required key on a dynamic plugin resets its sync state and wakes
the background sync loop immediately (D185) — no `admin_plugins_refresh` needed.

Setting kinds: `string`, `secret`, `bool`, `number`, `url` and `oauth`. An `oauth` setting
holds no operator value (`admin_settings_list` shows `"value": null`;
`admin_settings_set` with a non-null value → 400 `invalid_request`); its value is the
host-injected current access token (`get_setting("oauth")`). Connect/disconnect it via the
OAuth ops (36–39) or the admin UI; see `usage.md` §17.

## OAuth settings

A plugin that wants host-managed OAuth declares a setting of kind `oauth` (`required:
true`, `default: null`) and a matching `descriptor.oauth` block (`oauth-config` in WIT
0.4.0): `name`, `flow` (`authorization_code` | `device_code` | `client_credentials`),
`scopes`, `resource` (RFC 8707, discovery base), optional static `issuer` /
`authorization_endpoint` / `token_endpoint` / `device_authorization_endpoint` /
`revocation_endpoint` / `registration_endpoint`, `client_id` (pre-registered; absent =
DCR), `client_auth` (`none` | `client_secret_post` | `client_secret_basic`),
`client_secret_setting` (name of a declared `secret` setting), `redirect_uri` override and
`extra_authorize_params`. The guest reads the access token with
`get_setting("oauth")` and returns `provider_error(400, "missing_setting", "oauth")` when
it is absent. The host fills the token before every `describe`/`install`/`sync`/`invoke`
and refreshes single-flight when due (D270–D272). Full flow, security and ops:
`usage.md` §17, `spec/provider-contract.md` "OAuth settings", `spec/security.md` "OAuth".

## Dynamic catalogs and sync

- `descriptor.catalog_ttl_s` (seconds; 0 = static) declares when the snapshot is stale;
  the six dynamic plugins use 86400 s. `sync()` pulls the provider's live list and
  rewrites the snapshot under the plugin's private `/data`; `sync_ms` (default 180 s)
  bounds one sync.
- With a required setting (API key) unset, `sync()` is a no-op and the plugin's
  `synced_at` stays 0 — it stays due, the admin UI shows **"Needs api_key — set the key
  to sync the full catalog"**, and the admin `Plugin` JSON lists the names in
  `missing_settings` (`[]` when satisfied) with `models_count` and `entries_count`
  (D184). A keyless default install therefore succeeds quickly.
- Sync triggers: after `install()` with the TTL set (the install returns after
  hook/describe with `synced_at = 0` and wakes the background loop instead of calling
  `sync()` inline, D216), on `admin_plugins_refresh` ("Sync now" — the blocking sync-now
  path), on `admin_settings_set` for a dynamic plugin (the loop wakes immediately), and
  from the background loop every `catalog_check_interval_s` (60 s) when
  `now - synced_at >= catalog_ttl_s`. A setting change while a sync is in flight keeps the
  plugin due and re-syncs the new configuration (D185). `catalog_check_interval_s = 0`
  disables the loop and the wake.
- A sync failure keeps the previous snapshot, sets `Plugin.sync_error` and leaves
  `status = active`; a describe failure keeps the last good catalog and sets
  `status = error` (D99, D109). Removed provider entries disappear on the next ingest;
  operator price edits on surviving rows are kept.
- Caps: ≤ 8192 models, ≤ 8192 entries, ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 16
  dependencies, ≤ 16 MiB descriptor.
- Large catalogs: `tools/list` is 100 per page (`search_tool` first, then the 25 admin
  tools sorted by name, then catalog entries sorted by `mcp_name`, D204); `search_tool`
  splits the query into OR-ed terms (4+ chars prefix, shorter tokens exact), drops
  stopwords and ranks known-price entries first, then weighted bm25 (name/tags over
  description), then price, then name, with a `hint` on zero results (D242). Chat tool merge
  defaults to `[tools] merge = "matching"` (whole words ≥ 3 chars, stopwords dropped) with
  `merge_max = 32`; the number merged is returned in `X-Atomic-Router-Merged-Tools`;
  `all`/`off` and `merge_max` are in `config.toml` (D140, D147, D205).
- **Tool name qualification.** The provider short name is the `local:<stem>` stem or the
  GitHub asset stem without `.wasm` and without a leading `atomic_router_provider_`
  (e.g. `fal`, `aimlapi`, `monid`); `tools/call` and `/v1/images/generations` accept
  `<short>:<local_name>` such as `fal:image_generate` to disambiguate (D201). Ambiguous
  names list priced/curated candidates first and a resolvable example.

## Dependencies and combo plugins

- `descriptor.dependencies` lists plugin ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, or `local:<stem>`); ≤ 16, no self, no cycles.
- Install resolves missing dependencies recursively (key form: same repo → the dependent's
  tag, else that repository's latest release via `/releases/latest`) and installs them
  first; if one fails the
  dependent is rolled back with `install_failed` (`details.stage = "dependency"`,
  `details.dependency`) while already-installed dependencies stay. A missing `local:<stem>`
  is 400 `invalid_request` (`details.field = "dependencies"`).
- A plugin calls a dependency only through the host `call-plugin` import; the host checks
  the declaration and the dependency's catalog entry/model. Dependencies keep their own
  settings (a combo declares none of their keys). Every nested call is recorded as an
  attempt row on the same request, cost attributed to the dependency (budget included).

## Write your own plugin

A plugin is a wasm component implementing one WIT world: `describe`, an optional one-time
`install` hook, `sync` (the dynamic-catalog pull — persist a JSON snapshot in `/data` and
return it from `describe`), and one generic `invoke` covering every surface. Its
descriptor declares models, tools, media entries, skills, settings, dependencies (other
plugins callable through `call-plugin`) and the exact hosts it may reach — a bare
`host[:port]` entry matches any scheme and any port unless one is given; a
scheme-qualified `http://`/`https://`/`ws://`/`wss://host[:port]` entry requires that
scheme (D225). HTTP and WebSocket calls go through host calls checked against that
allowlist (redirects re-checked, response bodies capped at 64 MiB while streaming,
D223/D228).

In Rust, depend on `atomic-router-provider-sdk` (it re-exports the bindings), implement
the guest trait and export the component — see
[`crates/provider-openrouter`](../crates/provider-openrouter) and the reference
[`crates/test-plugin`](../crates/test-plugin):

```sh
cargo build --release --target wasm32-wasip2 -p my-provider
cargo run -p atomic-router-conformance -- target/wasm32-wasip2/release/my_provider.wasm
```

Do not use `cargo component build`: plain `cargo build --target wasm32-wasip2` uses
rustc's bundled `wasm-component-ld` and produces the component (D112). Install the result
through `POST /api/v1/admin/plugins` as above. The complete walkthrough is the agent skill
[`skills/add-a-plugin/SKILL.md`](../skills/add-a-plugin/SKILL.md); the contract is
[`spec/provider-contract.md`](../spec/provider-contract.md) and
[`wit/provider.wit`](../wit/provider.wit).

## Caveats

- Plugins are unsigned: the trust anchor is the GitHub tag you install; sha256 is
  recorded and shown by `admin_plugins_get`. A plugin runs sandboxed (default-deny WASI,
  one `/data` preopen, host allowlist, `cpu_budget_ms` 5 s cumulative per invocation,
  256 MiB linear memory plus table/instance limits, 64-chunk stream channels, 64 MiB
  nested-stream cap, 8 KiB guest log cap, deadlines on every call — D223/D224).
- A combo plugin inherits its dependencies' trust (D148); it can call only its declared
  dependencies, and the host validates the entry/model.
- **MCP is admin** unless `[mcp] require_token = true` (D211): anything reaching `/mcp`
  can call all 25 `admin_*` tools; see [`self-hosting.md`](./self-hosting.md#exposing-beyond-loopback).
- Plugin `/data` files are private: 0700 data dirs, 0600 files (created under the
  router's `umask 0o077`; the jobs crate also writes 0600 explicitly).
- What data leaves the machine per plugin and the confirmation rules for email sending:
  [`self-hosting.md`](./self-hosting.md) and
  `skill://router/atomic-router-security/SKILL.md`.
