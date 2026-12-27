# Docs, spec, skills, and agent workflow

> Scope: documentation, the spec, bundled skills, and agent workflow — doc layout, reviews, truth passes, and processes.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D5. Documentation layout

*2026-12-21*

**Decision.** Knowledge lives in four places, one purpose each:
[`docs/vision.md`](./vision.md) (target picture),
[`docs/research/`](./research/README.md) (dated, append-only research notes + index),
[`docs/decisions.md`](./decisions.md) (this append-only ADR log),
[`docs/architecture.md`](./architecture.md) (narrative design linking to `spec/`).
The diagram spec lives in [`spec/`](../spec/README.md).

**Why.** Each doc answers one question and is loaded on demand; nothing is inlined into the
always-loaded instructions (research: [agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)).

**Cost.** More files to keep linked; the link map is the maintenance burden.

---

### D6. AGENTS.md is the instruction file; CLAUDE.md imports it

*2026-12-21*

**Decision.** `AGENTS.md` is the only instruction file and holds rules only: non-negotiables,
where things live, change flow, skills, commands. No repository tour, no restating docs.
`CLAUDE.md` is a single `@AGENTS.md` import. Everything deeper is linked, not inlined.

**Why.** AGENTS.md is the cross-agent standard; Claude Code reads only `CLAUDE.md` when both
exist and follows the import when it is there. Context files raise cost >20% without
generally raising success, and repo overviews are the unhelpful part — instructions are the
part that works (research: [agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)).

**Cost.** Agents must follow links to learn the system; a stale link hurts more than a
verbose file would.

---

### D7. Skills are the unit of repeatable workflow

*2026-12-21*

**Decision.** Any workflow we want agents to run the same way lives as an Agent Skill:
canonical at `.agents/skills/<name>/SKILL.md` (read by Cursor/Codex/Copilot), with
`.claude/skills/<name>` symlinked to it so Claude Code loads the same file. First two:
`interview` and `change`.

**Why.** Progressive disclosure: only the name + description sit in every session; the body
loads on invocation (research: [agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)).
One source file serves every agent.

**Cost.** Two paths (real dir + symlink) must stay in sync; skill descriptions consume context.

---

### D8. The spec is layered diagrams; every change starts at a diagram

*2026-12-21*

**Decision.** The source of truth for the design is `spec/`: Mermaid diagrams in five layers —
L0 context, L1 containers, L2 components, L3 flows (one sequence per flow), L4 tech/data.
Any change begins by editing the diagram of the layer it touches; code follows the diagram.
`docs/architecture.md` is narrative that links to `spec/`; where they disagree, the diagram
is intent.

**Why.** Spec-driven development whose core is a diagram is reviewable at a glance where
markdown specs are walls of text (research: [spec-as-diagrams](./research/2026-12-21-spec-as-diagrams.md));
the C4 zoom levels give a change a natural home; a diagram is text, so it diffs and renders.

**Cost.** Discipline: every behaviour must be drawable; a diagram that lags the code is a bug.

*Superseded by D51:* diagrams are best-effort documentation, kept up to date — not a gate.

---

### D9. Gap interview is a skill; gaps live in a ledger

*2026-12-21*

**Decision.** Undecided points are recorded in `spec/open-questions.md` (open / answered) and
closed by the `interview` skill: one question per turn, the least-specified and
highest-blast-radius gap first; every answer is written into the owning diagram immediately,
plus an ADR when it is a real decision.

**Why.** The spec is worth only what its unknowns are honest about; the interview pattern is
the recommended way to turn "not thought through" into a written spec (research:
[agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)). One question at a time
keeps answers short and specific.

**Cost.** Interview turns are slow and serial; the ledger must be pruned as answers shift the
questions.

---

### D51. Diagrams are best-effort documentation, not a gate

*2026-12-21*

**Decision.** Drop the diagram-first requirement (supersedes D8). The `spec/` layers and their
Mermaid diagrams stay as documentation — best-effort, always kept up to date — but a change no
longer starts at, or waits for, a diagram. The ADRs, the research notes, the vision and the
architecture are the record.

**Why.** The diagram gate slowed changes without adding truth. Diagrams are a reading aid;
code, decisions and docs are the source.

**Cost.** Diagrams can lag if nobody updates them; "always kept up to date" is a norm, not a
gate.

---

### D94. Implementation boundary: file manifest, crate dependency map, per-phase write allowlist, test doubles and harness

*2026-12-23*

**Decision.** `spec/implementation-plan.md` is extended to an exact boundary: (1) a
repository-relative file manifest for every crate (`Cargo.toml`, `src/*.rs`, `main.rs`,
migrations) and root files (`Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` = 1.100.1,
`.gitignore`, `AGENTS.md`, `README.md`, `wit/provider.wit`, `config/default.toml`, the two
bundled skills); (2) an allowed internal-dependency table (enforced by
`crates/atomic-router/tests/workspace_deps.rs`); (3) a per-phase write allowlist for
P0–P6 (files created or modified in that phase); (4) `crates/test-plugin` is package
`atomic-router-test-plugin` (convention `atomic-router-<name>`, directory `<name>`),
declares a fixed behaviour matrix driven by its settings/inputs, and the integration
harness's boot/port/readiness contract (config `port = 0` accepted; binary logs one
`listening data=<addr> mcp=<addr> admin=<addr>` line; harness parses it, timeout 10 s;
admin token from the managed dir); (5) named test cases per phase, the fake-upstream
endpoints (`/chat`, `/tool`, `/install` on `127.0.0.1:18080`), and the fixture file format
(`crates/conformance/fixtures/<wire_format>/<case>.json`); (6) verification order: build
the test plugin wasm first (`cargo component build --release -p atomic-router-test-plugin`,
artifact path `target/wasm32-wasip2/release/atomic_router_test_plugin.wasm`, overridable
with `ATOMIC_ROUTER_TEST_PLUGIN`), then `cargo test --workspace`, then
`cargo test -p atomic-router-conformance`; `control-macros` (`#[admin_op]`) lands in P1
with the bootstrap operations. Amends D78's crate list and verification order.

**Why.** BL-6/BL-7 left the file boundary crate-level, phase order put `control` before its
macro, the test plan was categories only, and verification could not run in the stated
order.

**Cost.** A precise plan to maintain; every file the implementer may touch is named.

---

### D96. Supersession index: every superseded or amended clause has one pointer

*2026-12-23*

