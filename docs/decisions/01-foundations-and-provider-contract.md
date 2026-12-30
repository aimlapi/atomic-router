# Foundations, stack, and the provider contract

> Scope: the core stack and provider contract — binary shape, Wasm providers, the WIT world, descriptors, payloads, and contract versions.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D1. Rust, one binary, modular

*2026-12-21*

**Decision.** atomic-router is written in Rust and ships as a single binary with modular
internal crates. No runtime dependency beyond the binary itself; extensions are wasm modules,
not services.

**Why.** One artifact to install and run on the machine where agents run. In-process wasm
host, native async, and Switchyard itself is Rust. Module boundaries in a workspace keep the
ownership rules (one owner per concern) enforceable.

**Cost.** Rust build times and the wasm guest toolchain; we take on async-Rust complexity.

---

### D2. Switchyard is the API-format library

*2026-12-21*

**Decision.** Use NVIDIA NeMo Switchyard as a library — `switchyard-libsy` (model pool, routing
algorithms), `switchyard-protocol` (normalized conversation/stream types), and
`switchyard-translation` (OpenAI Chat Completions, OpenAI Responses, Anthropic Messages,
Bedrock Converse) — pinned to an exact `0.5.x` version. Not `switchyard-server`. All Switchyard
types are confined to one adapter module.

**Why.** Stream translation across four wire formats is the hardest commodity part; Switchyard
already does it (research: [switchyard](./research/2026-12-21-switchyard.md)). Embedding the
crates keeps us a single binary and leaves listeners and policy to us.

**Cost.** 0.x with low download counts and a fast-moving API; upgrades may hurt. Pinning and
containing the types in one module is the mitigation.

---

### D3. Providers are WebAssembly components

*2026-12-21*

**Decision.** Every provider is a WebAssembly component running in the router's in-process
Wasmtime host (component model, WASI 0.3 async), typed by a WIT world we define. The module
contains the entire connector and exports its models and tools.

**Why.** A new provider is a dropped-in `.wasm`, not a PR + release; providers are
sandboxed by default-deny capabilities; provider authors can use any language that targets
the component model. WASI 0.3's native async is what makes streaming across the boundary
practical (research: [wasm-provider-runtime](./research/2026-12-21-wasm-provider-runtime.md)).

**Cost.** Wasmtime version churn, `cargo-component` tooling lag, cold-start and backpressure
work; we own the WIT contract and its evolution.

---

### D4. Passthrough first, translate on crossing

*2026-12-21*

**Decision.** When the client's wire format is the provider's wire format and nothing has to
change, request and response bytes go through untouched. Switchyard translation applies only
when crossing formats (or when a policy needs to modify the body).

**Why.** Fidelity: provider-specific fields survive. Latency: no parse-and-rebuild on the
common path. It is the brief's "passthrough requests to providers".

**Cost.** Two paths to test and observe; passthrough requests must still produce telemetry.

*Amended by D13:* the wasm boundary is normalized, so passthrough is no longer raw bytes by
construction. *Answered by D16:* passthrough is the router's posture — it validates nothing
beyond what routing needs and returns whatever the provider answers.

---

### D10. Local daemon for one developer on one machine

*2026-12-21*

**Decision.** atomic-router runs as a local daemon for a single developer on the machine where
their agents run. No multi-tenancy, no shared-server mode, no team accounts. (Q1 = A.)

**Why.** The first-class client is a coding agent on a developer's workstation; the promise is
that prompts, keys and spend records never leave the machine. Existing local routers validate
the niche (research: [llm-router-prior-art](./research/2026-12-21-llm-router-prior-art.md)).

**Cost.** No team features by construction: a shared deployment would need its own design
(tenancy, auth, storage) rather than a config flag. Keep the door open by not baking
single-user assumptions into shapes, not by building for teams now.

---

### D13. The provider boundary is Switchyard-normalized, not wire bytes

*2026-12-21*

**Decision.** A provider module never sees a wire format. It receives Switchyard's normalized
model and returns a normalized stream — `LlmRequest` in, `LlmResponseStream` out, the
`RoutedLlmClient` shape — mirrored in the WIT world that types the component. The other
surfaces take their normalized equivalents in the same WIT world (decisions: `state` + typed
`questions`; tool run: manifest input; media: typed per family). Wire formats live only at the
router's edges: `translation` decodes the client's format into the normalized request and
encodes the normalized stream back. (Q4 = B.)

**Why.** One contract for every client format and every provider; a module knows no wire
format; Switchyard's codecs are used for everything the router touches; the normalized model
already carries tools, streaming events, usage and stop reasons.

**Cost.** Amends D4: passthrough is no longer raw bytes by construction — it is a codec-level
identity round-trip or a raw path yet to be defined (Q7). Provider authors target the WIT /
normalized types, not their provider's JSON.

*Amended by D26:* the WIT boundary is one generic opaque `invoke`; the normalized model stays
the payload for the standardised surfaces.

---

### D14. Models are addressed by bare name; routing picks the provider

*2026-12-21*

**Decision.** A client names a model by a bare name — `claude-sonnet-5.5`, not
`anthropic/claude-sonnet-5.5` (Q8 = B). Provider modules declare model names; `catalog` maps
a name to every provider module that serves it; `routing` picks the provider among them
(policy and, when a bucket is judged, the decision model — D11).

**Why.** The caller wants a model, not a vendor; a local router is the one that knows which
provider can serve it, at what price and health. Unlike aimlapi, whose `<vendor>/<slug>` ids
are an account/billing concept, the router has no vendor to bill.

