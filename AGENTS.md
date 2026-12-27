# atomic-router — agent instructions

Always-on rules for any agent working in this repo. Depth lives behind the links, not here.

## Non-negotiables

1. **Write decisions down.** A choice worth keeping gets an ADR in the owning cluster
   file under `docs/decisions/` — append-only: supersede, never edit.
2. **Unknowns go to the ledger.** A load-bearing gap: add a row to `spec/open-questions.md`
   (numbered `Q<n>`), ask the person with the `interview` skill. Never guess silently.
3. **Keep the docs true.** When a change makes `docs/architecture.md`, `docs/vision.md` or a
   `spec/` doc lie, fix it in the same change. The diagrams in `spec/` are a best-effort
   reading aid, always kept up to date — not a gate (D51).
4. **Append, never rewrite.** ADRs and research notes are append-only.
5. **Names are the code's names.** The same word means the same thing in docs, diagrams, code.
6. **Dense and factual.** No marketing tone, no filler.
7. **Ask, don't assume.** When the docs are silent on something load-bearing, use the
   `interview` skill — one question at a time.

## Where things are

| Path | What |
| --- | --- |
| `docs/usage.md` | User guide — per-client connect (§2), surfaces, MCP, media, plugins/keys (§7), admin UI/API (§8, 39 ops), records/costs, timeouts/scale (§13), router updates (§14), plugin updates (§14 `#plugin-updates`), usage analytics (§15), telemetry (§16), OAuth connections (§17), caveats. |
| `docs/plugins.md` | Plugins — the two worlds (aimlapi in this repo; 8 in the registry `aimlapi/atomic-router-plugins`), install/update/remove, registries, OAuth settings, catalogs/sync, dependencies, writing one. |
| `docs/registry.md` | Plugin registries — `registry.json` schema 1, publishing a registry, install sources (`registry:<id>`), admin ops 30–35, caching/offline/trust. |
| `docs/keys-needed.md` | API keys and signup links each plugin/workflow needs. |
| `llms.txt` | LLM-facing index of docs, skills, spec and contracts. |
| `skills/` | The four bundled router skills (atomic-router, atomic-router-plugins, atomic-router-security, add-a-plugin) — embedded in the binary, ≤ 64 KiB total; plugin skills (monid, hirebase, atomic-mail, atomic-mail-agentic, jobs) live with their provider crates in `aimlapi/atomic-router-plugins`. |
| `docs/self-hosting.md` | Service mode, ports/fallback, connect, exposure, Docker, backups, logs, update signing, registries/updates/OAuth config, caches/lazy boot, release smoke test, telemetry (planned), analytics retention. |
| `docs/privacy.md` | Planned anonymous usage telemetry — v0.5.0 sends nothing; payload, what is never sent, opt-out, first-party collector, planned GitHub-native baseline, schema changelog. |
| `docs/vision.md` | Target picture — why this exists. |
| `docs/architecture.md` | The architecture — the consolidated design. |
| `docs/decisions.md` | Generated ADR index (`D1`, `D2`, …): pointers and status only; never hand-edit. |
| `docs/decisions/` | ADR cluster files (`NN-<topic>.md`), append-only — the reasoning lives here (D1–D289). |
| `docs/research/` | Dated research notes; `README.md` is the index. |
| `spec/` | Layered notes + Mermaid diagrams (L0–L4, flows) — best-effort, kept up to date (D51). Start at `spec/README.md`. |
| `spec/open-questions.md` | Gap ledger — every undecided point, numbered `Q<n>` (Q1–Q87 answered; Q88–Q91 open v0.5 follow-ups; new gaps get the next number). |
| `spec/provider-contract.md` | Provider-module contract: WIT world, descriptor, payloads, install hook. |
| `spec/data-shapes.md` | SQLite DDL, boot config, admin ops, error envelopes, MCP specifics, pricing, defaults. |
| `spec/security.md` | Threat model and security posture (D69). |
| `spec/implementation-plan.md` | Workspace layout, phases P0–P6, test plan, verification commands. |
| `spec/glossary.md` | The code's names (D54). |
| `ui/` | Admin UI: SolidJS + Tailwind SPA source + committed `ui/dist`; rebuild with `cd ui && npm ci && npm run build` (D131). |
| `.agents/skills/` | Repo skills (canonical); symlinked from `.claude/skills/`. |
| `.agents/skills/interview/SKILL.md` | Gap interview flow. |
| `.agents/skills/change/SKILL.md` | Change flow. |
| `.agents/skills/housekeeping/SKILL.md` | Cleanup after builds, tests, tryouts, releases and worktrees. |
| `.agents/skills/manager/SKILL.md` | Manager workflow for big multi-stream work: waves, isolated child sessions, gates, reviews, release. |
| `.agents/skills/design/SKILL.md` | Public presentation: README, banner/social preview, badges, screenshots, repo description/topics. |

## Change flow (short form)

1. Do the work; if you chose something, append an ADR to the owning cluster file under
   `docs/decisions/` with the next free `D<n>`, then regenerate the index with
   `scripts/gen-adr-index.py`.
2. If the docs now lie, fix `docs/architecture.md`, `docs/vision.md` or `spec/` in the same change.
3. Blocked by an unknown: add it to `spec/open-questions.md` and ask the person.
4. Update `spec/open-questions.md` — close what is answered, add what opened.

Full flow: `.agents/skills/change/SKILL.md`.

## ADR tree discipline

ADRs live in semantic cluster files under `docs/decisions/NN-<topic>.md`; `docs/decisions.md`
is their generated index (pointers and status only — never reasoning).

