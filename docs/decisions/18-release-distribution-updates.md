# Releases, distribution, and auto-update

> Scope: releases and distribution — versioning, licensing, repository conventions, install, signing, and auto-update.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D133. Open-source license: Apache-2.0

The repository is licensed under the **Apache License, Version 2.0**: `LICENSE` at the repo
root, `license = "Apache-2.0"` in `[workspace.package]` (root `Cargo.toml`) inherited by
every workspace crate via `license.workspace = true`, and the license badge in `README.md`.
Not MIT, not dual.

**Why.** Apache-2.0 is permissive like MIT and adds an explicit patent grant and a
trademark clause — the right default for a tool with a wasm plugin ecosystem, third-party
provider connectors and corporate contributors. It is the dominant license among
agentic-era OSS of comparable scope (openai/codex, google-gemini/gemini-cli, block/goose,
cline, astral-sh/uv); MIT is common for smaller CLIs (opencode, badlogic/pi-mono,
astral-sh/ruff). Permissive either way; patent clarity and corporate contribution
friendliness decide it. Wasm plugin components are separate works invoked through the WIT
host boundary, not linked into the binary, so plugins carry their own license.

**Cost.** Longer license text and NOTICE obligations for redistributors; Apache-2.0 is
incompatible with GPLv2-only downstream (accepted for this audience).

**Refs.** `LICENSE`; `README.md`; `Cargo.toml`; `CONTRIBUTING.md`.

---

### D134. Repository conventions: protected `main`, CI gate, squash-only, agent entry points

The launch conventions for the public repository (2026-12-24):

- **`main` is protected.** PR required (approvals not required, stale approvals dismissed),
  required status check `verify` from `.github/workflows/ci.yml`, conversation resolution
  required, linear history, force-pushes and deletions blocked, admins not enforced so
  automation can still push; head branches auto-delete on merge. Squash merges only
  (`allow_squash_merge=true`, merge commits and rebase off), update-branch allowed.
- **CI is the verification sequence.** `ci.yml` runs the `AGENTS.md` /
  `spec/implementation-plan.md` order on every push and PR — fmt, clippy, check, the six
  wasm builds, the four provider host-target unit-test lines, workspace tests, conformance —
  plus a Node step that builds the admin UI, typechecks it and fails if `ui/dist` is stale.
- **Release workflow.** `.github/workflows/release.yml` runs on `v*` tags (and
  `workflow_dispatch` as a build-only dry run): the five provider wasm components and
  Linux/macOS `atomic-router` binaries are attached to the GitHub release, so
  `github:aimlapi/atomic-router:<tag>:<asset>` installs resolve.
- **Contributor flow.** Conventional commits with the area as scope (`feat(ingress): …`);
  branch `type/<topic>`; `CONTRIBUTING.md`, issue forms (bug, feature, plugin),
  Discussions, labels, and a PR template checklist (tests, ADR, docs/spec truth, ledger,
  UI dist, no secrets); Dependabot weekly for cargo, npm (`ui/`) and GitHub Actions.
- **Agent entry points.** `AGENTS.md` (always-on rules, unchanged), `llms.txt`
  (llmstxt.org index of every doc), and `skills/` (also served over MCP). README is the
  front door and references `docs/assets/admin-ui.png`.

**Why.** A green, linear `main`; every change carries its decision and doc updates; humans
and agents enter through the same files. Mirrors the strongest agentic-era OSS repositories.

**Cost.** Every change goes through a PR and the full verification sequence (runner
minutes); admins can bypass in emergencies.

**Refs.** `.github/workflows/ci.yml`; `.github/workflows/release.yml`;
`.github/dependabot.yml`; `.github/ISSUE_TEMPLATE/`; `.github/PULL_REQUEST_TEMPLATE.md`;
`CONTRIBUTING.md`; `SECURITY.md`; `SUPPORT.md`; `CODE_OF_CONDUCT.md`; `llms.txt`;
`docs/assets/admin-ui.png`; `README.md`; `AGENTS.md`.

---

### D152. Distribution: public repository, release assets, `install.sh`, GitHub ids as `[plugins] default`, GitHub token and the v0.1.0 tag

*2026-12-24*

**Decision.**

- **Repository public.** `aimlapi/atomic-router` becomes public at `v0.1.0` (Apache-2.0,
  community files and branch protection already in place; secret scan clean — no secrets
  in git history). Public makes unauthenticated `raw.githubusercontent.com` and release
  asset downloads work (private repositories need a token for both). Optional token
  support covers private forks (below).
- **Release assets per tag** (`v*`) — the 8 plugin wasms (`atomic_router_provider_aimlapi.wasm`,
  `_openrouter.wasm`, `_fal.wasm`, `_monid.wasm`, `_hirebase.wasm`,
  `_atomic_mail.wasm`, `_jev.wasm`, `_jobs.wasm`), the router binaries
  (`atomic-router-x86_64-unknown-linux-gnu.tar.gz`, `atomic-router-x86_64-apple-darwin.tar.gz`,
  `atomic-router-aarch64-apple-darwin.tar.gz`; the release matrix already builds the linux
  and both macos targets), `install.sh` (a copy of the repo-root script) and `SHA256SUMS`
  (sha256 of every other uploaded asset). `.github/workflows/release.yml` gains the three
  new wasm builds/uploads, copies `install.sh` into `dist`, generates `SHA256SUMS` in the
  `release` job before `gh release create/upload` (a `--clobber` re-upload regenerates it).
- **`[plugins] default` lists shipped plugins by GitHub id, not local paths.** Exact
  default in `config/default.toml` and the embedded `DEFAULT_CONFIG`:

  ```toml
  [plugins]
  default = [
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_aimlapi.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_openrouter.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_fal.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_monid.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_hirebase.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_atomic_mail.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_jev.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_jobs.wasm",
  ]
  ```

  `jobs` resolves its three dependencies transitively (D148), so listing only it also
  works; the full list keeps each provider visible in `admin_plugins_list`. Local-path
  install (`/abs/file.wasm`) is for developing/testing your own plugin only (README, docs
  skills). A default install has no keys: dynamic `sync()` is a no-op without required
  settings, so boot stays fast; setting a key makes the background sync (≤
  `catalog_check_interval_s`) or `admin_plugins_refresh` populate the catalog.