**Decision.** The log is append-only. This entry is the one index of clauses that a later
ADR supersedes or amends, so a reader landing on an old ADR finds the current rule. One row
per superseded/amended clause:

| earlier clause | superseded / amended by |
| --- | --- |
| D56 exhaustion sentence (timeout or trap → `chain_exhausted`) | D81 (last-failure-wins: `timeout` / `wasm_trap` own kinds) |
| D56 `routing.plan(model_name)` | D91 (`plan(surface, model_name)`) |
| D56 "every attempt gets one `request_attempts` row" for realtime | D100 (one attempt row per attempted target) |
| D57 "`0.1.x` accepted" contract versioning | D84 (exact `0.1.0` predicate) |
| D57 host import `http-request` | D85 (`http-fetch`; the record keeps `http-request`) |
| D57 payload definitions (chat `response` event, audio stream, cached-token reading) | D85 (chat `complete` is the response envelope, `chat.event/v1` only; audio complete-only; cached tokens split) |
| D58 `"session": <json>?` in the realtime payload | D100 (`session` omitted in v1; client uses `session.update`) |
| D59 timeout/budget/limit list, "pooled pre-instantiated instances" | D82 (scoped timeout table, `describe_ms`/`install_ms`, lazily created instances, 503 `overloaded`) |
| D59 `first_event_ms` scope for a realtime open | D82 + D100 (`first_event_ms` runs from the invoke call incl. pool-queue wait) |
| D60/D88 "crossing formats emits only normalized fields" | D103 (the response always encodes into the client's own wire format; `extensions` re-emit on that response) |
| D61 invocation tuple (`surface = tool`, `entry = mcp name`, `{"arguments"}`) | D90 |
| D62 `audio-tts` / `audio-stt` surface spelling | D95 (`audio_tts` / `audio_stt`) |
| D64 `raw` definition and truncation-collision rule | D86 |
| D64 "router-owned names never collide" | D86 (reserved names fail install with `conflict` 409) |
| D65 skill `contents: bytes` | D85 (`string`, UTF-8) |
| D65 `invalid_skill` implied install-only | D84 + D99 (install and refresh) |
| D67 open error-kind list, `configuration_error` details | D81 (closed set, `code` rule, last-failure-wins, `details` shapes) |
| D68 `request_attempts.kind` = `model \| tool` | D105 (adds `media` for a media entry run) |
| D69 admin token gates the admin API | D79 (REST listener only; MCP admin tools any-key) |
| D70 FTS5 columns `(name, description, tags, schema_text)` | D104 (adds `mcp_name`; mapping and query rules recorded there) |
| D70 "rebuilt at boot when row count differs" | D104 (rebuilt unconditionally at boot) |
| D71 `[refresh]` section | D82 |
| D72 alias whose target disappears | D105 (alias stays; resolves to `unknown_model` 404) |
| D73 `admin_settings_set` validates a string only | D102 (`{"value": null}` clears; kind validation skipped) |
| D73 `provider_host` snapshots settings with no allowed read path | D102 (`shared::SettingsSource` trait, `store` implements, composition root injects) |
| D76 `audio-tts` / `audio-stt` surface spelling | D95 |
| D77 contract `0.1.x` | D84 |
| D77 update bullet and DDL keyed on `plugin_id` | D80 |
| D77 lazy refresh ("model/tool lookup miss", no validation outcome) | D99 (tool miss refreshes; refresh validation failure keeps the last good catalog, sets `status = error`, admin refresh returns 400) |
| D77/D84 install-hook failure rollback (fresh install only) | D99 (update hook failure restores the previous record, module and catalog rows) |
| D78 crate list and verification order | D94 |
| D83 realtime attempt-row cardinality and token summation | D100 (attempt row per attempted target; `tokens_in = input_tokens − cached_tokens`) |
| D86 attribution of the FTS mapping/query and skill URI rules | D104 (recorded there; D86 keeps `described_at`, `entries.sort_price`, the `sort_price` writer, capabilities, reserved names, `raw`) |
| D86 `entries.sort_price` with no reader | D105 (`admin_tools_list` orders by it) |
| D88 "crossing formats" clause | D103 |
| D94 per-phase write allowlist, manifest, dependency map, verification | D97 (complete P0 workspace, standing wiring rule, phase moves, `conformance` → `translation`, validator in `shared::validate`) |
| D94 test doubles, harness, fixtures, named-test coverage | D98 |
| D94/D75 remaining pins (`getrandom`, `tracing-subscriber`, `tempfile`, `axum multipart`, toolchain `1.100.1`) | D106 |
| D28/D50 semantic-search half | D70 (already stated in D70) |
| D82 "bad values" (no validation rules) | D101 (boot config validation is total) |
| D88 "realtime passes the session object and events verbatim" | D100 + D108 (no session object; events verbatim) |
| D95 "No other spelling is used" | D105 (`mimeType` exception) |
| D103 "Realtime passes session JSON verbatim" | D108 (OpenAI Realtime events verbatim; D100 removed the session) |
| D105 "`not_found` covers ... model rows, undeclared settings" (omits tool rows) | D109 (unknown admin tool row is `not_found`; an MCP tool name is `-32602`) |
| D84 "descriptor rules → invalid_descriptor" covering skill counts / `mcp_name` collisions | D108 (skill count/size → `invalid_skill`; `mcp_name` conflicts → `conflict` 409) |
| D93 `admin_plugins_install` body `{"source"}` | D107 (optional `settings` map, written pre-hook) |
| D98 test doubles (per-test `upstream_url`, plugin-wide `behavior`, fixture recipe) | D107 (install settings, chat-only `behavior` + response queue, feature-built fixture) |
| D99 `install_ms` bound on the GitHub fetch and refresh validation outcome | D109 (`install_ms` shared with the hook; refresh describe trap/timeout → 200 `Plugin` `status = error`) |
| D128 Jobs API plugin (`crates/provider-jobs`, seven `jobs_*` tools) | D130 (plugin removed; the Jobs API is the `jobs` skill on the Hirebase tools) |

**Why.** Review #3 M-19/M-20: later ADRs changed earlier rules without naming them, so a
reader following a D56/D57/D59/D77 citation saw the superseded rule as current, and D70's
rebuild clause contradicted the spec.

**Cost.** One index to maintain whenever an ADR is superseded.

---

### D97. Workspace, phases, dependency map and verification corrected

*2026-12-23*

**Decision.** `spec/implementation-plan.md` is made satisfiable (amends D94):

- **P0 is the complete workspace skeleton.** The root `Cargo.toml` lists all 16 crates;
  P0 creates every crate's `Cargo.toml` and a minimal `src/lib.rs` (the `ingress`, `mcp`
  and `control` stubs are 404/405 routers), the full `shared`, `config`, `store` code (incl.
  `migrations/0001_init.sql`), `config/default.toml`, and
  `crates/atomic-router/{Cargo.toml,src/main.rs,src/lib.rs,tests/harness.rs,tests/p0_boot.rs}`.
  `README.md` is created/modified in P0. `shared` has eight files: `lib.rs`, `error.rs`,
  `surface.rs`, `price.rs`, `naming.rs`, `validate.rs`, `settings.rs` and `Cargo.toml`.
