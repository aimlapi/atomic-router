# Provider contract — the WIT world and the payloads

The boundary between the router and a provider module (plugin). Decided in D57; WIT
versioning in D57/D84, realtime in D58, amendments in D85, D95, D99, D100, D103, D104,
D105, D108, D109, D118, D119, D123, D124, D127, D128, D129, D130, D137, D138, D139; provider module notes: aimlapi D117/D121,
OpenRouter D125, fal D126, Monid D127, Jobs D128, Hirebase D130; WIT text fixed verbatim in D111, amended in D124 (`ws-handle.recv` is `async func`); contract 0.2.0 in D147 (dynamic catalogs: `sync`, `catalog_ttl_s`, `dependencies`) and D148 (`call-plugin`); provider module notes: atomic-mail D149, jev D150, jobs combo D151; `timeout_ms` optional on `model` and `manifest` in D248; contract **0.3.0** in D257 (the `timeout-ms` fields change the positional component-model record ABI — 0.2.0 wasms are `incompatible`; shipped v0.3.1 plugins are refreshed via `[update] update_plugins`);
contract **0.4.0** in D270 (host-owned OAuth: `setting-kind oauth`, `oauth-flow`/`oauth-client-auth` enums, `oauth-config` and `descriptor.oauth` appended last — 0.3.0 wasms are `incompatible` with the actionable reinstall message; WIT keyword `resource` is written `%resource`), amendment range through **D281** (D260–D279 v0.5.0 decisions; D280 the additive `oauth_configs` table, D281 integration; install source grammar D263–D264, plugin updates D265–D266, runtime scale D267–D269, OAuth D270–D273, 3D D278). The normative file is
`wit/provider.wit` (the block below is that file verbatim).

## The WIT world

```wit
package atomic-router:provider@0.4.0;

interface host-api {
  use types.{surface, provider-error, call-result};

  enum log-level { trace, debug, info, warn, error }

  record http-request {
    method: string,
    url: string,
    headers: list<tuple<string, string>>,
    body: option<list<u8>>,
  }
  record http-response {
    status: u16,
    headers: list<tuple<string, string>>,
    body: list<u8>,
  }
  record ws-message {
    text: option<string>,
    binary: option<list<u8>>,
  }
  resource ws-handle {
    send: func(message: ws-message) -> result<_, string>;
    recv: async func() -> result<option<ws-message>, string>;
    close: func();
  }

  record plugin-call {
    plugin: string,
    surface: surface,
    model: option<string>,
    entry: option<string>,
    payload: list<u8>,
  }

  get-setting: func(name: string) -> option<string>;
  http-fetch: func(request: http-request) -> result<http-response, string>;
  // http-stream: open(request) -> (http-stream-head, http-stream-handle { next: async -> option<list<u8>>, close })
  // (D348) a response body read chunk by chunk; additive, same contract 0.4.0.
  ws-connect: func(url: string, headers: list<tuple<string, string>>) -> result<ws-handle, string>;
  call-plugin: async func(call: plugin-call) -> result<call-result, provider-error>;
  log: func(level: log-level, message: string);
  now-ms: func() -> u64;
}

interface types {
  enum surface { chat, realtime, decision, audio-tts, audio-stt, embedding, tool, media }
  enum entry-kind { tool, media }
  enum setting-kind { %string, secret, %bool, number, url, oauth }

  enum oauth-flow { authorization-code, device-code, client-credentials }
  enum oauth-client-auth { none, client-secret-post, client-secret-basic }

  record oauth-config {
    name: string,
    flow: oauth-flow,
    scopes: list<string>,
    %resource: option<string>,
    issuer: option<string>,
    authorization-endpoint: option<string>,
    token-endpoint: option<string>,
    device-authorization-endpoint: option<string>,
    revocation-endpoint: option<string>,
    registration-endpoint: option<string>,
    client-id: option<string>,
    client-auth: oauth-client-auth,
    client-secret-setting: option<string>,
    redirect-uri: option<string>,
    extra-authorize-params: list<tuple<string, string>>,
  }

  record setting {
    name: string,
    kind: setting-kind,
    required: bool,
    default: option<string>,
    description: option<string>,
  }

  record price-rule { measure: string, rate: f64, per: f64 }
  record price { currency: string, rules: list<price-rule> }

  record model {
    declared-name: string,
    surface: surface,
    capabilities: list<string>,
    price: price,
    timeout-ms: option<u64>, // D248: entry attempt timeout, 0 = no deadline
  }

  record manifest {
    name: string,
    description: string,
    input-schema: string,
    output-schema: option<string>,
    tags: list<string>,
    price: price,
    timeout-ms: option<u64>, // D248: entry attempt timeout, 0 = no deadline
  }
  record entry { kind: entry-kind, manifest: manifest }

  record skill-file { path: string, contents: string }
  record skill { name: string, description: string, files: list<skill-file> }

  record descriptor {
    contract: string,
    models: list<model>,
    entries: list<entry>,
    skills: list<skill>,
    settings: list<setting>,
    hosts: list<string>,
    dependencies: list<string>,
    catalog-ttl-s: u32,
    oauth: option<oauth-config>,        // appended last
  }

  record install-report { message: option<string> }
  record sync-report { message: option<string> }
  record provider-error { status: u16, code: string, message: string }

  record invocation {
    surface: surface,
    model: option<string>,
    entry: option<string>,
    payload: list<u8>,
    inbound: option<stream<list<u8>>>,
  }
  record session-handle {
    outbound: stream<list<u8>>,
  }
  variant call-result {
    complete(list<u8>),
    %stream(stream<list<u8>>),
    session(session-handle),
  }
}

interface provider {
  use types.{descriptor, provider-error, install-report, sync-report, invocation, call-result};
  describe: func() -> result<descriptor, provider-error>;
  install: func() -> result<install-report, provider-error>;
  sync: func() -> result<sync-report, provider-error>;
  invoke: async func(call: invocation) -> result<call-result, provider-error>;
}

world provider-world {
  import host-api;
  include wasi:clocks/imports@0.3.0;
  include wasi:random/imports@0.3.0;
  include wasi:filesystem/imports@0.3.0;
  export provider;
}
```