- **`install.sh` contract** (repo root; POSIX `sh`, `set -eu`, pipe-safe):
  - One-liner: `curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh`
    (also served at `https://github.com/aimlapi/atomic-router/releases/latest/download/install.sh`).
  - Env: `ATOMIC_ROUTER_VERSION` (a tag; default latest via the
    `releases/latest/download/<asset>` URL), `ATOMIC_ROUTER_INSTALL_DIR` (default
    `$HOME/.local/bin`), `ATOMIC_ROUTER_GITHUB_TOKEN` (private forks; sent as
    `Authorization: Bearer` to `github.com`).
  - Detects `uname -s` (`Linux` → `x86_64-unknown-linux-gnu`; `Darwin` → `x86_64` or
    `arm64` `apple-darwin`) and `uname -m`; anything else exits 1 with the supported list
    (Windows → WSL). Downloads the tarball and `SHA256SUMS` for the version, verifies with
    `sha256sum` or `shasum -a 256` (fail closed on missing tool or mismatch), extracts to a
    temp dir and installs `atomic-router` (`install -m 0755`, atomic replace, no sudo;
    unwritable dir → error naming `ATOMIC_ROUTER_INSTALL_DIR`), checks
    `atomic-router --version` (new `--version` flag, the binary's second option besides
    `--config`/`rotate-admin-token`), and prints next steps: how to start (writes
    `~/.atomic-router/config.toml`), the admin UI URL and `admin.token` path, the MCP URL,
    `docs/keys-needed.md` for keys, and the bundled skills' URI
    (`skill://router/atomic-router/SKILL.md`). Idempotent; prints the installed version and
    path.
- **GitHub token support.** `ATOMIC_ROUTER_GITHUB_TOKEN` is read by every GitHub fetch
  (`control::fetch_plugin`, boot `fetch_default_asset`, the D148 latest-release lookup)
  and sent as `Authorization: Bearer <token>` to the GitHub base origin only; reqwest drops
  it on the cross-host redirect to the signed asset URL. Without the token a private
  repo's asset download answers 404: the `install_failed` (`stage = "fetch"`) message
  keeps the URL and status and adds "repository may be private — set
  ATOMIC_ROUTER_GITHUB_TOKEN"; 401/403 likewise. Public repositories need no token.
  `ATOMIC_ROUTER_GITHUB_BASE_URL` stays for tests.
- **Version / tag plan.** Do not tag before the implementation wave lands and the full CI
  gate is green. Commit the v0.1.0 default list above first, then tag `v0.1.0` (contract
  0.2.0, 8 plugins, 4 bundled skills); if a staging checkpoint is useful, `v0.1.0-rc.N` and
  the final tag later (releases are additive; the default list pin moves in a normal
  commit before each tag). Plugin and binary share the tag; the WIT contract version is
  independent (D57/D84).
- **Install test plan.** (1) Script unit: `shellcheck` in CI; a loopback HTTP test of the
  URL/version resolution and checksum verification with a fixture `SHA256SUMS`. (2)
  Acceptance against a real release after the tag: in a clean temp `HOME`,
  `curl … | sh` from the public repo installs the binary; `atomic-router --version`;
  boot with a temp config; `/healthz`, `/readyz`; `admin_plugins_list` shows 8 default
  plugins `active` (no keys, dynamic catalogs empty); set one key and see the catalog
  sync; MCP `tools/list`/`skills/list` return the bundled skills. (3) Private-fork
  variant with `ATOMIC_ROUTER_GITHUB_TOKEN` and a tokenless failure that names the env var.
- **Verification and docs updates (same wave).** `spec/implementation-plan.md` workspace
  layout and file manifest add `provider-atomic-mail`, `provider-jev`, `provider-jobs`,
  `test-dep-plugin` (26 workspace members), the verification sequence adds their wasm
  builds (`wasm32-wasip2`, 10 wasm steps incl. `test-dep-plugin`) and host unit tests
  (`cargo test -p atomic-router-provider-atomic-mail --lib`, `-provider-jev`,
  `-provider-jobs`), and every host-command `--exclude` list (AGENTS.md, CONTRIBUTING.md,
  `.github/workflows/ci.yml`, `spec/implementation-plan.md`) gains the new guest crates;
  `workspace_deps.rs` `ALLOWED` and the count assertion (26). `docs/keys-needed.md` adds
  the obtained `ATOMIC_MAIL_API_KEY` (hosted MCP inbox API key; the send channel — Resend
  / SMTP / ATS APIs become alternatives) and `JEV_API_KEY` (System One), and notes the
  Free-plan allowances already listed. `README.md` gains the one-liner, the 8-plugin
  table and the skills list; `llms.txt`, `CONTRIBUTING.md`, `.github/ISSUE_TEMPLATE/plugin.yml`
  move to 0.2.0.

**Why.** Plugins that live by GitHub id are only installable by users without a clone or
local wasm paths; a public repo plus release assets plus a checksum-verifying installer is
the shortest path from "curl this" to "MCP with 8 plugins". Private forks keep working
through one env var. Pinning the default list in the embedded config makes a fresh
`~/.atomic-router` come up complete.

**Cost.** Every public release publishes the wasm assets and hashes; the installer needs
network and SHA tooling; the default list is pinned to a tag (a new release means bumping
the list); the public repo exposes the full spec and ADR history (already intended); the
binary gains `--version`.

**Refs.** D43, D77, D82, D99, D109, D134, D136, D140, D147, D148, D149, D150, D151;
`install.sh`; `.github/workflows/{release,ci}.yml`; `config/default.toml`;
`crates/config/src/{schema.rs,bootstrap.rs}`; `crates/atomic-router/src/{lib.rs,main.rs}`;
`crates/control/src/plugins.rs`; `crates/shared/src/naming.rs`;
`spec/implementation-plan.md`; `docs/keys-needed.md`; `AGENTS.md`; `CONTRIBUTING.md`;
`README.md`; `llms.txt`; `.github/ISSUE_TEMPLATE/plugin.yml`.

**Tests.** Config default list validation and boot default install through the loopback
GitHub stub (8 ids; jobs pulls deps; already-installed skipped); token env sent to the
stub's `/releases/download` and `/releases/latest` and absent without it; 404 message
mentions `ATOMIC_ROUTER_GITHUB_TOKEN`; `install.sh` fixture test (checksum, OS/arch
mapping, version env, install dir env); `--version` prints `atomic-router 0.1.0`;
release-workflow dry run via `workflow_dispatch` lists the 10 assets + `SHA256SUMS`.

---

### D169. `install.sh` and `--version` details (Stream 8 of D152)

*2026-12-24*

**Decision.** Details left open by D152's `install.sh` contract, fixed during
implementation.

- **URLs.** Default (no `ATOMIC_ROUTER_VERSION`):
  `https://github.com/aimlapi/atomic-router/releases/latest/download/<asset>` and
  `.../latest/download/SHA256SUMS`. Pinned: the value is used verbatim as the tag in
  `https://github.com/aimlapi/atomic-router/releases/download/<tag>/<asset>` and
  `.../<tag>/SHA256SUMS` (no `v` normalization). Asset names are
  `atomic-router-<target>.tar.gz`; target map: Linux `x86_64`/`amd64` →
  `x86_64-unknown-linux-gnu`; Darwin `arm64`/`aarch64` → `aarch64-apple-darwin`,
  `x86_64` → `x86_64-apple-darwin`; anything else exits 1 naming the supported list,
  with a WSL hint for `MINGW*`/`MSYS*`/`CYGWIN*`/`Windows_NT`.