- **Standing wiring allowance (every phase).** Any phase may edit a crate's `Cargo.toml`
  and `src/lib.rs`/`src/main.rs` to declare, expose or wire files that phase creates, the
  composition root's `crates/atomic-router/src/{main.rs,lib.rs}`,
  `crates/atomic-router/tests/harness.rs`, `crates/atomic-router/tests/support/**` and
  `Cargo.lock`. No other file is touched outside a phase's row.
- **Phase moves.** `crates/control/src/settings.rs` lands in P1 (P2 tests arrange settings
  through the admin REST API); `crates/catalog/src/refresh.rs` and its lazy path land in
  P2 (`p2_unknown_model` needs them); P5 also lists `crates/ingress/src/routes.rs` and
  `crates/provider-host/src/invoke.rs`.
- **Dependency map.** `conformance` may depend on `shared`, `provider-host` **and
  `translation`** (golden-fixture comparison). The D84 descriptor validator is
  `shared::validate` (pure checks over the descriptor JSON view, used by `catalog`
  install/refresh and `conformance`); the settings snapshot source is
  `shared::settings::SettingsSource` (D102). Neither adds an edge: `catalog`,
  `conformance`, `store` and `provider-host` already may depend on `shared`.
- **Verification.** The six-command order holds from P6. Per phase: P0 runs
  `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`,
  `cargo check --workspace --all-targets` and `cargo test --workspace`; P1–P5 build the
  test plugin (`cargo component build --release -p atomic-router-test-plugin`) before
  `cargo test --workspace`; P6 runs all six commands.
- **Conformance CLI.** `cargo run -p atomic-router-conformance -- <plugin.wasm>` (or
  `--plugin <path>`) runs the contract matrix, prints one line per check, exits 0 when all
  pass and 1 otherwise; library entry `conformance::run(path) -> Report`;
  `crates/conformance/tests/run_test_plugin.rs` calls the library on the built test-plugin
  wasm.
- **Fixture directory tokens** are the canonical wire formats: `openai_chat`,
  `openai_responses`, `anthropic_messages`.

**Why.** Review #3 BL-1: the 16-member workspace had 7 crates at P0, `config/default.toml`
was P1-only, `README.md` was in no phase, later phases could not declare their modules and
`conformance` could not read `translation`; the verification claim "from P0 on" was false
(M-16, M-17).

**Cost.** P0 is bigger; every phase may touch its own wiring files.

---

### D98. Test doubles, harness, fixtures and named tests corrected

*2026-12-23*

**Decision.** Amends the D94 test boundary in `spec/implementation-plan.md`:

- **Fake upstream** lives in `crates/atomic-router/tests/support/mod.rs`: one shared axum
  server per test binary bound once on `127.0.0.1:0` (OS-assigned port, `OnceLock`); each
  test registers a base path `/t/<id>` and sets the test plugin's `upstream_url` to
  `http://127.0.0.1:<port>/t/<id>`; per-test response tables sit behind a mutex (no shared
  mutable state across parallel tests). Under the base path it serves `GET /install` → 200
  `{}` (500 toggles hook failure), `POST /{surface}` for the canonical surface tokens
  (`chat`, `decision`, `embedding`, `audio_tts`, `audio_stt`, `tool`, `media`) → a canned
  envelope named for the surface (`atomic-router.chat.response/v1`,
  `atomic-router.decision.response/v1`, `atomic-router.embedding.response/v1`,
  `atomic-router.audio_tts.response/v1`, `atomic-router.audio_stt.response/v1`, and
  `atomic-router.opaque.response/v1` for `tool` and `media`) or a chat event stream,
  recording the received payload; `GET /realtime` accepts the module's WS. It also serves
  the GitHub-release-asset path for the offline update test (D99).
- **Test plugin** descriptor gives every model and entry a non-zero price rule (chat
  `input_tokens` 1.0 / `output_tokens` 2.0 per 1000; embedding `input_tokens` 1.0 per
  1000; decision `requests` 0.01 per 1; `audio_tts`/`audio_stt`/`realtime` `seconds` 0.01
  per 1; `echo` and media `image` `calls` 0.01 per 1) so cost assertions work in P2/P5;
  `invoke` first checks the required `api_key` and returns
  `provider-error{status:400, code:"missing_setting", message:"api_key"}` when it is
  unset/none (the `missing_setting` behaviour), then dispatches on `behavior`; it forwards
  to `POST {upstream_url}/{surface}` with the canonical token.
- **Harness contract**: valid boot-config keys — `[listen] data = "127.0.0.1:0"`,
  `mcp = "127.0.0.1:0"`, `admin = "127.0.0.1:0"`, temp `[database] path`, and per-test
  overrides as schema keys (`tool_rounds = 1`, `total_ms`, `first_event_ms`); sets
  `ATOMIC_ROUTER_GITHUB_BASE_URL` for the child; repo-relative paths resolve from
  `CARGO_MANIFEST_DIR/../..`; reads **stderr** for the readiness line
  `listening data=<addr> mcp=<addr> admin=<addr>` (logged once after all boot work,
  D105); reads `admin.token`; kills the child on drop.
- **Fixtures**: directories `openai_chat`, `openai_responses`, `anthropic_messages` (D95);
  `fixtures/wasm/incompatible.wasm` is the test-plugin source built against the 0.1.0 WIT
  package with descriptor `contract = "atomic-router:provider@0.2.0"` (the describe-string
  mismatch branch of D84; the stored `contract` is that string; the type-check branch
  stores `""`).