- **File layout and WIT spelling** (D111, D147, D148): `wit/provider.wit` is the world; the
  three WASI 0.3.0 packages it includes are copied on disk as `wit/deps/clocks.wit`,
  `wit/deps/random.wit`, `wit/deps/filesystem.wit` (required for `include
  wasi:*@0.3.0`). The interface is `provider` and the world is `provider-world` (a world and
  an interface of the same name collide in one package; the exported interface is
  `atomic-router:provider/provider@0.4.0`). WIT keywords are escaped: setting-kind cases
  `%string`/`%bool` and call-result case `%stream`. `invoke` and `call-plugin` are
  `async func`s (with `wit-bindgen` 0.64 only a WIT-async export gets a task context for
  `spawn_local`). `describe`, `install` and `sync` stay synchronous. `host-api` uses
  `types.{surface, provider-error, call-result}` for `plugin-call` / `call-plugin`.
- **Realtime streams** (D111): the host creates the client→module stream and passes it as
  `invocation.inbound: option<stream<list<u8>>>`; `session-handle` carries `outbound` only
  (`wasmtime` 52 lifts guest-returned streams as host-readable only, so a host-written
  `session-handle.inbound` could never work).
- **JSON naming** (D95, D105): WIT kebab-case identifiers map mechanically to snake_case in
  JSON (`declared-name` → `declared_name`; surface variant `audio-tts` → `audio_tts`). Every
  JSON surface in this spec is snake_case — except MCP content blocks passed verbatim
  (`mimeType`, D105).
- **WASI** (D85): the world includes WASI 0.3 clocks, random and filesystem; exactly one
  filesystem preopen `/data` → `<managed_dir>/plugins/<slug>/data/` (read/write); no
  sockets, no environment variables, no stdio. Outbound HTTP/WS only through `http-fetch` /
  `ws-connect`.

## Versioning and capabilities

- **Contract version** (D84, D147, D257): one exact predicate — the host instantiates only
  components typed by the WIT package `atomic-router:provider@0.4.0` (the component-type
  check is authoritative) **and** whose `describe().contract` equals
  `"atomic-router:provider@0.4.0"` exactly. "0.3.x" is not accepted. A wrong-contract
  install copies the module to `plugins/<slug>/module.wasm` and persists a plugin record
  with `status = 'incompatible'` (contract `""` when the type check failed, else the
  returned string; `hosts = '[]'`, `dependencies = '[]'`, `catalog_ttl_s = 0`,
  `described_at = 0`, D105), no catalog rows, no data dir, hook not run; the admin install
  returns that record with an actionable `status_error` (e.g. a pre-0.3.0 wasm: rebuild or
  refresh the plugin). 0.2.0 was the breaking bump from 0.1.0: descriptor `dependencies`
  + `catalog-ttl-s`, the `sync` export and the `call-plugin` import (D147, D148). 0.3.0 is
  the breaking bump from 0.2.0: `record model` and `record manifest` gained
  `timeout-ms: option<u64>` (D248); component-model records are positional, so a 0.2.0
  wasm does not type-check against the 0.4.0 host and is recorded `incompatible`. The
  v0.5.0 release rebuilds the in-repo `aimlapi` provider from the new WIT; the other seven
  providers were rebuilt against contract 0.4.0 in the plugins repo
  `aimlapi/atomic-router-plugins` v0.2.0 (D260–D262, D273, D302). `[update] update_plugins`
  refreshes the default `aimlapi` plugin pinned to this repo's old tag, and plugin
  updates / reinstall from the registry refresh the rest (0.3.0-contract plugins must be
  reinstalled or refreshed; D247, D257, D265, D266). Third-party providers rebuild against
  the 0.4.0 `wit/provider.wit`.
- **Per-entry `timeout_ms` (D248; contract 0.3.0 since D257).** A
  descriptor may set an optional `timeout-ms: option<u64>` on a `model` and on an entry
  `manifest` (so both tool and media entries). Absent (`none`) → the surface's global
  config key (`first_event_ms` streaming / `nonstream_ms` non-streaming for models,
  `tool_run_ms` tools, `media_ms` media); `> 0` → that entry's attempt deadline in
  milliseconds (e.g. 604_800_000 for a 7-day batch call, 86_400_000 for a 24 h render),
  capped by `[timeouts] total_ms` when set and clamped to 30 days (`2_592_000_000`); `0`
  → no deadline for that entry. A module cannot raise its own deadline above the config
  clamp; `idle_ms` stays global. Validation: any `u64` is accepted and clamped to
  `2_592_000_000` at ingest; the admin descriptor JSON view shows `timeout_ms` as a
  number (absent → `null`). **Compatibility rule (D257):** `model` and `manifest` gained
  `timeout-ms: option<u64>`, which changed the positional component-model record ABI, so
  the contract string and the `describe().contract` predicate are
  `atomic-router:provider@0.4.0`; the host's `wit/provider.wit` is the authoritative
  component type. A module built against the 0.3.0 WIT (pre-D270 record shape: no
  `oauth` field on `descriptor`, no `oauth` setting kind) no longer type-checks against
  the 0.4.0 host and is recorded `status = 'incompatible'` with an actionable
  `status_error` (rebuild/refresh the plugin); the v0.5.0 release rebuilt the in-repo
  `aimlapi` provider and the plugins repo rebuilt the other seven at v0.2.0, and
  `[update] update_plugins` refreshes the default plugin from this repo's old tag while
  registry plugin updates / reinstall refresh the rest (0.3.0 plugins must be refreshed;
  D247, D257, D265, D266, D273).