- **Checksums fail closed before touching the install dir.** `SHA256SUMS` is parsed by
  exact filename match (`awk` field 2, tolerating a `*` binary-mode prefix) and compared
  lowercase; a missing entry, a missing `sha256sum`/`shasum`, or a mismatch exits 1
  with `install.sh: error: …` (mismatch prints expected and actual). No download is
  extracted or installed on failure.
- **Atomic install.** `install -m 0755` stages `.atomic-router.install.$$` in the target
  directory and `mv -f` renames it over `atomic-router`; no `sudo`. Any `mkdir`/`install`/
  `mv` failure exits 1 naming `ATOMIC_ROUTER_INSTALL_DIR`. `atomic-router --version` must
  succeed and print a non-empty line, which is reported as
  `Installed <version output> to <path>`; the next-steps block names
  `~/.atomic-router/config.toml`, `http://127.0.0.1:8789/`,
  `~/.atomic-router/admin.token`, `http://127.0.0.1:8788/mcp`,
  `docs/keys-needed.md` and `skill://router/atomic-router/SKILL.md` (plus a PATH note
  when the install dir is not on `PATH`).
- **Token.** `ATOMIC_ROUTER_GITHUB_TOKEN` is sent only as
  `Authorization: Bearer <token>` on the github.com download requests; the script uses
  plain `curl -L` (never `--location-trusted`), so curl drops the header on a cross-host
  redirect to the signed asset URL.
- **Test seam.** The installer adds no env var beyond D152's three: the fixture test
  redirects `https://github.com/...` to a loopback release stub through a `curl` PATH
  shim (still the real curl) and drives `uname` through a `uname` PATH shim, piping
  `install.sh` to `sh` on stdin (`curl | sh`-safe).
- **`--version`.** Already provided by clap's `version`; `main.rs` states
  `version = env!("CARGO_PKG_VERSION")` explicitly and a unit test pins the
  `atomic-router <CARGO_PKG_VERSION>` output; `p13_distribution.rs` asserts it on the
  built binary. `spec/data-shapes.md` §2 notes the flag.

**Refs.** D152; `install.sh`; `crates/atomic-router/src/main.rs`;
`crates/atomic-router/tests/p13_distribution.rs`; `spec/data-shapes.md` §2.

**Tests.** `cargo test -p atomic-router --test p13_distribution` (9 tests: `--version`;
latest default `~/.local/bin` install with SHA256SUMS verification, next steps,
idempotent re-run and no auth header; pinned tag with Linux/Darwin x86_64/Darwin arm64
asset selection and bearer header; checksum mismatch; missing checksum entry; missing
sha tool; unsupported platform + WSL hint; unwritable install dir naming
`ATOMIC_ROUTER_INSTALL_DIR`; HTTP 404 download failure) and the `main.rs` unit test.
`shellcheck install.sh` is clean (0.11.0).

---

### D170. Release pipeline: eight wasm assets, both macOS binaries, `SHA256SUMS`, dry run and CI shellcheck (Stream 8 of D152)

*2026-12-24*

**Decision.** Implements D152's release and CI changes.

- **Wasm job.** Builds and uploads all eight provider wasms: the five existing plus
  `atomic_router_provider_atomic_mail.wasm`, `..._jev.wasm`, `..._jobs.wasm`.
- **Binary job.** Explicit target matrix so every D152 asset is produced:
  `ubuntu-latest` → `x86_64-unknown-linux-gnu`, `macos-latest` →
  `aarch64-apple-darwin`, `macos-13` → `x86_64-apple-darwin`; each runs
  `cargo build --release --target <target> -p atomic-router` and tars
  `target/<target>/release/atomic-router` as
  `atomic-router-<target>.tar.gz`. (Previously only one macOS asset depended on the
  runner architecture.)
- **Release job.** Checks out the repo, downloads all artifacts into `dist`, copies
  `install.sh` to `dist/install.sh`, deletes any stale `dist/SHA256SUMS`, regenerates it
  with `sha256sum` over every other file in `LC_ALL=C` glob order, lists `dist`, then on
  a tag runs `gh release create` or `gh release upload --clobber` with `dist/*` (the
  regenerated `SHA256SUMS` is clobbered with the rest). On `workflow_dispatch` the job
  runs as a dry run: it prints the file list and `SHA256SUMS` and skips create/upload.
  A release therefore carries 12 hashed files (8 wasms + 3 binaries + `install.sh`) plus
  `SHA256SUMS`.
- **CI.** `ci.yml` runs `shellcheck install.sh` (installs shellcheck via apt when the
  runner lacks it), builds the ten wasm steps of the AGENTS.md verification sequence
  (adds `atomic-mail`, `jev`, `jobs`, `test-dep-plugin`) and runs the seven provider
  host-target unit-test lines (adds `atomic-mail`, `jev`, `jobs`).

**Refs.** D152; `.github/workflows/release.yml`; `.github/workflows/ci.yml`.

**Tests.** `shellcheck install.sh`; `cargo test -p atomic-router --test p13_distribution`;
the `workflow_dispatch` dry run lists the 13 release files; the tag acceptance run
happens in the final integration stream.

---

### D179. Release binary matrix: `x86_64-apple-darwin` cross-built on `macos-latest` (`macos-13` retired)

*2026-12-24*

**Context.** The `v0.1.0` Release workflow's
`binary (atomic-router-x86_64-apple-darwin.tar.gz)` job stayed queued forever: the
`macos-13` hosted runner image was retired in December 2025. D170's matrix mapped
`macos-13` → `x86_64-apple-darwin`.

**Decision.** The `x86_64-apple-darwin` matrix entry now uses `os: macos-latest`
(arm64) and cross-compiles via the existing
`rustup target add ${{ matrix.target }}` + `cargo build --release --target
${{ matrix.target }} -p atomic-router` + `tar -czf ... -C target/${{ matrix.target }}/release
atomic-router` steps. The three assets (`atomic-router-x86_64-unknown-linux-gnu.tar.gz`,
`atomic-router-aarch64-apple-darwin.tar.gz`, `atomic-router-x86_64-apple-darwin.tar.gz`),
the `wasm` job and the `release` job are unchanged; no other workflow job used a retired
runner (`macos-latest` and `ubuntu-latest` only). Verified locally on the arm64 Mac:
`rustup target add x86_64-apple-darwin`, `cargo build --release --target
x86_64-apple-darwin -p atomic-router` succeeds and `file` reports Mach-O 64-bit x86_64.
The `v0.1.0` tag is re-pointed at this fix before any release is published.