- **Named tests** added: `p0_config_invalid_value_rejected`,
  `p1_install_update_hook_failure_rolls_back`, `p2_http_errors` (413/415/405/404
  envelopes), `p2_models_listing` (OpenAI and Anthropic shapes, dedup, order, empty-list
  nulls); `p4_admin_errors` names the 409 cases (reserved name, same-descriptor `mcp_name`
  collision, slug collision).

**Why.** Review #3 M-14, N-5, N-27, N-31, N-32, N-33, N-39, N-40: the fake upstream
endpoints contradicted the surface tokens and had no file, the shared port raced,
`port = 0` was not a config key, the test plugin had no model prices or `missing_setting`
behaviour, and the new named tests were missing.

**Cost.** Tests set `upstream_url` per test; one extra test-support module.

---

### D107. Test doubles and harness: install settings, incompatible fixture, scripted upstream, conformance host

*2026-12-23*

**Decision.** Closes the review-#4 test-double seam in `spec/implementation-plan.md`
(amends D98/D99):

- **Install request settings (B-1).** `admin_plugins_install` accepts an optional `settings`
  map beside `source`: `{"source": "…", "settings"?: {"<name>": "<string value>"}}`. The
  values are validated against the described descriptor's settings (unknown name or bad
  kind → 400 `invalid_request`, `details.field`) and written in the same pre-hook
  transaction as the plugin record, descriptors and catalog rows, so a fresh install's
  `install()` sees them through `get-setting` (else the declared default or `none`). They
  obey the normal rollback: a fresh install that fails discards them; an update that fails
  restores the previous values. An `incompatible` install ignores the map. Every
  test-plugin install passes its per-test `upstream_url`
  (`http://127.0.0.1:<port>/t/<id>`) this way; the declared default
  `http://127.0.0.1:18080` is never relied on.
- **`incompatible.wasm` fixture (B-2).** `test-plugin` gains a cargo feature `incompatible`
  (default off): when on, `describe().contract` returns `"atomic-router:provider@0.2.0"`
  while the module is still compiled against the 0.1.0 WIT package (the describe-string
  mismatch branch of D84). The fixture is built and committed in P1 (not P6) by
  `cargo component build --release -p atomic-router-test-plugin --features incompatible &&
  cp target/wasm32-wasip2/release/atomic_router_test_plugin.wasm
  crates/conformance/fixtures/wasm/incompatible.wasm`; step 4's normal build then restores
  the good plugin wasm. No new source file: the feature lives in the existing
  `crates/test-plugin/src/lib.rs` + `Cargo.toml`.
- **Per-test response queue and chat-only `behavior` (M-5).** The fake upstream's response
  table is a per-test, per-surface queue of canned responses behind a mutex (default: the
  surface's canned envelope); a test scripts sequences (e.g. chat `tool_call` then final
  text) and overrides one surface (e.g. a `tool` opaque response with `is_error: true`).
  `behavior` overrides apply to `surface = chat` only; every other surface (including
  `tool` and `media`) always forwards to the response table. The `missing_setting` check
  runs for every `invoke`.
