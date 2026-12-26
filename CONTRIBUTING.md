# Contributing to atomic-router

Thanks for helping. atomic-router keeps docs with the code: decisions are ADRs, gaps are
ledger rows, and the spec and diagrams are kept true as work happens. The short version
lives in [`AGENTS.md`](./AGENTS.md); the full change flow is
[`.agents/skills/change/SKILL.md`](./.agents/skills/change/SKILL.md).

## Prerequisites

- [Rust via rustup](https://rustup.rs). [`rust-toolchain.toml`](./rust-toolchain.toml) pins
  the toolchain (`1.100.1`) and the `rustfmt` + `clippy` components.
- The `wasm32-wasip2` target — the guest crates ship wasm components:
  `rustup target add wasm32-wasip2`.
- Node 22+ with npm — only when you change the admin UI in [`ui/`](./ui/README.md).
- No GitHub CLI is required; `curl` is enough for the admin API.

## Set up

```sh
git clone https://github.com/aimlapi/atomic-router.git
cd atomic-router
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
```

The test plugin must be built before the workspace tests: the integration tests and the
conformance kit read `target/wasm32-wasip2/release/atomic_router_test_plugin.wasm`.

## Verification commands

Run in this order. CI (`.github/workflows/ci.yml`) runs the Rust sequence below, then the
anti-slop gates (`shellcheck install.sh`, `cargo machete --skip-target-dir`) and the UI
checks (`npm ci`, `npm run build`, `npm run typecheck`, `npm run test`, the committed
`ui/dist` freshness check and `npm run arch && npm run knip && npm run dup`), plus the
README banner freshness check (`npm ci --prefix scripts && node scripts/render-banner.mjs
--check`); `cargo deny check bans` runs in the separate weekly `advisories` workflow. All
of this runs on every pull request and on pushes to `main`; the `verify` check is required
on `main`.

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
cargo machete --skip-target-dir
cargo deny check bans
shellcheck install.sh
```

Never use `cargo component build`: plain `cargo build --target wasm32-wasip2` uses rustc's
bundled `wasm-component-ld` and produces the component (D112).

If you touched `ui/`, also rebuild and check the committed build output:

```sh
cd ui && npm ci && npm run build && npm run typecheck && npm run test
cd ui && npm run arch && npm run knip && npm run dup   # or: npm run check:arch
cd .. && git diff --exit-code -- ui/dist
```

The second UI line is the v0.4.0 anti-slop gate (D254): dependency-cruiser architecture,
knip dead code/dependencies and jscpd duplication. If you touched the banner sources,
check the committed PNGs: `npm ci --prefix scripts && node scripts/render-banner.mjs --check`.

`ui/dist` is committed and embedded in the binary (`include_dir!`, D131); commit source and
dist together. Host-workspace coverage: `scripts/coverage.sh --summary-only` (needs
`cargo-llvm-cov`; same eleven excluded crates — `atomic-router-provider-sdk` plus the ten
wasm guest crates; CI has a coverage job).

## Change flow

1. **Do the work.**
2. **Record the decision.** If you chose something — a trade-off, a new rule, a shape, a
   convention — append an ADR to the owning cluster file under [`docs/decisions/`](./docs/decisions/)
   (next free `D<n>`) and regenerate [`docs/decisions.md`](./docs/decisions.md) with
   `scripts/gen-adr-index.py`. The ADR log is append-only: never edit an old entry; supersede
   it in a new one.
3. **Keep the docs true.** If `docs/architecture.md`, `docs/vision.md` or anything in
   `spec/` now lies, fix it in the same change. `spec/` layers (L0–L4, flows) and their
   Mermaid diagrams are a best-effort reading aid, always kept current (D51).
4. **Unknowns go to the ledger.** A load-bearing gap gets the next `Q<n>` in
   [`spec/open-questions.md`](./spec/open-questions.md); ask with the `interview` skill
   instead of guessing silently. Close what you answered, add what you opened.
5. **Names are the code's names** ([`spec/glossary.md`](./spec/glossary.md)) — same word in
   docs, diagrams and code.
6. **Commit code and docs together**, naming the area.

## Branches, commits and PRs

- Branch from `main`: `feat/<topic>`, `fix/<topic>`, `docs/<topic>`, `chore/<topic>`, or
  `plugin/<name>`.
- Conventional commits with the area as scope: `feat(provider-fal): …`,
  `fix(ingress): …`, `docs: …`, `spec: …`, `test: …`, `chore(ci): …`.
- Keep a PR focused on one concern. Fill in the pull request template.
- `main` is protected: a PR is required, the CI `verify` check must pass, conversations
  must be resolved, and history is linear — **squash-merge only**. Head branches are
  deleted automatically on merge.
- A good PR: tests for behaviour changes; an ADR when a decision was made; docs/spec kept
  true; the ledger updated; no secrets; the verification commands run locally.

## Adding a provider plugin

A plugin is one wasm component typed by the WIT world `atomic-router:provider@0.3.0`
([`wit/provider.wit`](./wit/provider.wit)). The complete walkthrough is the agent skill
[`skills/add-a-plugin/SKILL.md`](./skills/add-a-plugin/SKILL.md); the contract is
[`spec/provider-contract.md`](./spec/provider-contract.md). Plugins built against the old
`0.2.0` contract are incompatible with v0.4.0 (`status = incompatible`); reinstall or
refresh them from the v0.4.0 release assets.

1. Create `crates/provider-<name>` with package `atomic-router-provider-<name>`,
   `[lib] crate-type = ["cdylib"]`, `atomic-router-provider-sdk` plus workspace dependencies
   (exact `=x.y.z` pins), and `[lints] workspace = true`.
2. Implement `describe` (must work with no settings and no network; `contract` exactly
   `atomic-router:provider@0.3.0`), `install` if needed, and the generic `invoke`. Declare
   models, tool/media entries, skills, settings, prices and the exact outbound `hosts`.
3. Add the crate to `[workspace] members` in the root `Cargo.toml`. Add an `ALLOWED` row in
   `crates/atomic-router/tests/workspace_deps.rs` and update the member-count assertion there;
   the test pins every workspace crate and its internal dependencies. Keep the workspace
   layout, dependency table and member counts in `spec/implementation-plan.md` in sync.
4. Build the component and run the conformance kit:

   ```sh
   cargo build --release --target wasm32-wasip2 -p atomic-router-provider-<name>
   cargo run -p atomic-router-conformance -- target/wasm32-wasip2/release/atomic_router_provider_<name>.wasm
   ```

5. Integrate the crate into verification and releases. Add the crate to every `--exclude`
   list for host workspace commands (including this file) and to `EXCLUDES` in
   `.github/workflows/ci.yml`; add its wasm build to the verification sequences in this file,
   [`AGENTS.md`](./AGENTS.md), [`spec/implementation-plan.md`](./spec/implementation-plan.md)
   and `.github/workflows/ci.yml`; add any host-target unit-test line to those sequences and
   CI. Add the wasm build and artifact path to `.github/workflows/release.yml` so releases
   ship it.
6. Update the plugin list in [`README.md`](./README.md) and [`docs/plugins.md`](./docs/plugins.md),
   record new keys in [`docs/keys-needed.md`](./docs/keys-needed.md), and append an ADR to
   the owning cluster file under [`docs/decisions/`](./docs/decisions/) (next free `D<n>`),
   regenerating [`docs/decisions.md`](./docs/decisions.md) with `scripts/gen-adr-index.py`.
7. Test it live: boot the router, install the `.wasm` via `POST /api/v1/admin/plugins`, and
   exercise its surfaces (see [`docs/usage.md`](./docs/usage.md)).

## UI changes

`ui/` is a SolidJS + Vite + TypeScript + Tailwind v4 SPA ([`ui/README.md`](./ui/README.md)).
`ui/dist` is committed. After changing `ui/src`, run `cd ui && npm ci && npm run build &&
npm run typecheck` and commit source and dist together; CI checks `ui/dist` is current.

## Community

- Questions, ideas and plugin showcases: [GitHub Discussions](https://github.com/aimlapi/atomic-router/discussions).
- Bugs and feature requests: the [issue forms](https://github.com/aimlapi/atomic-router/issues/new/choose).
- Security reports: privately, per [`SECURITY.md`](./SECURITY.md).
- By participating you agree to the [`CODE_OF_CONDUCT.md`](./CODE_OF_CONDUCT.md).
