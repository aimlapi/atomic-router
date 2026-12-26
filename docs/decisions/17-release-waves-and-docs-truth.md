# Release waves, truth passes, and CI hardening

> Scope: release waves and hardening — truth passes, CI gates, integration, review fixes, and anti-slop gates.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D144. Dependabot hygiene: grouped bumps, Solid majors ignored, `ui/dist` rebuild workflow (issue #8)

*2026-12-24*

**Decision.**

- **PR triage.** Merged `#2` (`typescript` 5.9.3 → 7.1.2) and `#4` (`syn` 2.0.119 → 3.0.10,
  both green). Took `vite` 8.4.4 from `#5` on `main` together with the regenerated
  `ui/dist` (Vite 8 builds and typechecks but changes asset hashes). Closed `#3`
  (`solid-js` 2.0.6) and `#6` (`@solidjs/router` 2.0.1): independent majors cannot
  satisfy the peer graph (`solid-js@2` needs `@solidjs/router@2` and vice versa).
- **`.github/dependabot.yml`.** Group Cargo minor+patch (`cargo-minor-patch`) and npm `/ui`
  minor+patch (`ui-minor-patch`) into one PR each; ignore semver-major for `solid-js` and
  `@solidjs/router` until the Solid 2 migration is intentional.
- **`.github/workflows/dependabot-dist.yml`.** On Dependabot PRs touching
  `ui/package.json` or `ui/package-lock.json`, run `npm ci && npm run build && npm run
  typecheck`, commit `ui/dist` to the PR branch when it changed, and re-dispatch `ci.yml`
  on that branch (`gh workflow run ci.yml --ref <head_ref>`) because pushes made with
  `GITHUB_TOKEN` do not trigger workflow runs.
- **Contributor wording (issue #7 follow-up).** `CONTRIBUTING.md` says CI runs the Rust
  sequence above and then the UI checks; `.github/PULL_REQUEST_TEMPLATE.md` states the
  N/A convention (write N/A with a short reason when an item does not apply).

**Why.** Open Dependabot PRs could not become green without manual follow-up, and the
UI manifest bumps could not update the committed `ui/dist` themselves (issue #8); the
contributor docs overstated what CI runs and the PR template had no N/A rule.

**Cost.** Minor/patch UI bumps lose per-package PR granularity; the auto-rebuild workflow
needs `contents: write` + `actions: write` for Dependabot PRs and one extra CI run when
`ui/dist` changes; Solid 2 majors require a manual coordinated migration.

**Refs.** `.github/dependabot.yml`; `.github/workflows/dependabot-dist.yml`;
`.github/PULL_REQUEST_TEMPLATE.md`; `CONTRIBUTING.md`; `ui/package.json`;
`ui/package-lock.json`; `ui/dist`.

---

### D153. Documentation as bundled skills: four router skills, a size budget, README slimmed

*2026-12-24*

**Decision.** The user docs ship inside the binary as router-bundled skills (owner
`router`), served by the MCP Skills extension (`skills/list`, `skills/get`,
`resources/read`), so an agent connected to the router can read how to install, configure
and use it without the network or a repository checkout. Four bundled skills:

| skill | covers |
| --- | --- |
| `atomic-router` | what it is and enables; listeners; quickstart (data plane, MCP connect with the `Accept` header, `/v1/models`); models, tools, media, `search_tool`; skills; admin API/UI; budgets, costs and records; troubleshooting and error envelopes. |
| `atomic-router-plugins` | operator view: GitHub ids (`github:org/repo:tag:asset`) vs local `.wasm` dev; `[plugins] default`; dynamic catalogs, `sync`, `catalog_ttl_s`, sync time/errors, `admin_plugins_refresh`; dependencies and combo plugins; settings per plugin; removing with dependents (`force`); the three sync triggers. |
| `atomic-router-security` | caveats and risks: `/mcp` is any-key and exposes `admin_*`; loopback by default; secret settings, `reveal` gate, 0600 state; sandbox (wasm, `/data`, host allowlists, CPU/memory); what leaves the machine per plugin (Hirebase uploads of resume text/files; Jev receives resume + job text; Atomic Mail sends email; fal prompts; aimlapi/openrouter/monid requests); confirmation-before-send rule; budget and rate limits; unsigned plugins; links to `spec/security.md`. |
| `add-a-plugin` | authoring, contract `atomic-router:provider@0.2.0`: WIT world, `describe`/`install`/`sync`/`invoke`, the **dynamic-catalog best practice** (D147), dependencies + `call-plugin` (D148), payload envelopes, registered names, install/config, conformance kit, ship checklist. |

- **Budget.** Total embedded bundled-skill bytes ≤ 40 KiB (40,960 bytes), checked by a
  unit test in `crates/mcp/src/skills.rs`; today's two skills are 18.1 KiB, the target is
  ~30–36 KiB. Each skill stays one `SKILL.md` (no extra files); frontmatter `name` +
  `description` unchanged in shape; `skills/list` returns 4 skills; the MCP `instructions`
  and the default system prompt (D129) name all four plus `search_tool` and the skills
  URIs.
- **Plugin skills stay plugin-owned.** `jobs` moves to the `jobs` combo plugin (D151);
  the Hirebase plugin's skill is renamed `hirebase` (tool reference + meters/costs);
  `monid` and the new `atomic-mail` stay with their plugins. No two owners share a skill
  name, so every short `skill://<skill>/SKILL.md` URI is unambiguous.
- **README slims, it does not vanish.** Keep: the pitch, the one-liner install, a 60-second
  quickstart, the 8-plugin table (name, what it does, key setting, dynamic catalog),
  architecture-at-a-glance pointers, contributing/license. Move into `atomic-router`
  (usage, MCP details, keys/settings how-to, costs/records), `atomic-router-plugins`
  (install/update/remove, catalogs, dependencies, local dev), `atomic-router-security`
  (caveats/risks/data flows). README links each bundled skill by `skill://router/<name>/SKILL.md`.
  `llms.txt` lists the four skills. The full spec/ADR links stay in `docs/` and README.
- **Offline and versioned.** Skills are embedded (`include_str!`), so they match the binary
  version and work without GitHub; docs that must not go stale (WIT, SQLite DDL, admin
  ops) live in the repo under `docs/`/`spec/`, which the skills link to, while the skills
  carry the operational how-to.

**Why.** The person asked for docs reachable from the router itself and for the
dynamic-catalog rule to be the plugin-creation best practice. Bundling them as skills
reaches every agent that connects over MCP, needs no hosting, and keeps the README from
carrying details that change per release (D147/D148/D149 changes).

**Cost.** ~30–40 KiB embedded in the binary; four skills to keep true with each change
(they are part of the docs-truth rule); the `instructions`/system-prompt strings change
(tests updated); `add-a-plugin` grows with the 0.2.0 contract; skill content is English
only.

**Refs.** D41, D47, D65, D104, D129, D137, D147, D148, D151, D152; `skills/*/SKILL.md`;
`crates/mcp/src/skills.rs`; `crates/mcp/src/server.rs`; `README.md`; `llms.txt`;
`spec/L3-flows/mcp-skills.md`; `spec/data-shapes.md` §7.

**Tests.** `skills.rs`: bundled count 4, URIs/frontmatter, total byte budget ≤ 40 KiB,
unique skill names across bundled + fixture plugin skills; `skills/list` MCP response
includes the four; `instructions` contains all four names and `search_tool`; default
system prompt mentions the four skills (or the overview skill + search_tool).

---

### D175. Four bundled router skills embedded: MCP instructions and default system prompt (Stream 9 of D153)

*2026-12-24*

**Decision.** `crates/mcp/src/skills.rs` embeds the four router-bundled `SKILL.md` files
under owner `router` (not `skills` rows, D104): `atomic-router`,
`atomic-router-plugins`, `atomic-router-security` and `add-a-plugin` — 32,856 bytes total
(≤ 40 KiB, asserted by unit test), four unique frontmatter names, URIs
`skill://router/<name>/SKILL.md`. The MCP `instructions` (`crates/mcp/src/server.rs`) name
the four skills and `search_tool`; the default system prompt
(`crates/config/src/schema.rs::default_system_prompt_text`, 388 chars ≤ the 400-char test)
names all four, the `skill://router/<name>/SKILL.md` URI shape and `search_tool`.
Integration tests `p4_mcp_skills` and `p6_bundled_skills` now expect 5 skills/5 resources
(the four bundled plus the fixture plugin skill) and read the two new bundled skills over
MCP (`resources/read`).

Content drift fixed in the same change: `skills/atomic-router/SKILL.md`'s plugin-skill URI
example now uses the renamed `hirebase` skill (`skill://local_atomic_router_provider_hirebase/hirebase/SKILL.md`);
`skills/atomic-router-plugins/SKILL.md` and `skills/add-a-plugin/SKILL.md` say sixteen
static Hirebase tools (D172), not fifteen.

**Why.** D153's four-skill budget and prompt/instructions mention is the last piece of the
design that lived only in the docs; embedding the files makes `skills/list` return the
four guides every connection sees.

**Refs.** D41, D47, D104, D153, D172; `crates/mcp/src/{skills,server}.rs`;
`crates/config/src/schema.rs`; `skills/*/SKILL.md`; `spec/data-shapes.md` §7.

**Tests.** `cargo test -p atomic-router-mcp -p atomic-router-config --lib` (bundled count 4,
URIs, unique names, ≤ 40 KiB; default prompt names the four + `search_tool`);
`cargo test -p atomic-router --test p4_mcp_admin --test p6_lifecycle`.

---

### D176. Final truth pass: ADR bounds, ledger references, conformance network coverage and store test cleanup (Stream 9)

*2026-12-24*

**Decision.** Closing documentation pass over the merged tree: ADR upper bounds in
`docs/architecture.md`, `docs/vision.md`, `README.md` and `llms.txt` move to D1–D178 and
`spec/data-shapes.md` to D79–D178; `spec/implementation-plan.md`'s header records the
implementation streams (D154–D174) and final integration (D175–D178); stale "closed
(Q1–Q80)" ledger wording in `docs/vision.md`, `spec/README.md` and `AGENTS.md` becomes
Q1–Q87 answered; `spec/implementation-plan.md`'s conformance note matches the test
(eight shipped plugin wasms, `run_with_dependencies` with the `jobs` dependency map).
`crates/conformance/tests/run_network_plugins.rs` now runs the kit over all eight shipped
provider wasms (adds `atomic-mail`, `jev`, `jobs` to the previous five) with the jobs
dependency map. `crates/store/src/plugins.rs` tests drop the unused
`AtomicU64`/`Ordering` imports and dead `COUNTER` static so `clippy -D warnings` is green.
No provider behavior changed.

**Why.** After nine parallel streams, the docs' bounds and the conformance test's plugin
list were the remaining cross-stream drift; the gate must run on the same inputs it
describes.

**Refs.** D147–D174; `docs/{architecture,vision,decisions}.md`; `spec/{data-shapes,implementation-plan,README}.md`;
`AGENTS.md`; `README.md`; `llms.txt`; `crates/store/src/plugins.rs`;
`crates/conformance/tests/run_network_plugins.rs`; `skills/*/SKILL.md`.

**Tests.** The full sequence in D177.

---

### D177. Final integration gate: full verification sequence green (Stream 9)

*2026-12-24*

**Result.** From this tree (base `d76ed6a` plus D175–D178 commits):
`cargo fmt --check` clean; `cargo clippy --workspace <11 guest exclusions> -- -D warnings`
clean; `cargo check --workspace --all-targets <exclusions>` clean; all ten
`wasm32-wasip2` release builds succeeded — `atomic_router_test_plugin.wasm` 279,535 B,
`atomic_router_test_dep_plugin.wasm` 206,206 B, `atomic_router_provider_aimlapi.wasm`
861,134 B, `_openrouter.wasm` 494,168 B, `_fal.wasm` 542,019 B, `_monid.wasm` 501,696 B,
`_hirebase.wasm` 909,631 B, `_atomic_mail.wasm` 431,008 B, `_jev.wasm` 392,837 B,
`_jobs.wasm` 895,834 B.

Provider host unit tests (7 lines): openrouter 23, fal 24, monid 33, hirebase 29,
atomic-mail 25, jev 19, jobs 25 — 178 passed, 0 failed. Workspace tests (host crates):
283 passed, 0 failed across 51 test binaries (p0 6, p1 11, p2 14, p3 17, p4 14, p5 19,
p6 5, p7_system_prompt 9, p7_admin_ui 5, p8 14, p9 7, p10 4, p11 7, p12 8, p13 9,
workspace_deps 1, plus unit tests and the conformance crate's two integration tests).
`cargo test -p atomic-router-conformance`: 5 unit + `run_network_plugins` 1 (all eight
shipped wasms, ~19 s) + `run_test_plugin` 1 = 7 passed, 0 failed. UI:
`cd ui && npm ci && npm run build && npm run typecheck` clean; `ui/dist` rebuilt
byte-identically to the committed output (no diff).

**Why.** The acceptance gate for the public tag: every command in AGENTS.md is the
sequence in `spec/implementation-plan.md`, run in order from the merged tree.

**Refs.** `spec/implementation-plan.md` "Verification commands"; `AGENTS.md`.

---

### D178. Live smoke on the v0.1.0 default plugin list (Stream 9)

*2026-12-24*

**Result.** Router built from this tree (`target/release/atomic-router`), temporary managed
dir/database, loopback ports 19787/19788/19789, `catalog_check_interval_s = 0`,
`ATOMIC_ROUTER_GITHUB_BASE_URL=http://127.0.0.1:18990` pointing at a loopback release stub
serving `/aimlapi/atomic-router/releases/download/v0.1.0/<asset>` from
`target/wasm32-wasip2/release`, `[plugins] default` = the eight GitHub ids at `v0.1.0`
(D152) — no real GitHub tag exists yet.

- **Boot:** 8 asset fetches; `admin_plugins_list` → 8 `active`, contract
  `atomic-router:provider@0.2.0`; `catalog_ttl_s` 86400 for aimlapi, openrouter, fal,
  monid, atomic-mail, jev and 0 for hirebase and jobs; jobs declares three dependencies
  (`hirebase`, `atomic-mail`, `jev`), `missing_dependencies: []`, `sync_error: null`.
- **Keys + dynamic catalogs** (`admin_settings_set` with dev-vault keys, then
  `admin_plugins_refresh`; all free read-only listing syncs, `status = active`,
  `sync_error = null`): atomic-mail 0.89 s → 14 `mail_*` entries; jev 0.44 s → 5 models
  (2 aliases + 3 versioned ids); aimlapi 2.67 s → 448 models + 987 entries (8 static +
  979 `aimlapi_tools_*`); openrouter 0.83 s → 532 models (489 chat + 43 embedding); fal
  39.66 s → 1,504 entries (8 curated + `fal_schema` + 1,495 dynamic; the live list grew
  by 2 endpoints since D157's 1,493); monid 110.5 s → 5,210 entries (8 static + 5,202
  dynamic). Total catalog: **985 models** (chat 852, embedding 58, audio_tts 24,
  audio_stt 24, decision 17, realtime 10) and **7,737 tool/media entries** (aimlapi 987,
  monid 5,210, fal 1,504, hirebase 16, atomic-mail 14, jobs 6; kinds tool 6,228 / media
  1,509).
- **MCP:** `initialize` instructions name the four bundled skills and `search_tool`;
  `skills/list` → **8 skills**: the four router-bundled (`skill://router/atomic-router`,
  `atomic-router-plugins`, `atomic-router-security`, `add-a-plugin`) plus plugin-owned
  `atomic-mail`, `hirebase`, `jobs`, `monid`; `search_tool` finds the six `jobs_*` tools.
- **Calls:** `jobs_profile {"action":"get"}` → ok, empty skeleton, 15 missing fields,
  `next_question` "What is your full name?", record `01a2a94a-a94b-73e4-a98d-d1f700d34c78`,
  cost **$0.00**. Jev noul: `POST /v1/decisions` with model `jev-latest`, one `noul`
  question `must_smoke_1` → `{"answers":[{"noul":0.98,"question_id":"must_smoke_1",
  "type":"noul"}],"usage":{"input_tokens":352,"output_tokens":24,"cached_input_tokens":0,
  "measures":{"requests":1}}}`, record `01a2a94a-a9f4-7059-9e29-4b735b12d83a`,
  `cost_usd = 0.000014784` ($0.042/M × 352 input tokens; < $0.001). Atomic Mail self-send:
  `mail_send_email` to `test-agent@atomicmail.ai`, subject "atomic-router v0.1.0 final
  smoke" → `{"status":"sent","message_id":"Mdf77575dd2d6a4a71c0fdc15","to":
  ["test-agent@atomicmail.ai"]}`, record `01a2a94b-1b05-7395-b4c9-f43a047c0ed2`, cost
  **$0.00** (1 of the 100/day quota). Optional Hirebase upload: `hirebase_embed_resume
  {"text": …}` → MCP `isError: true`, `{"error":{"code":"limit_exceeded","message":
  "You've reached your plan's included usage of 0 for this period. Upgrade at
  /v2/billing/portal to continue."}}` (the Free plan includes 0 resume embeds, D151);
  record `01a2a94b-343f-7516-a2c7-4195d3f8d24f`, status `error`, cost **$0.00**.
- **Live spend: $0.000014784 total.** Records summary: 4 requests, tokens_in 352,
  tokens_out 24, `cost_usd = 0.000014784`; by plugin: jobs 1/$0, jev 1/$0.000014784,
  atomic-mail 1/$0, hirebase 1/$0. Router and stub stopped afterwards.

**What still blocks the public tag** (manager actions): flip `aimlapi/atomic-router` from
private to public; run the release workflow so the `v0.1.0` assets exist (8 wasms, 3
binaries, `install.sh`, `SHA256SUMS`); commit/tag `v0.1.0` and push; then run the real
one-liner `curl … install.sh | sh` acceptance against the public release (not runnable at
this tree because no tag or public release exists yet).

**Refs.** D147–D153, D154–D174; `config/default.toml`; `crates/provider-*`; `skills/*/SKILL.md`.

**Tests.** Live smoke (never in CI); the hermetic versions are `p11_dynamic_catalogs`,
`p12_dependencies`, `p13_distribution` and the conformance network-plugin test (D177).

---

### D193. README slimming, user-docs consolidation and bundled-skills refresh (budget held at 40 KiB)

*2026-12-25*

**Context.** The README had grown to 320 lines with large tables (asset tables, a media
table, curl examples, architecture tables) and did not load comfortably on a phone. The
user-facing "how do I / how does it work / what are the risks" material was spread
between the README and the bundled skills, and the skills still described the pre-fix
behaviour (no service mode, no port fallback, no connect, old sync triggers, old alias
wording). The D153 byte budget for the four embedded router skills is 40 KiB.

**Decision.**
- `README.md` is a landing page (about 100 lines / 6 KB): one-paragraph pitch, install
  one-liner, 60-second quickstart (service status/logs → admin UI Connect page → agent
  data/MCP URLs and the `atomic-router-local` key rule → provider key + auto-sync),
  compact eight-plugin one-line list, four bundled skill URIs, doc pointers, contributing
  and license. No wide tables.
- User-side detail moves to `docs/usage.md` (listeners/URLs, connect and client key
  rule, standardized surfaces and request examples, aliases/fallback/failover, MCP tools
  and media, fal entries and `/v1/images/generations`, plugins/keys, admin UI and 20 admin
  ops, records/costs/budgets, architecture at a glance, caveats and risks) and
  `docs/plugins.md` (eight shipped plugins, install/update/remove, settings/sync states,
  dynamic catalogs and triggers, dependencies/combo plugins, writing a plugin, caveats).
  `docs/self-hosting.md` gains service mode, ports/fallback/readiness/overrides, connect,
  logs and uninstall; `docs/keys-needed.md` gets the auto-sync note and rounded catalog
  counts; `llms.txt` is a short four-skills + docs/spec index.
- Bundled skills are updated to D180–D192 behaviour: `atomic-router` (install progress +
  service auto-start, service commands/log path, busy-port fallback/readiness line/
  CLI overrides/`--help`, `connect` CLI + Connect page + client key rule, provider key
  setting and auto-sync/`missing_settings`, alias chain merge/shadowing, 20 admin ops
  incl. `admin_connect_info`, costs/records), `atomic-router-plugins` (keyless no-op
  stays due, `missing_settings`, setting change wakes the loop, Sync now, counts),
  `atomic-router-security` (client key/data_tokens rule, 20 admin tools, service logs),
  `add-a-plugin` (sync triggers and `Plugin` fields; contract unchanged by D180–D192).
- The four skills total 40,281 bytes — inside the existing 40 KiB (40,960 B) budget, so
  the cap and its test stay unchanged (no 48 KiB bump needed).

**Why.** A phone-friendly README with the docs/skills carrying depth keeps the front page
loadable while every user-side "how / what / caveats / risks" question still has one
canonical place.

**Refs.** D153, D180–D192; `README.md`; `docs/usage.md`; `docs/plugins.md`;
`docs/self-hosting.md`; `docs/keys-needed.md`; `llms.txt`; `skills/*/SKILL.md`;
`crates/mcp/src/skills.rs` (`bundled_skills_are_embedded_under_router`).

**Tests.** `cargo test -p atomic-router-mcp --lib` (skills count/URI/size); markdown link
check of README/docs/llms.txt; `wc -l -c README.md` (103 lines / 6,338 B).

---

### D194. v0.2.0 release prep: workspace version 0.2.0 and `[plugins] default` ids at v0.2.0

*2026-12-25*

**Decision.** Bump the workspace package version to `0.2.0`
(`Cargo.toml`, with `Cargo.lock` updated by cargo) and point the eight `[plugins]
default` GitHub ids at the `v0.2.0` tag in `config/default.toml` and the embedded
`PluginsConfig::default()` in `crates/config/src/schema.rs`; the config test
`default_plugin_list_is_the_eight_shipped_github_ids` and the spec default-config block
(`spec/data-shapes.md` §2) move to `v0.2.0`. `ui/package.json` and
`ui/package-lock.json` move to `0.2.0` too (`ui/dist` is unchanged by the version). The `p13_distribution` fake binary fixture
prints `atomic-router 0.2.0` to match. `install.sh` is unchanged (it installs the latest
release or `ATOMIC_ROUTER_VERSION`); README install examples stay tagless. Release
preconditions: tag `v0.2.0` and let the release workflow publish the 8 wasms, 3 binaries,
`install.sh` and `SHA256SUMS`; a first boot on an older config keeps its own
`[plugins] default` ids, and a fresh install resolves the `v0.2.0` ids once the tag
exists.

**Why.** The fix streams D180–D192 change default behaviour (port fallback, service,
connect, sync states, alias chain merge, pre-failover stream errors), so the shipped
binary and the plugin ids users install by default move to the `v0.2.0` release together.

**Refs.** D152, D158, D179; `Cargo.toml`; `Cargo.lock`; `config/default.toml`;
`crates/config/src/schema.rs`; `crates/atomic-router/tests/p13_distribution.rs`;
`spec/data-shapes.md` §2.

**Tests.** `cargo test -p atomic-router-config --lib`;
`cargo test -p atomic-router --test p13_distribution`; the AGENTS.md verification
sequence (fmt, clippy, check, wasm builds, workspace tests, conformance) and
`cd ui && npm ci && npm run typecheck`.

---

### D195. Docs and spec brought to D180–D192 truth; ADR bounds to D1–D195

*2026-12-25*

**Decision.** Update the living docs/spec where D180–D192 changed truth (old ADRs stay
untouched): `docs/architecture.md` (bind fallback/readiness/CLI overrides, service mode,
`connect`, sync triggers and `missing_settings`/counts, `admin_connect_info`/Connect page,
CLI scope, clap flags, ADR bound D1–D195, ledger Q1–Q87), `docs/vision.md` (port
fallback/service/connect, alias chain merge, bound D1–D195), `spec/data-shapes.md`
(bound D79–D195, default ids `v0.2.0`), `spec/implementation-plan.md` (stream D187–D195
history), `spec/L1-containers.md` (busy-port fallback, CLI-only process management, logs
dir, client key sample), `spec/L2-components.md` (alias chain merge, settings wake,
connect info, sync fields), `spec/L3-flows/mcp-admin.md` (20 admin ops), `spec/L3-flows/
provider-load.md` (keyless no-op, setting-change wake), `spec/security.md` (sample key,
service log location), and `spec/open-questions.md` (state 2026-12-25: no new gaps, skill
budget held). Headers carry the latest ADR (`D1–D195` / `D79–D195`).

**Why.** The fixes changed observable behaviour and the op count; leaving the headers at
`D1–D178`/`D79–D192` or the flow lists at 19 ops would make the spec lie.

**Refs.** D51, D180–D192; `docs/architecture.md`; `docs/vision.md`; `spec/*.md`.

**Tests.** `grep` for stale `19 admin`, `v0.1.0` default ids and `D1–D178`/`D79–D192`
headers; full AGENTS.md verification sequence.

---

### D212. Docs, spec and skills truth pass for D196–D210; bundled-skills cap raised to 48 KiB

*2026-12-25*

**Decision.** All user docs, spec, bundled skills and plugin skills are brought to the
merged D196–D210 behavior and v0.2.1 state: `README.md` (≤ ~120 lines, points at connect
live URLs, service, key rule, a qualified media example, jobs, backups), `docs/usage.md`,
`docs/plugins.md`, `docs/self-hosting.md` (LAN sample with MCP bound + `require_token`,
service hardening, `run.json`, backup set + self-heal, permissions, curl|sh caveat,
`[system_prompt] mcp_url`, `retention_days` × `budget_period = "total"`),
`docs/keys-needed.md`, `llms.txt`, `SECURITY.md` (0.2.x, 20 admin tools, permissions,
trust model, token scope, LAN MCP admin note); spec (`data-shapes.md`, `security.md`,
`implementation-plan.md`, `glossary.md`, L0–L4/flows, `open-questions.md` state);
the four bundled skills (`atomic-router`, `atomic-router-plugins`,
`atomic-router-security`, `add-a-plugin`) and the plugin skills where behavior changed.
The bundled-skills byte budget in `crates/mcp/src/skills.rs` (D153) is raised from 40 KiB
to **48 KiB** (49,152 bytes); the four skills stay at or below it and lean. ADR bound
headers are set to D1–D213 (D211–D213 appended by this stream).

**Why.** D196–D210 were recorded only in ADRs (plus partial spec drifts); the user docs
and skills still described v0.2.0 behavior (any-key MCP, alias without `/`, `merge_max =
64`, `GET /mcp` stream, single-label launchd, 0644 state, no `run.json`, no `require_token`
or `mcp_requires_token`), and the new `require_token` + tryout fixes no longer fit in
40 KiB without gutting the coverage.

**Cost.** Bundled skills prompt/list bytes rise at most 8 KiB (48 KiB cap); docs stay
hand-maintained against the ADR log and drift on new behavior unless updated in the same
change.

**Refs.** D153, D193, D195, D196–D210, D211; `README.md`, `docs/{usage,plugins,self-hosting,keys-needed}.md`,
`llms.txt`, `SECURITY.md`, `skills/*/SKILL.md`, `crates/provider-*/SKILL.md`,
`spec/*.md`, `spec/L3-flows/*.md`, `crates/mcp/src/skills.rs`.

**Tests.** `mcp::skills::tests::...` budget assertion (≤ 48 KiB);
`p7_admin_ui` bundle strings; `cargo test --workspace` (docs-bearing tests such as
`p13_distribution` bundled-skills count).

---

### D213. v0.2.1 release prep: workspace/UI version 0.2.1 and `[plugins] default` ids at `v0.2.1`

*2026-12-25*

**Decision.** Workspace version `0.2.1` (`Cargo.toml`, `Cargo.lock` refreshed);
`[plugins] default` GitHub ids use tag `v0.2.1` in `config/default.toml`,
`PluginsConfig::default()`, the config default tests and the `spec/data-shapes.md` §2
default block; `ui/package.json` + `ui/package-lock.json` at `0.2.1` (SPA `ui/dist`
rebuilt for the D211 Connect note); `p13_distribution` fixture ids/outputs and the
`run.json` version fixtures in `p14_service`/`p17_ops`/`runinfo` tests updated to
`0.2.1` (no stale `0.2.0` assertions; the WIT contract stays `0.2.0`). No push, no tag.

**Why.** Release prep for v0.2.1 after the tryout-fix streams D196–D210 and D211.

**Cost.** A fresh install fetches assets from the `v0.2.1` release (the release must be
cut with those assets); existing installs unaffected until reinstall.

**Refs.** D194 (v0.2.0 prep), D147; `Cargo.toml`, `config/default.toml`,
`crates/config/src/schema.rs`, `ui/package.json`, `spec/data-shapes.md`;
`p13_distribution`, `p14_service`, `p17_ops`.

**Tests.** `config::schema` default plugin-id tests, `p13_distribution`,
full AGENTS verification sequence + conformance + `cd ui && npm ci && npm run build && npm
run typecheck`.

---

### D235. CI and release hardening: aimlapi tests, all-targets clippy, release gate

*2026-12-25*

**Decision.** The verification sequence (AGENTS.md, CONTRIBUTING.md,
`spec/implementation-plan.md`, `.github/workflows/ci.yml`) adds
`cargo test -p atomic-router-provider-aimlapi --lib`; clippy runs with `--all-targets` and
a second step lints the ten wasm guest crates on the host target
(`cargo clippy -p … --all-targets -- -D warnings`). The duplicate conformance step in CI
is removed (the crate is a workspace member). The release workflow gains a `version` job
(tag = `v[workspace.package] version` = `ui/package.json` version = `[plugins] default`
tag), `timeout-minutes` on every job, top-level `contents: read` with `contents: write`
only on the `release` job, and release jobs `needs: version`. A weekly `advisories.yml`
runs `cargo audit` and `npm audit --omit=dev`. `p13_release_version_consistency` tests the
version/tag agreement in-tree. Fixed the three existing clippy lints
(`telemetry/src/writer.rs`, `provider-atomic-mail/src/mcp.rs`, `test-plugin/src/lib.rs`).

**Why.** `provider-aimlapi`'s unit tests never ran in CI; `--all-targets` and guest crates
escaped clippy; a tag could ship a binary whose version and default plugin ids disagreed;
the workflow token was write-wide with no timeouts; no advisory scan existed.

**Cost.** CI runs ~46 more provider tests and clippy on ten more targets; the tag check
fails a release whose versions diverge.

**Refs.** D75, D106, D152, D153, D194, D212, D213; `.github/workflows/{ci,release,advisories}.yml`,
`AGENTS.md`, `CONTRIBUTING.md`, `spec/implementation-plan.md`,
`crates/atomic-router/tests/p13_distribution.rs`, `crates/telemetry/src/writer.rs`,
`crates/provider-atomic-mail/src/mcp.rs`, `crates/test-plugin/src/lib.rs`.

**Tests.** `cargo test -p atomic-router-provider-aimlapi --lib` (46 tests),
`p13_release_version_consistency`, `cargo clippy --all-targets` on the workspace and guest
crates.

---

### D236. Unused deps removed; workspace metadata and thin-LTO release profile

*2026-12-25*

**Decision.** Drop `serde` and `switchyard-protocol` from `atomic-router-translation` and
`tracing` from `atomic-router-ingress`; drop the now-unused `switchyard-protocol` entry
from `[workspace.dependencies]`; set `unused_workspace_dependencies = "warn"`. Add
`description`, `repository`, `homepage`, `rust-version = "1.100"` to `[workspace.package]`
(inherited by the `atomic-router` binary) and `[profile.release] lto = "thin"`. `.gitignore`
drops the dead `!.env.example` negation and ignores `.idea/`, `.vscode/`, `*.profraw`,
`lcov.info` and `/coverage/`.

**Why.** The three per-crate deps were unreferenced; `cargo metadata` saw blank package
metadata; the default release profile left size on the table; housekeeping needed
coverage/editor ignores.

**Cost.** Slightly longer release builds (thin LTO); `Cargo.lock` refreshed.

**Refs.** D75, D106; `Cargo.toml`, `crates/atomic-router/Cargo.toml`,
`crates/{translation,ingress}/Cargo.toml`, `.gitignore`; the unused `proc-macro2` workspace
entry is removed too.

**Tests.** `cargo check --workspace --all-targets`, `cargo test --workspace` (dep tree
unchanged).

---

### D242. v0.3.0 prep and the three v0.2.1 acceptance lows

*2026-12-25*

**Decision.**
- `atomic-router service status` / `service install` are best-effort when the config is
  syntactically invalid: `bootstrap::load` errors are caught in `service::run`, a
  `warning: config error: …` is printed to stderr, the config path resolves like the
  router's (`--config` or `~/.atomic-router/config.toml`) and the managed dir falls back
  to `$HOME/.atomic-router`, then `status` still prints installed/loaded/running, live
  addresses or crash-loop note + log tail, and `install` still writes the unit. Other
  service actions still return the config error.
- `admin_plugins_refresh` resolves short plugin references through `resolve_plugin_ref`
  like the other plugin ops: `/plugins/fal/refresh` works; an unknown ref is 404
  `not_found` with `details.candidates`, an ambiguous ref 409 `conflict`.
- `search_tool` (`Db::search_entries_fts`) weights `bm25` with name/tags at 8×
  description (`bm25(entries_fts, 1.0, 8.0, 1.0, 8.0, 0.2)` for `mcp_name, name,
  description, tags, schema_text`) and uses prefix phrases only for tokens ≥ 4 chars
  (shorter tokens are exact phrases, so `cat` no longer matches `catalog`/`category`).
  Priced-first ordering, OR terms, the zero-result hint, and `mcp_name`/`sort_price`
  tie-breaks stay.
- Version v0.3.0: workspace `Cargo.toml` + `Cargo.lock`, `ui/package.json` +
  `ui/package-lock.json`, `config/default.toml` `[plugins] default` ids (`v0.3.0`),
  `PluginsConfig::default()` and its config tests, `p13_distribution` fixtures (version
  output, run.json, installer assertions), `runinfo` unit fixture, and the
  `spec/data-shapes.md` default block. The WIT contract stays `0.2.0`.

**Why.** The v0.2.1 acceptance run (10/10 pass) left three low-severity defects, and the
next release is v0.3.0 after D215–D241.

**Cost.** `status`/`install` can succeed with a broken config (the router then logs the
config error); `search_tool` is slightly less forgiving for 2–3 char tokens; plugins must
be fetched from the `v0.3.0` release assets on a fresh boot.

**Refs.** `crates/atomic-router/src/service.rs`, `crates/control/src/plugins.rs`,
`crates/store/src/catalog.rs`, `crates/config/src/schema.rs`, `config/default.toml`,
`ui/package.json`, `Cargo.toml`, `spec/data-shapes.md`; acceptance report
`~/.freehand/atomic-router-work/accept-v0.2.1/report.md` defects 1–3.

**Tests.** `p17_service_status_and_install_tolerate_an_invalid_config`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim` /
`p14_linux_service_install_status_uninstall_with_systemctl_shim` (invalid-config cases),
`p1_admin_plugins_refresh` (candidates + slug refresh),
`p18_admin_plugin_short_refs_and_empty_body_content_type` (refresh short refs),
`p11_search_tool_boosts_name_tags_and_exact_short_tokens`,
`store::catalog::tests::search_boosts_name_tags_and_matches_short_tokens_exactly`.

---

### D243. Verification-gate drift repair, CI coverage job and docs/spec/skills truth pass

*2026-12-25*

**Decision.**
- Merge drift fixed: `host_api_limits` initializes the D224 `HostState.cpu_remaining`
  field; `p11_dynamic_catalogs` uses a `tokio::sync::Mutex` for its env lock (no guard
  held across `.await`); the `host_api_limits` redirect assertions match D228's manual
  redirect re-check (`redirect target is not in the plugin's allowlist`, `too many
  redirects` instead of reqwest's `error following redirect`).
- `.github/workflows/ci.yml` gains a `coverage` job (same excludes and ten wasm builds,
  `taiki-e/install-action@cargo-llvm-cov`, `scripts/coverage.sh --summary-only`).
- Docs/spec/skills truth pass for D215–D241: `README.md` (123 lines), `docs/usage.md`,
  `docs/plugins.md`, `docs/self-hosting.md`, `docs/keys-needed.md`, `SECURITY.md`
  (0.3.x, hosted-tool cap, error sanitization, scheme-aware hosts, fail-closed admin
  token, confirmation binding), `llms.txt` (ADR bound D1–D244 + coverage script), the
  four bundled skills (51,875 B ≤ 64 KiB), `docs/architecture.md` / `docs/vision.md`,
  and `spec/*` (ADR bound D1–D244, manifest for `p19`–`p21`,
  `provider-host/tests/host_api_limits.rs`, `translation/tests/decode_goldens.rs`,
  `conformance/tests/cli.rs`, `ui/vitest.config.ts`, `scripts/coverage.sh`;
  implementation-plan test list and verification order aligned with AGENTS.md;
  `spec/security.md` header). `AGENTS.md` and `CONTRIBUTING.md` add `npm run test` and
  the coverage script.

**Why.** The three merged EGM streams left spec/docs behind D215–D241 and two test
targets failed under `--all-targets` clippy / the workspace suite.

**Cost.** CI has a second (coverage) job; no runtime change.

**Refs.** `.github/workflows/ci.yml`, `scripts/coverage.sh`, `README.md`, `SECURITY.md`,
`AGENTS.md`, `CONTRIBUTING.md`, `docs/*.md`, `spec/*.md`, `skills/*/SKILL.md`,
`crates/provider-host/tests/host_api_limits.rs`,
`crates/atomic-router/tests/p11_dynamic_catalogs.rs`.

**Tests.** Full host verification sequence green (D244).

---

### D244. v0.3.0 verification gate

*2026-12-25*

**Decision.** Record the v0.3.0 gate run on this tree (no tag, no push): `cargo fmt
--check`; host `cargo clippy --workspace <11 excludes> -- -D warnings` and `--all-targets
-D warnings`; guest-clippy (ten wasm crates, `--all-targets`); `cargo check --workspace
--all-targets <excludes>`; all ten wasm builds; the eight provider `--lib` suites (240
tests: aimlapi 46, openrouter 26, fal 28, monid 36, hirebase 29, atomic-mail 25, jev 20,
jobs 30); the host workspace suite (394 passed, 0 failed, 62 test binaries) and
`cargo test -p atomic-router-conformance` (10 passed: 5 unit, 3 CLI, 1 test-plugin, 1
network); `cd ui && npm ci && npm run build && npm run typecheck && npm test` (6 passed);
`shellcheck install.sh`; `bash -n scripts/coverage.sh`; `cargo run -p atomic-router --
--help` and `--version` (0.3.0). `target/` is kept for the next verification.

**Why.** Release-gate evidence for v0.3.0; the D241 coverage script is wired into CI and
syntax-checked locally, its full instrumented run is left to the CI coverage job.

**Cost.** None.

**Refs.** `spec/implementation-plan.md` "Verification commands", D242, D243.

---

### D254. Anti-slop gates: dependency-cruiser, knip, jscpd, cargo-machete, cargo-deny; CI wiring; Dependabot policy including PR #20 and the Solid 2 note

*2026-12-26*

**Decision.** Four blocking gates in the existing CI `verify` job, all fast (≈ 6 s
total): **TS/JS** devDependencies `dependency-cruiser@17.4.3`, `knip@6.58.0`,
`jscpd@5.4.4` in `ui/package.json` with scripts `arch`, `arch:json`, `knip`, `knip:all`,
`dup`, `check:arch` and configs `ui/.dependency-cruiser.mjs` (rules: no-circular error,
not-to-unresolvable error, no-dead-modules error, lib-not-to-pages-or-app,
components-not-to-pages, `uikit` not to pages/app, pages-not-to-pages, not-to-dev-dep,
no-duplicate-dep-types warn; options: `tsPreCompilationDeps`, `doNotFollow`
node_modules, includeOnly `^src`, explicit resolver extensions — **no `tsConfig`**, since
TypeScript 7 has no compiler API — and pinned to 17.x because 18.x refuses Node 25),
`ui/knip.json` (entry `src/index.tsx`, include files/dependencies/unlisted/binaries,
exports/types advisory with a 33-item baseline, `ignoreDependencies: ["tailwindcss"]`)
and `ui/.jscpd.json` (`minTokens` 70, threshold 3 %, ignore tests, typescript/tsx/css);
one CI step `Admin UI — architecture, dead code, duplication` runs `npm run arch`,
`npm run knip`, `npm run dup`. The dependency-cruiser rules know the D252 boundary:
`ui/src/uikit/**` must not import pages or app code, and app/pages must not bypass a
`uikit` primitive where the kit has an equivalent. **Rust**: `cargo-machete` 0.10.1
(`taiki-e/install-action@cargo-machete`, `cargo machete --skip-targets`, clean baseline)
blocking in `verify`; `deny.toml` (`multiple-versions = "warn"` — 23 transitive
duplicates exist today; `wildcards = "allow"` because path deps of public crates trip
the default deny; workspace-dependencies duplicates/unused deny) with a weekly `cargo
deny check bans` job in `advisories.yml` via `taiki-e/install-action@cargo-deny` (the
licence/advisory audit stays). The crate-graph gate stays
`crates/atomic-router/tests/workspace_deps.rs` (D78; extended for the two new crates in
D247/D250). **Not gated**: `cargo-modules --acyclic` (false cycles from inherent
methods, real module cycles in ingress/provider-host/store, slow), `cargo-udeps`
(nightly only), nextest / llvm-cov / semver-checks in this wave; clippy size lints stay
advisory. **Existing violations**: fix = delete the dead
`ui/src/components/ui/Textarea.tsx`; allow = `lib/` → `components/ui/`; ignore =
`tailwindcss` in knip; the rest are advisory baselines kept in the report, not files.
**Dependabot**: PR #20 (`@solidjs/router` 0.15.4 → 0.16.3) is low risk — 0.16.3 still
peers `solid-js@^1.8.6`, a local merge built the identical bundle hash
`index-B9mAbKiD.js` — wait for green `verify` + `coverage`, squash-merge, confirm main
CI and `git status --porcelain -- ui/dist` empty. PR #3 (`solid-js` 2.0.6) and #6
(`@solidjs/router` 2.0.1) are closed as a **coordinated Solid 2 migration** and stay
ignored by Dependabot; #4 (`syn` 3.0.10) is merged. Nothing to recreate.

**Why.** TypeScript/JS code written quickly grows cycles, dead exports and copy-paste;
knip, dependency-cruiser and jscpd catch all three in ~5 s and fit Vite 8 / Solid 1.9 /
vitest 4. On the Rust side the crate-dependency policy is already enforced by
`workspace_deps.rs`; `cargo-machete` adds the unused-dependency check in ~1 s on stable;
`cargo-deny bans` in the weekly advisory workflow catches duplicate and wildcard
dependencies without blocking PRs on the 23 existing duplicates. Research: `r7-slop-tooling`
(§0–§5).

**Cost.** Three npm devDependencies to update; a new CI step that can fail on new
duplication; a weekly deny job; dependency-cruiser needs explicit resolver extensions
while TypeScript 7 lacks the compiler API; a Node 25 local trap pins v17.

**Refs.** `ui/package.json`; `ui/.dependency-cruiser.mjs`; `ui/knip.json`;
`ui/.jscpd.json`; `deny.toml`; `.github/workflows/{ci,advisories}.yml`;
`.github/dependabot.yml`; `crates/atomic-router/tests/workspace_deps.rs`;
`spec/implementation-plan.md` (workspace membership); research
`v04/research/r7-slop-tooling/report.md`.

**Tests.** The gates are themselves the tests: `cd ui && npm ci && npm run arch && npm
run knip && npm run dup && npm run build && npm run typecheck && npm run test`; `cargo
machete --skip-targets`; `cargo deny check bans`; `cargo test -p atomic-router --test
workspace_deps` (28 members and the extended allowlist); CI `verify` + `coverage`
green on main after PR #20.