- **Conformance kit host (M-6).** `conformance::run(path)` starts an in-process stub HTTP
  server on `127.0.0.1:0` and a static settings snapshot: every `url`-kind setting →
  `http://127.0.0.1:<port>/kit`; every other required setting → a kind-valid placeholder
  (`secret`/`string` `"conformance"`, `bool` `"true"`, `number` `"1"`); optional settings
  absent (defaults apply). The stub serves under `/kit`: `GET /kit/install` 200 `{}`,
  `POST /kit/chat` a canned chat event stream, `POST /kit/tool` a canned
  `atomic-router.opaque.response/v1`, other surfaces their canned envelopes (the test
  plugin's `hosts: ["127.0.0.1"]` allows it). Checks: contract predicate, descriptor
  validation (`shared::validate`), `describe`, `install`, a chat stream (a fixed
  `atomic-router.chat.request/v1` with one user message and `stream: true`, events valid
  ending in `finish`), an opaque tool call (`surface = tool`, `entry` = the first tool
  entry's manifest name, arguments `{}`), an error return (a chat invoke with every
  required setting omitted → `provider-error`; the test plugin returns `missing_setting`;
  a plugin with no required settings passes on a valid result), and budgets.
- **P1 operator price (M-7).** `p1_install_update_keeps_state` writes the operator price
  directly through `store` on the `test-chat` model row (`price` + `price_source =
  'operator'`); the price admin ops land in P4.
- **Realtime path (N-8).** The test plugin opens realtime with `ws-connect` to
  `{upstream_url}/realtime` (the canonical token, scheme `ws`, no POST); the fake
  upstream's `GET /realtime` accepts it.
- **Harness and verification (N-18, N-21, N-22).** `p2_unknown_model` sets
  `refresh_min_interval_ms = 0` (a harness override). `rust-toolchain.toml` pins channel
  `1.100.1` with `components = ["rustfmt", "clippy"]`; the two guest crates
  (`atomic-router-provider-sdk`, `atomic-router-test-plugin`) build for `wasm32-wasip2`
  only, so host commands exclude them (`--exclude …`) and step 4 builds them. The P0
  stubs answer 404/405 with their listener's envelope: OpenAI for `ingress`, admin
  `{"error":{…}}` for `control`, and JSON-RPC
  `{"jsonrpc":"2.0","id":null,"error":{"code":-32601,"message":"…"}}` for `mcp`.

**Why.** Review #4 B-1, B-2, M-5, M-6, M-7, N-8, N-18, N-21, N-22: a fresh test-plugin
install could not reach the per-test fake upstream, the incompatible fixture had no
producer or phase, one plugin-wide `behavior` could not stage the P3 tool loop, the kit had
no host environment, and the P1 test had no price writer.

**Cost.** One optional field on `admin_plugins_install`, one cargo feature, one stub server
in the kit; no new source file.

---

### D110. Documentation consistency after D106

*2026-12-23*

**Decision.** Mechanical fixes, no rule change: document headers name the full log
(`D1–D110`; `data-shapes.md` D79–D110); the canonical path is
`shared::settings::SettingsSource` (D102's heading abbreviates it); the `mcp-skills`
diagram reads bundled skills from the binary and plugin skills from the `skills` table
(D104); D96 gains the missing rows (D82→D101, D88/D103 session wording→D100 and D108,
D95→D105, D105 `not_found` wording→D109) and D105's preamble names D95.

**Why.** Review #4 N-2, N-4, N-9, N-10: stale header bounds, one path spelled two ways and
one diagram attributing bundled skills to `catalog`.

**Cost.** None.

---

### D116. Implementation plan and status docs match the shipped tree

*2026-12-23*

**Decision.** Housekeeping after P0–P6 (no behaviour change beyond D115):

- **Manifest** (`spec/implementation-plan.md`): add `wit/deps/{clocks,random,
  filesystem}.wit`; `crates/shared` is seven files (not "eight"); the uncompiled P2
  `crates/ingress/src/chat.rs` is deleted from the tree (dead code, never declared with
  `pub mod chat`) instead of listed.
- **Phase allowlists**: the phase table names the real deviations (P2 `wit/provider.wit`,
  `test-plugin`, fixture rebuild, root lint; P3 `catalog/src/lib.rs`; P5 `test-plugin`
  relay fix; P6 `p4_mcp_admin.rs` counts and `Control::install_bytes`), with a short
  "recorded deviations" list for the rest; the standing wiring allowance is unchanged.
- **Conformance kit**: the settings snapshot is read verbatim by `provider_host`, so the
  kit inserts every optional setting's non-null declared default text explicitly and
  overrides every `url` setting (optional included); the error snapshot is the same minus
  the required settings.
- **Status**: `README.md`, `docs/architecture.md` (§12 risk row, §15) and
  `spec/implementation-plan.md` state the implemented P0–P6 state and the commands that
  run; §14/L4 name the D112 toolchain; `p6_conformance_against_test_plugin` is recorded as
  living in `crates/conformance/tests/run_test_plugin.rs`.

**Why.** EGM drift report 1 (Low findings 8–10, Medium 6–7): the plan's "exact" manifest,
allowlists and kit wording disagreed with the shipped tree; status docs still said no code
existed.

**Cost.** Documentation only; one dead source file removed.

---

### D214. Agents clean up build artifacts, worktrees, temp state and test services

*2026-12-25*

**Decision.** Add the repo skill `.agents/skills/housekeeping/SKILL.md` (symlinked at
`.claude/skills/housekeeping`): an actionable checklist to run after builds, tests,
tryouts, releases and worktree work — `git worktree remove` + `prune` + delete merged
branches, clean `target/` (including `target/llvm-cov-target` and `target/wasm32-wasip2`),
remove `/tmp/ar-*` / `/tmp/tryout-*` / temp `HOME` / `ATOMIC_ROUTER_INSTALL_DIR` dirs, stop
router/test services (`service uninstall`, `launchctl`, `systemctl --user`, background
servers), prune raw coverage/JSONL output while keeping reports, clean
`~/.freehand/atomic-router-work` children, verify with `du -sh target` / `df -h .` and
report what was cleaned. `AGENTS.md` carries it as an always-on rule and the `change` skill
checklist ends with it. Never delete source, `Cargo.lock`, committed `ui/dist`, docs,
reports/ADRs, the shared `~/.cargo` cache, or real user data under `~/.atomic-router`.

**Why.** Builds left 88 GB of stale git worktrees and 30 GB in the main checkout; agents
had no cleanup step and forgot it.

**Cost.** One more skill file and AGENTS/skill lines to keep true; no code or build change.

**Refs.** `AGENTS.md`, `.agents/skills/housekeeping/SKILL.md`,
`.agents/skills/change/SKILL.md`, `.claude/skills/housekeeping`.

**Tests.** None (docs/skills-only change); `cargo fmt --check` untouched.

---

### D238. Bundled-skills budget raised to 64 KiB with a headroom assertion

*2026-12-25*

**Decision.** The bundled-skills byte budget in `crates/mcp/src/skills.rs` (D153, D212) is
raised from 48 KiB to **64 KiB** (65,536 bytes); the assertion reports per-skill sizes and
requires at least 1 KiB of headroom. The four bundled skills total 49,367 bytes after the
D231/D239 doc updates (16,169 bytes headroom). Spec/docs mentions updated (data-shapes §9,
architecture, vision, implementation-plan, mcp-skills flow, open-questions Q68/Q87).

**Why.** 48 KiB left 551 bytes of headroom, so any one-sentence truth fix tripped the
test; the EGM review asked for headroom or a breakdown.

**Cost.** At most 16 KiB more bundled prompt/list bytes; the assertion keeps a drift
margin.

**Refs.** D153, D212; `crates/mcp/src/skills.rs`, `skills/*/SKILL.md`, `spec/*.md`,
`docs/{architecture,vision}.md`.

**Tests.** `mcp::skills::tests::bundled_skills_are_embedded_under_router` (≤ 64 KiB,
≥ 1 KiB headroom, per-file breakdown in the failure message).

---

### D239. EGM review 6 docs truth pass (F1–F11; ADR bounds D1–D240; D163–D164 numbering note)

*2026-12-25*

**Decision.** Fix the docs/spec findings: every API reference to the connect op is
`GET /api/v1/admin/connect` (the `/connect` UI route stays `/connect`); the admin UI stack
row says Vite 8.4.4 / TypeScript 7.1.2 (+ Vitest 4.1.12); L0 names the four bundled skills
and describes fallback chains as derived (not an admin resource); `spec/L3-flows/mcp-admin.md`
matches the body-present-only `Content-Type` rule; L4 says the default system prompt names
the four bundled skills; the "Shapes (index)" citations include later decisions; ADR bound
headers, `llms.txt`, architecture/data-shapes/implementation-plan rows read **D1–D240**
(D231–D240 appended by this stream); `docs/keys-needed.md` is written in user voice with
signup links; `skills/atomic-router` no longer says MCP admin tools need "no token" and
`skills/atomic-router-security` scopes `rate_limit_rpm`/`allowed_origins` to the data
plane. Note on numbering: **D163 and D164 are unused** (the ADR log has holes there; no
entries are renumbered — ranges covering them remain valid).

**Why.** The connect path `/connect` on the admin listener returns the SPA `index.html`
(200 HTML), silently misleading anyone curling it; the remaining findings were stale
versions, stale counts/citations and internal-voice text in the public key guide.

**Cost.** None beyond keeping the docs in sync.

**Refs.** EGM review 6 docs findings F1–F11; `docs/{usage,architecture,vision,keys-needed}.md`,
`llms.txt`, `SECURITY.md`, `spec/{L0-context,L2-components,L4-tech,data-shapes,security,implementation-plan,open-questions}.md`,
`spec/L3-flows/{admin-ui,mcp-admin,mcp-skills}.md`, `skills/*/SKILL.md`.

**Tests.** `cargo test -p atomic-router --test {p7_admin_ui,p13_distribution,p16_connect}`
(docs-bearing needles), link/citation grep sweep.

---

### D241. Test-only seams and graceful teardown to make coverage measurable

*2026-12-25*

**Context.** EGM review 6 measured the host workspace with `cargo llvm-cov`: the
integration harness stopped every router child with SIGKILL, so the LLVM profile runtime
never flushed and the run reported 51.67 % lines (0 % on the ingress/mcp/control files
the suite exercises) instead of the real ~86 %. Provider dynamic-catalog sync had no
host-target tests for fetch/pagination/pricing/cap logic, translation decode of
tool/image/`tool_choice` blocks was untested, and provider-host `http_fetch`/`ws-connect`
limits plus admin/ingress/MCP error branches had no coverage.

**Decision.**
- Router children in tests stop gracefully: SIGTERM, wait up to 3 s (10 s in `p17`), then
  SIGKILL (`tests/harness.rs::terminate_child`, used by `Harness::kill`/`Drop`,
  `p14_service::Running::drop`, `p17_ops::Router::{stop,terminate,Drop}`).
- `scripts/coverage.sh` runs the corrected `cargo llvm-cov --workspace` with the eleven
  guest crates excluded (the AGENTS.md host list); the docs/CI stream should reference it.
- Provider sync seams are test-only injection points: `provider-fal`, `provider-openrouter`
  and `provider-monid` take a `HostFetch` closure (production: `host_api::http_fetch`) and
  keep snapshot paths parameterized; keyed-sync tests script canned pages, cursors,
  pricing prose, caps and error mappings. `provider-jev::catalog` gets path-parameterized
  `load_snapshot_at`/`write_snapshot_at`.
- `test-plugin` reuses its existing `behavior` setting for the opaque `tool` surface:
  `trap` traps and `error` returns a 500 provider error, so MCP error mapping is
  testable without a new descriptor setting (keeps the descriptor settings count at 4).
- Tests must not rely on the fixed `127.0.0.1:18080` install stub silently: it is bound
  once per binary through `support::spawn_install_stub` and a bind failure panics with the
  port and OS error. Nested `cargo build` calls in `p11`/`p12` strip the llvm-cov rustc
  wrapper env and include cargo stderr on failure.

**Cost.** The seams are internal function parameters in provider guests; no wire format,
contract or runtime behaviour changes. `scripts/coverage.sh` is a new script (docs owned
by the docs stream).

**Refs.** `crates/atomic-router/tests/{harness.rs,support/mod.rs,p11_dynamic_catalogs.rs,p12_dependencies.rs,p14_service.rs,p17_ops.rs,p19_admin_rest_errors.rs,p20_ingress_failures.rs,p21_mcp_errors.rs}`,
`crates/provider-{fal,openrouter,monid}/src/*`, `crates/provider-jev/src/catalog.rs`,
`crates/test-plugin/src/lib.rs`, `crates/provider-host/tests/host_api_limits.rs`,
`crates/translation/tests/decode_goldens.rs`, `crates/conformance/tests/cli.rs`,
`scripts/coverage.sh`; EGM review 6 coverage report F1–F14.

**Tests.** `cargo test --workspace <AGENTS.md excludes>` (62 test binaries green, includes
`p19`–`p21`, `host_api_limits`, `decode_goldens`, conformance `cli`), the seven provider
`--lib` suites, `cargo test -p atomic-router-conformance`; corrected coverage
`cargo llvm-cov --workspace <excludes> --summary-only` = 86.57 % lines / 85.90 %
functions (branch run: 71.39 %); conformance crate 73.11 % lines (its CLI 100 %).

---

### D246. Manager workflow skill: orchestrate big work into waves with isolated children, gates and adversarial review

*2026-12-26*

**Decision.** The way this project's large work has actually been run — manager keeps the map,
child sessions do design, implementation, integration, acceptance and review — is codified
as a repo skill, `.agents/skills/manager/SKILL.md` (symlinked at `.claude/skills/manager` and
listed in `AGENTS.md`). It is deliberately **principles, not directions**: context is the
budget; decide load-bearing unknowns; share context then isolate writes (disjoint ownership
is what makes parallel writers safe); waves not a swarm; the brief is the product; one
worktree/branch/prompt/log per child; evidence in / evidence out; integration is a stage;
real-user and fresh-context adversarial review on the published artifact; release
discipline; close the loop (decisions, logs, housekeeping). A short Mechanics section records
only the harness-neutral how (non-interactive child sessions, prompt files outside the repo,
union-merged append-only logs, rebuilt generated files) with the Freehand invocation as an
example.

It is not for small or fast tasks: a one-file fix is done directly. Its principles synthesize
this session's workflow with external practice — Anthropic's orchestrator-workers pattern
and multi-agent research lessons (workers need objective, output format, boundaries, and
compress context back to the lead), Cognition's context-engineering principles ("share
context, actions carry implicit decisions" → parallel writes need a shared plan and, in
practice here, exclusive ownership), and LangChain/AWS notes on subagents as context-bloat
relief.

**Why.** The workflow produced v0.1.0–v0.3.1 across dozens of child sessions (design →
parallel implementation → integration → 6 persona tryouts → EGM review 6 → fix waves →
acceptance) and repeatedly turned multi-hour, multi-stream work into validated releases. It
should be reusable without re-deriving it, and the repo's own agent rules (ADRs, docs truth,
ledger) still apply to the merged result.