**Refs.** D170, D152; `.github/workflows/release.yml`.

**Tests.** Local cross-build + `file` + `tar -tzf`; YAML parse of
`.github/workflows/release.yml`; `cargo fmt --check`.

---

### D247. Auto-update: GitHub release check, signed staged binary, apply/restart (exit 75 or execv), crash-loop guard, plugin update

*2026-12-26*

**Decision.** The router updates itself from its GitHub releases with one background task
and four admin ops. **Check.** Stable channel (default) reads the tag from the existing
`github_latest_tag` web redirect (`https://github.com/<repo>/releases/latest` → 302 → tag)
and builds deterministic asset URLs `releases/download/<tag>/<asset>` — no API quota;
`channel = "prerelease"` lists `GET /repos/<repo>/releases?per_page=10` with `ETag` /
`If-None-Match` (304 keeps state). `ATOMIC_ROUTER_GITHUB_API_BASE_URL` (default
`https://api.github.com`) is the test seam next to the existing
`ATOMIC_ROUTER_GITHUB_BASE_URL`; `ATOMIC_ROUTER_GITHUB_TOKEN` is sent only to GitHub
origins and never logged or returned. The asset is matched from the **compile-time**
target triple captured by `build.rs` (`ATOMIC_ROUTER_TARGET`) —
`atomic-router-x86_64-unknown-linux-gnu.tar.gz`, `atomic-router-aarch64-apple-darwin.tar.gz`,
`atomic-router-x86_64-apple-darwin.tar.gz`; any other target is `unsupported_platform`
(no "closest" asset; no Linux aarch64 in v0.4.0). **Verify (fail closed).** Download
`SHA256SUMS` + `SHA256SUMS.minisig`; verify the Ed25519 minisign signature over
`SHA256SUMS` with the embedded public key (`crates/update/src/pubkey.rs`) and require the
trusted comment `atomic-router <tag>` (binds the tag); `[update] minisign_pubkey` overrides
the key for forks; then the asset's SHA-256 from `SHA256SUMS`, the GitHub asset `digest`
when the API path carries one, and finally run the staged binary `--version` (5 s timeout,
no config) expecting exactly `atomic-router <version>`. The release workflow signs
`SHA256SUMS` with `minisign -S -E -m SHA256SUMS -t "atomic-router ${TAG}"` after checksums
and uploads `SHA256SUMS.minisig`; the secret `MINISIGN_SECRET_KEY` is a GitHub secret
(absent secret → the step fails in CI, releases cannot be unsigned). **Stage.**
`<managed_dir>/updates/` (0700): `state.json` (0600), `.lock`, `<version>/` with the asset,
`SHA256SUMS`, `SHA256SUMS.minisig` and the extracted `atomic-router` (0755), `previous/`
with the last-known-good binary. Downloads stream to `<asset>.part` (0600) and are renamed
on complete; caps: asset 128 MiB, extracted binary 256 MiB, `SHA256SUMS` 1 MiB, signature
64 KiB; strict tar extraction (exactly one regular file named `atomic-router`, no absolute
or `..` paths, entry and size caps); state writes are temp + rename + fsync; one staged
version at a time. **Apply/restart.** `POST /update/apply` returns 202
`{status:"applying", from_version, to_version, restart, restart_in_ms}` and schedules the
restart ~300 ms later: stop accepting, drain in-flight requests up to `[update]
drain_timeout_s` (10 s), copy the staged binary to a sibling temp in the install directory
(0755, fsync), rename over the running executable (the running inode survives), then
service mode (`XPC_SERVICE_NAME`, or `INVOCATION_ID`/`JOURNAL_STREAM`) exits **75** and
the supervisor restarts it (launchd `KeepAlive`, systemd `Restart=on-failure`), while a
foreground process `execv`s the new binary with the original argv. No helper, no
`SO_REUSEPORT`, no `systemctl`/`launchctl` call from inside — strict stop-then-start, so
the configured ports are free and no busy-port fallback fires. **Crash-loop guard.**
`pending {from_version, to_version, boots, backup_path, started_at}` is written before the
rename; each boot increments `boots`; after more than 2 failed boots the previous binary
is restored, `rolled_back` recorded and the process exits 75 again; a successful readiness
clears `pending`. **Plugins.** With `[update] update_plugins = true`, after the binary
restart each installed plugin whose `source_ref` is exactly
`github:aimlapi/atomic-router:v<old>:<asset>` is reinstalled from the new tag through the
existing install path; a failure keeps the old wasm and records `plugin_error` — it never
rolls the binary back and never rewrites `config.toml`. **Background.** One task after
readiness: first check 90 s + jitter 0–90 s, then every `check_interval_s` (86400) ±
jitter 0–30 min, single-flight; failures back off 1 h → 24 h (±10 %, honouring
`Retry-After` / `x-ratelimit-reset`); a found update auto-downloads once;
`enabled = false` disables everything, `check_interval_s = 0` keeps manual checks.
State machine: `idle | checking | available | downloading | staged | applying | error`
plus the `rolled_back` flag; `ignored_version` suppresses one exact version. **Surfacing.**
Admin ops 21–24 (`admin_update_info` `GET /update`, `admin_update_check` `POST
/update/check`, `admin_update_apply` `POST /update/apply`, `admin_update_ignore` `POST
/update/ignore`); agent-visible `update` object in the `search_tool` and
`admin_connect_info` JSON text only when a newer/staged version exists;
`_meta["io.atomic-router/update"] = {available, version, staged}` on every successful
`tools/call` result when known; one static sentence in `INSTRUCTIONS` naming
`admin_update_info`. Admin UI: a global update banner (available/downloading → staged
"Restart & update" + Release notes link + Later + Skip this version → applying → updated),
"Check now" and "Last checked" in Settings; no blocking modal, no auto-restart. Not in
v0.4.0: sticky `last_bound` fallback ports (the UI hint says to run `atomic-router
connect`), Windows, delta/resumable downloads, release-note rendering, in-process Sigstore.

