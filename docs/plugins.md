# Plugins

Every provider is served by one sandboxed WebAssembly plugin (provider module) typed by
the WIT contract `atomic-router:provider@0.4.0`
([`wit/provider.wit`](../wit/provider.wit)). A plugin carries its connector, models,
tools, media entries, skills, prices, settings, declared dependencies, optional OAuth
config and outbound host allowlist. **Catalogs are dynamic by default** (D147): a
plugin's `sync()` pulls the provider's live list into a `/data` snapshot and `describe()`
exposes it, so a new model or tool on an existing surface needs no new plugin version.
Anything non-standard is an MCP tool, not a `/v1/models` row. Plugins built for the
`0.3.0` contract (or older) are incompatible with the current host
(`atomic-router:provider@0.4.0`; `status = incompatible`): reinstall or refresh them from
the plugins-repo release (`aimlapi/atomic-router-plugins`, contract 0.4.0) or the
matching router release assets.

## The plugins

Two places hold plugins (D260–D262, D273):

- **This repository** holds one shipped provider, `aimlapi` — the only plugin in
  `[plugins] default` and installed at first boot (D249). It ships as a release asset of
  `aimlapi/atomic-router` (`atomic_router_provider_aimlapi.wasm`).
- **The default plugin registry** `github:aimlapi/atomic-router-plugins` (separate public
  repo, per-plugin releases `<id>-v<X.Y.Z>` (D344), contract 0.4.0, `min_router_version 0.7.0`) holds the other eight:
  `openrouter`, `fal`, `monid`, `hirebase`, `atomic-mail-agentic`, `jev`, `jobs`. Install
  any of them with `registry:<id>`, the Admin UI Plugins → Discover tab, or `[plugins]
  default`.

| Plugin | Where | Surfaces / catalog | Credentials |
| --- | --- | --- | --- |
| aimlapi (`atomic_router_provider_aimlapi.wasm`) | this repo | chat, embedding, decision, audio, realtime; full dynamic catalog: 448 models across all six surfaces, 1,348 entries (371 per-model media incl. 3D + 968 per-tool + 9 generic baseline; own schema, listed price + `usd`); hosts `api.aimlapi.com`, `tools.aimlapi.com`, `files.aimlapi.com` (TTS audio, D311); snapshot v2 | `api_key` |
| openrouter | registry | chat, embedding, decision, audio_tts, audio_stt, realtime + 133 entries (70 image, 37 video, 1 3D, 13 rerank, 11 server tools, `or_video_get`); 625 models; snapshot v2 | `api_key` |
| fal | registry | 1,499 entries: 1,497 per-model entries (62 tool + 1,435 media; 1,465 own schema, 32 generic `schema_unavailable`; 1,447 priced, 50 unpriced) + `fal_schema` + `fal_request_get`; 0 Model rows (entries only); snapshot v2 | `api_key` |
| monid | registry | 5,300 entries (5,292 pinned, own inspect schema + listed price + actual `usd`, generators are `media`; 8 static; 7 documented `schema_unavailable`) + 9 `embedding` models + `monid` skill; snapshot v2; first sync budget-sliced at 43 min (D325) | `api_key` |
| hirebase | registry | 16 static job-market tools + `hirebase` skill | `api_key` |
| atomic-mail-agentic | registry | the hosted Atomic Mail MCP's 14 `mail_*` tools with **OAuth sign-in** + `atomic-mail` skill; the only Atomic Mail plugin (API-key `atomic-mail` removed in v0.6, D301) | `oauth` setting (no key; §OAuth settings) |
| jev | registry | decision (TypeSafe System One: `noul`/`choice`/`score`/`box`), dynamic models | `api_key` |
| jobs | registry | six `jobs_*` workflow tools + `jobs` skill; depends on `hirebase`, `atomic-mail-agentic`, `jev` | none (dependencies) |