**Cost.** Needs a matching rule (what makes two providers' models the same model) and a way
for a caller to pin a provider — Q26. Name collisions become a routing concern.

---

### D15. The router owns the provider keys; clients need no real key; everything is discoverable

*2026-12-21*

**Decision.** Provider modules declare the credentials they need; the router accumulates the
key values and uses them on the client's behalf (Q14). Clients bring no provider keys and
there is no router-issued key to manage: the loopback listener accepts any key the client's
protocol requires (or a default when the protocol sends none). An agent pointed at the router
picks up **all** models and tools the router has accumulated — the catalog is exposed whole.

**Why.** Zero setup: point the agent at the base URL with any token and everything the router
serves is there. The keys live in one place — the router — not in every agent's config.

**Cost.** No per-client access control or per-client budgets (a key is not an identity);
anything on the loopback can spend. The module's credential declaration is part of the
provider contract (Q25), and where the key values live is Q6.

---

### D16. The router is transparent: no validation of its own

*2026-12-21*

**Decision.** The router does not validate request bodies. It reads only what routing needs
(the model name), routes the request to the provider module, and returns whatever the
provider answers — an error or a success. Anything a provider module exposes is reachable
through the router API without the router learning its schema. (Q7; closes Q21: the router
modifies nothing beyond format translation.)

**Why.** Anything can be exposed through the router very easily: a new surface or a
provider-specific parameter costs the router nothing. Errors stay the provider's own.

**Cost.** No early validation, no router-made friendly errors: a malformed request costs an
upstream call and returns the provider's error. The router's own policy payload (buckets,
route table) still needs some validation — Q28.

---

### D23. Only providers are wasm modules

*2026-12-21*

**Decision.** Provider modules are the only extension point (Q16 = A). Routing, translation
and telemetry are built-in code; the wasm host exists to add providers — models and tools.

**Why.** One extension kind to define, document and secure. The deep kernel is written once
in Rust; a wasm plugin system for policies or translators would be a second contract to keep.

**Cost.** A custom routing policy or translator means a change to the router. If that day
comes, it is a new decision, not a config flag.

---

### D46. Three listeners: data plane, MCP plane, admin API

*2026-12-21*

**Decision.** The router binds three separate listeners, each on its own port: the **data
plane** (the standardised APIs), the **MCP plane** (Streamable HTTP) and the **admin API**
(REST under `/api/v1/admin`) (Q55). Default port numbers are still open — Q67.

**Why.** Each face has its own traffic shape (streaming responses, long-lived MCP sessions,
operator calls) — separate listeners so one can never block another.

**Cost.** Three ports to configure and remember (the boot settings file holds them, D45).

---

### D52. Any agent, any protocol, any model

*2026-12-21*

**Decision.** One of the router's goals: any agent can speak any protocol with any model —
Claude Code (Anthropic Messages) talking to DeepSeek through Switchyard, for example. The
client's wire format never limits which model or provider is reachable.

**Why.** The agent picks its protocol for convenience; the router is the one place where
formats meet (D2, D26).

**Cost.** Every supported client format has to translate to every provider's format —
Switchyard's codecs carry this.

---

### D54. Canonical vocabulary and names

*2026-12-23*

**Decision.** One vocabulary everywhere; the glossary lives in
[`spec/glossary.md`](../spec/glossary.md). A **provider** is an upstream service; a **provider
module** is a **plugin** — the wasm component. The admin resources are **plugins, settings,
aliases, models, tools, records** ("providers", "keys" and "catalog" are not resource nouns:
keys are settings of kind `secret`; the catalog is the models and tools lists). The
client-facing realtime protocol is **OpenAI Realtime**; provider modules adapt **Gemini Live**
and **GPT-Live** ("Grok Live" in D26/D38 is the same family as GPT-Live — GPT-Live is the
name). **Request identity** means the request id, `requests.id` (UUIDv7, also the
`X-Request-Id` response header). Spelling in new prose: "standardized", "normalized".
**Surfaces**: chat, realtime, decision, audio (TTS, STT), embedding; **opaque entries**:
tool, media (image, video, music/audio, OCR) — TTS/STT are the standardized audio surface,
opaque media never includes speech.

**Why.** Names are the code's names; three resource lists, two realtime family names and two
spellings had drifted across the docs.

**Cost.** Earlier ADRs keep the old words (append-only); the glossary maps them.

---

### D57. Provider contract: WIT world `atomic-router:provider@0.1.0`

*2026-12-23*

**Decision.** The boundary is the WIT world in
[`spec/provider-contract.md`](../spec/provider-contract.md), implemented as
`wit/provider.wit` (package `atomic-router:provider@0.1.0`). A module exports `describe()`,
`install()` and `invoke(call)` and imports the host interface (`get-setting`, `http-request`,
`ws-connect`, `log`, `now-ms`). `invoke` takes `{surface, model?, entry?, payload:
list<u8>}` where the payload is a UTF-8 JSON envelope with a `schema` string (shapes per
surface in the contract) and returns `complete(bytes)`, `stream<list<u8>>` or a
`session-handle` (inbound/outbound streams), or `provider-error {status, code, message}`.
`describe()` returns the descriptor: models (`declared_name`, surface, capabilities, price),
entries (kind `tool` | `media`; manifest: `name`, `description`, `input_schema`,
`output_schema?`, `tags`, `price`), skills, settings (`name`, `kind`, `required`,
`default?`, `description?`), and `hosts` (outbound host allowlist). `install()` runs once
after the module is copied and recorded. Contract versioning: the host accepts `0.1.x`; a
module built against another version is recorded `incompatible` and skipped until replaced.

**Why.** The boundary was names without types: no surface domain, no payload encoding, no
stream or error form, no `install` in the export list.

**Cost.** The WIT world is our compatibility surface within 0.1.x; a breaking change bumps
the package version and requires reinstall.

---

### D75. Tech stack pins: crates and versions; `switchyard-libsy` dropped; normalized payload is router-owned JSON

*2026-12-23*

**Decision.** Exact pins (crates.io, 2026-12-23; research
[spec-closeout-references](./research/2026-12-23-spec-closeout-references.md)): Rust edition
2024 (D1), toolchain pinned in `rust-toolchain.toml`; `tokio` 1.55.0; `axum` 0.8.9 (`ws`
feature) with `tokio-tungstenite` 0.30.0; MCP server `rmcp` 3.17.0 (MCP revision
**2026-07-28**, stateless Streamable HTTP); `rusqlite` 0.44.0 (`bundled`, WAL);
`reqwest` 0.13.5 (rustls); `serde` 1.0.230 / `serde_json` 1.0.157; `uuid` 1.29.3 (v7);
`sha2` 0.11.3; `base64` 0.23.1; `thiserror` 2.0.21; `anyhow` 1.0.105; `tracing` 0.1.45;
`clap` 4.6.10 (`--config` only); `schemars` 1.2.3; `wasmtime` 52.0.0 + `wasmtime-wasi`
52.0.0 (WASI 0.3 async); `wit-bindgen` 0.64.1, `cargo-component` 0.21.1. Switchyard:
`switchyard-protocol` 0.5.0 + `switchyard-translation` 0.5.0 only — `switchyard-libsy` is
dropped (routing is our policy over the catalog; D56), amending D2's crate set. Only
`translation` imports Switchyard. The normalized payload is the router-owned JSON schema in
`spec/provider-contract.md`; Switchyard types never leave `translation`. Status vocabulary
in every doc: **decided** (an ADR) · **tentative** (chosen, not contentious) · **open** (a
ledger row). Version policy: exact `=x.y.z` pins in the workspace `Cargo.toml` and
`Cargo.lock`; bump deliberately.

**Why.** MCP, WebSocket and SQLite crates were unnamed, statuses mixed, and libsy was
pinned unused.

**Cost.** Exact pins mean deliberate bumps; `rmcp` 3.x tracks the stateless MCP revision.

---

### D78. v1 scope, phases, workspace, verification, and non-goals

*2026-12-23*

**Decision.** v1 covers all six standardized surfaces plus MCP (opaque tools, FTS5
`search_tool`, admin tools, skills) and is built in phases P0–P6 (`spec/implementation-plan.md`);
each phase leaves the workspace building and tested. Workspace crates (packages
`atomic-router-<name>`): `atomic-router` (binary `atomic-router`), `config`, `store`,
`telemetry`, `catalog`, `routing`, `translation`, `provider-host`, `ingress`, `mcp`,
`control`, `control-macros`, `shared`, `provider-sdk`, `conformance`; plus `wit/provider.wit`,
`config/default.toml`, `skills/atomic-router/SKILL.md`, `skills/add-a-plugin/SKILL.md`,
migrations under `crates/store/migrations/`. Platforms: macOS arm64 and Linux x86_64;
install with `cargo install --path crates/atomic-router`. Verification (planned, once P0
lands): `cargo check --workspace --all-targets`, `cargo test --workspace`, `cargo clippy
--workspace -- -D warnings`, `cargo fmt --check`, and the conformance run
`cargo test -p atomic-router-conformance` against the test plugin built with `cargo
component build --release -p test-plugin`. Test plan in `spec/implementation-plan.md`. The
name "atomic" means one self-contained unit — one binary, one SQLite store, one wasm host,
no sidecars (Q22). **Non-goals (deferred, not dropped)**: caching/dedup (Q18), budgets and
rate limits (Q41), provider pinning (Q26), reliability re-ordering (Q37), CLI tool runs
(Q35), semantic search + local embedding model (D70), standardized models as MCP tools
(D74), Bedrock Converse client route (D76), async run handles (D66), other git hosts and
rollback commands (Q51: rollback = reinstall the old tag).

**Why.** BL-7/BL-8: no file boundary, phases, test plan or MVP slice.

**Cost.** The deferred list is the honest v1 boundary; each item points to the ADR that
reopens it.

---

### D84. Contract version predicate, descriptor validation, and the `incompatible` outcome

*2026-12-23*

**Decision.** One predicate: the host accepts only components typed by the WIT package
`atomic-router:provider@0.1.0` (exact; the component-type check is authoritative) **and**
whose `describe().contract` equals `"atomic-router:provider@0.1.0"` exactly. A breaking
change bumps both to `0.2.0`. Wrong-contract install: the module is copied, a `plugins` row
persists with `status = 'incompatible'`, `status_error` names the mismatch, `contract` is
`""` when the type check failed or the returned string otherwise, no catalog rows, no data
directory, `install()` not called; `admin_plugins_install` returns that record (HTTP 200).
The record is skipped by catalog/routing and replaced by reinstalling (update, D80).

Install-time validation is complete and all-or-nothing: `invalid_descriptor` (400) or
`invalid_skill` (400) fail the install with rollback (no row, wasm removed, no data dir)
and `details.errors` lists the violations; a describe trap/timeout is `install_failed`
(stage `describe`); a hook failure is `install_failed` (stage `install`); fetch failure,
size > `max_plugin_bytes`, or not a component is `install_failed` (stage `fetch` or
`validate`). Validation rules (limits):

| item | rule |
| --- | --- |
| counts | ≤ 256 models, ≤ 1024 entries, ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 32 files and ≤ 128 KiB total per skill |
| model | `declared_name` non-empty ≤ 128 chars; surface in `chat\|realtime\|decision\|audio_tts\|audio_stt\|embedding` (`tool`/`media` invalid); unique `(surface, declared_name)`; capabilities from the closed set |
| entry | `kind` in `tool\|media`; manifest `name` non-empty ≤ 128 chars; unique `(kind, name)`; `input_schema` parses as a JSON object; `output_schema`, if present, parses as a JSON object |
| price | `currency == "USD"`; each rule: `measure` non-empty, finite `rate >= 0`, finite `per > 0`; ≤ 64 rules |
| setting | name non-empty and unique; `kind` in the closed set; `default`, if present, validates as its kind (D73) |
| skill | name non-empty and unique; `path` relative, no `..`, no leading `/`; `SKILL.md` present with `name` + `description` frontmatter |
| host | `hostname[:port]`, ASCII `[a-z0-9.-]` hostname (no scheme, path or wildcard), port 1–65535; unique; no port = any port on that host |

**Why.** "Accepts any 0.1.x" contradicted "must equal 0.1.0"; `incompatible` was both
recorded-and-skipped and a rollback; validation rules had no limits.

**Cost.** Every 0.1.x-compatible edit stays 0.1.0; an incompatible install persists one
cleanup-able record.

---

### D85. Provider contract amendments: WASI imports, naming, representations, payload fixes

*2026-12-23*

**Decision.** The WIT world and payloads in `spec/provider-contract.md` are amended:

- **WASI is imported by the world**: `include wasi:clocks/imports@0.3.0;
  include wasi:random/imports@0.3.0; include wasi:filesystem/imports@0.3.0` (plus the
  `wasi:io` imports they pull), with the single preopen `/data`; no sockets — outbound
  HTTP/WS still only through the host calls.
- The host function `http-request` is renamed **`http-fetch`** (the record keeps the name
  `http-request`); `ws-connect`, `get-setting`, `log`, `now-ms` unchanged. The host moves
  the invocation's address into `invocation.surface`/`entry`; `invocation.entry` is always
  the manifest's `name` (plugin-local).
- `skill-file.contents` is a **`string`** (UTF-8 text), not `list<u8>`; size limits count
  its UTF-8 bytes.
- Descriptor JSON view (admin API): `input_schema` and `output_schema` are **JSON objects**
  (the admin layer parses the WIT string); `catalog` stores serialized JSON text in
  `entries.input_schema`; `mcp` parses it into the object `inputSchema`.
- **Chat `complete`** is exactly one `atomic-router.chat.response/v1` envelope; the
  `response` event row is deleted. Every stream item is a `chat.event/v1` envelope
  `{"schema":"atomic-router.chat.event/v1","type":"start|text_delta|reasoning_delta|tool_call_start|tool_call_delta|usage|finish", ...fields}`; `type` is the discriminator.
- Audio (TTS/STT) is **complete-only** in v1: no stream branch in the flow.
- **Cached tokens:** every module normalizes `input_tokens` = uncached input tokens,
  `cached_input_tokens` = cached input tokens, so total prompt tokens = `input_tokens +
  cached_input_tokens`; cost sums every field as a measure (no subtraction);
  `requests.tokens_in = input_tokens`, `cached_tokens_in = cached_input_tokens`.
  `output_tokens` includes reasoning tokens.
- **Required usage per surface** (else cost is 0 for the missing measure, but the module
  must report): chat/embedding `input_tokens`, `output_tokens`, `cached_input_tokens`
  (0 when none); decision `measures.requests` = 1; audio TTS/STT `measures.seconds`;
  opaque tool/media `measures.calls` = 1; realtime host-measured (D83).

**Why.** The WIT world imported no WASI interface (a module could not reach clocks,
random or `/data`), two identifiers shared the name `http-request`, the JSON view changed
types silently, chat `complete` was defined twice, audio had a stream branch with no
envelope, and cached-token arithmetic under-determined cost.

**Cost.** Contract text and one WIT identifier change before any module exists.

---

### D106. Remaining dependency pins and their sources

*2026-12-23*

**Decision.** The pins D75/D94 did not name are recorded here (extends D75), from the
2026-12-23 research notes: Rust toolchain **1.100.1** (`rust-toolchain.toml`); `axum` 0.8.9 with the `ws`
**and `multipart`** features plus `tokio-tungstenite` 0.30.0; `reqwest` 0.13.5 (rustls);
`getrandom` 0.4.4 (admin token); `tracing-subscriber` 0.3.24; `tempfile` 3.27.0 (dev);
`reqwest` and `tokio-tungstenite` as test clients. Every exact `=x.y.z` pin lives in the
workspace `Cargo.toml` with `Cargo.lock` committed; sources are research
[spec-closeout-references](./research/2026-12-23-spec-closeout-references.md) and
[spec-closeout-additions](./research/2026-12-23-spec-closeout-additions.md). The tech-stack
tables in `docs/architecture.md` §14 and `spec/L4-tech.md` mark these `decided` and cite
this ADR.

**Why.** Review #3 N-7: toolchain `1.100.1`, `getrandom`, `tracing-subscriber`, `tempfile`
and `axum multipart` were backed only by a research note or another ADR, and the
architectural §14 did not cite `spec-closeout-additions`.

**Cost.** Three small crates and one feature pinned in the ADR log; no new decision.

---

### D108. Provider contract clarifications: conflict kinds, realtime wording, extensions, validation rules

*2026-12-23*

**Decision.** `spec/provider-contract.md` corrected (amends the D88/D103 wording and
D84/D86/D105 details):

- **Conflict vs invalid_descriptor (M-1).** Descriptor rules → `invalid_descriptor` 400,
  skill rules → `invalid_skill` 400, both with `details.errors`; the two `mcp_name`
  conflict rules (reserved router name; same-descriptor collision) fail with `conflict`
  409 and `details.mcp_name`. On refresh the same kinds apply (admin refresh returns 400
  or 409).
- **Realtime wording (M-2).** "Realtime passes the session object/session JSON verbatim"
  is replaced by "Realtime passes OpenAI Realtime events verbatim" (D100 removed the
  session object); `extensions` still excludes realtime and opaque calls. D88's clause is
  pointed at D100 by D96.
- **Streaming `extensions` (N-15).** Unknown top-level client fields are re-emitted on the
  non-streaming response object and, for a stream, on every emitted SSE event/chunk
  object.
- **`start` event (N-19).** `chat.event/v1` `start` (canonical model name) is synthesized
  by `translation` from the routing canonical name; the module does not emit it (a
  module-emitted `start` is ignored).
- **Skill limits (N-14).** ≤ 16 skills per descriptor, ≤ 32 files and ≤ 128 KiB per skill
  are skill rules → `invalid_skill` 400; model/entry/setting/host counts stay
  `invalid_descriptor`.
- **Host allowlist (N-20).** A bare host and `host:port` entry for the same hostname may
  not both appear (a bare host matches every port); two distinct `host:port` entries for
  one hostname are allowed.
- **Hygiene (N-1, N-3).** Review-round id `MJ-18` removed; the `log` doc comment moved
  onto `log`.

**Why.** Review #4 M-1, M-2, N-1, N-3, N-14, N-15, N-19, N-20: one violation had two
error kinds, the extensions paragraph still described a removed session object, and four
rule ambiguities.

**Cost.** No shape changes.

---

### D111. Final provider WIT: `provider-world`, escapes, async `invoke`, `invocation.inbound`

*2026-12-23*

**Decision.** `spec/provider-contract.md` carries `wit/provider.wit` verbatim. The final
WIT differs from the D57/D85/D100 sketch in five places (amends those clauses; the text of
old entries is unchanged):

- the package stays `atomic-router:provider@0.1.0`, the interface stays `provider`, and
  the **world is `provider-world`** (a world and an interface of one name collide in one
  package);
- WIT keywords are escaped: setting-kind `%string`, `%bool`, call-result `%stream`;
- **`invoke` is `async func`** (with `wit-bindgen` 0.64 only a WIT-async export gets a task
  context for `spawn_local`); `describe` and `install` remain synchronous;
- `invocation` carries **`inbound: option<stream<list<u8>>>`** (the host-created
  client→module stream, realtime only) and `session-handle` carries **`outbound` only**
  (`wasmtime` 52 lifts guest-returned streams as host-readable only, so a host-written
  `session-handle.inbound` could never work);
- the world's WASI 0.3.0 includes need the three WIT packages on disk as
  `wit/deps/{clocks,random,filesystem}.wit` (copied from `wasmtime-wasi` 52's p3 WIT;
  `crates/test-plugin/Cargo.toml` points at them).

**Why.** P1/P2 implementation deviations: keyword escapes and world rename are WIT
compiler requirements, async `invoke` is a `wit-bindgen` 0.64 requirement, and the inbound
stream direction follows wasmtime 52's stream lifting.

**Cost.** Contract text only; no version bump (0.1.0 is still the only version).

---

### D112. Guest build command: plain cargo `wasm32-wasip2`, not `cargo component build`

*2026-12-23*

**Decision.** Provider modules build with
`cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin` (fixture: add
`--features incompatible`), producing
`target/wasm32-wasip2/release/atomic_router_test_plugin.wasm` via rustc's bundled
`wasm-component-ld`. `cargo-component` 0.21.1 stays pinned in the stack table but is not
used: it cannot decode `wit-bindgen` 0.64.1's encoded world (`invalid leading byte 0x43`).
This replaces the `cargo component build` step in D75/D106/D109 and is the command in
`AGENTS.md`, `spec/implementation-plan.md`, `docs/architecture.md` and `spec/L4-tech.md`
(research note `docs/research/2026-12-23-guest-toolchain.md`; the 2026-12-21 note stays
untouched).

**Why.** Every agent following `AGENTS.md` ran a command that failed; plain cargo emits
the same component path with the already-pinned toolchain.

**Cost.** One fewer wrapper; the tooling row names both the pin and the command.

---

### D145. Conformance kit runs network provider plugins from its loopback stub; spec drift fixes

*2026-12-24*

**Decision.**

- **Loopback stub host allowlisted.** The kit passes the descriptor's `hosts` plus
  `127.0.0.1` as the runtime host allowlist to `provider_host::install/invoke` (deduped);
  `validate` still checks the unmodified descriptor hosts. Every `url`-kind setting
  (`base_url`, `tools_base_url`) is already rewritten to `http://127.0.0.1:<port>/kit`, so
  the allowlist must admit the stub host or network plugins reject every outbound fetch
  (`host "127.0.0.1" is not in the plugin's allowlist`).
- **Catch-all stub paths.** The stub keeps `/kit/install`, `/kit/chat` and the direct
  `/kit/{surface}` contract envelopes for the test plugin and adds a `/kit/{*path}`
  catch-all that answers network plugins' upstream API shapes with canned responses:
  OpenAI-style SSE/complete `/chat/completions`, `/embeddings`, `/images/generations|edits`;
  aimlapi `/v1/tools*` and `/v2/video/generations` + `/v2/generate/audio` (terminal
  jobs); monid `/v1/run` + `/v1/runs/*` run objects, `{}` for other `/v1/*` and
  `/public/v1/*`; hirebase `/v2/jobs/estimate` `{"cost":0}` and empty lists for other
  `/v2/*`; fal queue submit (multi-segment POST)/poll `COMPLETED` pointing at
  `{base}/_fal/status` / `{base}/_fal/result`, with `{"images":[...]}` at the result.
  Unknown paths are 404. Raw request bodies are read as bytes (binary/multipart bodies
  are accepted, not rejected as non-UTF-8). No real upstream is called.
- **Surface-aware checks.** `opaque_tool_call` probes the first `tool` entry, else the
  first `media` entry, invoked on that entry's surface (`Surface::Tool` / `Surface::Media`;
  fal accepts only `media`); the check is skipped as `ok` when neither exists. A plugin
  without a chat model gets `ok chat_stream: skipped: no chat model in descriptor` and
  `ok budgets` with `first_event=n/a (no chat model)`; `error_return` falls back to the
  opaque invoke on its surface when there is no chat model (so tool/media plugins still
  exercise the missing-required-setting path). The test plugin's behavior is unchanged.