**Why.** The router is installed as a user service with a fixed binary path and GitHub
release assets; polling the releases page every day is polite (no unauthenticated REST
quota on the stable path) and the existing install path already pins
`github:org/repo:tag:asset`. `SHA256SUMS` alone is not a signature (a CDN/repo tamper
changes both asset and sums); Ed25519 minisign over `SHA256SUMS` with a version-bearing
trusted comment costs one CI step and a ~200-line verifier, and fail-closed is safe
because the old binary keeps serving. Service supervisors restart on non-zero exit
(exit 75) and a foreground run needs no supervisor (execv); refusing `SO_REUSEPORT`
avoids two processes serving the same SQLite database. The crash-loop guard is the
smallest thing that makes replacing a running binary safe: a staged binary that passes
`--version` can still fail to boot. Plugins are pinned to the old tag in the user's
written `config.toml` (`[plugins] default` was copied on first boot), so binary-only
updates would leave provider fixes behind. Research: `r1-auto-update` (state machine,
GitHub etiquette, minisign Ed25519 vs SLH-DSA 2.x default, trusted-comment downgrade
argument, exit-code/execv comparison, `_meta` vendor-key legality in MCP 2026-07-28).

**Cost.** A new host crate (`atomic-router-update`), a minisign keypair to guard
(`MINISIGN_SECRET_KEY` + public key in the repo), a release-workflow signing step, exit
75 semantics in `main.rs`, a second state directory under the managed dir, and a restart
that briefly drops the listeners and in-flight streams after `drain_timeout_s`. A failed
release cannot be patched without a new tag (key rotation is a release). Update text is
never rendered as HTML (release notes are an external link).

**Refs.** `spec/data-shapes.md` §2 `[update]`, §6 (`UpdateInfo`, ops 21–24), §7 (MCP
`_meta` and `update` fields); `spec/security.md` (update trust model);
`docs/usage.md` "Updates"; `docs/self-hosting.md` (update state, signing, release
workflow); `crates/update/` (package `atomic-router-update`); `.github/workflows/release.yml`;
`crates/atomic-router/src/{main.rs,lib.rs,runinfo.rs}`; `crates/control`, `crates/mcp`;
research `v04/research/r1-auto-update/report.md`; D152 (GitHub ids), D180 (busy-port
fallback), D196 (`run.json`), D197 (service units), D248 (`timeout_ms` rebuild note).

**Tests.** `crates/update` unit tests: semver compare (tags like `v0.4.0`, prerelease
ordering, non-semver ignored); target→asset mapping (three triples + unknown);
minisign verification fixtures (valid, wrong key, wrong trusted comment, missing
`.minisig`, tampered asset → `last_error.kind = signature|checksum`, no replace); tar
extraction strictness; state round-trip and version dir cleanup; boot-guard counter and
rollback. Integration (`crates/atomic-router/tests`): fake GitHub web/API server (stable
redirect → tag → sums → asset, prerelease ETag/304, 403 + `Retry-After`, 404 then 200 with
token, token never sent off-origin); `admin_update_info/check/ignore/apply` REST↔MCP
parity, 409 `update_not_staged`, 202 body; restart: service env → exit 75, foreground
`execv`, `run.json` removed and rewritten; two failed boots restore the previous binary;
plugin refresh from the old tag; MCP `_meta["io.atomic-router/update"]` and the `update`
field present only when a newer version exists; UI vitest for banner states. `p13`
release-consistency test keeps `[plugins] default` on the release tag.

---

### D257. v0.4.0 review-wave fixes: contract 0.3.0, header clamps, update restart/verify hardening, analytics concurrency, MCP arg flexibility, UI fixes, docs/coherence sweep

*2026-12-26*