Catalog sizes drift with the upstream; the admin UI shows live counts. Full catalogs mean
first syncs are longer (aimlapi ~10 min, fal ~17 min, openrouter ~17 s, monid first sync
~43 min budget-sliced with the next sync completing the rest, D325; `sync_ms` 45 min,
D297) and entries load in paged/summary responses (D299). Keys and credentials each workflow needs are tracked in
[`keys-needed.md`](./keys-needed.md).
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

**Sources (D263).** The admin install body (`POST /api/v1/admin/plugins` / MCP
`admin_plugins_install`) takes one `source` string:

| Source | Form | Notes |
| --- | --- | --- |
| GitHub release URL (primary) | `https://github.com/<o>/<r>/releases/download/<tag>/<asset>` | paste the asset link from the release page; tags are exact |
| GitHub latest URL | `https://github.com/<o>/<r>/releases/latest/download/<asset>` | resolves the latest tag at install and pins it in `source_ref` |
| GitHub alias | `github:<o>/<r>:<tag>:<asset>` | what `[plugins] default` names |
| Local `.wasm` (primary) | `file:/abs/path.wasm` (also `file:///…`, `file://localhost/…`) | path is literal — no `~`, no percent decoding |
| Local alias | `/abs/path.wasm` | relative `file:` paths are rejected with a hint (service mode's cwd is not your shell's) |
| Registry | `registry:<plugin-id>` (default registry) or `registry:<o>/<r>:<plugin-id>` | installs the index entry's pinned `version`/`asset` as a derived `github:` id after verifying `sha256` and `size_bytes` |

`[plugins] default` accepts `github:`, `registry:` and local `/abs` ids; boot expands
`registry:` ids against the synced index (the default registry is seeded at boot, D261).
Tags are never auto-rewritten: a 404 hint suggests the latest tag. Relative local paths
and colon mistakes are recovered with a hint (`file:/…`, `github:…`).

**Errors (D264).** Every source/install failure is `invalid_request` or `install_failed`
with `details.hint` (the fix), `details.example` (a corrected value when one exists) and
`details.docs` (a docs link); in the data plane the fix is inline in `message`.
`install_failed` carries `details.stage` (`fetch` | `verify` | `describe` | `install` |
`dependency`).

**Install.** REST `POST /api/v1/admin/plugins` (bearer token from
`<managed_dir>/admin.token`) or MCP `admin_plugins_install`; an optional `settings` map
sets values in the same call, and an optional `replace` names an installed plugin to
migrate on success. Install resolves declared dependencies recursively and installs them
first; a dependency failure rolls the dependent back (`details.stage = "dependency"`).
One installed version per key; reinstalling the same key with a new tag is the update
(data dir, settings, operator prices survive); reinstall an old tag to roll back. Two
keys for one provider need two local `.wasm` copies with distinct file names. There is
no downgrade path beyond reinstalling an older tag or `replace`.

**Cross-key `replace` (D261).** A registry plugin's install key is
`github:<registry repo>:<asset>`, which differs from the old per-provider GitHub ids of
the router repo. After a successful install, `replace: "<installed plugin id or ref>"`
removes the old row and moves its operator settings values, operator prices and `/data`
directory to the new key (a different short name is a 400; `admin_registries_plugins`
reports `installed_elsewhere` so the UI offers **Replace <slug>**).

**Update.** Installs from a registry or GitHub source are offered newer versions by the
plugin-update loop (`[update] plugin_check_interval_s`, 6 h; ops 26–29, the Admin UI
Update / Update all buttons, `usage.md#plugin-updates`); manual apply only.

**Remove.** `admin_plugins_remove` deletes the record, catalog rows, module and data dir;
**409 `conflict` with `details.dependents`** when another installed plugin depends on it —
pass `force=true` to remove anyway (dependents then show `missing_dependencies` and
their calls answer `dependency_unavailable`).

**Private forks.** Set `ATOMIC_ROUTER_GITHUB_TOKEN` for the router process (GitHub
asset fetch, latest-tag lookup, and private registry indexes); a tokenless 404 names the
env var.