- **Regression test.** `crates/conformance/tests/run_network_plugins.rs` runs the kit on
  the five built provider wasms (hirebase, monid, openrouter, fal, aimlapi).
- **Spec drift.** `spec/implementation-plan.md` file manifest lists
  `crates/atomic-router/tests/p9_cost_prompt.rs`, `p10_wire_media.rs` and
  `crates/conformance/tests/run_network_plugins.rs`, and its conformance-kit paragraph
  matches the stub/checks above; `spec/data-shapes.md` no longer claims `details.field` on
  data-plane OpenAI envelopes for `/v1/responses` and `/v1/images/generations` — the
  `RouterError` sets `details.field`, the data-plane envelope carries no `details` (D114),
  and the message names the field.

**Why.** Acceptance verification (verify-p0.md bug 1) showed the conformance CLI failed
`opaque_tool_call` on every real network plugin before reaching the invalid-input verdict;
the plan's workspace tree omitted two new integration tests (bug 2); and the data-shapes
validation prose contradicted D114 and the emitted OpenAI envelope (bug 3).

**Cost.** The stub hardcodes the five shipped providers' upstream path shapes; a new
network provider with a different path scheme needs a stub branch (404 surfaces clearly),
and chat-less plugins leave `first_event_ms` unmeasured. Skipped checks do not exercise a
surface the descriptor does not declare.