**Decision.**
- **Provider contract 0.3.0.** The `timeout-ms: option<u64>` fields added to `record
  model` and `record manifest` by D248 change the positional component-model record ABI,
  so the contract is `atomic-router:provider@0.3.0` (supersedes D248's "contract stays
  0.2.0" rule). The host instantiates only components typed by the 0.3.0 package whose
  `describe().contract` is `"atomic-router:provider@0.3.0"`; old 0.2.0 wasms are recorded
  `status = 'incompatible'` with an actionable `status_error` (rebuild/refresh the
  plugin), and v0.3.1 shipped plugins must be refreshed — `[update] update_plugins`
  reinstalls installed plugins pinned to this repo's old release tag from the new tag.
  `wit/provider.wit` carries the 0.3.0 package line; the provider-contract spec WIT block
  stays verbatim identical.
- **Per-request timeout headers.** A nonzero header value is clamped to its ceiling:
  `x-atomic-router-timeout-ms` to `min(header, total_ms)` when `total_ms > 0` (else 30
  days), `x-atomic-router-first-event-ms`/`x-atomic-router-idle-ms` to 30 days,
  `x-atomic-router-keepalive-ms` to `1000..=300000`; `0` disables that deadline for the
  request on all four headers; malformed values are ignored. `details.deadline` includes
  `analytics_query_ms` (the 3 s analytics reader deadline).
- **Update hardening.** `POST /update/apply` with `[update] enabled = false` is 409
  `conflict` `details.reason = "update_disabled"`; `POST /update/ignore {"version": null}`
  clears `ignored_version`; `release_url` is always `https://`; apply re-verifies the
  staged file's hash and `--version` before replacing the binary; restart exits 75 in the
  SIGTERM apply window under a supervisor; readiness is marked only after the servers
  serve; staging takes the state lock; the background update loop refreshes installed
  plugins from the old tag (`update_plugins`).
- **Analytics concurrency.** The analytics query runs without blocking the writer (its
  own read-only reader connection; the Tokio worker is not blocked and the reader mutex
  is not held across the query); an empty bucketless, ungrouped query returns `rows: []`;
  `source = attempts` counts `requests` as a per-group distinct count (rows/totals may
  over-count across groups).
- **MCP arg flexibility.** `admin_update_ignore` accepts `{"version": null}`; MCP tool
  arguments tolerate omitted/null optional fields (update ops, analytics query, records
  list); catalog `tools/call` honours the entry's per-entry `timeout_ms`.
- **Admin UI fixes.** The SPA fallback serves any committed `ui/dist` file (fonts, Inter
  OFL notice) before `index.html`; the Analytics page, update banner and Settings About
  card; CSV formula-injection guard covers leading whitespace; `release_url` is
  scheme-validated (`https://`); the update banner/About card show the deployed version.
- **Docs and coherence sweep.** Every owned doc/spec updated for D247–D257: telemetry §16
  keeps only the D255 truth; wire vs content commit points and keepalive in usage,
  architecture and `llm-chat-request.md`; D251 restored verbatim (append-only); migration
  0006 (D248) documented in data-shapes §1, architecture §9 and L2; sign command matches
  `.github/workflows/release.yml` (`minisign -S -s <key_file> -m SHA256SUMS -t
  "atomic-router ${TAG}" -x SHA256SUMS.minisign`, no `-E` with `-s`, key file carries
  Ed25519); stack pins (`@solidjs/router` 0.16.3, kit deps, anti-slop tooling);
  dynamic-catalog counts approximated; `admin_*` counts 25; implementation-plan counts
  and excluded-crate wording; open-questions state line and Q87 wording; ADR bounds
  D1–D257 (data-shapes D79–D257).

**Why.** The v0.4.0 review wave (coherence, docs, security, user tryouts) found
truthfulness drift and edge-case mismatches against D247–D256; the contract bump is
forced by the positional record ABI rather than an optional additive field.

**Cost.** All shipped plugins are rebuilt for 0.3.0 and pre-0.4.0 wasms are
`incompatible` until refreshed; docs/spec churn across all owned files.

**Refs.** `spec/provider-contract.md`, `spec/data-shapes.md` (§1, §2, §4, §6, §9),
`spec/security.md`, `spec/L2-components.md`, `spec/L4-tech.md`,
`spec/implementation-plan.md`, `spec/open-questions.md`, `spec/glossary.md`,
`spec/L3-flows/*`, `docs/{usage,architecture,vision}.md`; `wit/provider.wit`;
`crates/ingress/src/tool_loop.rs`; `crates/control/src/{update,analytics}.rs`;
`crates/update/src/*`; `crates/admin-ui/src/lib.rs`; `.github/workflows/release.yml`;
research `v04/research/{coherence,review-docs,review-security,review-user}/report.md`.

**Tests.** `p23_update` (5), `p24_analytics` (2), `p25_defaults_and_ops` (5),
`p26_mcp_update_surface` (3); `p0_boot`/`p11_dynamic_catalogs` schema version 6;
`p15` D248 200 + SSE error frame; p4/p18 counts 28/25; WIT diff against
`wit/provider.wit`; documentation link/anchor and stale-string greps.

---

### D258. v0.4.0 release: version bump, contract 0.3.0 default plugin tag v0.4.0, release contents and verification

*2026-12-26*

**Decision.**
- **Version 0.4.0.** `Cargo.toml` `[workspace.package] version = "0.4.0"` (all 27 workspace
  members inherit; `Cargo.lock` refreshed), `ui/package.json` and `ui/package-lock.json`
  `0.4.0` (root package and `packages[""]`), `config/default.toml` `[plugins] default`
  `github:aimlapi/atomic-router:v0.4.0:atomic_router_provider_aimlapi.wasm`,
  `PluginsConfig::default()` and its config test, `spec/data-shapes.md` default block and
  telemetry example `app_version` `0.4.0`. Current-version test fixtures follow the tag:
  `p23_update_mark_ready_refreshes_default_plugins` (old tag `v0.3.0` → current `v0.4.0`)
  and `update_flow::mark_ready_clears_pending_and_refreshes_plugins` (staged version dir
  uses `current_version()`). Historical `v0.3.1` notes in provider-contract/usage/flow
  docs, the `v9.9.9` update fixtures, the `plugins.rs` old-tag tests and the installer
  stub fixtures stay unchanged. ADR bound headers move to D1–D258 (data-shapes
  D79–D258). `ui/dist` embeds no version string and is unchanged by the bump.
- **Contract 0.3.0.** `wit/provider.wit` and the provider host use
  `atomic-router:provider@0.3.0` (D257); the eight shipped plugins rebuild against it.
  Plugins built for `0.2.0` (the v0.3.1 assets) are `incompatible` with an actionable
  `status_error` until reinstalled or refreshed by `[update] update_plugins` from the
  `v0.4.0` release assets. The `spec/provider-contract.md` WIT block is byte-identical to
  `wit/provider.wit` (only the markdown fence differs).
- **Release contents.** The v0.4.0 wave D247–D257: signed self-update and boot guard
  (D247); keepalive, timeout model, per-request overrides and contract 0.3.0 (D248, D257);
  aimlapi-only default plugins (D249); user usage analytics rollups, query op, CSV,
  percentiles and empty-row semantics (D251, D256, D257); admin UI on the AI/ML API UI
  kit with the Analytics source switch, update banner/About card and the retaken
  admin UI screenshot (D252, D257; `docs/assets/admin-ui.png` retaken 1800×1543, 633,511 B);
  public presentation (D253); anti-slop gates (D254); integration (D256); review-wave
  fixes and docs/coherence sweep (D257). Release assets: `atomic-router-<target>.tar.gz`
  for the three targets (Linux x86_64; macOS aarch64, x86_64), `SHA256SUMS`, `SHA256SUMS.minisig`, `install.sh`, the eight
  provider wasms (0.3.0) and the bundled skills.
- **Docs/spec truth deltas.** `docs/self-hosting.md` documents that
  `POST /update/ignore {"version": null}` clears `ignored_version`; `spec/data-shapes.md`
  lists `staged_verification_failed` among update-apply 409 `details.reason`s, documents
  `StagedBinary.sha256` = extracted executable SHA-256 (`latest.sha256` stays the asset
  archive SHA-256), bounds percentiles to the last 30 days of the requested range and
  1,000,000 `ok` values per aggregate (overflow → `null`), and names the analytics
  deadline message `analytics query exceeded the 3000 ms deadline`
  (`details.deadline = "analytics_query_ms"`); `docs/usage.md` §15 matches
  (`percentiles` 30-day/1,000,000 cap, timeout 504 message and deadline); the plugin
  issue template names `atomic-router:provider@0.3.0`.
- **Release signing.** The release workflow signs `SHA256SUMS` with minisign 2.0.1 using
  the Ed25519 GitHub secret `MINISIGN_SECRET_KEY` (configured; a missing secret fails the
  step): `minisign -S -s <key_file> -m SHA256SUMS -t "atomic-router ${TAG}"
  -x SHA256SUMS.minisig` (the key file carries Ed25519, no `-E` with `-s`). The built-in
  public key verifies `SHA256SUMS.minisig` and the trusted comment binds the tag
  (D247); forks override `[update] minisign_pubkey`.
- **Telemetry.** Design-only in v0.4.0: no client, endpoint, token, `[telemetry]` usage
  keys, admin ops or `telemetry` CLI subcommand — v0.4.0 sends nothing (D255). The
  telemetry implementation (first-party collector, snapshot, opt-out, GitHub-native
  baseline) is deferred out of v0.4.0 to a later release (D255).
- **Verification summary.** `cargo fmt --check` pass; host clippy (11 excludes) and
  guest clippy (10 wasm crates) `--all-targets -- -D warnings` pass; `cargo check
  --workspace` (11 excludes) `--all-targets` pass; ten `wasm32-wasip2` release builds
  pass; eight provider `--lib` suites 46/26/28/36/29/25/20/30 = 240 passed; `cargo test
  --workspace` (11 excludes) 531 passed, 0 failed (incl. `p13_release_version_consistency`);
  `cargo test -p atomic-router-conformance` 10 passed; UI `npm ci`, `npm run build`
  (250 modules), `typecheck`, `test` (5 files, 39 passed), `arch`, `knip`, `dup`
  (11 clones, 1.11%) pass and `ui/dist` stays clean; `cargo machete --skip-target-dir`
  pass; `cargo deny --offline check bans` bans ok; banner freshness check ok; edited
  markdown links 0 bad; four bundled skills 56,347 B ≤ 65,536 B. Screenshot verified
  from a temp HOME with five seeded requests/attempts and matching hourly rollups:
  `/analytics` 7d/day/group_by=model in light theme shows KPIs 5 / 20.00% / 810 in /
  $0.003413 / 954 ms, the stacked chart, four rows and totals; Requests/Attempts
  toggles are 80 px wide and adjacent (`277+80 == 357`) with no overlap.

**Why.** Cut the v0.4.0 release from the review-wave tree: the version and default
plugin tag must match the release tag, the contract is 0.3.0, and the docs/spec must
state the exact behavior the code shipped.

**Cost.** Fresh boots fetch the `v0.4.0` aimlapi plugin; pre-0.4.0 plugins are
`incompatible` until refreshed; release signing requires the `MINISIGN_SECRET_KEY`
secret; telemetry ships later (D255).

**Refs.** `Cargo.toml`, `Cargo.lock`, `ui/package.json`, `ui/package-lock.json`,
`config/default.toml`, `crates/config/src/schema.rs`, `crates/atomic-router/tests/p23_update.rs`,
`crates/update/tests/update_flow.rs`, `spec/data-shapes.md`, `spec/provider-contract.md`,
`spec/implementation-plan.md`, `docs/{usage,self-hosting,architecture,vision}.md`,
`docs/assets/admin-ui.png`, `llms.txt`, `.github/ISSUE_TEMPLATE/plugin.yml`,
`.github/workflows/release.yml`, `wit/provider.wit`.

**Tests.** `p13_release_version_consistency`; `p23_update` (10); `update_flow` (25);
`cargo test --workspace` 531; conformance 10; UI 39; full v0.4.0 gate sequence above.

---

### D260. v0.5.0 release train: contract 0.4.0, router/plugins repo boundary, versions

*2026-12-27*

**Decision.** Release target is router **v0.5.0** with provider contract
**`atomic-router:provider@0.4.0`** (the contract bump is OAuth-only, D270). The router
repository keeps exactly `crates/provider-aimlapi`, `crates/test-plugin`,
`crates/test-dep-plugin`, `crates/provider-sdk`, `wit/` and `crates/conformance`; the seven
other provider crates move to the new public repository `aimlapi/atomic-router-plugins`
(D262). `[plugins] default` stays the single aimlapi GitHub id at the release tag
(`github:aimlapi/atomic-router:v0.5.0:atomic_router_provider_aimlapi.wasm`);
`DEFAULT_PROVIDER_ASSETS` is trimmed to that one asset; the router release workflow builds
and uploads only the aimlapi wasm (test fixtures build in CI only). The plugins repository
carries workspace version `0.1.0`, tag `v0.1.0`, `contract = "0.4.0"`,
`min_router_version = "0.5.0"`. Old `github:aimlapi/atomic-router:v0.4.0:<asset>` ids remain
installable forever but stop receiving fixes after v0.5.0. Verification commands drop to 4
workspace excludes (sdk, test-plugin, test-dep-plugin, provider-aimlapi), 3 guest clippy/wasm
entries and 1 provider `--lib` line.

**Why.** One release tag per repo keeps `[plugins] default` simple and makes the router
release independent of plugin publishing; the plugins repo versions on its own cadence
(contract-gated), and the router repo stops building seven wasms it no longer owns.

**Cost.** Existing users of the seven moved plugins must reinstall from the registry
(old ids frozen); AGENTS.md/spec/CI command lists change; a contract bump touches both
repos (D262 drift check).

**Refs.** `Cargo.toml`, `config/default.toml`, `crates/update/src/plugins.rs`,
`.github/workflows/{ci,release}.yml`, `spec/implementation-plan.md`, `AGENTS.md`, D259.

**Tests.** `p13_release_version_consistency`; `workspace_deps`; full v0.5.0 gate.

---

### D274. CI e2e smoke: script + loopback stub + empty network namespace

*2026-12-27*

**Decision.** Add `scripts/e2e-smoke.sh` (bash 3.2-safe; flags `--binary`, `--plugin-wasm`,
`--profile full|boot`, `--with-realtime`, `--require-loopback-only`, `--summary`, `--out-dir`,
`--expect-version`) and `scripts/e2e_smoke_stub.py` (Python stdlib loopback upstream with
hit counters and a minimal WebSocket for realtime). The 39-probe matrix (P0–P39) boots the
real binary from an empty temp HOME with `[plugins] default = []`, `[update] enabled =
false`, no keys and loopback hosts, installs the local test-plugin wasm with `file:<abs>`,
and exercises health/readiness/metrics, UI and admin REST fail-closed, MCP 2026-07-28,
every data-plane surface through the sandboxed wasm, records/analytics, offline update
(`enabled=false, idle`; apply 409 `update_disabled`) and graceful SIGTERM. Zero provider
traffic is structural and proven with `sudo unshare -n` (lo only) on Linux plus stub hit
counts. `ci.yml` gets a parallel `smoke` job (release binary + test-plugin wasm, full
matrix with realtime, shellcheck); `release.yml` adds a `smoke` matrix after `binary`
(Linux tarball full, macOS tarballs `boot`) and `release.needs += smoke`. No harden-runner,
no new router endpoint.

**Why.** The shipped artifact and release tarball are the only things the existing suites
never touch; a shell + stdlib stub stays out of the cargo graph and is operator-runnable.

**Cost.** ~3–6 runner-minutes per PR; stub bodies mirror `tests/support/mod.rs` (drift is a
smoke failure); `unshare` depends on runner privileges (falls back to structural proof).

**Refs.** `scripts/e2e-smoke.sh`, `scripts/e2e_smoke_stub.py`, `.github/workflows/ci.yml`,
`.github/workflows/release.yml`, `spec/implementation-plan.md`, `docs/self-hosting.md`.

**Tests.** smoke self-check (bad wasm fails at install; `--ready-timeout 0` fails fast);
CI `smoke` job; `--profile boot` on macOS.

---

### D281. v0.5.0 integration: seven-stream union merge, real registry index seam, 39 ops, release version 0.5.0 / contract 0.4.0

*2026-12-27*

**Decision.** Merge the v0.5.0 streams (S1 plugins-core, S3 OAuth/contract 0.4.0/aimlapi 3D,
S2 plugin updates, S4 runtime scale, S7 UI, S5 e2e smoke, S8 design assets) onto
`stream/integration` as a union: workspace `Cargo.toml` members/deps and `Cargo.lock`
regenerated (not hand-merged), config blocks `[registries]`/`[oauth]`/`[limits]`/`[update]`/
`[timeouts] registry_sync_ms` unioned with `config/default.toml == Config::default()`,
migrations `0007_registries` → `0008_plugin_updates` → `0009_oauth` → `0010_descriptor_snapshot`
dispatched in numeric order (fresh `user_version` 10), `provider-host` OAuth hook and cache
fields side by side, registry routes/ops before OAuth routes/ops and the op table contiguous
1–39 (`admin_ops().len() == 39`: 25 base + 26–29 updates + 30–35 registries + 36–39 OAuth),
docs/spec conflicts resolved as union, and `.github/workflows/{ci,release}.yml` keeping the
trimmed 4-exclude / 3-guest lists plus the `smoke` job (`release.needs` includes `smoke`).
The plugin update service's placeholder `EmptyRegistryIndex` is replaced with a real
`StoreRegistryIndex` over the `registries` rows (one ETag conditional GET per stale
registry, 304 reuses the cached index, per-registry `RegistryError`s). The seven moved
provider crates and their moved `skills/atomic-mail`/`skills/jobs` copies are deleted from
the router tree (the plugins repo owns them); the router embeds only the four bundled
skills. Release identity bumps to router v0.5.0 across `Cargo.toml`, `Cargo.lock`,
`ui/package.json`/`package-lock.json`, `config/default.toml`,
`PluginsConfig::default`, `spec/data-shapes.md`, the update tests and the p23 fixture
expectations; the SIGINT/SIGTERM handlers are registered eagerly before the readiness line
(`tokio::signal::unix::signal` at boot, not on first poll of the spawned task) to close the
p23 SIGTERM race.

**Why.** The streams were developed against disjoint write sets and a shared plan; a union
merge preserves every stream's contract while integration owns the seams (registry index,
op order, migration dispatch, config, version, `ui/dist`, ADR index) and the single
coherent v0.5.0 tree.