**Short plugin references.** Admin routes (`admin_plugins_get`, `admin_plugins_refresh`,
`admin_plugins_remove`, `admin_settings_list?plugin_id=`, `admin_settings_set`) accept a
unique short reference in place of the full id: plugin key, unique slug, unique short
provider name or asset stem (`fal`, `atomic_router_provider_fal`); an ambiguous reference
is 409 `conflict` with `details.candidates`, an unknown one 404 `not_found` with
`details.candidates`.

**Backup / restore (D198).** The backup set includes the whole `plugins/` directory
(every `module.wasm` and `data/`). A database-only restore self-heals: boot re-fetches
each active plugin's `module.wasm` from its recorded source id (GitHub/registry ids need
network; local `.wasm` installs need the file restored) and reinstalls it keeping
settings and operator prices; a failed re-fetch marks the plugin `status = "error"` with
`status_error`, and `admin_plugins_list` / `admin_plugins_get` report the same effective
status. Files are 0600 (`module.wasm`, `/data` files) in 0700 directories (`plugins/`,
`plugins/<slug>/`, `data/`).

## Registries

A registry is a GitHub repo whose default branch holds a `registry.json` index (schema 1)
and whose releases hold the `.wasm` assets the index describes (D261). The default
registry is `github:aimlapi/atomic-router-plugins` (`[registries] default`), seeded at
boot and remembered as removed if you remove it.

- **Browse:** Admin UI → Plugins → **Discover** (registry selector, search, version and
  contract badges, install / update / reinstall / replace, Sync now / Remove) or
  `admin_registries_plugins` (`GET /api/v1/admin/registries/{id}/plugins`).
- **Add a custom registry:** `admin_registries_add` with `source` = `owner/repo`,
  `github:owner/repo` or `https://github.com/owner/repo`; `admin_registries_list`,
  `admin_registries_get`, `admin_registries_remove`, `admin_registries_sync` complete the
  ops 30–35 set (`registry.md#admin-ops`).
- **Install from a registry:** `{"source": "registry:<id>"}` or
  `registry:<owner>/<repo>:<id>` (see the source table above).
- **Trust:** the GitHub owner plus the per-entry `sha256`/`size_bytes` verified before
  install; the index itself is not minisign-signed in v1 (Q89). A private registry's
  token (`ATOMIC_ROUTER_GITHUB_TOKEN`) is sent to the `github.com` and
  `raw.githubusercontent.com` origins only.
- **Offline:** the last good index is cached (`ETag`/304, 6 h sync, `sync_interval_s`,
  `registry_sync_ms` 15 s); browsing and installing from cached entries keep working until
  a first successful sync is required.
- **Replace:** `replace` on install migrates an existing install keeping settings, prices
  and `/data`.

Schema, publishing, install-source details and the admin ops table:
[`registry.md`](./registry.md).

## Settings and keys

Set keys with `admin_settings_set` (REST `PUT /api/v1/admin/settings/{plugin_id}/{name}`
or the MCP tool), the admin UI **Plugins → <plugin> → Settings**, or the install `settings`
map. Secret values are masked `"••••"` in admin responses (`null` when unset);
`reveal=true` returns plaintext only over REST with the bearer, or over MCP with the admin
bearer on the request or `[mcp] reveal_secrets = true`. A setting change hot-swaps for the
next invocation. Setting a required key on a dynamic plugin resets its sync state and wakes
the background sync loop immediately (D185) — no `admin_plugins_refresh` needed.

| Kind | Value | Notes |
| --- | --- | --- |
| `string` | text | plain value |
| `secret` | text | API key; masked `"••••"` in admin responses until `reveal=true` |
| `bool` | `"true"` / `"false"` | |
| `number` | decimal string | |
| `url` | absolute URL | validated |
| `oauth` | always `null` | set by connecting an account (ops 36–40, §OAuth settings); the guest reads the current access token via `get_setting("oauth")` |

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
it is absent. `admin_settings_set` with a non-null value on an `oauth` setting is 400
`invalid_request`. The host fills the token before every `describe`/`install`/`sync`/`invoke`
and refreshes single-flight when due (D270–D272); a successful connect wakes the catalog
sync and a required `oauth` setting never blocks `sync()` (D300). Connect/Disconnect it from the admin UI
(**Plugins → <plugin> → Settings** → OAuth control) or ops 36–40; full flow, browser
handling and security: `usage.md#17-oauth-connections`, `spec/provider-contract.md`
"OAuth settings", `spec/security.md` "OAuth".