**Cost.** One more skill to keep honest (a pointer, not a duplicate of the change flow); the
principles are deliberately tool-agnostic so a different harness needs its own mechanics.

**Refs.** `.agents/skills/manager/SKILL.md`; `.claude/skills/manager`; `AGENTS.md`;
Anthropic orchestrator-workers (platform.claude.com/cookbook/patterns-agents-orchestrator-workers)
and multi-agent research system (anthropic.com/engineering/multi-agent-research-system);
Cognition "Don't Build Multi-Agents" and "Multi-Agents: What's Actually Working"
(cognition.com/blog); `docs/research/` (prior art notes).

**Tests.** None (documentation); the skill is reviewed by reading it against the workflow
above and the change flow's existing rules.

---

### D253. Public presentation: README rewrite, banner/social assets, design skill, repo metadata

*2026-12-26*

**Decision.** `README.md` is rewritten to ≤ 150 lines in the r5 outline: centred hero
`<picture>` (dark/light 1280×360 banner) + one-line pitch, 5–6 badges (CI, release,
Apache-2.0, Rust, downloads, Discussions), a nav line, a two-line one-liner, `## Install`
(one fenced one-liner + pointer to `docs/self-hosting.md` for the env flags),
`## 60-second quickstart` (four one-line steps), feature bullets / a short comparison
table, a "why local-first" section, an architecture line, and links to `docs/` — no
installer env vars, service internals or permission lists inline. Visual assets live
under `docs/assets/`: `banner/` holds the dark/light 1280×640 social source SVGs, the
rendered `banner-social.png` (dark, < 1 MB, the social-preview upload) and the
1280×360 `banner-readme.{dark,light}.{svg,png}` pair, with the OFL Inter fonts under
`docs/assets/fonts/` and the generator `scripts/render-banner.mjs` (`@resvg/resvg-js`
2.6.2, exact palette: bg `#0F1114`, card `#14161A`, border `#282C33`, text `#F4F6FA`,
body `#C9CFD9`, muted `#9AA1AD`, brand `#2463EB` / dark accent `#3C83F6`, light bg
`#FCFCFC`, light fg `#14181F`); an admin UI screenshot `docs/assets/admin-ui.png` is
retaken after the D252 rebuild. Repo metadata via `gh repo edit`: the 142-character
description, the final 20 topics (adding `ai-gateway`, `mcp-server`, `self-hosted`,
`developer-tools`), homepage; the social-preview upload stays a manual step (no API —
`Settings → Social preview`). The repo gains `.agents/skills/design/SKILL.md` (the
reusable design skill: README structure, banner spec, palette, asset pipeline,
checklist), symlinked at `.claude/skills/design` and listed in the `AGENTS.md` skills
table. `docs/keys-needed.md` stays the key-getting reference linked from the quickstart.