**Refs.** `verify-p0.md` bugs 1–3; `crates/conformance/src/matrix.rs`;
`crates/conformance/tests/run_network_plugins.rs`; `spec/implementation-plan.md` (file
manifest, conformance kit); `spec/data-shapes.md` §5; `spec/provider-contract.md` (worked
opaque call); D114, D138.

---

### D146. Conformance kit budget overrides; network-plugin test uses generous budgets

*2026-12-24*

**Decision.**

- **`Budgets` + `run_with`.** `crates/conformance` exposes `Budgets { describe_ms,
  install_ms, first_event_ms }` with `Default` equal to the contract defaults (5 s /
  30 s / 30 s) and `run_with(path, Budgets) -> Report`; `run(path)` delegates to
  `run_with(path, Budgets::default())`, so the kit's default budget checks are unchanged
  and still exercised by `p6_conformance_against_test_plugin` and the unit tests. The
  budget check detail always prints measured/budget timings, pass or fail.
- **CLI env overrides.** `atomic-router-conformance` reads
  `ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS`, `ATOMIC_ROUTER_CONFORMANCE_INSTALL_MS` and
  `ATOMIC_ROUTER_CONFORMANCE_FIRST_EVENT_MS` (integer milliseconds; invalid value exits
  2) and passes them to `run_with`.