- **Capabilities** (closed set, per model): `streaming`, `tools` (function calling),
  `vision` (image input), `reasoning` (reasoning deltas), `audio_in`, `audio_out`. Exposed
  in `admin_models_list` and the descriptor view (D86).
- **Dynamic catalogs (D147; supersedes D119's static models).** A plugin's exposed
  resource list (models, entries, pricing) is dynamic by default:
  - `describe()` returns the plugin's **static descriptor** (settings, hosts, skills,
    `dependencies`, `catalog_ttl_s`, static models/entries) **plus the last persisted
    catalog snapshot** in its own `/data` directory. It never needs network and must work
    with no settings set; a missing or malformed snapshot yields the static descriptor,
    never an error.
  - The snapshot is plugin-owned, format plugin-private, **JSON** (one file with a schema
    version), written atomically (temp file + rename in `/data`). The host never reads it.
  - `sync()` fetches the provider's live list(s), writes the snapshot and returns
    `ok(sync-report)`; with a required setting unset it returns `ok` without network and
    leaves the snapshot unchanged. It runs under the `sync_ms` timeout and the standard
    CPU/memory budget. A sync failure, trap or timeout keeps the previous snapshot, records
    `plugins.sync_error`, and never fails `describe()`.
  - `catalog_ttl_s` (seconds, 0 = static, `0..=2_592_000`) declares the snapshot TTL. The
    host calls `sync()` (then `describe()` and re-ingests): after a successful `install()`
    hook when the TTL is non-zero; on `admin_plugins_refresh`; and from the background
    `catalog_sync_loop` when `now - synced_at >= catalog_ttl_s * 1000` (single flight,
    every `catalog_check_interval_s`). A sync failure never changes `status`; `synced_at`
    and `sync_error` are stored on the plugin row. Lazy lookup-miss refresh and boot
    describe only read the snapshot. Setting fields belong to the host; see
    `data-shapes.md` §2 for the config keys.
  - A setting change through `admin_settings_set` sets `synced_at = 0` so the next
    `catalog_sync_loop` tick re-syncs (D155).
  - Removed remote entries disappear on the next ingest (replacement semantics D109);
    operator price edits on surviving rows stay; aliases to gone models stay and resolve
    `unknown_model`; the FTS index is rebuilt in the same transaction.
- **`ws-handle.recv` is `async func` (D124):** the host awaits the socket asynchronously
  through the generated `HostWsHandleWithStore` trait; a sync WIT `recv` returning a host
  `Future` blocks the whole store event loop (wasmtime `block_on`) until the socket yields,
  stalling the other guest tasks and the realtime inbound stream. `send`/`close` remain sync.
- **`ws-connect` HTTP upgrade refusals (D123):** when the upstream answers the upgrade with
  an HTTP error the host error string is `HTTP error: <status> <reason>: <body>` — the
  status line text (e.g. `403 Forbidden`) plus the response body, UTF-8-lossy, control
  characters replaced by spaces, trimmed and capped at 2048 bytes (a trailing `…` marks
  truncation); an empty body omits `: <body>`. Other `ws-connect` failures are the
  transport error's display text. A module that maps a refusal like an HTTP error (a JSON
  error envelope → upstream status, code and message; otherwise `upstream_error` with the
  status text and bounded body) surfaces the upstream refusal in its `provider-error`, the
  client error event and the attempt record (D123).
- A `provider-error` returned by `invoke` is mapped by the listener to the client's error
  envelope (D67); `status` is the upstream HTTP status idea (e.g. 429, 500), `code` a short
  machine string, `message` human text. `invoke` failures map per D81 (last-failure-wins).

## Plugin dependencies and `call-plugin` (D148)