**Why.** The README was accurate but written for operators, not for someone deciding in
10 seconds whether to try it: no banner, no screenshot, badges scattered, install and
service details inline. The best OSS dev-tool READMEs lead with a visual hero, a
one-liner, a copy-paste install and a 60-second path, then link depth. The banner uses
AI/ML API's own palette and logo mark so the project reads as a sibling of aimlapi.com.
Research: `r5-readme` (§1–§5).

**Cost.** Binary PNGs committed to the repo (banner < 1 MB each, fonts ~1 MB) and a node
script to keep them reproducible; the social preview image and topics need a human /
`gh` credentials; a design skill to keep truthful when the brand changes.

**Refs.** `README.md`; `docs/assets/**`; `scripts/render-banner.mjs`;
`.agents/skills/design/SKILL.md`; `.claude/skills/design`; `AGENTS.md`;
research `v04/research/r5-readme/report.md`.

**Tests.** None automated beyond the repo's own gates: `wc -l README.md ≤ 150`, the
referenced assets exist and every PNG is < 1 MB (checked by the design skill
checklist); `scripts/render-banner.mjs` re-renders the committed PNGs byte-stable on
run; markdown links resolve.

---

### D259. Decision log is a tree of semantic cluster files with a generated index

*2026-12-27*

**Decision.** The decision log is a tree. Entries `D1`–`D258` live in 18 semantic cluster
files under `docs/decisions/NN-<topic>.md`; each entry keeps its `D<n>` ID permanently and
its heading becomes `### D<n>. <title>`, with the date line and body unchanged.
`docs/decisions.md` becomes a generated index — pointers and status only, never reasoning —
rendered by `scripts/gen-adr-index.py` between `<!-- BEGIN GENERATED -->` and
`<!-- END GENERATED -->` markers around a hand-written preamble. New decisions are appended
to the semantically appropriate cluster file with the next free `D<n>`; the index is
regenerated in the same change, and CI runs `scripts/gen-adr-index.py --check` and
`scripts/check-adr-refs.py --quiet`. `scripts/check-adr-refs.py` validates that every
`D<n>` reference resolves (except the documented holes `D163` and `D164`), that definitions
are unique, and that `superseded by D<n>` markers name an existing entry.

**Why.** A single 642 KB file is loaded whole for every decision lookup. The tree keeps the
index cheap (pointers and shape only) and opens only the owning cluster on demand; the
index is generated so it cannot drift from the entries. `D<n>` IDs remain permanent
addresses — never renumbered, never reused — so the existing references across docs, spec
and code stay valid; the cluster is a filing location only. Append-only semantics still
hold: an entry's body is never edited; a changed decision is superseded by a new entry, and
the old heading may carry a trailing `*(superseded by D<n> — reason)*` status note that the
index surfaces. The checker catches dangling references and stale indexes in CI.

**Cost.** Two Python scripts to maintain and a CI gate that fails on a stale index; links
to old `decisions.md#…` anchors would change (none exist in the repo); `git log --follow`
stops at the split (IDs are the stable address); cluster files need occasional rebalancing
when a topic outgrows the ~40 KB review band.

**Refs.** `scripts/gen-adr-index.py`; `scripts/check-adr-refs.py`; `docs/decisions/*.md`;
`docs/decisions.md`; `.github/workflows/ci.yml`; `AGENTS.md`; `.agents/skills/change/SKILL.md`;
`llms.txt`; `CONTRIBUTING.md`.

**Tests.** `python3 scripts/gen-adr-index.py --check`; `python3 scripts/check-adr-refs.py --quiet`;
`python3 -m py_compile scripts/gen-adr-index.py scripts/check-adr-refs.py`; migration check:
256 entries D1–D258 unique and bodies byte-identical to the pre-split log.

---

### D279. Design assets: README banner recomposed for GitHub width, AI/ML API mark as banner logo and favicon

*2026-12-27*

**Decision.** Rebuild the README banner at the same file set and dimensions (1280×360
README dark/light, 1280×640 social) but composed for ~888 px GitHub README display: larger
headline type, fewer/tighter chips, tighter safe area and vertical rhythm; the AI/ML API
mark (the `AppLogoMark` hexagon/graph glyph on the `#2463EB` tile) replaces the old logo
lockup in the banner and becomes `ui/public/favicon.svg` (with the existing
`ui/index.html` icon link). Brand tokens stay those of `ui/src/styles/tokens.css`
(`#2463EB`, dark/light palettes, Inter, contrast ≥ 4.5:1). `scripts/render-banner.mjs`
assertions and `.agents/skills/design/SKILL.md` recipe are updated to the new sizes/type
minimums; SVG and PNG are committed together and `node scripts/render-banner.mjs --check`
must exit 0. `docs/assets/admin-ui.png` is retaken after the UI changes (integration);
README claims/counts are finalized in the integration truth pass and README stays ≤ 150
lines.