**Cost.** One integration commit over the seven stream commits; the old
`github:aimlapi/atomic-router:v0.4.0:*` ids stay installable but the default plugin tag is
now v0.5.0; `EmptyRegistryIndex` remains only as a test seam.

**Refs.** `crates/control/src/registries.rs` (`StoreRegistryIndex`),
`crates/control/src/plugin_updates.rs`, `crates/control/src/lib.rs`,
`crates/atomic-router/src/lib.rs`, `crates/store/src/db.rs`, `crates/provider-host/src/lib.rs`,
`config/default.toml`, `Cargo.toml`, `docs/decisions/18-release-distribution-updates.md`,
D260–D279, D280.

**Tests.** `p13_release_version_consistency`, `p25_defaults_and_ops`, `p4_mcp_admin`,
`p27_registries`, `p28_plugin_updates`, `p29_oauth`, `p30_plugin_scale`, `p23_update`,
`workspace_deps`, full v0.5.0 verification gate (39 ops, `user_version` 10).

---

### D302. v0.6.0 release train: router v0.6.0, plugins v0.2.0, contract stays 0.4.0, plugins `min_router_version 0.6.0`

*2026-12-27*

**Decision.** Router release **v0.6.0**; plugins repo (`aimlapi/atomic-router-plugins`)
release **v0.2.0**. The provider contract stays **0.4.0** (no WIT change: D290–D309 only
change descriptor contents within the existing validation, host caps/defaults and host
behavior; `wit/provider.wit` is untouched). Consequences:

- `[workspace.metadata.atomic-router]` in the plugins repo: `contract = "0.4.0"` unchanged,
  `min_router_version = "0.6.0"` (the plugins rely on the new host behavior: 16 KiB schema
  cap acceptance, `sync_ms` 45 min / `describe_ms` 30 s / `cpu_budget_ms` 120 s /
  `memory_mib` 512, `usd`-authoritative cost, `sort_price` usd fallback, OAuth sync wake).
  Its `ROUTER_PINNED_TAG` in `.github/workflows/ci.yml` stays `v0.5.0` until the router
  v0.6.0 tag exists (the WIT drift diff stays green since WIT is unchanged), then is bumped to
  `v0.6.0` in the release stream so the drift/conformance jobs run against v0.6.0.
- Plugins repo version `0.2.0` (`Cargo.toml`, `Cargo.lock`, `RELEASING.md` tag `v0.2.0`);
  7 wasm assets (atomic-mail removed, D301) + `SHA256SUMS` + `registry.json` regenerated
  against the release assets by the release workflow (one owner at integration with
  `registry-gen`, never hand-edited).
- Router version `0.6.0` (`Cargo.toml`, `Cargo.lock`, `ui/package.json`/lock,
  `config/default.toml`, `PluginsConfig::default` default plugin id tag `v0.6.0`,
  `spec/data-shapes.md`, `spec/implementation-plan.md`, release tests
  `p13_release_version_consistency`/`p25_defaults_and_ops`).
- Plugin update: an installed v0.1.0 plugin is offered v0.2.0 only once router ≥ 0.6.0
  (exact contract 0.4.0 and `min_router_version 0.6.0 <= current`); v0.1.0 wasms keep
  working on v0.6.0 (same contract) but the old catalogs are replaced after the update
  triggers a v2 sync (D292).
- Registry `aimlapi/atomic-router-plugins` index v0.2.0 commits `registry.json` via the
  release workflow; the router's boot default remains the aimlapi plugin at the v0.6.0 tag.
- No contract bump procedure is run in v0.6; `sdk/`/`wit/` in the plugins repo stay the
  0.4.0 copies.

**Why.** Host behavior changes are backward compatible at the contract level; keeping 0.4.0
avoids a coordinated contract bump and a re-vendored WIT, while `min_router_version 0.6.0`
prevents installing v0.2.0 plugins on old routers that would reject 16 KiB schemas,
trap large syncs or double-count `usd`.

**Cost.** Two repos released a minor version apart; router v0.5.0 → v0.6.0 and plugins
v0.1.0 → v0.2.0.

**Refs.** D258, D260, D281; `Cargo.toml`, `Cargo.lock`, `ui/package.json`,
`config/default.toml`, `spec/data-shapes.md` §9, `spec/implementation-plan.md`;
plugins repo `Cargo.toml`, `RELEASING.md`, `.github/workflows/{ci,release}.yml`,
`registry.json`.

**Tests.** `p13_release_version_consistency`, `p25_defaults_and_ops`, `p4_mcp_admin`,
`p27_registries`, `p28_plugin_updates` fixtures at 0.6.0; plugins repo full verification +
CI drift job against `ROUTER_PINNED_TAG` (v0.5.0 then v0.6.0); release dry-run.