- **Network-plugin test budgets.** `crates/conformance/tests/run_network_plugins.rs`
  runs the kit with `Budgets { describe_ms: 120_000, install_ms: 120_000,
  first_event_ms: 120_000 }` on the five provider wasms; failure output includes the
  path and the per-check lines with timings. Every other check is unchanged.

**Why.** `p6_conformance_against_provider_plugins` failed on the slow GitHub runner
with `describe: 13279 ms exceeds describe_ms 5000 ms` (and `budgets: exceeded:
describe_ms`; install 11059 ms < 30000 ms) — a cold wasmtime compile, not a plugin
regression. The test checks contract/surface conformance, not host speed, so its
budgets should not be a runner-speed gate while the kit's default rules stay intact.

**Cost.** The network-plugin test no longer fails on a pathological >120 s compile
time (the real boot paths enforce their own budgets); the CLI env vars add a second way
to configure budgets besides the library API.

**Refs.** `crates/conformance/src/{matrix,lib,main}.rs`;
`crates/conformance/tests/run_network_plugins.rs`; `spec/implementation-plan.md`
(Provider conformance kit); D145.

---

### D154. Contract 0.2.0 host core: caps, validation, migration 0004, sync loop, token helper and conformance (Stream 1 of D147/D148)

*2026-12-24*