- **`descriptor.dependencies: list<string>`** (static, ≤ 16, unique): each entry is
  `github:<org>/<repo>:<tag>:<asset>` (pinned plugin id), `github:<org>/<repo>:<asset>`
  (plugin key; resolved at install time — same repo as the dependent AND a legacy
  repo-wide `vX.Y.Z` dependent tag → the dependent's tag, otherwise the dependency's own
  latest tag from the repository's `releases.atom` feed, D344/D346), or
  `local:<stem>` (must already be installed). The moved providers declare their
  dependencies on the plugins repo, e.g. `jobs` →
  `github:aimlapi/atomic-router-plugins:atomic_router_provider_hirebase.wasm`,
  `…atomic_mail_agentic.wasm`, `…jev.wasm` (D260, D273, D301). A registry entry's `dependencies` list
  uses registry plugin ids (`hirebase`, `atomic_mail_agentic`, `jev`, D261, D301); registry installs
  apply the same grammar and verification (`registry:<id>` /
  `registry:<owner>/<repo>:<id>` resolve to a derived `github:<registry repo>:<asset>`
  key with the index's `sha256`/`size_bytes` expected map, D263; the full source grammar
  is in `data-shapes.md` §6 and `docs/registry.md#install-sources`). A dependency on the plugin's own key and
  cycles across the installed graph are rejected (`invalid_descriptor`); a missing
  `local:<stem>` dependency at install is `invalid_request` `details.field =
  "dependencies"`. Already-installed keys satisfy any dependency on the key (one installed
  version per key). Dependencies install first in topological order, each its own atomic
  install; a dependency failure leaves earlier-installed dependencies installed and fails
  the dependent with `install_failed` (`details.stage = "dependency"`,
  `details.dependency`). `[plugins] default` resolves transitively.
- **`call-plugin(call: plugin-call) -> result<call-result, provider-error>`** (async host
  import): `plugin` is a declared dependency's id string or its plugin key; `payload` is
  the same normalized request envelope the router would send to the dependency's own
  `invoke` (`atomic-router.<surface>.request/v1`), and the result is the same normalized
  response envelope or stream. Supported surfaces: `tool`, `media`, `decision`, `chat`,
  `embedding`, `audio_tts`, `audio_stt` (`400 unsupported_surface` for `realtime`). The
  host resolves the dependency as installed and not `incompatible`
  (`502 dependency_unavailable`), checks the entry (`manifest.name`, matching kind) or
  model against the dependency's catalog (`404 unknown_entry` / `unknown_model`), enforces
  a recursion depth limit of 8 (`502 dependency_depth`), and runs the nested `invoke` in
  the dependency's own sandbox (its settings, hosts, `/data`, CPU/memory budget and
  surface deadline, capped by the remaining outer deadline). The nested invocation runs
  under the outer invocation's single pool permit (no second permit is acquired), so a
  depth-2 request holds one permit and nested calls cannot starve the pool (D217). A
  nested stream is collected in host memory up to 64 MiB and then fails
  `provider_error {502, "stream_overflow"}` (D223). The dependency's
  `provider-error` propagates verbatim; host timeouts map to `{504, "timeout"}`.
  Undeclared dependencies → `400 dependency_not_declared`.
- **Settings and attribution.** A dependency keeps its own settings; the caller cannot read
  them. Each nested call appends a `request_attempts` row to the caller's request
  (`plugin_id` = dependency, `entry`/`provider_model` = dependency-local, its usage and
  cost, `attempt_index` in occurrence order); `requests.*` sums and the budget include it
  (`data-shapes.md` §8).
- **Uninstall guard and admin views.** Removing a plugin with installed dependents is 409
  `conflict` with `details.dependents` unless `force=true`; `Plugin` carries
  `dependencies`, `missing_dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error`
  (`data-shapes.md` §6).

## Payload envelopes

All payloads are UTF-8 JSON bytes with a `schema` string naming the shape and its version.
Money is USD. Every `usage` object is
`{"input_tokens": u32, "output_tokens": u32, "cached_input_tokens": u32, "measures": {string: number}}`;
measures may be absent, and opaque calls report only `measures`.

**Token convention** (D85): `input_tokens` is uncached input, `cached_input_tokens`
is cached input; total prompt tokens = `input_tokens + cached_input_tokens`; `output_tokens`
includes reasoning tokens. Modules normalize to this convention. Cost = Σ usage[measure] ×
rate / per over the effective price rules (no subtraction).

**Required usage per surface** (D85):

| surface | must report |
| --- | --- |
| chat, embedding | `input_tokens`, `output_tokens`, `cached_input_tokens` (0 when none) |
| decision | `measures.requests` = 1 (token fields may also be reported, D150) |
| audio_tts, audio_stt | `measures.seconds` |
| tool, media | `measures.calls` = 1 |
| realtime | host-measured session seconds (D83, D100); the module reports no usage block |

**`extensions`** (D60, D88, D103, D108): the five translated normalized request envelopes —
chat, decision, embedding, audio_tts, audio_stt — carry an optional
`"extensions": { "<unknown top-level client field>": "<value>" }` object, omitted when
empty. The router always encodes the response back into the client's own wire format, so
unknown top-level fields are re-emitted on the response to the request that carried them
(there is no cross-format response path); nested unknowns are dropped. A non-streamed
response re-emits them on the response JSON object; a streamed response repeats them on
every emitted SSE event/chunk object. Realtime passes OpenAI Realtime events verbatim and
the opaque envelope carries only `arguments`; neither has `extensions`.

**Model-specific knobs travel in `extensions` (D118).** The normalized chat schema carries
cross-format fields only (the JSON below); a model's own reasoning control is not a
normalized field. OpenAI Chat `reasoning_effort`, OpenAI Responses `reasoning` and
Anthropic Messages `thinking` are therefore unknown top-level fields to `translation`:
they land verbatim in `extensions`, and a module that understands them forwards the
extension key top-level to its upstream unchanged (a mapped field wins on collision).
`translation`'s known-top-level tables (`crates/translation/src/extensions.rs`) must not
list such a field without a normalized field to carry it.

### chat (`surface = chat`)

**Request** — `atomic-router.chat.request/v1`:

```json
{
  "schema": "atomic-router.chat.request/v1",
  "model": "<canonical name the client asked for>",
  "messages": [
    {
      "role": "system | user | assistant | tool",
      "content": [
        { "type": "text", "text": "…" }
        | { "type": "image", "mime": "…", "url": "…", "data_base64": "…" }
        | { "type": "tool_call", "id": "…", "name": "…", "arguments": "{…json…}" }
        | { "type": "tool_result", "tool_call_id": "…", "content": [ "…text/image blocks…" ], "is_error": false }
      ]
    }
  ],
  "tools": [ { "name": "…", "description": "…", "parameters": { } } ],
  "tool_choice": "auto | none | required | { \"name\": \"…\" }",
  "max_tokens": 1024, "temperature": 0.0, "top_p": 1.0, "stop": ["…"],
  "presence_penalty": 0.0, "frequency_penalty": 0.0, "seed": 0,
  "response_format": { "type": "text | json_object | json_schema", "json_schema": { } },
  "stream": true,
  "extensions": { "<unknown top-level client field>": "<value>" }
}
```

Optional fields are omitted when the client did not send them (or the wire format has no
equivalent). Model-specific reasoning controls are not normalized fields (D118): OpenAI
Chat `reasoning_effort`, OpenAI Responses `reasoning` and Anthropic Messages `thinking`
travel in `extensions`. `ingress` merges catalog entries into `tools` after decoding:
every catalog entry (kind `tool` or `media`) whose `mcp_name` is not already among the client's declared
tools, as `{name: mcp_name, description, parameters: <parsed input_schema>}`, in `mcp_name`
ascending order, no cap in v1 (D88); the client's own tools are never altered. When
`[system_prompt]` is enabled, `ingress` also prepends the router instruction as the first
`role: system` message of `messages` (idempotent; D129) — an ordinary normalized system
message. `usage` and `finish_reason` live only on the way back.

**Response** (non-streaming, one `complete` result) — `atomic-router.chat.response/v1`:

```json
{ "schema": "atomic-router.chat.response/v1",
  "message": { "role": "assistant", "content": [ "…text | tool_call blocks…" ] },
  "finish_reason": "stop | length | tool_calls | content_filter | error",
  "usage": { "input_tokens": 1, "output_tokens": 2, "cached_input_tokens": 0, "measures": {} } }
```

**Stream item** — each item of `stream<list<u8>>` is one `atomic-router.chat.event/v1`
envelope in order, ending with one `finish` event:

```json
{ "schema": "atomic-router.chat.event/v1", "type": "<event type>", "...": "<fields>" }
```

`type` is the discriminator:

| `type` | fields |
| --- | --- |
| `start` | `model`: canonical name |
| `text_delta` | `text` |
| `reasoning_delta` | `text` |
| `tool_call_start` | `index` (u32, 0-based), `id`, `name` |
| `tool_call_delta` | `index`, `arguments_delta` (string fragment of the JSON arguments) |
| `usage` | the usage object above (may appear once, before `finish`) |
| `finish` | `reason` (same enum as `finish_reason`); optional `error: {code, message}` |

`complete` returns `chat.response/v1`; there is no `response` stream event. Translation maps
every wire format's SSE/JSON stream to and from these events; a wire format's error partway
through a stream is a `finish` with `reason = "error"` and the error object. The `start`
event is synthesized by `translation` from the request's canonical model name; the module
does not emit it (a module-emitted `start` is ignored) (D108).

### decision (`surface = decision`)

- Request `atomic-router.decision.request/v1` (D150 extends D11/D17/D92 additively):

```json
{ "schema": "atomic-router.decision.request/v1",
  "state": "<any JSON>",
  "questions": [
    { "id": "q1", "prompt": "…", "options": [{ "value": "a", "description": "…" }] },
    { "id": "q2", "type": "noul", "prompt": "Is this spam?", "criteria": { "true": "…", "false": "…" } },
    { "id": "q3", "type": "score", "prompt": "How urgent?", "criteria": ["Can wait", "This week", "Today"] },
    { "id": "q4", "type": "box", "prompt": "Locate the logo" }
  ],
  "assets": { "<placeholder>": { "mime": "image/png", "data_base64": "…" } },
  "extensions": { "…": "…" } }
```

  `type` defaults to `choice` when omitted (the pre-D150 shape is unchanged). `criteria` is
  optional `{true?, false?}` for `noul`, an ordered 1–10 array for `score`; `choice` keeps
  `options`; `box` takes no extra field and uses `assets` (placeholders inside `state`,
  `prompt` or criteria strings). `assets` and `extensions` are optional and omitted when
  empty.
- Response `atomic-router.decision.response/v1`:

```json
{ "schema": "atomic-router.decision.response/v1",
  "answers": [
    { "question_id": "q1", "type": "choice", "choice": "a", "confidence": 0.0, "probabilities": { "a": 0.0 } },
    { "question_id": "q2", "type": "noul", "noul": 0.98 },
    { "question_id": "q3", "type": "score", "score": 1.7, "confidence": 0.9, "legend": { "0": "…" }, "probabilities": { "0": 0.1 } },
    { "question_id": "q4", "type": "box", "box": { "top": 0.2, "bottom": 0.66, "left": 0.19, "right": 0.68 }, "confidence": 0.9 }
  ],
  "usage": { "…": "…" } }
```

  `choice` is the System One shape (D11, D17); `noul` is the 0–1 probability; `score`
  carries the expected score, confidence, legend and level probabilities; `box` carries
  normalized edge fractions. The client wire request/response (with `model`, without
  `schema`, `assets` a top-level field) is in `spec/data-shapes.md` §5 (D92). Decision
  `usage` must report `measures.requests = 1`; token fields may also be reported (D150).

### embedding (`surface = embedding`)

- Request `atomic-router.embedding.request/v1`:
  `{"schema":"atomic-router.embedding.request/v1","input":["…"],"dimensions":null,"extensions":{…}?}`