## Dynamic catalogs and sync

- `descriptor.catalog_ttl_s` (seconds; 0 = static) declares when the snapshot is stale;
  the dynamic plugins use 86400 s. `sync()` pulls the provider's live list and
  rewrites the snapshot under the plugin's private `/data`; `sync_ms` (default 2700000,
  45 min, D297) bounds one sync.
- With a required setting (API key) unset, `sync()` is a no-op and the plugin's
  `synced_at` stays 0 — it stays due, the admin UI shows **"Needs api_key — set the key
  to sync the full catalog"**, and the admin `Plugin` JSON lists the names in
  `missing_settings` (`[]` when satisfied) with `models_count` and `entries_count`
  (D184). A keyless default install therefore succeeds quickly. An `oauth` setting with
  no grant stays listed in `missing_settings` for onboarding, but it does not gate
  `sync()` (D300; `atomic-mail-agentic`'s keyless `sync()` is a no-op ok).
- Sync triggers: after `install()` with the TTL set (the install returns after
  hook/describe with `synced_at = 0` and wakes the background loop instead of calling
  `sync()` inline, D216), on `admin_plugins_refresh` ("Sync now" — the blocking sync-now
  path), on `admin_settings_set` for a dynamic plugin (the loop wakes immediately), and
  from the background loop every `catalog_check_interval_s` (60 s) when
  `now - synced_at >= catalog_ttl_s`. A setting change while a sync is in flight keeps the
  plugin due and re-syncs the new configuration (D185). `catalog_check_interval_s = 0`
  disables the loop and the wake. The background sync is due-time (`plugins_due_sync`,
  bounded by `catalog_sync_concurrency`) and holds no global lifecycle lock (D268).
- A sync failure keeps the previous snapshot, sets `Plugin.sync_error` and leaves
  `status = active`; a describe failure keeps the last good catalog and sets
  `status = error` (D99, D109). Removed provider entries disappear on the next ingest;
  operator price edits on surviving rows are kept.
- Caps: ≤ 8192 models, ≤ 8192 entries, ≤ 16 KiB entry `input_schema`, ≤ 16 tags (≤ 64
  chars), ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 16 dependencies, ≤ 64 MiB descriptor.
- Large catalogs: `tools/list` is 100 per page (`search_tool` first, then the 40 admin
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
  `<short>:<local_name>` such as `fal:fal_fal-ai_flux_schnell` to disambiguate (D201). Ambiguous
  names list priced/curated candidates first and a resolvable example.

## Dependencies and combo plugins

- `descriptor.dependencies` lists plugin ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, or `local:<stem>`); ≤ 16, no self, no cycles. The moved
  providers depend on the plugins repo ids, e.g.
  `github:aimlapi/atomic-router-plugins:atomic_router_provider_hirebase.wasm` (`jobs`).
- Install resolves missing dependencies recursively (key form: same repo → the dependent's
  tag only when it is a legacy repo-wide `vX.Y.Z` tag; otherwise the dependency's own
  per-plugin tag from the repository's `releases.atom` feed — D346, D344) and installs them
  first; if one fails the
  dependent is rolled back with `install_failed` (`details.stage = "dependency"`,
  `details.dependency`) while already-installed dependencies stay. A missing `local:<stem>`
  is 400 `invalid_request` (`details.field = "dependencies"`).
- Registry entries list their dependency ids and the index validator rejects an id that
  is not present in the same index (`registry.md#registry-index-schema`); installing a
  registry entry verifies the `sha256` of same-version dependencies in its closure.
- A plugin calls a dependency only through the host `call-plugin` import; the host checks
  the declaration and the dependency's catalog entry/model. Dependencies keep their own
  settings (a combo declares none of their keys). Every nested call is recorded as an
  attempt row on the same request, cost attributed to the dependency (budget included).

## Write your own plugin

A plugin is a wasm component implementing one WIT world: `describe`, an optional one-time
`install` hook, `sync` (the dynamic-catalog pull — persist a JSON snapshot in `/data` and
return it from `describe`), and one generic `invoke` covering every surface. Its
descriptor declares models, tools, media entries, skills, settings, dependencies (other
plugins callable through `call-plugin`), an optional `oauth` block and the exact hosts it
may reach — a bare `host[:port]` entry matches any scheme and any port unless one is
given; a scheme-qualified `http://`/`https://`/`ws://`/`wss://host[:port]` entry requires
that scheme (D225). HTTP and WebSocket calls go through host calls checked against that
allowlist (redirects re-checked, response bodies capped at 64 MiB while streaming,
D223/D228).

In Rust, depend on `atomic-router-provider-sdk` (it re-exports the bindings). The SDK and
`wit/` are **vendored** in the plugins repo (`aimlapi/atomic-router-plugins`: `sdk/` +
`wit/`, kept in sync with the router by a CI drift diff against the pinned router tag);
inside this router repo they are `crates/provider-sdk` and `wit/provider.wit` (contract
0.4.0). Implement the guest trait and export the component — see the eight provider
crates in the plugins repo (e.g.
[`provider-openrouter`](https://github.com/aimlapi/atomic-router-plugins)) and the
reference [`crates/test-plugin`](../crates/test-plugin):

```sh
cargo build --release --target wasm32-wasip2 -p my-provider
cargo run -p atomic-router-conformance -- target/wasm32-wasip2/release/my_provider.wasm
```

Do not use `cargo component build`: plain `cargo build --target wasm32-wasip2` uses
rustc's bundled `wasm-component-ld` and produces the component (D112). Install the result
through `POST /api/v1/admin/plugins` as above. The complete walkthrough is the agent skill
[`skills/add-a-plugin/SKILL.md`](../skills/add-a-plugin/SKILL.md) (updated for contract
0.4.0, `oauth-config`, and where to publish: the plugins repo); the contract is
[`spec/provider-contract.md`](../spec/provider-contract.md) and
[`wit/provider.wit`](../wit/provider.wit).

## Caveats

- Plugins are unsigned: the trust anchor is the GitHub tag (or registry) you install;
  sha256 is recorded and shown by `admin_plugins_get`, and registry installs verify the
  index's `sha256`/`size_bytes` before install (no minisign on the index in v1, Q89;
  trust is the GitHub owner). A plugin runs sandboxed (default-deny WASI, one `/data`
  preopen, host allowlist, `cpu_budget_ms` 120 s cumulative per invocation (D297), 512 MiB linear
  memory plus table/instance limits, 64-chunk stream channels, 64 MiB nested-stream cap,
  8 KiB guest log cap, deadlines on every call — D223/D224). The Wasmtime precompiled
  cache lives under `<managed_dir>/cache/wasmtime` (0700 managed tree).
- A combo plugin inherits its dependencies' trust (D148); it can call only its declared
  dependencies, and the host validates the entry/model.
- **MCP is admin** unless `[mcp] require_token = true` (D211): anything reaching `/mcp`
  can call all 40 `admin_*` tools; see [`self-hosting.md`](./self-hosting.md#exposing-beyond-loopback).
- Plugin `/data` files are private: 0700 data dirs, 0600 files (created under the
  router's `umask 0o077`; the jobs crate also writes 0600 explicitly). OAuth tokens live in
  `router.sqlite3` (0600), never in `/data`, admin responses or logs.
- What data leaves the machine per plugin and the confirmation rules for email sending:
  [`self-hosting.md`](./self-hosting.md) and
  `skill://router/atomic-router-security/SKILL.md`.

> REST path note: registry ids contain `:` and `/`; percent-encode both
> (`github%3Aowner%2Frepo`) in `/api/v1/admin/registries/{registry_id}` paths.