**Decision.** Implements the host half of D147 and the contract-side half of D148.

- **WIT and host.** `wit/provider.wit` is the D147/D148 text verbatim; `provider-host`
  `CONTRACT = "atomic-router:provider@0.2.0"`, `descriptor_to_json` emits `dependencies`
  and `catalog_ttl_s`, `HostConfig.sync_ms` bounds a new `ProviderHost::sync()` (same
  shape as `install()`, returns `ok(())` for `ok(sync-report)`). `call-plugin` is a stub
  `HostWithStore` method returning `{400, dependency_not_declared}` until D162; `host_api.rs`
  is otherwise untouched.
- **Validation (`shared::validate`).** `MAX_MODELS = MAX_ENTRIES = 8192`,
  `MAX_DESCRIPTOR_BYTES = 16 MiB` (serialized descriptor JSON), `catalog_ttl_s` integer
  `0..=2_592_000`, `dependencies` ≤ 16 syntactic ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, `local:<stem>`), unique, and not equal to the declaring
  plugin's own key; both fields are required in the descriptor JSON view. Cycle detection
  across the installed graph is left to the install/refresh graph check in D162+.
- **Store.** `0004_dynamic_catalogs_dependencies.sql` adds `plugins.dependencies`,
  `catalog_ttl_s`, `synced_at`, `sync_error`; `PluginRow` round-trips them;
  `set_plugin_synced` / `set_plugin_sync_error` / `reset_plugin_synced` update sync state
  without touching the catalog; the catalog-wide `mcp_name` check is one owner-map scan
  (`entry_mcp_name_owners`) instead of a per-entry probe.