- Response `atomic-router.embedding.response/v1`:
  `{"schema":"atomic-router.embedding.response/v1","embeddings":[[0.1,0.2]],"usage":{"input_tokens":5,"output_tokens":0,"cached_input_tokens":0,"measures":{}}}`

### audio_tts (`surface = audio_tts`) and audio_stt (`surface = audio_stt`)

Both are **complete-only** in v1 (D85): no stream result.

- TTS request `atomic-router.audio_tts.request/v1`:
  `{"schema":"atomic-router.audio_tts.request/v1","input":"…","voice":"alloy","format":"mp3","speed":1.0,"extensions":{…}?}`
  Response `atomic-router.audio_tts.response/v1`:
  `{"schema":"atomic-router.audio_tts.response/v1","audio_base64":"…","mime":"audio/mpeg","usage":{…}}`
- STT request `atomic-router.audio_stt.request/v1`:
  `{"schema":"atomic-router.audio_stt.request/v1","audio_base64":"…","mime":"audio/wav","language":null,"prompt":null,"extensions":{…}?}`
  Response `atomic-router.audio_stt.response/v1`:
  `{"schema":"atomic-router.audio_stt.response/v1","text":"…","usage":{…}}`

### realtime (`surface = realtime`, D58)

- Request payload: `{"schema":"atomic-router.realtime.session/v1","model":"<declared>"}` —
  `session` is omitted in v1: the client configures the session with a `session.update`
  client event after open (D100).
- The host passes the client→module stream as `invocation.inbound` and returns the
  module's `session-handle.outbound` (`invocation.inbound` is `none` for other surfaces);
  both stream items are **OpenAI Realtime JSON events verbatim** (one JSON object per
  item, no envelope). The module adapts Gemini Live / GPT-Live into OpenAI Realtime events
  inside. The module reports no usage block; usage is host-measured (D83, D111).

### tool and media (`surface = tool | media`, D66, D90)

- Request `atomic-router.opaque.request/v1` — the full envelope, `schema` included:
  `{"schema":"atomic-router.opaque.request/v1","arguments":<the MCP tools/call arguments object>}`
- Response `atomic-router.opaque.response/v1`:
  `{"schema":"atomic-router.opaque.response/v1","content":[{"type":"text","text":"…"} | {"type":"image","data":"<base64>","mimeType":"…"} | {"type":"resource","uri":"…","mimeType":"…","text":"…"}],"is_error":false,"usage":{"measures":{"calls":1}}}`
- Content blocks are MCP content types passed through verbatim, so `mimeType` keeps MCP's
  camelCase spelling — the sole exception to D95 (D105).
- Invocation addressing (D90): `surface = entry.kind` (`tool` → `tool_run_ms` deadline;
  `media` → `media_ms`), `model = none`, `entry = manifest.name` (plugin-local).

**Worked opaque call (D138).** Manifest entry `{"kind":"tool","manifest":{"name":"echo",
"description":"Echo a message","input_schema":{"type":"object","properties":{"message":
{"type":"string"}},"required":["message"]},"price":{"currency":"USD","rules":[
{"measure":"calls","rate":0.01,"per":1}]}}}`. MCP `tools/call` with
`{"name":"echo","arguments":{"message":"hi"}}` (or the registered name) sets
`invocation.entry = "echo"`, `surface = tool` and payload bytes:

```json
{"schema":"atomic-router.opaque.request/v1","arguments":{"message":"hi"}}
```

The guest returns `complete`:

```json
{"schema":"atomic-router.opaque.response/v1","content":[{"type":"text","text":"echo: hi"}],"is_error":false,"usage":{"measures":{"calls":1}}}
```

The router lifts `content` blocks into MCP `content`, `is_error` into `isError`, and
records `measures.calls` (plus `usd` when reported) on the attempt. The router does not
validate `arguments` against `input_schema`: reject missing or wrong fields in `invoke`
with `provider-error{status: 400, code: "invalid_request", message: …}` or an
`is_error: true` opaque response. A response whose `schema` is not
`atomic-router.opaque.response/v1` is a protocol failure. The conformance kit (D138, D145)
derives a valid arguments object from the first opaque entry's `input_schema` required
fields — the first `tool` entry, else the first `media` entry, invoked on that entry's
surface — and calls with it; when the schema has required fields it also calls with `{}`
and reports `correctly rejected invalid input (...)` for a 400/422 `provider-error` or an
`is_error: true` response, versus `FAIL opaque_tool_call` for a broken valid call.

### Registered tool names and skill URIs (D137)

`manifest.name` is plugin-local; the registered MCP name is
`naming::mcp_name(plugin_key, manifest.name)`: local `local:<stem>` →
`local_<stem>__<name>`; GitHub `github:<org>/<repo>:<asset>` →
`<org>_<repo>__<asset>__<name>`, lowercased with chars outside `[a-z0-9_-]` replaced by
`_`, and over 64 chars truncated to `raw[..55] + "_" + sha256_hex(raw)[..8]` (D64, D86).
`search_tool` and `admin_*` are reserved. `tools/list`, `search_tool`, and the chat
`tools` merge expose the registered name; `tools/call` resolves an exact (or normalized)
registered name first, then the declared plugin-local `manifest.name` when exactly one
installed entry has it — ambiguous → JSON-RPC `-32602` listing candidate registered
names, unknown → `-32602` with the closest names. Skill URIs are
`skill://<owner>/<skill>/SKILL.md` (`owner` = `router` for bundled skills, the plugin slug
`local_<stem>` or `github_<org>_<repo>__<asset>` otherwise); `skills/get` and
`resources/read` also resolve the short `skill://<skill>/<path>` when exactly one owner
has that skill — ambiguous lists candidate canonical URIs, unknown suggests available
URIs.

