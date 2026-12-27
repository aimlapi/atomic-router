---
name: add-a-plugin
description: Build a wasm provider module for atomic-router and install it with the admin API or MCP; covers the WIT contract, descriptor, settings, install hook and the conformance kit.
---

# Add a plugin to atomic-router

A plugin is a wasm component typed by the WIT package `atomic-router:provider@0.4.0`
(plugins built for the old `0.3.0` contract are incompatible with the current host
(`status = incompatible`); reinstall or refresh them from the plugins repo or the
matching router release assets) (`wit/provider.wit` in the atomic-router repository). It exports `describe`, `install`,
`sync` and one generic `invoke` (covering every surface); `/data` files must be written
0600 in 0700 dirs (the host runs with `umask 0o077`, D199). It may call the `host-api` imports
(`get-setting`, `http-fetch`, `ws-connect`, `call-plugin`, `log`, `now-ms`) plus WASI 0.3
clocks, random and filesystem with one preopen `/data` (its private data directory).
Outbound HTTP/WS hosts must be listed in the descriptor's `hosts`.

**Dynamic catalogs are the default (D147).** A plugin's exposed resource list — models,
tools, media, pricing — must be synced from the provider: `sync()` fetches the live list,
writes a JSON snapshot atomically under `/data`, and `describe()` returns that snapshot
(static descriptor + snapshot entries). Set `catalog_ttl_s > 0` so the host calls `sync()`
after install (the install returns due with `synced_at = 0`; the background loop runs the
sync, D216), on `admin_plugins_refresh` (blocking), when the operator sets a required
setting (the background loop wakes immediately, D185) and from the background loop when
the TTL expires; with a required setting unset the host skips `sync()` (keyless no-op, the plugin
stays due and reports `missing_settings`). Static lists are only for fixed protocol surfaces (e.g. Hirebase's 16 API tools).
A new model/tool/price on an existing surface needs **no new plugin version**; only a new
API surface or protocol shape does. Keep the snapshot format versioned and tolerate a
missing/corrupt snapshot (describe returns the static descriptor); `sync()` with a required
setting unset must return `ok` without network and leave the snapshot; a failed sync keeps
the previous snapshot and never fails `describe()`.

## Build

In Rust, depend on `atomic-router-provider-sdk` (re-exports the `wit-bindgen` bindings;
the SDK + `wit/` are **vendored** in the plugins repo `aimlapi/atomic-router-plugins` as
`sdk/` + `wit/` — use `path = "../../sdk"`, and the sdk's `wit_bindgen::generate!` path is
`../wit`; kept in sync with the router by a CI drift diff against the pinned tag — or
`crates/provider-sdk` in this repo for the in-repo `provider-aimlapi`), implement the
guest trait and export with `atomic_router_provider_sdk::export!(Component);`.
Build for `wasm32-wasip2`:
`cargo build --release --target wasm32-wasip2 -p <crate>`.
(`cargo component build` does not decode wit-bindgen 0.64 output; plain cargo uses rustc's
bundled wasm-component-ld and produces the same component.)

## Describe

`describe()` returns a descriptor and must work with no settings set and no network:
- `contract = "atomic-router:provider@0.4.0"` exactly (the component-type check is
  authoritative too; a mismatch installs as `incompatible`)
- `catalog_ttl_s`: seconds (0 = static; e.g. 86400 for a daily-synced provider) and
  `dependencies`: plugin ids (≤ 16; pinned `github:org/repo:tag:asset`, key
  `github:org/repo:asset`, or `local:<stem>`; no self, no cycles)
- `models`: `declared_name`, `surface` (`chat|realtime|decision|audio_tts|audio_stt|embedding`),
  `capabilities` (closed set `streaming|tools|vision|reasoning|audio_in|audio_out`), `price`,
  optional `timeout_ms` (entry attempt deadline in ms, 0 = none, clamp 30 days, D248)
- `entries`: `kind` (`tool|media`) + manifest (`name`, `description`, `input_schema` JSON
  object, optional `output_schema`, `tags`, `price`, optional `timeout_ms`)
- `skills`: Agent Skills (`name`, `description`, `files` including `SKILL.md` with `name`
  and `description` frontmatter)
- `settings`: `name`, `kind` (`string|secret|bool|number|url|oauth`), `required`,
  `default`, `description`; an `oauth` setting is `required: true`, `default: null`, and
  pairs with an `oauth` block — `oauth-config` in WIT 0.4.0: `{name, flow:
  authorization-code|device-code|client-credentials, scopes, resource?, issuer?,
  authorization-endpoint?, token-endpoint?, device-authorization-endpoint?,
  revocation-endpoint?, registration-endpoint?, client-id?, client-auth: none|
  client-secret-post|client-secret-basic, client-secret-setting?, redirect-uri?,
  extra-authorize-params[]}`. The host runs discovery (RFC 9728 → 8414/OIDC), DCR,
  PKCE S256, the loopback callback and refresh; the guest calls
  `get_setting("<oauth name>")` for the token, else `provider_error(400,
  "missing_setting", "<name>")`. Example (`atomic-mail-agentic`): `oauth: {name:
  "oauth", flow: "authorization-code", scopes: ["mail.read", "mail.send"], resource:
  "https://mcp.atomicmail.ai/mcp", issuer: "https://auth.atomicmail.ai", client-auth:
  "none"}` + setting `oauth`.
- `hosts`: `host[:port]` entries for `http-fetch` / `ws-connect` (both checked; no port
  = any port, bare host = any scheme) or scheme-qualified `http://`/`https://`/`ws://`/
  `wss://host[:port]` entries that require that scheme (D225)

Limits: ≤ 8192 models, ≤ 8192 entries, ≤ 16 KiB entry `input_schema`, ≤ 16 tags (≤ 64
chars), ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills (≤ 32 files, ≤ 128 KiB each), ≤ 16
dependencies, ≤ 64 MiB serialized descriptor (monid's 5,300-entry catalog is the measured
worst case, 9.26 MiB). Host caps: `http-fetch` response 64 MiB (streamed
cap), nested `call-plugin` stream 64 MiB, stream pipe channel 64 chunks with backpressure,
guest `log` 8 KiB, `cpu_budget_ms` 120 s cumulative per invocation, 512 MiB linear memory with
table/instance limits (D223, D224, D297). Prices are USD: `{"currency":"USD","rules":[{"measure":
"input_tokens","rate":1.0,"per":1000000}]}`, with `per > 0`, `rate >= 0`, ≤ 64 rules.
An empty `rules: []` is valid and means unknown/unavailable price (cost 0 unless the
module reports `measures.usd`, sorts last); a free service uses a zero-rate `calls` rule.

## Payloads

Every `invoke` payload is UTF-8 JSON named by `schema`
(`atomic-router.<surface>.request/v1` / `.response/v1`, `atomic-router.opaque.request/v1`
/ `.response/v1`, or `atomic-router.chat.event/v1` stream items ending with one `finish`
event; realtime is verbatim OpenAI Realtime JSON on the session streams). Usage follows
the token convention: `input_tokens` is uncached input, `cached_input_tokens` cached
input, `output_tokens` includes reasoning; decision, audio, tool/media and realtime use
`measures` (`requests`, `seconds`, `calls`). Report the usage the surface requires.

### Opaque tool call: request → invoke → response (worked example)

An entry manifest's `name` is plugin-local (here `echo`):

```json
{
  "kind": "tool",
  "manifest": {
    "name": "echo",
    "description": "Echo a message",
    "input_schema": {
      "type": "object",
      "properties": { "message": { "type": "string" } },
      "required": ["message"]
    },
    "price": { "currency": "USD", "rules": [{ "measure": "calls", "rate": 0.01, "per": 1 }] }
  }
}
```

1. MCP client calls `tools/call` with
   `{"name": "echo", "arguments": {"message": "hi"}}` (the name is declared `echo` or the
   registered name — see below).
2. The router sets `invocation.entry = "echo"` and passes these UTF-8 JSON bytes as
   `invocation.payload`:

```json
{"schema":"atomic-router.opaque.request/v1","arguments":{"message":"hi"}}
```

3. The guest returns `CallResult::complete` with these bytes:

```json
{"schema":"atomic-router.opaque.response/v1","content":[{"type":"text","text":"echo: hi"}],"is_error":false,"usage":{"measures":{"calls":1}}}
```

The router lifts `content` blocks into MCP `content` and `is_error` into `isError`;
`usage.measures.calls = 1` is required (add `usage.measures.usd` for list-price cost).
`is_error: true` with an explanatory text block is a tool-level error result. The router
does not validate `arguments` against `input_schema` — reject missing or wrong fields in
`invoke` with `provider-error{status: 400, code: "invalid_request", message: …}` (or an
`is_error: true` response). The response `schema` must be exactly
`atomic-router.opaque.response/v1`; anything else is a protocol failure.

### Registered tool names and skill URIs

`manifest.name` is declared, not registered. The router registers each entry as
`naming::mcp_name(plugin_key, name)`:
- local install `/abs/atomic_router_provider_arxiv.wasm` → plugin key
  `local:atomic_router_provider_arxiv`, slug `local_atomic_router_provider_arxiv`;
  declared `arxiv_search` registers as
  `local_atomic_router_provider_arxiv__arxiv_search`.
- GitHub install `github:org/repo:tag:asset.wasm` → `<org>_<repo>__<asset>__<declared name>`.

The registered name is lowercased, every char outside `[a-z0-9_-]` becomes `_`, and names
over 64 chars become `raw[..55] + "_" + sha256_hex(raw)[..8]`. Reserved names:
`search_tool`, `admin_*`. `tools/list`, `search_tool`, and the chat `tools` merge expose
the registered name; `tools/call` and `/v1/images/generations` also accept a
provider-qualified `<short>:<local_name>` (e.g. `fal:image_generate`) where `<short>` is
the `local:<stem>` stem or the GitHub asset stem minus `.wasm` and without a leading
`atomic_router_provider_` — name shipped assets `atomic_router_provider_<short>.wasm` —
then the declared name when exactly one installed entry has it (ambiguity lists
priced-first candidates plus a resolvable example, D201). Skills
are served at `skill://<plugin-slug>/<skill>/SKILL.md` (local slug
`local_<wasm-stem>`); the short `skill://<skill>/SKILL.md` also resolves when exactly one
owner declares that skill name. `skills/list` shows the canonical URIs.

## Dependencies and combo plugins

A plugin may declare other plugins in `descriptor.dependencies` and call their entries or
models through the async `call-plugin` host import:

```wit
record plugin-call { plugin: string, surface: surface, model: option<string>, entry: option<string>, payload: list<u8> }
call-plugin: async func(call: plugin-call) -> result<call-result, provider-error>
```

`plugin` is a declared dependency id (or its key), `payload` is the same normalized
request envelope `invoke` would receive (e.g. `atomic-router.opaque.request/v1` for a
dependency tool, `atomic-router.decision.request/v1` for a decision model), and the result
is the same normalized response envelope or stream. Supported surfaces: tool, media,
decision, chat, embedding, audio_tts, audio_stt. The host checks the declaration, that the
dependency is installed and not `incompatible`, and that the entry/model exists in its
catalog; it runs the nested invoke in the dependency's own sandbox (its settings, hosts,
`/data`, deadline capped by yours, depth ≤ 8) and records a nested attempt on your request
(cost attributed to the dependency). Errors: `dependency_not_declared`,
`dependency_unavailable`, `unknown_entry`/`unknown_model`, `unsupported_surface`,
`dependency_depth`, timeout; the dependency's `provider-error` passes through verbatim.
Dependencies keep their own settings — a combo declares none of their keys. Installing
resolves missing dependencies recursively (same repo → your tag, else latest release; a
missing `local:<stem>` fails); removing a plugin with dependents is 409 `conflict` unless
`force=true`. See `crates/provider-jobs` in `aimlapi/atomic-router-plugins` for a combo plugin.