- **Catalog and boot.** `apply_descriptor` is the single describe→validate→replace ingest
  (replacement semantics unchanged, metadata fields updated from the descriptor).
  `sync_and_ingest` runs `sync()` → `describe()` → ingest and on any failure keeps the
  previous catalog and `status = active`, records `sync_error`, and returns the message.
  `spawn_catalog_sync_loop` runs one pass after the readiness line then every
  `catalog_check_interval_s` (0 disables), sharing the control lifecycle mutex and the
  per-plugin lock (single flight), logging WARN on failure. Boot uses a describe-only
  `Control::describe_plugin`; `refresh_dependencies_stub` is the no-op boot dependency
  repair seam for D162+. Install (`install_source` and boot `install_bytes`) runs
  `sync_and_ingest` after a successful hook when `catalog_ttl_s > 0`.
- **Config and merge.** `config/default.toml` and `Config::default()` carry the 8 shipped
  GitHub ids at `v0.1.0`, `sync_ms = 180000`, `catalog_check_interval_s = 60`,
  `[tools] merge = "matching"`, `merge_max = 64` (0..=1024); validation names each key.
  `translation::merge_catalog_tools_with_mode` takes `merge_max` and caps merged entries
  after filtering in `mcp_name` order; `IngressConfig.tools_merge_max` carries it and
  `prompt_breakdown.merged_tools` already measures the capped merge.
- **Conformance and fixtures.** `matrix.rs` moves to 0.2.0 and adds a `sync` smoke check
  (empty settings snapshot → keyless no-op `ok` for dynamic plugins); `DependencyMap` +
  `run_with_dependencies(path, budgets, deps)` is the plumbing D162+ fills, and
  `run_network_plugins.rs` passes the `jobs` dependency paths. `incompatible.wasm` is
  rebuilt from the 0.1.0 WIT with the 0.2.0 contract string (type-check branch, stored
  contract `""`). `test-plugin` gains feature `dynamic` (`catalog_ttl_s = 3600`, settings
  `catalog_json`/`sync_behavior`, atomic `/data/catalog.json` snapshot written by `sync()`,
  snapshot entries appended by `describe()`); `p11` builds it on demand into
  `target/dynamic` unless `ATOMIC_ROUTER_TEST_DYNAMIC_PLUGIN` is set.
- **Existing tests adapted.** Contract strings move to 0.2.0; default merge expectations
  (`p2`, `p3`, `p9`) either set `merge = "all"` explicitly or match request words; the
  incompatible-fixture assertions expect `contract = ""`; user_version moves to 4; harness
  configs default `[plugins] default = []`.

**Refs.** D147, D148, D149, D152; `wit/provider.wit`; `crates/provider-host/src/*`;
`crates/shared/src/validate.rs`; `crates/store/**`; `crates/catalog/**`;
`crates/control/src/{lib,plugins,settings}.rs`; `crates/atomic-router/src/lib.rs`;
`crates/translation/src/tools.rs`; `crates/ingress/src/{lib,tool_loop}.rs`;
`crates/config/src/schema.rs`; `config/default.toml`; `crates/conformance/**`;
`crates/test-plugin/src/lib.rs`; `crates/atomic-router/tests/p11_dynamic_catalogs.rs`.

**Tests.** `p11_dynamic_catalogs.rs` (7 tests: install/refresh sync and removed entries,
keyless no-op then background TTL sync, sync failure keeps snapshot and sets
`sync_error`, GitHub token/latest helper/404 hint, empty price rules → `null` pricing,
merge default/cap, migration 0004 from 0003); unit tests in `shared`, `config`,
`translation`, `store`, `catalog`, `provider-host`; conformance kit on `test-plugin`.

---

### D155. Dynamic sync trigger details, merge cap counting and token scope (Stream 1 completion)

*2026-12-24*

**Decision.** Details left open by D147/D148/D152, fixed during implementation.

- **Setting changes mark the catalog due.** `admin_settings_set` on a plugin with
  `catalog_ttl_s > 0` sets `synced_at = 0` so the next `catalog_sync_loop` tick (≤
  `catalog_check_interval_s`) re-syncs; this is how setting a key after a keyless default
  install gets entries populated (D149/D152). A keyless `sync()` no-op still returns `ok`
  and records `synced_at = now` per D147; failure leaves `synced_at` unchanged (0 after
  install → the loop retries each tick).
- **Install / refresh outcomes.** Install (`admin_plugins_install`, boot defaults) calls
  `sync_and_ingest` after the hook; a sync, post-sync describe or validation failure
  records `sync_error`, keeps the pre-sync catalog and leaves the plugin `active` (install
  succeeds). Admin refresh applies the pre-sync describe first (active, clears
  `sync_error`), then for `catalog_ttl_s > 0` syncs and re-ingests; sync or post-sync
  failure records `sync_error`, keeps the catalog and returns 200 `Plugin` with
  `status = active`; a pre-sync describe trap/timeout/validation keeps D109 semantics.
  The background loop never changes `status`.