**Why.** The previous README banner read thin and small at GitHub's rendered width and the
product now has a brand mark to stand on; keeping SVG/PNG co-committed with a check keeps
them current.

**Cost.** Three PNG pairs re-rendered; design skill wording changes; README hero edited by
the design stream while the rest stays integration-owned.

**Refs.** `docs/assets/banner/*.svg`, `scripts/render-banner.mjs`,
`.agents/skills/design/SKILL.md`, `ui/public/favicon.svg`, `ui/index.html`, `README.md`.

**Tests.** `node scripts/render-banner.mjs --check`; PNG dimensions/size inspection; favicon
render at 16/32 px.

---

### D309. v0.6 design truth pass: docs/spec/skills updated in the design commit, open questions Q92–Q95

*2026-12-27*

**Decision.** The v0.6 design commit (D290–D309) updates the docs and spec that would
otherwise lie about the full-catalog, OAuth and `atomic_mail` state in the same change:
`docs/architecture.md` (catalog model, caps/budgets, OAuth sync wake, `usd` cost,
paging), `docs/vision.md` (providers, full catalogs), `docs/plugins.md` (per-provider
catalog rows and counts, `atomic-mail` removed, snapshot v2/sync duration, OAuth wake),
`docs/usage.md` (provider lists, admin paging, long-sync note, OAuth), `docs/keys-needed.md`
(no `ATOMIC_MAIL_API_KEY`; `jobs` uses OAuth), `docs/self-hosting.md` (provider list,
timeouts defaults), `README.md` (provider table), `spec/data-shapes.md` (§1/§2/§3/§6/§9:
caps, budgets, `usd`-authoritative cost, `sort_price`, decision canonical usage, admin
paging, defaults), `spec/provider-contract.md` (16 KiB entry schema cap + tags caps, 64 MiB
descriptor cap, registry deps `atomic_mail_agentic`, contract stays 0.4.0),
`spec/glossary.md`, `spec/L2-components.md`, `spec/L4-tech.md`,
`spec/implementation-plan.md`, `spec/security.md`, `skills/atomic-router-plugins/SKILL.md`
and `skills/atomic-router-security/SKILL.md` (atomic-mail removal, jobs deps; bundled skills
stay ≤ 64 KiB), and `ui/src/lib/pluginHelp.ts` (in the UI stream).

`spec/open-questions.md` gets the new open rows and closes Q91:

- **Q92** — monid catalog growth (5,292 + ~82/3 days) vs `MAX_ENTRIES` 8,192 and the
  descriptor budget: keep all rows, prune `alternatives`/`offer` or raise the cap when the
  count passes ~7,000 (assumed default: keep all in v0.6, monitor).
- **Q93** — OpenRouter `:batch` rows (94 chat + 5 embedding + 4 STT-only, 108 batch rows
  total): v0.6 skips them from Model rows because `:batch` ids 404 on `/chat/completions`
  and the batch submit/poll flow is not in scope (assumed default: expose when the batch
  adapter exists).
- **Q94** — monid decision/TTS/STT as standardized `Model` rows: v0.6 keeps them as
  tool/media entries (vendor payloads; embeddings become 9 Model rows) — assumed default.
- **Q95** — fal text/LLM models as chat/decision `Model` rows: v0.6 exposes all 1,497 fal
  models as entries (no standardized wire; the OpenRouter passthrough is a non-streaming
  queue endpoint) — assumed default; revisit if a chat adapter is added.
- **Q91** answered: API-key `atomic-mail` removed in v0.6, only `atomic-mail-agentic`
  remains (D301); `[plugins] default` stays aimlapi only.

The design commit does not implement code; the implementation plan
(`v06/plans/plan.md`) assigns every stream, file ownership, the implementation ADR ranges (IDs 310–359;
reserved in the plan, not yet written), verification commands, live budget (≤ $0.25
total) and the acceptance checklist.

**Why.** D3/D51: docs and spec must be true in the same change; the design commit is where
the new names (full-catalog mapping, snapshot v2, 16 KiB schema cap, 45-min sync, OAuth
wake, `atomic_mail` removal, versions) first appear.

**Cost.** Several doc/spec rows rewritten; skills kept under the 64 KiB cap; Q92–Q95 open
for the next interview.

**Refs.** `docs/architecture.md`, `docs/vision.md`, `docs/plugins.md`, `docs/usage.md`,
`docs/keys-needed.md`, `docs/self-hosting.md`, `README.md`, `spec/*.md`, `skills/**`,
`spec/open-questions.md`.

**Tests.** `python3 scripts/gen-adr-index.py --check`, `python3 scripts/check-adr-refs.py
--quiet`; skills size check (`scripts/skills-budget` test / CI); docs-link anchor guard
(`ui` `docs.test.ts` when anchors move), `grep` checks for removed `atomic-mail`.

### D343. v0.6 docs truth pass: fal entries/exceptions, OAuth missing-setting wording, version-agnostic references

*2026-12-27*

**Decision.** Docs/spec updated in the same change: fal is 1,497 entries (0 Model rows) in
`docs/plugins.md`, `spec/L4-tech.md`, `spec/open-questions.md` Q85; fal schema/price
exceptions (1,465 own schemas / 32 generic `schema_unavailable`; 1,447 priced / 50
unpriced) stated in `docs/usage.md`, `docs/plugins.md`, `docs/keys-needed.md`; retired
curated count fixed to 7 generative entries with `fal_schema` kept; `docs/plugins.md`
OAuth paragraph now says a grantless oauth setting stays in `missing_settings` but does
not gate `sync()` (D300); `docs/usage.md` qualifies that only `atomic-mail-agentic`'s
keyless `sync()` is a no-op (others sync keyless against public lists); `registry.md`,
`docs/plugins.md` and `skills/add-a-plugin/SKILL.md` use version-agnostic wording instead
of v0.5.0-only references; admin op count is 40 everywhere.

**Why.** Real-user review must-fix 7–10: post-v0.6 readers saw wrong fal counts and stale
v0.5-only references that the release version bump does not touch.

**Refs.** D297, D300, D304, D325, D339, D340; `docs/{usage,plugins,keys-needed,registry}.md`,
`spec/*.md`, `skills/add-a-plugin/SKILL.md`, `llms.txt`, `README.md`.