## Install and configure

Install the module with the admin API (bearer token) or the MCP `admin_plugins_install`
tool:
- `POST /api/v1/admin/plugins` with `{"source": "file:/absolute/path/module.wasm"}` for
  your own plugin during development (`/absolute/path.wasm` is the alias), or
  `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>` (alias
  `github:<org>/<repo>:<tag>:<asset>`; private forks set `ATOMIC_ROUTER_GITHUB_TOKEN`),
  or `registry:<id>` when it is published in a registry; optional
  `"settings": {<name>: <string>}`. Every source error carries `details.hint`,
  `details.example` and `details.docs`.
- Set secrets and other values with `admin_settings_set` (REST
  `PUT /api/v1/admin/settings/{plugin_id}/{name}`, MCP tool, or `"settings"` at install);
  a change hot-swaps for the next invocation.
- `install()` runs once after the catalog is written, bounded by `install_ms`; a failure
  rolls the install back with `install_failed` (`stage: install`). A missing, unreadable,
  oversized or non-wasm local `/absolute/path/module.wasm` is a `400 invalid_request`
  (`details.field = "source"`) and leaves no `plugins/<slug>` directory or catalog rows
  (D136).
- A database-only restore self-heals your plugin by re-fetching `module.wasm` from the
  recorded source id (GitHub ids need network; a local `/abs/file.wasm` install must be
  reinstalled), keeping settings and operator prices; a failed re-fetch marks `status =
  "error"` with `status_error` (D198).