- **Merge cap counting.** `merge_max` counts catalog entries actually merged (after
  skipping entries already shadowed by client-declared tools), in `mcp_name` ascending
  order, for both `all` and `matching`; `0` is uncapped.
- **GitHub token scope and latest tag.** `github_fetch` follows redirects manually (≤ 10)
  and attaches `Authorization: Bearer <ATOMIC_ROUTER_GITHUB_TOKEN>` only when the request
  origin equals the `ATOMIC_ROUTER_GITHUB_BASE_URL` origin, so the signed asset redirect
  never sees the token; `github_latest_tag` reads the tag from the final
  `/releases/tag/<tag>` URL; 401/403/404 messages keep URL and status and name
  `ATOMIC_ROUTER_GITHUB_TOKEN`. Boot `fetch_default_asset` shares the helper.
- **Doc touch.** `spec/data-shapes.md` and `spec/provider-contract.md` note the
  `synced_at = 0` reset on setting changes.

**Refs.** D147, D148, D149, D152; `crates/control/src/{plugins,settings}.rs`;
`crates/catalog/src/refresh.rs`; `crates/translation/src/tools.rs`; `spec/data-shapes.md`
§§1, 2, 6; `spec/provider-contract.md`.

**Tests.** Covered by the D154 tests (`p11_dynamic_catalogs.rs`, `settings_set` reset +
background tick, refresh failure active semantics, merge cap).

---

### D270. Provider contract 0.4.0: host-owned OAuth, `setting-kind oauth`, descriptor `oauth-config`, token via `get_setting`

*2026-12-27*

**Decision.** Contract `atomic-router:provider@0.4.0`: WIT appends `oauth` to
`setting-kind`, adds `oauth-flow` (`authorization-code`, `device-code`,
`client-credentials`), `oauth-client-auth` (`none`, `client-secret-post`,
`client-secret-basic`) and `oauth-config` (`name`, `flow`, `scopes`, `resource`, `issuer`,
`authorization-endpoint`, `token-endpoint`, `device-authorization-endpoint`,
`revocation-endpoint`, `registration-endpoint`, `client-id`, `client-auth`,
`client-secret-setting`, `redirect-uri`, `extra-authorize-params`), and appends
`oauth: option<oauth-config>` last to `descriptor`. No new host import: the host injects
the current access token into the settings snapshot before `describe`/`install`/`sync`/
`invoke`, so a guest reads it with the existing `get_setting("oauth")` (host refreshes
first when due; absent → `missing_setting`). Descriptor JSON carries `oauth` (snake_case
tokens, `null` when absent) and validation requires `oauth.name` to match exactly one
required kind-`oauth` setting with no default, bounded scopes, https endpoints, resource
url, and client-auth/secret consistency (`invalid_descriptor` otherwise). Contract
constant `CONTRACT = "atomic-router:provider@0.4.0"` in provider-host bindings, conformance,
all guest crates; `provider-sdk` regenerates bindings. 0.3.0 wasms remain installable but
report `incompatible` until refreshed/reinstalled. The 3D work adds no WIT change.

**Why.** One credential channel (settings) and one host implementation (D271) keep plugins
simple and tokens consistent; a descriptor block lets the admin UI and validation see OAuth
without running the guest.

**Cost.** Every wasm must be rebuilt against 0.4.0; the descriptor validator grows; a
malicious descriptor's OAuth URLs are host-side HTTP (mitigated by https-only, no redirects,
size/time caps, issuer/resource validation).

**Refs.** `wit/provider.wit`, `crates/provider-host/src/bindings.rs`,
`crates/shared/src/validate.rs`, `crates/provider-sdk`, `spec/provider-contract.md`, D271.

**Tests.** `p29_oauth` flow + token injection; descriptor validation unit;
conformance contract check; 0.3.0 wasm incompatible message.


---

### D348. `http-stream`: a streaming host HTTP response; provider-aimlapi chat streams incrementally

*2026-12-30*

**Decision.** Add the `http-stream` interface to the provider WIT package (same contract
`atomic-router:provider@0.4.0`, additive): `open(request: http-request) -> result<tuple<http-stream-head, http-stream-handle>, string>`,
`http-stream-head {status, headers}`, `http-stream-handle { next: async func() -> result<option<list<u8>>, string>; close: func(); }`.
The host (`crates/provider-host`) implements `open` (same allowlist and redirect rules as
`http-fetch`) plus a `next` fed by a task reading the reqwest response body chunk by
chunk. `provider-aimlapi` chat with `stream:true` opens an `http-stream` and writes each
completed SSE event into the returned WIT stream as it arrives (incremental
`StreamParser`); the non-stream path keeps `http-fetch`. Existing plugins are unchanged
(they import only `host-api@0.4.0`), so no contract bump or plugin releases.

**Why.** `http-fetch` returns the whole body (`list<u8>`), so provider-aimlapi read the
entire SSE response before parsing it and the router replayed all chat events at once:
measured direct aimlapi streaming delivered 13 chunks from 1.29 s to 1.71 s while through
the router 25 lines arrived together at 2.19 s (`first == total`); non-streaming was equal
(2.09 vs 2.20 s). The lag was buffering, not per-request work.

**Cost.** A new interface in the WIT world and linker; the host holds one mpsc receiver per
open stream; provider-aimlapi's SSE parsing is incremental (the tests keep `stream_events`
as a cfg(test) wrapper over the parser).

**Refs.** `wit/provider.wit`, `crates/provider-host/src/{bindings,host_api,invoke}.rs`,
`crates/provider-aimlapi/src/lib.rs`, D85, D248.

**Tests.** provider-aimlapi lib tests (104), provider-host lib tests; conformance on the
provider-aimlapi wasm (`chat_stream: 3 events, first in 10 ms`) and on an old plugin (exa).
