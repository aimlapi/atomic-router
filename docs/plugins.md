# Plugins

Every provider is one sandboxed WebAssembly component typed by the WIT contract
`atomic-router:provider@0.2.0` ([`wit/provider.wit`](../wit/provider.wit)). A plugin
carries its connector, models, tools, media entries, skills, prices, settings, declared
dependencies and outbound host allowlist. **Catalogs are dynamic by default** (D147): a
plugin's `sync()` pulls the provider's live list into a `/data` snapshot and `describe()`
exposes it, so a new model or tool on an existing surface needs no new plugin version.
Anything non-standard is an MCP tool, not a `/v1/models` row.

## The eight shipped plugins

They live in this repository, are installed by GitHub release id through `[plugins]
default` in `config/default.toml` at first boot, and ship as release assets:

| Plugin | Crate | Surfaces / catalog | Keys |
| --- | --- | --- | --- |
| aimlapi | `crates/provider-aimlapi` | chat, embedding, decision, audio, realtime, tools/media; dynamic catalog (about 450 models + 980 Agent Tools) | `api_key` |
| openrouter | `crates/provider-openrouter` | chat, embedding; dynamic models with pricing (about 530 chat + 40 embedding) | `api_key` |
| fal | `crates/provider-fal` | media; the dynamic endpoint catalog (about 1,500 entries) + 8 curated entries + `fal_schema` | `api_key` |
| monid | `crates/provider-monid` | tools; 8 static + dynamic endpoint catalog (about 5,300 entries) + `monid` skill | `api_key` |
| hirebase | `crates/provider-hirebase` | 16 static job-market tools + `hirebase` skill | `api_key` |
| atomic-mail | `crates/provider-atomic-mail` | the hosted Atomic Mail MCP's 14 `mail_*` tools (dynamic) + `atomic-mail` skill | `api_key` |
| jev | `crates/provider-jev` | decision (TypeSafe System One: `noul`/`choice`/`score`/`box`), dynamic models | `api_key` |
| jobs | `crates/provider-jobs` | six `jobs_*` workflow tools + `jobs` skill; depends on `hirebase`, `atomic-mail`, `jev` | none (dependencies) |

Catalog sizes drift with the upstream; the admin UI shows live counts. Keys and
credentials each workflow needs are tracked in [`keys-needed.md`](./keys-needed.md).
The `jobs` combo chains Hirebase job data, Atomic Mail and Jev: interview → profile →
anti-slop resume → estimate → search → match → contacts → confirmed send.

## Install, update, remove

- **GitHub id:** `github:<org>/<repo>:<tag>:<asset>` downloads the release asset at
  `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>`.
- **Local `.wasm`** (`/abs/file.wasm`): for developing or testing your own plugin.
- REST `POST /api/v1/admin/plugins` (bearer token from `<managed_dir>/admin.token`) or MCP
  `admin_plugins_install`; an optional `settings` map sets values in the same call.
- Reinstalling the same key with a new tag is the update (data dir, settings, operator
  prices survive); reinstall an old tag to roll back. One installed version per key; two
  keys for one provider need two local `.wasm` copies with distinct file names.
- `admin_plugins_remove` deletes the record, catalog rows, module and data dir; **409
  `conflict` with `details.dependents`** when another installed plugin depends on it —
  pass `force=true` to remove anyway (dependents then show `missing_dependencies` and
  their calls answer `dependency_unavailable`).
- Private forks: set `ATOMIC_ROUTER_GITHUB_TOKEN` for the router process (asset fetch and
  latest-tag lookup); a tokenless 404 names the env var.

## Settings and keys

Set keys with `admin_settings_set` (REST `PUT /api/v1/admin/settings/{plugin_id}/{name}`
or the MCP tool), the admin UI Settings page, or the install `settings` map. Secret
values are masked `"••••"` in admin responses (`null` when unset); `reveal=true` returns
plaintext only over REST with the bearer, or over MCP with the admin bearer on the
request or `[mcp] reveal_secrets = true`. A setting change hot-swaps for the next
invocation. Setting a required key on a dynamic plugin resets its sync state and wakes
the background sync loop immediately (D185) — no `admin_plugins_refresh` needed.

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
- Sync triggers: after `install()` with the TTL set, on `admin_plugins_refresh` ("Sync
  now"), on `admin_settings_set` for a dynamic plugin (the loop wakes immediately), and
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
- Large catalogs: `tools/list` is 100 per page; `search_tool` picks one entry. Chat tool
  merge defaults to `[tools] merge = "matching"` with `merge_max = 64`; `all`/`off` and
  `merge_max` are in `config.toml` (D140, D147).

## Dependencies and combo plugins

- `descriptor.dependencies` lists plugin ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, or `local:<stem>`); ≤ 16, no self, no cycles.
- Install resolves missing dependencies recursively (key form: same repo → the dependent's
  tag, else the repository's latest release) and installs them first; if one fails the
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
plugins callable through `call-plugin`) and the exact hosts it may reach; HTTP and
WebSocket calls go through host calls checked against that allowlist.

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
  one `/data` preopen, host allowlist, CPU budget 5 s and 256 MiB per instance, deadlines
  on every call).
- A combo plugin inherits its dependencies' trust (D148); it can call only its declared
  dependencies, and the host validates the entry/model.
- What data leaves the machine per plugin and the confirmation rules for email sending:
  [`self-hosting.md`](./self-hosting.md) and
  `skill://router/atomic-router-security/SKILL.md`.
