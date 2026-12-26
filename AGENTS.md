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
| `docs/usage.md` | User guide — connect, surfaces, MCP, media, admin, records/costs, streaming keepalive and timeouts (§13), updates (§14), usage analytics (§15), telemetry (§16), caveats. |
| `docs/plugins.md` | Plugins — the eight shipped (aimlapi is the only default), catalogs/sync, dependencies, writing one. |
| `docs/keys-needed.md` | API keys and signup links each plugin/workflow needs. |
| `llms.txt` | LLM-facing index of docs, skills, spec and contracts. |
| `skills/` | Bundled router skills (atomic-router, atomic-router-plugins, atomic-router-security, add-a-plugin) and plugin skills (atomic-mail, jobs). |
| `docs/self-hosting.md` | Service mode, ports/fallback, connect, exposure, Docker, backups, logs, update signing, telemetry (planned), analytics retention. |
| `docs/privacy.md` | Planned anonymous usage telemetry — v0.4.0 sends nothing; payload, what is never sent, opt-out, first-party collector, planned GitHub-native baseline, schema changelog. |
| `docs/vision.md` | Target picture — why this exists. |
| `docs/architecture.md` | The architecture — the consolidated design. |
| `docs/decisions.md` | Generated ADR index (`D1`, `D2`, …): pointers and status only; never hand-edit. |
| `docs/decisions/` | ADR cluster files (`NN-<topic>.md`), append-only — the reasoning lives here. |
| `docs/research/` | Dated research notes; `README.md` is the index. |
| `spec/` | Layered notes + Mermaid diagrams (L0–L4, flows) — best-effort, kept up to date (D51). Start at `spec/README.md`. |
| `spec/open-questions.md` | Gap ledger — every undecided point, numbered `Q<n>` (Q1–Q87 answered; new gaps get the next number). |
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

