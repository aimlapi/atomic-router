# Provider contract — the WIT world and the payloads

The boundary between the router and a provider module (plugin). Decided in D57; WIT
versioning in D57/D84, realtime in D58, amendments in D85, D95, D99, D100, D103, D104,
D105, D108, D109, D118, D119, D123, D124, D127, D128, D129, D130, D137, D138, D139; provider module notes: aimlapi D117/D121,
OpenRouter D125, fal D126, Monid D127, Jobs D128, Hirebase D130; WIT text fixed verbatim in D111, amended in D124 (`ws-handle.recv` is `async func`). The normative file is `wit/provider.wit` (the
block below is that file verbatim).

## The WIT world

```wit
package atomic-router:provider@0.1.0;

interface host-api {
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

  get-setting: func(name: string) -> option<string>;
  http-fetch: func(request: http-request) -> result<http-response, string>;
  ws-connect: func(url: string, headers: list<tuple<string, string>>) -> result<ws-handle, string>;
  log: func(level: log-level, message: string);
  now-ms: func() -> u64;
}

interface types {
  enum surface { chat, realtime, decision, audio-tts, audio-stt, embedding, tool, media }
  enum entry-kind { tool, media }
  enum setting-kind { %string, secret, %bool, number, url }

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
  }

  record manifest {
    name: string,
    description: string,
    input-schema: string,
    output-schema: option<string>,
    tags: list<string>,
    price: price,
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
  }

  record install-report { message: option<string> }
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
  use types.{descriptor, provider-error, install-report, invocation, call-result};
  describe: func() -> result<descriptor, provider-error>;
  install: func() -> result<install-report, provider-error>;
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

- **File layout and WIT spelling** (D111): `wit/provider.wit` is the world; the three WASI
  0.3.0 packages it includes are copied on disk as `wit/deps/clocks.wit`,
  `wit/deps/random.wit`, `wit/deps/filesystem.wit` (required for `include
  wasi:*@0.3.0`). The interface is `provider` and the world is `provider-world` (a world and
  an interface of the same name collide in one package; the exported interface stays
  `atomic-router:provider/provider@0.1.0`). WIT keywords are escaped: setting-kind cases
  `%string`/`%bool` and call-result case `%stream`. `invoke` is an `async func` (with
  `wit-bindgen` 0.64 only a WIT-async export gets a task context for `spawn_local`).
  `describe` and `install` stay synchronous.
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

- **Contract version** (D84): one exact predicate — the host instantiates only components
  typed by the WIT package `atomic-router:provider@0.1.0` (the component-type check is
  authoritative) **and** whose `describe().contract` equals `"atomic-router:provider@0.1.0"`
  exactly. "0.1.x" is not accepted. A wrong-contract install copies the module to `plugins/<slug>/module.wasm` and persists a
  plugin record with `status = 'incompatible'` (contract `""` when the type check failed,
  else the returned string; `hosts = '[]'`, `described_at = 0`, D105), no catalog rows, no
  data dir, hook not run; the admin install returns that record. A breaking change bumps both to `0.2.0` (D57).
- **Capabilities** (closed set, per model): `streaming`, `tools` (function calling),
  `vision` (image input), `reasoning` (reasoning deltas), `audio_in`, `audio_out`. Exposed
  in `admin_models_list` and the descriptor view (D86).
- **Descriptor models are static (D119).** Models come from `describe()` only: v1 never
  calls a provider's `/v1/models` at `describe()`, install or request time, and an
  account's model allowlist is not consulted when the descriptor is ingested. A key's
  allowlist may be narrower than the descriptor — a declared model the key cannot use is
  still listed in `/v1/models` and surfaces as the upstream error (e.g. 403
  `model_not_allowed`) on the request and its record. Operator `aliases`
  (`data-shapes.md` §6) rename canonical names to declared names; they do not hide a
  declared model.
- `describe()` must work with no settings set (no network required); `install()` may read
  settings and call the network and must tolerate `none` for every setting (D87); `invoke()`
  is the only call that serves traffic. All three run with `cpu_budget_ms = 5000`,
  `memory_mib = 256` and their own deadline: `describe_ms`, `install_ms` (one install
  operation incl. the GitHub fetch, D82, D109); `invoke`
  deadlines are in `spec/data-shapes.md` §2.
- Host calls are scoped to the calling plugin: settings are that plugin's own; HTTP and WS
  URLs must have a host listed in `hosts` — an entry without a port matches that host on
  any port, an entry with `host:port` matches only that port; schemes `http`/`https`/`ws`/
  `wss`; anything else fails the call with a string error.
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
| decision | `measures.requests` = 1 |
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

- Request `atomic-router.decision.request/v1`:
  `{"schema":"atomic-router.decision.request/v1","state":<any JSON>,"questions":[{"id":"q1","prompt":"…","options":[{"value":"a","description":"…"}]}],"extensions":{…}?}`
- Response `atomic-router.decision.response/v1`:
  `{"schema":"atomic-router.decision.response/v1","answers":[{"question_id":"q1","type":"choice","choice":"a","confidence":0.0,"probabilities":{"a":0.0}}],"usage":{…}}`
  (System One shape: `choice`, `confidence` 0–1, `probabilities`; D11, D17.) The client wire
  request/response (with `model`, without `schema`) is in `spec/data-shapes.md` §5 (D92).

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

## Install hook (D48, D57, D77, D87)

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

## Descriptor JSON view

The WIT `descriptor` serializes to JSON for the admin API (snake_case, D95) as:

```json
{
  "contract": "atomic-router:provider@0.1.0",
  "models": [{ "declared_name": "claude-sonnet-5.5", "surface": "chat",
               "capabilities": ["streaming", "tools"],
               "price": { "currency": "USD", "rules": [{ "measure": "input_tokens", "rate": 3.0, "per": 1000000 }] } }],
  "entries": [{ "kind": "tool",
                "manifest": { "name": "search", "description": "…", "input_schema": { },
                              "output_schema": null, "tags": ["web"],
                              "price": { "currency": "USD", "rules": [{ "measure": "calls", "rate": 0.01, "per": 1 }] } } } ],
  "skills": [{ "name": "my-skill", "description": "…", "files": [{ "path": "SKILL.md", "contents": "…" }] }],
  "settings": [{ "name": "api_key", "kind": "secret", "required": true, "default": null, "description": "…" }],
  "hosts": ["api.example.com"]
}
```

`input_schema` / `output_schema` are JSON **objects** here (parsed from the WIT string;
D85); `catalog` stores serialized JSON text, and `mcp` parses it into the object
`inputSchema`. `skill-file.contents` is a UTF-8 string.

## Validation at install and refresh (D84, D99, D108)

Violations of any descriptor or skill rule fail the install or refresh: descriptor rules →
`invalid_descriptor` 400, skill rules → `invalid_skill` 400, both with `details.errors`
listing the violations. The two `mcp_name` conflict rules (a reserved router name; a
same-descriptor `mcp_name` collision) are the exception: they fail with `conflict` 409 and
`details.mcp_name` (D86, D105). On install nothing is persisted (rollback). On refresh
(admin or lazy) a failure keeps the last good catalog and `described_at`, sets
`status = 'error'` with `status_error`; the admin refresh returns the error (400 or 409),
except that a describe trap/timeout returns 200 `Plugin` with `status = 'error'`
(D99, D109). Wrong contract → `status = 'incompatible'` record (above); on install a
describe trap/timeout → `install_failed` (stage `describe`) for a GitHub source, 400
`invalid_request` (`details.field = "source"`) for a local `/abs/file.wasm` source (D136).

| item | rule |
| --- | --- |
| counts | ≤ 256 models, ≤ 1024 entries, ≤ 64 settings, ≤ 64 hosts |
| model | `declared_name` non-empty ≤ 128 chars; surface in `chat\|realtime\|decision\|audio_tts\|audio_stt\|embedding` (`tool`/`media` invalid here — use `entries`); unique `(surface, declared_name)`; capabilities from the closed set |
| entry | `kind` in `tool\|media`; manifest `name` non-empty ≤ 128 chars; unique `(kind, name)`; normalized `mcp_name`s unique across all entries of the descriptor (D105); `input_schema` parses as a JSON object; `output_schema`, if present, parses as a JSON object |
| price | `currency == "USD"`; ≤ 64 rules; each: `measure` non-empty, finite `rate >= 0`, finite `per > 0` |
| setting | name non-empty and unique; kind in the closed set; `default`, if present, validates as its kind |
| skill | name non-empty and unique; `path` relative, no `..`, no leading `/`; `SKILL.md` present with `name` + `description` frontmatter; ≤ 16 skills per descriptor; ≤ 32 files and ≤ 128 KiB (UTF-8 bytes) total per skill |
| host | `hostname[:port]`; ASCII `[a-z0-9.-]` hostname, no scheme, path or wildcard; port 1–65535; unique; a bare host and a `host:port` entry for the same hostname may not both appear (a bare host matches every port); two distinct `host:port` entries for one hostname are allowed |
| reserved names | a registered `mcp_name` normalizing to `search_tool` or an `admin_*` name fails install or refresh with `conflict` 409 (D86); so does a same-descriptor `mcp_name` collision (D105) |