- **IDs are permanent addresses.** `D<n>` stays `D<n>` forever; never renumber, never reuse.
  Cross-reference by ID, never by file path.
- **A cluster file is append-only; supersede, never edit.** New ADRs get the next free `D<n>`
  and go in the semantically appropriate cluster file. A changed decision is a new entry; the
  old heading may carry a trailing `*(superseded by D<n> — reason)*` status note.
- **Regenerate the index in the same change.** Edit `docs/decisions/*.md`, run
  `scripts/gen-adr-index.py`, and run the checks:
  `python3 scripts/gen-adr-index.py --check` and `python3 scripts/check-adr-refs.py --quiet`.
  CI runs both.

After builds, tests, tryouts or worktree work, clean up build artifacts and temp state per
`.agents/skills/housekeeping/SKILL.md` (D214): no `target/` dirs, merged worktrees, temp
HOMEs, coverage output or background/test services left behind.

## Commands

The **4 excluded crates** are `atomic-router-provider-sdk` plus the **3 wasm guest crates**
(`atomic-router-test-plugin`, `atomic-router-test-dep-plugin`,
`atomic-router-provider-aimlapi`); the 3 guests ship wasm32-wasip2 components and
`provider-sdk` is a thin wit-bindgen re-export with no wasm binary. The other eight
providers (`openrouter`, `fal`, `monid`, `hirebase`, `atomic-mail`,
`atomic-mail-agentic`, `jev`, `jobs`) and their SDK/WIT copy live in the plugins repo
`aimlapi/atomic-router-plugins` (contract **0.4.0**; bump its `sdk/` + `wit/` +
`[workspace.metadata.atomic-router].contract`/`min_router_version` in the same commit as a
router contract bump — its CI diffs `wit/provider.wit` against the pinned router tag).
Run in this order (`spec/implementation-plan.md` "Verification commands"):

```sh
cargo fmt --check
cargo clippy --workspace --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi --all-targets -- -D warnings
cargo clippy -p atomic-router-test-plugin -p atomic-router-test-dep-plugin -p atomic-router-provider-aimlapi --all-targets -- -D warnings
cargo check --workspace --all-targets --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-test-dep-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-aimlapi
cargo test -p atomic-router-provider-aimlapi --lib
cargo test --workspace --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi
cargo test -p atomic-router-conformance
```

Anti-slop gates, ADR checks and smoke (v0.4.0/v0.5.0):

```sh
cargo machete --skip-target-dir              # unused workspace dependencies
cargo deny check bans                        # advisories workflow; bans config deny.toml
python3 scripts/gen-adr-index.py --check     # docs/decisions.md up to date
python3 scripts/check-adr-refs.py --quiet    # every D<n> reference resolves
shellcheck install.sh scripts/*.sh
cargo build --release -p atomic-router       # required before the smoke script
scripts/e2e-smoke.sh --binary target/release/atomic-router --plugin-wasm target/wasm32-wasip2/release/atomic_router_test_plugin.wasm --with-realtime
```

`cargo machete` needs the `cargo-machete` binary and `cargo deny` the `cargo-deny`
binary (CI installs both via `taiki-e/install-action`).

`cargo build --release --target wasm32-wasip2` produces
`target/wasm32-wasip2/release/atomic_router_test_plugin.wasm` (required before the
workspace tests — integration tests and the conformance kit read it),
`atomic_router_test_dep_plugin.wasm` (the conformance dependency fixture) and
`atomic_router_provider_aimlapi.wasm`; plain cargo uses rustc's bundled
`wasm-component-ld` (do not use `cargo component build`: `cargo-component` 0.21.1 cannot
decode `wit-bindgen` 0.64.1's encoded world, D112). `cargo test -p
atomic-router-provider-aimlapi --lib` runs the one provider unit-test line on the host
target. `scripts/e2e-smoke.sh` runs the built binary against the stdlib loopback stub
(`scripts/e2e_smoke_stub.py`, zero provider traffic, 40 probes incl. realtime; `--profile
boot` for the boot subset; CI `smoke` job and release tarball smoke, D274);
`scripts/bench-plugins.sh 1000 100` runs the N=1000 scale benchmark. Never invent a
command that does not run.

## Admin UI (`ui/`)

`ui/` is the SolidJS + Vite + TypeScript + Tailwind v4 admin SPA (`ui/README.md`). Its build
output `ui/dist` is **committed** and embedded into the binary at compile time by
`crates/admin-ui` (`include_dir!`, D131) — the Rust sequence above does not need Node and
does not build the UI. After changing `ui/src`, rebuild and commit source + dist together:

```sh
cd ui && npm ci && npm run build && npm run typecheck && npm run test
cd ui && npm run arch && npm run knip && npm run dup   # or: npm run check:arch
```

The second line is the v0.4.0 anti-slop gate (D254): dependency-cruiser architecture,
knip dead code/dependencies and jscpd duplication.

Host-workspace coverage (needs `cargo-llvm-cov`): `scripts/coverage.sh --summary-only`
(same 4 excluded crates). CI also runs clippy `--all-targets` on the host workspace and
the 3 guest crates, the `provider-aimlapi --lib` line, `npm run test`, the `smoke` job
and `cargo deny` (advisories workflow).

## Do not

- Do not edit an existing ADR or research note — add a new one.
- Do not hand-edit the generated region of `docs/decisions.md` — edit the cluster file and re-run the generator.
- Do not put repo tours or restated docs in this file; link instead.