## Install hook and `sync()` (D48, D57, D77, D87, D147)

`install()` is called once after the module is copied to
`<managed_dir>/plugins/<slug>/module.wasm` and the plugin record, settings descriptors
(with defaults) and catalog rows are written, before the plugin becomes active. It may
read settings through `get-setting` — on a fresh install the values supplied in the
install request's `settings` map (D107) if any, else the declared default or `none`; on
reinstall an operator value if set, else the default or `none` — and must tolerate `none`
for every setting. It may use `http-fetch` / `ws-connect`; it is bounded by `install_ms`
(shared with the GitHub asset fetch of the same install, D109) and the standard
CPU/memory budget. Returning
`ok(install-report)` activates the plugin; returning `provider-error` (or a trap/timeout)
rolls the install back (record, catalog rows, module, new data dir) and the operation
returns `install_failed`. Reinstalling runs `install` again; the existing
`plugins/<slug>/data/` directory and operator settings/prices survive (D80). A failed
`install()` on a reinstall (update) restores the previous record (`id`, `version`,
`source_ref`, `sha256`, `contract`, `hosts`, `updated_at`), the previous `module.wasm` and
the previous catalog rows; child rows, setting values, data dir and operator prices stay;
the operation returns `install_failed` (stage `install`) (D99).

After a successful `install()` hook, a plugin with `catalog_ttl_s > 0` is marked due
(`synced_at = 0`) and the background catalog loop is woken: the install returns after the
hook/describe without blocking on `sync()` (D216); the loop runs `sync()` (budget
`sync_ms`) then `describe()` again with the catalog re-ingested (`synced_at = now`,
`sync_error = null`); with required settings unset `sync()` is a no-op. A sync failure or
timeout keeps the pre-sync catalog, sets `sync_error`, and leaves the plugin `active`.
`admin_plugins_refresh` is the explicit blocking sync-now path (describe → sync →
describe), and the background `catalog_sync_loop` does it when the TTL expires
(`data-shapes.md` §2). Dependencies (D148) are resolved before the pre-hook catalog write;
a dependency failure rolls the dependent back with `install_failed` (`stage =
"dependency"`).


## OAuth settings (contract 0.4.0, D270–D272)

A plugin declares OAuth with a setting of kind `oauth` **and** a matching `descriptor.oauth`
`oauth-config` block. The operator value of an `oauth` setting is always `null`
(`admin_settings_list` shows `"value": null`; `admin_settings_set` with a non-null value →
400 `invalid_request`, `details.field = "value"`, message `oauth settings are set by
connecting an account`). The router (not the guest) runs discovery (RFC 9728 protected
resource metadata → RFC 8414/OpenID authorization server metadata), DCR (RFC 7591), PKCE
S256, `state`, `iss` validation (RFC 9207), the loopback callback `GET /oauth/callback` on
the admin listener, paste-redirect completion, device code, client credentials, refresh
single-flight with rotation and revocation (RFC 7009). See `data-shapes.md` §2/§6 and
`security.md` "OAuth".

`get_setting("oauth")` semantics: before every `describe`/`install`/`sync`/`invoke` the
host fills kind-`oauth` settings in the settings snapshot with the plugin's **current
access token** (single-flight refresh when `expires_at - now <= refresh_skew_s`). No grant,
`needs_reauth`, or a failed refresh → the setting is absent (`None`) and the guest returns
`provider_error(400, "missing_setting", "oauth")`. Tokens are never returned by any admin
op (`OauthStatus` carries only `scope`/`token_type`/`expires_at`/`connected_at`/issuer/
client id/redirect URI/flow), never in `admin_settings_list`, records, errors or logs.

## Descriptor JSON view

The WIT `descriptor` serializes to JSON for the admin API (snake_case, D95) as:

```json
{
  "contract": "atomic-router:provider@0.4.0",
  "models": [{ "declared_name": "claude-sonnet-5.5", "surface": "chat",
               "capabilities": ["streaming", "tools"],
               "price": { "currency": "USD", "rules": [{ "measure": "input_tokens", "rate": 3.0, "per": 1000000 }] },
               "timeout_ms": null }],
  "entries": [{ "kind": "tool",
                "manifest": { "name": "search", "description": "…", "input_schema": { },
                              "output_schema": null, "tags": ["web"],
                              "price": { "currency": "USD", "rules": [{ "measure": "calls", "rate": 0.01, "per": 1 }] },
                              "timeout_ms": 604800000 } } } ],
  "skills": [{ "name": "my-skill", "description": "…", "files": [{ "path": "SKILL.md", "contents": "…" }] }],
  "settings": [{ "name": "api_key", "kind": "secret", "required": true, "default": null, "description": "…" }],
  "hosts": ["api.example.com"],
  "dependencies": ["github:aimlapi/atomic-router:atomic_router_provider_hirebase.wasm"],
  "catalog_ttl_s": 86400,
  "oauth": {
    "name": "oauth", "flow": "authorization_code", "scopes": ["mail.read", "mail.send"],
    "resource": "https://mcp.atomicmail.ai/mcp", "issuer": null,
    "authorization_endpoint": null, "token_endpoint": null,
    "device_authorization_endpoint": null, "revocation_endpoint": null,
    "registration_endpoint": null, "client_id": null, "client_auth": "none",
    "client_secret_setting": null, "redirect_uri": null, "extra_authorize_params": []
  }
}
```