The eleven excluded crates (`atomic-router-provider-sdk` plus the ten wasm guest crates:
`atomic-router-test-plugin`, `atomic-router-test-dep-plugin`,
`atomic-router-provider-aimlapi`, `atomic-router-provider-openrouter`,
`atomic-router-provider-fal`, `atomic-router-provider-monid`,
`atomic-router-provider-hirebase`, `atomic-router-provider-atomic-mail`,
`atomic-router-provider-jev`, `atomic-router-provider-jobs`) stay out of the host
workspace commands; the ten guest crates ship wasm32-wasip2 components and
`provider-sdk` is a thin wit-bindgen re-export with no wasm binary (they still compile and
run unit tests on the host target; the OpenRouter, fal, Monid, Hirebase, Atomic Mail, Jev
and Jobs crates' unit-test lines are in the sequence below).
Run in this order (`spec/implementation-plan.md` "Verification commands"):

```sh
cargo fmt --check
cargo clippy --workspace --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi --exclude atomic-router-provider-openrouter --exclude atomic-router-provider-fal --exclude atomic-router-provider-monid --exclude atomic-router-provider-hirebase --exclude atomic-router-provider-atomic-mail --exclude atomic-router-provider-jev --exclude atomic-router-provider-jobs --all-targets -- -D warnings
cargo clippy -p atomic-router-test-plugin -p atomic-router-test-dep-plugin -p atomic-router-provider-aimlapi -p atomic-router-provider-openrouter -p atomic-router-provider-fal -p atomic-router-provider-monid -p atomic-router-provider-hirebase -p atomic-router-provider-atomic-mail -p atomic-router-provider-jev -p atomic-router-provider-jobs --all-targets -- -D warnings
cargo check --workspace --all-targets --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi --exclude atomic-router-provider-openrouter --exclude atomic-router-provider-fal --exclude atomic-router-provider-monid --exclude atomic-router-provider-hirebase --exclude atomic-router-provider-atomic-mail --exclude atomic-router-provider-jev --exclude atomic-router-provider-jobs
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-aimlapi
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-openrouter
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-fal
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-monid
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-hirebase
cargo build --release --target wasm32-wasip2 -p atomic-router-test-dep-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-atomic-mail
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-jev
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-jobs
cargo test -p atomic-router-provider-aimlapi --lib
cargo test -p atomic-router-provider-openrouter --lib
cargo test -p atomic-router-provider-fal --lib
cargo test -p atomic-router-provider-monid --lib
cargo test -p atomic-router-provider-hirebase --lib
cargo test -p atomic-router-provider-atomic-mail --lib
cargo test -p atomic-router-provider-jev --lib
cargo test -p atomic-router-provider-jobs --lib
cargo test --workspace --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi --exclude atomic-router-provider-openrouter --exclude atomic-router-provider-fal --exclude atomic-router-provider-monid --exclude atomic-router-provider-hirebase --exclude atomic-router-provider-atomic-mail --exclude atomic-router-provider-jev --exclude atomic-router-provider-jobs
cargo test -p atomic-router-conformance
```

v0.4.0 anti-slop gates (D254; run alongside the sequence):

```sh
cargo machete --skip-target-dir              # unused workspace dependencies
cargo deny check bans                        # advisories workflow; bans config deny.toml
```

`cargo machete` needs the `cargo-machete` binary and `cargo deny` the `cargo-deny`
binary (CI installs both via `taiki-e/install-action`).

`cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin` produces
`target/wasm32-wasip2/release/atomic_router_test_plugin.wasm` via rustc's bundled
`wasm-component-ld` and must run before the workspace tests (integration tests and the
conformance kit read it). `cargo build --release --target wasm32-wasip2 -p
atomic-router-provider-aimlapi` produces
`target/wasm32-wasip2/release/atomic_router_provider_aimlapi.wasm`;
`cargo build --release --target wasm32-wasip2 -p atomic-router-provider-openrouter` produces
`target/wasm32-wasip2/release/atomic_router_provider_openrouter.wasm`;
`cargo build --release --target wasm32-wasip2 -p atomic-router-provider-fal` produces
`target/wasm32-wasip2/release/atomic_router_provider_fal.wasm`;
`cargo build --release --target wasm32-wasip2 -p atomic-router-provider-monid` produces
`target/wasm32-wasip2/release/atomic_router_provider_monid.wasm`;
`cargo build --release --target wasm32-wasip2 -p atomic-router-provider-hirebase` produces
`target/wasm32-wasip2/release/atomic_router_provider_hirebase.wasm`;
`cargo build --release --target wasm32-wasip2 -p atomic-router-provider-atomic-mail` produces
`atomic_router_provider_atomic_mail.wasm`; `-p atomic-router-provider-jev` produces
`atomic_router_provider_jev.wasm`; `-p atomic-router-provider-jobs` produces
`atomic_router_provider_jobs.wasm`; `-p atomic-router-test-dep-plugin` produces
`atomic_router_test_dep_plugin.wasm` (the conformance dependency fixture).
`cargo test -p atomic-router-provider-aimlapi --lib` runs the AI/ML API provider's unit
tests, `cargo test -p atomic-router-provider-openrouter --lib` the OpenRouter provider's unit
tests, `cargo test -p atomic-router-provider-fal --lib` the fal provider's unit tests,
`cargo test -p atomic-router-provider-monid --lib` the Monid provider's unit tests and
`cargo test -p atomic-router-provider-hirebase --lib` the Hirebase provider's unit tests on the
host target. Do not use `cargo component build`: `cargo-component` 0.21.1 cannot
decode `wit-bindgen` 0.64.1's encoded world (D112). `cargo test -p atomic-router` runs the
integration tests alone. The clippy lines cover all workspace targets plus the ten wasm
guest crates on the host target (L2/M4: provider-sdk is a thin wit-bindgen re-export).
Never invent a command that does not run.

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
(same eleven excluded crates). CI also runs clippy `--all-targets` on the host
workspace and the ten guest crates, the eight provider `--lib` suites and `npm run test`.

## Do not

- Do not edit an existing ADR or research note — add a new one.
- Do not hand-edit the generated region of `docs/decisions.md` — edit the cluster file and re-run the generator.
- Do not put repo tours or restated docs in this file; link instead.