- `admin_plugins_refresh` re-describes the plugin and, for a dynamic plugin, calls
  `sync()` first (the blocking sync-now path; a dynamic install returns due and syncs in
  the background, D216); `admin_plugins_remove` deletes it (record, catalog rows, module, data
  directory; 409 with `details.dependents` unless `force=true`);
  `admin_plugins_get` shows the record (`status`, `contract`, `hosts`, `sha256`,
  `dependencies`, `missing_dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error`,
  `missing_settings`, `models_count`, `entries_count`) and descriptor. Setting a required
  key on a dynamic plugin syncs automatically (D185); `admin_plugins_refresh` ("Sync
  now") forces it.

## Test before shipping

`crates/test-plugin` (`atomic-router-test-plugin`) is the reference module and test
double. Run the provider conformance kit against a built module:
`cargo run -p atomic-router-conformance -- <plugin.wasm>` (also
`cargo test -p atomic-router-conformance` for the test plugin).

The kit also checks `dependencies` and `call-plugin` (pass `--dep <declared-id>=<wasm>` for a
dependency fixture; the check prints `skipped: no dependencies` otherwise). The opaque-tool
check derives a valid arguments object from the first tool entry's
`input_schema` required fields and sends it; when the schema has required fields it also
sends `{}` and prints `correctly rejected invalid input (...)` when the plugin rejects
the missing field (a 400/422 `provider-error` or an `is_error: true` response). `FAIL
opaque_tool_call` means the valid call failed, returned `is_error: true`, or rejected
empty arguments with a non-4xx error; an ambiguous "accepted empty arguments despite
required fields" note means the plugin does not validate its input.

## Ship it

**The plugins repo (default).** The seven non-aimlapi providers live in
`aimlapi/atomic-router-plugins` (v0.2.0, contract 0.4.0, `min_router_version 0.6.0`: vendored `sdk/` + `wit/`,
per-crate `[package.metadata.atomic-router]`, `registry-gen`, `registry.json`,
`registry.schema.json`, CI `verify`/`drift`/`conformance`, release workflow; follow its
`AGENTS.md`). To add a provider there:

- Add `crates/provider-<name>` (package `atomic-router-provider-<name>`, wasm
  `atomic_router_provider_<name>.wasm`, id `<name>`) to `[workspace] members`, with
  `[package.metadata.atomic-router]` (`display_name`, `description`, `category`, `tags`,
  `dependencies`) and `atomic-router-provider-sdk = { path = "../../sdk" }`.
- Run the repo's fmt/clippy/test/wasm/conformance checks; the release workflow uploads
  the wasms, regenerates `registry.json` from the uploaded assets and commits it to
  `main`; `registry-gen --check --tag vX.Y.Z` guards the index.
- A router contract bump updates the vendored `sdk/` + `wit/`,
  `[workspace.metadata.atomic-router].contract`/`min_router_version`, and passes the
  `drift` job against the pinned tag.

**This repository (core provider, e.g. `aimlapi`).** Wire the crate into `[workspace]
members`, `workspace_deps.rs` (`ALLOWED` + count), the 4 `--exclude` / 3 guest clippy /
3 wasm / 1 `--lib` lines in `AGENTS.md`, `CONTRIBUTING.md`, `spec/implementation-plan.md`
and CI, and `release.yml` (wasm + `SHA256SUMS`). Update `README.md`, `docs/plugins.md`,
`docs/keys-needed.md`; append an ADR under `docs/decisions/` and regenerate
`docs/decisions.md`. Build, run the conformance kit, install and exercise it live.