`timeout_ms` is a number or `null` (`none` in WIT), an additive optional field (D248).
`oauth` is `null` when the descriptor declares no OAuth block (appended last, D270); flow
tokens are `authorization_code | device_code | client_credentials`, client-auth tokens
`none | client_secret_post | client_secret_basic`.
`input_schema` / `output_schema` are JSON **objects** here (parsed from the WIT string;
D85); `catalog` stores serialized JSON text, and `mcp` parses it into the object
`inputSchema`. `skill-file.contents` is a UTF-8 string. `dependencies` and `catalog_ttl_s`
are stored on the plugin row (D147, D148) and returned by the admin descriptor view; the
admin `Plugin` view also carries `dependencies`, `missing_dependencies`, `catalog_ttl_s`,
`synced_at` and `sync_error` (`data-shapes.md` §6).

## Validation at install and refresh (D84, D99, D108)

Violations of any descriptor or skill rule fail the install or refresh: descriptor rules →
`invalid_descriptor` 400, skill rules → `invalid_skill` 400, both with `details.errors`
listing the violations. The two `mcp_name` conflict rules (a reserved router name; a
same-descriptor `mcp_name` collision) are the exception: they fail with `conflict` 409 and
`details.mcp_name` (D86, D105). On install nothing is persisted (rollback). On refresh
(admin or lazy) a failure keeps the last good catalog and `described_at`, sets
`status = 'error'` with `status_error`; the admin refresh returns the error (400 or 409),
except that a describe trap/timeout returns 200 `Plugin` with `status = 'error'`
(D99, D109, D257). Wrong contract → `status = 'incompatible'` record with an actionable `status_error` (above); on install a
describe trap/timeout → `install_failed` (stage `describe`) for a GitHub source, 400
`invalid_request` (`details.field = "source"`) for a local `/abs/file.wasm` source (D136).

| item | rule |
| --- | --- |
| counts | ≤ 8192 models, ≤ 8192 entries, ≤ 16 KiB compact `input_schema` JSON per entry (`MAX_ENTRY_INPUT_SCHEMA_BYTES`, error names the entry), ≤ 16 tags per entry (≤ 64 chars each), ≤ 64 settings, ≤ 64 hosts; serialized descriptor JSON ≤ 64 MiB (`MAX_DESCRIPTOR_BYTES`; 16 MiB before D297); ≤ 16 dependencies (D147, D148, D293, D297) |
| dependencies | each string is `github:<org>/<repo>:<tag>:<asset>`, `github:<org>/<repo>:<asset>` or `local:<stem>`; unique; not the plugin's own key; no cycle across the installed graph (`invalid_descriptor`); a missing `local:<stem>` at install is `invalid_request` |
| catalog_ttl_s | `0..=2_592_000` seconds (0 = static) |
| model | `declared_name` non-empty ≤ 128 chars; surface in `chat\|realtime\|decision\|audio_tts\|audio_stt\|embedding` (`tool`/`media` invalid here — use `entries`); unique `(surface, declared_name)`; capabilities from the closed set; optional `timeout_ms` any `u64`, clamped to `2_592_000_000` (D248) |
| entry | `kind` in `tool\|media`; manifest `name` non-empty ≤ 128 chars; unique `(kind, name)`; normalized `mcp_name`s unique across all entries of the descriptor (D105); `input_schema` parses as a JSON object; `output_schema`, if present, parses as a JSON object; optional manifest `timeout_ms` any `u64`, clamped to `2_592_000_000` (D248) |
| price | `currency == "USD"`; ≤ 64 rules; each: `measure` non-empty, finite `rate >= 0`, finite `per > 0`; empty `rules: []` is valid and means unknown/unavailable price (D147) |
| setting | name non-empty and unique; kind in the closed set (`string\|secret\|bool\|number\|url\|oauth`); `default`, if present, validates as its kind; an `oauth` setting's operator value is always `null` |
| oauth | `oauth.name` names exactly one setting of kind `oauth`, which is `required: true` with `default: null`; `scopes` ≤ 32, each non-empty without whitespace; `resource` absolute `https` URL (loopback `http` allowed) without fragment and not ending in `/`; every endpoint and `issuer` absolute `https` (loopback `http` allowed); `client_auth != none` requires `client_secret_setting` naming a declared `secret` setting; `client_credentials` requires `client_id` and a client auth/secret; static `device_code` requires `device_authorization_endpoint` (or AS discovery advertising it, checked at flow start) |
| skill | name non-empty and unique; `path` relative, no `..`, no leading `/`; `SKILL.md` present with `name` + `description` frontmatter; ≤ 16 skills per descriptor; ≤ 32 files and ≤ 128 KiB (UTF-8 bytes) total per skill |
| host | `[scheme://]hostname[:port]` where scheme is optional `http`/`https`/`ws`/`wss` (D225); ASCII `[a-z0-9.-]` hostname, no path or wildcard; port 1–65535; unique; a bare host and a `host:port` entry for the same hostname may not both appear (a bare host matches every port); two distinct `host:port` entries for one hostname are allowed; a scheme-qualified entry requires that request scheme, a bare entry matches any of the four (and any port unless one is given) |
| reserved names | a registered `mcp_name` normalizing to `search_tool` or an `admin_*` name fails install or refresh with `conflict` 409 (D86); so does a same-descriptor `mcp_name` collision (D105) |
