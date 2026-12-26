# Boot config, settings, CLI, service mode, and connect

> Scope: boot config, settings precedence, CLI, service mode, connect, and operational commands.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D33. Boot settings come from one small file, read once at start

*2026-12-21*

**Decision.** Everything the router needs to start — listen addresses, database path, … —
comes from one small boot settings file, read once at start (Q32 = C). It is not
configuration: all configuration lives in the database and is dynamic (D24). The file's
format and location are still open — Q54.

**Why.** A daemon that binds ports and opens a database needs a few facts before a database
exists; a file is the quietest place for them. One read, no reload semantics.

**Cost.** A file the operator must find (its path is Q54); a wrong path fails boot.

---

### D45. Boot config: TOML at `~/.atomic-router/config.toml`, `--config` override, default state in the repo

*2026-12-21*

**Decision.** The boot settings file is **TOML** at `~/.atomic-router/config.toml`, overridable
with a single `--config <path>` argument (Q54 = B). The **default state of the config lives in
the router's repository**, so the default plugin list (D43) is visible to contributors like
any other file in the tree. It holds listen addresses, the database path and the default
plugins (D43).

**Why.** One predictable path, one flag to point elsewhere. Shipping the default state as a
repo file keeps the default plugin list reviewable instead of buried in code.

**Cost.** Two places to keep in step: the repo's default config and the settings the code
reads (Q66). Whether anything beyond listen addresses, database path and default plugins lives
in it is still open — Q66.

---

### D71. Boot config schema, managed directory layout and default ports

*2026-12-23*

**Decision.** TOML at `~/.atomic-router/config.toml` (or `--config <path>`), read once at
start; the default contents live in the repo at `config/default.toml`, are embedded in the
binary and written on first boot when the file is absent. Full schema (defaults):
`[listen] data = "127.0.0.1:8787"`, `mcp = "127.0.0.1:8788"`, `admin = "127.0.0.1:8789"`;
`[database] path = "~/.atomic-router/router.sqlite3"`; `[paths] managed_dir =
"~/.atomic-router"`; `[plugins] default = []` (plugin ids, D43); `[timeouts]`, `[limits]`,
`[telemetry]`, `[refresh]` as D59, D68, D77. No embedding keys in v1 (D70). Managed
directory layout: `config.toml`, `router.sqlite3`, `admin.token`, `plugins/<slug>/module.wasm`,
`plugins/<slug>/data/` (preopened as `/data`), `models/` (reserved). Relative paths resolve
against `managed_dir`. There is no other configuration file — everything else is in the
database (D24).

**Why.** "Configurable" named no surface, the managed directory had no path, default ports
were open.

**Cost.** The layout is fixed; moving it is a boot-config edit.

---

### D73. Settings: descriptors, host delivery, invocation snapshot, hot-swap semantics

*2026-12-23*

**Decision.** A setting descriptor is `{name, kind: string|secret|bool|number|url,
required, default?, description?}`. Values live in `settings.value` as text;
`admin_settings_set` validates the kind (bool `true`/`false`, number decimal, url absolute)
and returns 400 otherwise. Delivery: a module reads its own values through the host import
`get-setting(name) -> option<string>` (secrets included; the operator value, else the
default; `none` if unset) and sees only its own plugin's settings. **Snapshot**:
`provider_host` snapshots the plugin's settings when an invocation starts; the invocation
sees that snapshot for its whole life (in-flight calls keep the old value), new invocations
see the new value after `admin_settings_set` commits (hot-swap, no restart). A required
setting with no value and no default makes `invoke` return `provider-error{status:400,
code:"missing_setting", message:"<name>"}`; failover continues (D56). `admin_settings_list`
masks secrets unless `reveal=true` (D69).

**Why.** Credential delivery and in-flight hot-swap were undefined; the flow's
`invoke(…, credentials)` contradicted the WIT world.

**Cost.** Modules call `get-setting` inside an invocation; all values are strings validated
by kind.

---

### D101. Boot config validation: ranges, syntax and cross-field limits

*2026-12-23*

**Decision.** Boot config validation is total (amends D82: its "bad values" get rules):

- Keys absent from the file take their default shown in `spec/data-shapes.md` §2; unknown
  keys, bad TOML or a value violating a rule fail boot with a message naming the key.
- `[listen] data`, `mcp`, `admin`: `host:port` strings, non-empty host, port 0..=65535
  (port `0` = OS-assigned); two listeners may not share the same non-zero `host:port`.
- `[database] path` non-empty; `[paths] managed_dir` absolute or `~`-rooted, non-empty;
  `[plugins] default` an array of plugin-id strings (`github:<org>/<repo>:<tag>:<asset>`
  or a local absolute `.wasm` path).
- Timeouts: every value > 0 (`realtime_idle_s`, `realtime_max_s`, `describe_ms`,
  `install_ms` included).
- Limits: `max_instances >= 1`; `max_realtime_sessions` in `1..=max_instances`;
  `body_limit_bytes`, `max_plugin_bytes`, `telemetry_queue`, `memory_mib`, `tool_rounds`,
  `cpu_budget_ms` >= 1; `refresh_min_interval_ms >= 0`.
- `[telemetry] retention_days >= 0` (0 = keep forever).
- Add named test `p0_config_invalid_value_rejected` (a zero timeout and
  `max_realtime_sessions > max_instances` exit non-zero naming the key).

**Why.** Review #3 M-8: zero/negative timeouts, zero limits, `[listen]` syntax and the
session/instance relationship were undecided.

**Cost.** A few boot-time checks; all defaults valid.

---

### D102. Settings: `{"value": null}` clears a value; snapshot delivered through `shared::SettingsSource`

*2026-12-23*

**Decision.** Amends D73:

- **Unset.** `admin_settings_set` accepts `{"value": "…"}` (validated as the setting's
  kind, D73) **or `{"value": null}`**, which clears the operator value to `NULL` (the
  documented unset state: use the default) without kind validation. `Setting.value` is
  then `null`. An undeclared setting name is 404 `not_found`.
- **Snapshot mechanism.** `shared::settings::SettingsSource` is a trait
  `fn snapshot(&self, plugin_key: &str) -> SettingsSnapshot` (name → value text, operator
  value else default, unset omitted). `store` implements it; the composition root
  (`atomic-router`) constructs the source and injects it into `provider_host`.
  `provider_host` takes one snapshot per invocation when the invocation starts (before
  queueing) and uses it for the whole invocation, including `get-setting` and the
  `install()` hook; new invocations see new values. No new crate edge: `store` and
  `provider-host` already depend on `shared`.

**Why.** Review #3 M-9, M-10: `NULL = unset` was unreachable, and no allowed crate could
hand settings values to `provider_host` under the dependency allowlist.

**Cost.** `provider_host` holds a trait object; one extra `shared` module.

---

### D129. System-prompt injection: the router instruction

*2026-12-24*

**Decision.** Every chat request gets a short router-owned instruction prepended as the
first system message, controlled by a new boot config section:

```toml
[system_prompt]
enabled = true             # false = inject nothing
text    = ""               # "" = built-in default text built from mcp_url
mcp_url = ""               # "" = derived from the bound [listen].mcp listener
```

- **Effective MCP URL.** `mcp_url` when non-empty; otherwise `http://<host>:<port>/mcp`
  derived from the bound `[listen].mcp` listener: wildcard hosts become loopback
  (`0.0.0.0` → `127.0.0.1`, `::` → `[::1]`), IPv6 literals are bracketed, and a port-0
  listener uses its OS-assigned bound port.
- **Default text** (`default_system_prompt_text`, 266 chars at the default `8788` URL, tested
  ≤ 400): `This request is routed through atomic-router. The router exposes an MCP server at
  <mcp_url> with tools and skills: read the atomic-router skill
  (skill://router/atomic-router/SKILL.md) and use search_tool to discover tools, models
  and how to use them.` A non-blank `text` replaces it verbatim.
- **Injection point.** `ingress::prepare` after `decode_chat_request`, before the catalog
  tool merge and before planning: prepend `{role: "system", content: [{type: "text", text:
  instruction}]}` to the normalized request's `messages`, so it is the first system message
  before any client-provided system/developer message. It works identically for all three
  client wire formats (`/v1/chat/completions`, `/v1/responses`, `/v1/messages`) and for
  every provider module's upstream wire, in stream and non-stream, and in every tool-loop
  round (each round reuses the same normalized request, so the instruction appears once per
  payload). `translation::inject_system_prompt` owns the prepend and idempotency check.
- **Idempotency.** Nothing is added when the request's first message is already
  `role: "system"` and its concatenated text starts with the (trimmed) instruction — exact
  or prefix match — so a client that already carries it gets no second copy.
- **Chat only.** Decisions, embeddings, audio_tts, audio_stt and realtime have no system
  prompt and are untouched.
- **Validation.** `enabled` must be a boolean; `text` if non-empty must contain a
  non-whitespace character; `mcp_url` if non-empty must start with `http://` or `https://`,
  have a non-empty authority and contain no whitespace; bad values fail boot naming the key
  (`system_prompt.<key>`).

**Why.** The router sits in the inference path (MITM), and the client agent may not know
the router exists or that it exposes an MCP server with tools and skills. A short
instruction as the first system message makes the agent aware of the MCP endpoint, the core
`atomic-router` skill and `search_tool` without the client changing anything. Enabled by
default; `text`, `mcp_url` and `enabled` let the operator shape or disable it.

**Cost.** Every chat request (and every tool-loop round) carries one extra system message —
a small token cost and one extra system prompt before the client's own. This is a
deliberate configured exception to the transparency posture (D16, D60): the request
additions are now the catalog tool merge (D88) and the system-prompt injection (D129).
Disabled with `enabled = false`; a request that already starts with the instruction is
left unchanged.

**Refs.** D16, D47, D60, D88, D128; Q21; `spec/data-shapes.md` §2;
`spec/provider-contract.md` (chat request); `spec/L3-flows/llm-chat-request.md`;
`spec/glossary.md`; `crates/config/src/schema.rs`; `crates/translation/src/chat.rs`;
`crates/ingress/src/tool_loop.rs`; `crates/atomic-router/src/lib.rs`.

**Tests.** Config unit tests (defaults, types, validation, effective URL/text mapping,
wildcard/port-0); translation unit tests (first position in all 3 wire formats, idempotent
exact/prefix, no system message, no messages, blank instruction); integration
`crates/atomic-router/tests/p7_system_prompt.rs` (9 tests: all 3 client formats ×
stream/non-stream assert the injected first system message at the fake upstream before the
client system message; disabled absent; custom text; `mcp_url` override; `0.0.0.0:0`
wildcard maps to loopback; idempotent exact and prefix; tool-loop stream and complete keep
one copy in every round; embedding/decision/audio carry no injection; invalid config fails
boot naming the key). `p2_chat_stream_openai` updated to expect the injection before the
client user message. **EGM**: one fresh-context reviewer found 1×P2 + 3×P3 plus trailing
whitespace, all fixed: stale "nothing is injected into model requests" claims in
`spec/data-shapes.md` / `spec/L3-flows/mcp-skills.md` and the Q21 ledger row updated to
name D129; header citation/range drift (`data-shapes.md`, `provider-contract.md`,
`architecture.md`, `L2-components.md`); `valid_http_url` now rejects host-less authorities
(`http://:8788/mcp`, `http://?x`, `http://@/mcp`, bad ports/IPv6); a custom `text` is
inserted verbatim (trim only for the blank/prefix check); trailing whitespace removed.

---

### D180. Busy listener port falls back to an OS-assigned port on the same host; CLI listener overrides

*2026-12-25*

**Context.** A real user reported that `atomic-router` fails at boot with `bind data listener
127.0.0.1:8787: Address already in use` when another process holds one of the `[listen]`
ports. Port `0` already worked (`[listen]` validation accepts it and the readiness line
prints the bound addresses), but a non-zero busy port aborted startup.

**Decision.** The composition root binds each listener through `bind_listener(name,
configured)` (`crates/atomic-router/src/lib.rs`): it tries the configured `host:port`; on any
bind failure (busy port, privileged port, unresolvable host) it logs a WARN naming the
listener, the configured address, the bound address and the OS error, then binds the same
host on port `0` (OS-assigned). If the fallback bind also fails, boot fails with both
addresses named. Every self-reference uses the actual bound addresses, which are unchanged
in the readiness line (`listening data=<addr> mcp=<addr> admin=<addr>` on stderr): the
default system-prompt MCP URL is derived from the bound MCP listener, the MCP Host allowlist
from the bound MCP IP, the non-loopback WARNs from the bound addresses, and the admin UI
uses relative URLs only. New global CLI flags `--data-addr`, `--mcp-addr`, `--admin-addr`
(`host:port`) override `[listen]` for one run; `Config::apply_listen_overrides`
(`crates/config/src/schema.rs`) applies them in memory and re-validates with the same rules
as `[listen]` (non-empty host, port `0..=65535`, no duplicate non-zero address), naming the
CLI flag in errors. Overrides are not written back to `config.toml` and are not stored in
the service unit.

**Refs.** D82, D105, D129, D135, D136; `crates/atomic-router/src/{main.rs,lib.rs}`,
`crates/config/src/schema.rs`, `spec/data-shapes.md` §2.

**Tests.** `p14_boot_busy_port_falls_back_and_admin_is_reachable` (occupied data port →
another port on 127.0.0.1, fallback WARN, admin `/healthz` 200 on the actual address),
`p14_data_addr_override_zero_works_and_avoids_fallback`,
`p14_cli_addr_overrides_are_validated_like_config`; config unit tests
`listen_overrides_apply_and_validate_like_config`.

---

### D181. `--help` documents config discovery, listeners, readiness line, flags and the service subcommands

*2026-12-25*

**Context.** `--help` only listed `--config`, `--version` and `rotate-admin-token`. Users
could not discover where the config lives, what the default ports are, that port `0` or a
busy port yields the actual addresses in the readiness line, or how the service commands
work.

**Decision.** `crates/atomic-router/src/main.rs` carries a long help (`long_about` +
`after_help`/`after_long_help`): config discovery (`--config`, default
`~/.atomic-router/config.toml`, first-run default config written, key errors fail boot),
`[listen]` ports with defaults (`127.0.0.1:8787/8788/8789`), port `0` = OS-assigned, busy
port → WARN + OS-assigned fallback and the actual addresses in the readiness line, the
readiness line on stderr (`listening data=<addr> mcp=<addr> admin=<addr>`), `--version`,
`rotate-admin-token`, the `--data-addr`/`--mcp-addr`/`--admin-addr` overrides, and the
`service install|uninstall|status|start|stop|restart` subcommands with the macOS/Linux
mechanisms and log paths. (`connect` is added by its own branch and is not present on this
branch; its help doc lands with it.) Examples end the help. Each
subcommand and flag has a user-facing doc comment.

**Refs.** D180, D182; `crates/atomic-router/src/main.rs`.

**Tests.** `help_documents_config_ports_readiness_and_service` (unit) and
`p14_help_documents_config_ports_readiness_and_service` (binary `--help` output);
`cargo run -- --help` inspected.

---

### D182. `atomic-router service install|uninstall|status|start|stop|restart` (launchd / systemd user unit)

*2026-12-25*

**Context.** `install.sh` left the binary installed but not running; users had to start the
router by hand and re-start it after every login. `docs/self-hosting.md` only described a
hand-written system unit.

**Decision.** New `crates/atomic-router/src/service.rs` adds the `service` subcommand.
`--config` is resolved like the router (default `~/.atomic-router/config.toml`); `install`
first loads the config through the existing bootstrap, writing the embedded default config
when missing and creating the managed dirs, and stores the canonical absolute config path
plus the canonical `current_exe` path in the unit. macOS: LaunchAgent
`~/Library/LaunchAgents/com.aimlapi.atomic-router.plist` (Label `com.aimlapi.atomic-router`,
`ProgramArguments = [exe, --config, abs_config]`, `RunAtLoad`, `KeepAlive`,
`StandardOutPath`/`StandardErrorPath` under `~/.atomic-router/logs/`), installed with
`launchctl bootout` (idempotent, ignored) → `launchctl bootstrap gui/<uid> <plist>`
(fallback `launchctl load -w` when bootstrap fails) → `enable gui/<uid>/<label>` →
`kickstart -k gui/<uid>/<label>`. Linux: systemd **user** unit
`~/.config/systemd/user/atomic-router.service` (`ExecStart=<exe> --config <abs_config>`,
`Restart=on-failure`, `WantedBy=default.target`, output appended under
`~/.atomic-router/logs/`), installed with `systemctl --user daemon-reload` and
`systemctl --user enable --now atomic-router.service`, then prints the
`loginctl enable-linger $USER` hint. Other OSes fail with a clear message. `status` reports
installed/not from the unit file and running/not via `launchctl print gui/<uid>/<label>` /
`systemctl --user is-active --quiet atomic-router.service`, plus the unit path and log dir.
`start`/`stop`/`restart` require the unit; stop boots the job out (macOS) or stops the unit
(Linux) and keeps it installed; `uninstall` boots out, removes the unit file and leaves
config and data. Unit generation is pure and unit-tested (`launch_agent_plist`,
`systemd_unit`).

**Refs.** D45, D71, D152, D180; `crates/atomic-router/src/service.rs`,
`crates/atomic-router/src/main.rs`.

**Tests.** `p14_launch_agent_plist_contents`, `p14_systemd_unit_contents`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim` (temp HOME + fake
`launchctl` on PATH), `p14_linux_service_install_status_uninstall_with_systemctl_shim`
(temp HOME + fake `systemctl` on PATH).

---

### D183. `install.sh`: step progress + download progress bar, service auto-install (`ATOMIC_ROUTER_NO_SERVICE=1` opts out)

*2026-12-25*

**Context.** A real user reported `install.sh` gives no progress feedback while
downloading/verifying/installing, and after installation the router was neither running nor
started at login.

**Decision.** `install.sh` prints clear step lines on stdout (`Downloading <asset> ...`,
`Downloading SHA256SUMS ...`, `Verifying checksum ...`, `Installing atomic-router to
<path> ...`, `Starting service ...`) and uses `curl --progress-bar` when stderr is a
terminal (`[ -t 2 ]`), falling back to the plain lines when piped (pipe-safe for `curl |
sh`); checksum verification stays fail-closed and the install stays atomic and idempotent.
After installing the binary it runs `"$bin" service install` by default (starts now and on
every login, using the default config path; D182), prints `service status`, the log
directory `~/.atomic-router/logs/` and the `atomic-router service uninstall` command. If
service install fails (e.g. a container without launchd/systemd) it prints the manual
start and `service install` commands and continues with exit 0.
`ATOMIC_ROUTER_NO_SERVICE=1` skips the service step entirely and prints how to start or
install the service later.

**Refs.** D152, D182; `install.sh`.

**Tests.** `p13_install_reports_progress_steps_and_installs_service`,
`p13_install_no_service_env_skips_service_install`,
`p13_install_service_failure_prints_manual_command_and_continues`; `shellcheck install.sh`.

---

### D190. `admin_connect_info` (`GET /connect`): bound URLs, client key rule, snippets, no secret values

*2026-12-25*

**Context.** A person connecting Freehand to the running router failed because nothing in
the UI or API said which API key to paste or which base URL/MCP endpoint to use. Data and
MCP accept any key or none unless `[auth] data_tokens` is set (D15, D136), so the gap was
presentation, not auth.

**Decision.** Add the 20th admin op `admin_connect_info` — REST `GET /connect`, MCP
`admin_connect_info` (the existing 19 unchanged) — returning:
`{version, data_url, mcp_url, admin_url, ui_url, admin_token_path, client_key: {mode:
"any"|"required", sample: "atomic-router-local", note, required_keys_count}, models:
{chat, realtime, decision, audio_tts, audio_stt, embedding} (counts), counts: {plugins,
tools}, skills_uri: "skill://router/atomic-router/SKILL.md", snippets: {freehand,
claude_code, cursor, openai_sdk, mcp}}`. URLs are derived from the listener addresses the
router actually bound (port 0 resolved by the OS; wildcard binds map to loopback
`127.0.0.1` / `[::1]`): `data_url` is `http://<data addr>` (no `/v1`), `mcp_url` is
`http://<mcp addr>/mcp`, `admin_url` is `http://<admin addr>/api/v1/admin`, `ui_url` is
`http://<admin addr>/`. `mode` is `"required"` iff `[auth] data_tokens` is non-empty and
`required_keys_count` is its length; `sample` is always the non-secret
`atomic-router-local`, and in required mode `note` tells the client to replace it with a
configured token. Snippets use the bound URLs and the sample: Freehand
(`api_base: <data>/v1`, `api_key`, `mcp_url`), Claude Code (`ANTHROPIC_BASE_URL`,
`ANTHROPIC_AUTH_TOKEN`, plus export lines), Cursor (`base_url`, `api_key`, MCP url +
`Authorization: Bearer <sample>`), OpenAI SDK (`base_url`, `api_key`, Python and Node
code), generic MCP (`mcpServers` config with URL + Authorization header and pretty JSON).
No secret value is ever returned, over REST or MCP: the admin token appears only as
`admin_token_path` (the UI is already bearer-authenticated and shows the path + a
`cat <path>` copy command), and `[auth] data_tokens` entries appear only as the count.

**Why.** One authenticated introspection op gives the UI, the CLI and agents the same
truth without duplicating config parsing; returning the token value would leak it onto
the any-key MCP plane (D79), so path-only is both sufficient locally and safe remotely.

**Refs.** D15, D79, D136; `spec/data-shapes.md` §6 (`ConnectInfo`, op 20).

**Tests.** `crates/atomic-router/tests/p16_connect.rs`, `p4_admin_all_ops_parity`.

---

### D192. `atomic-router connect` CLI subcommand

*2026-12-25*

**Decision.** Add `atomic-router connect` (global `--config` accepted). It prints a short
copy-paste summary: version, data/OpenAI/Anthropic/MCP/admin REST/admin UI URLs, admin
token path and `cat` command, the client API key mode/note, a catalog line when live,
one snippet per client (Freehand, Claude Code, Cursor, OpenAI SDK Python/Node, generic
MCP) and `skill://router/atomic-router/SKILL.md`. It first tries the running router's
`GET /api/v1/admin/connect` with `<managed_dir>/admin.token` (800 ms timeout) to print
actual bound URLs and counts; when unreachable (or `listen.admin` is port 0) it falls
back to URLs from `config.toml` and prints a note to start the router (or open the admin
UI Connect page) for live values. It never prints the admin token or data token values.

**Why.** Terminal users and scripts can get the same connection details as the UI
without opening a browser; reusing the admin op avoids a second copy of the snippet
strings.

**Refs.** D190; `crates/atomic-router/src/main.rs` (`Command::Connect`),
`crates/atomic-router/src/lib.rs` (`connect`, `fetch_connect_info`),
`crates/control/src/connect.rs` (`render_connect_summary`).

**Tests.** `p16_connect_cli_summary_live_and_fallback`.

---

### D196. Runtime address file `<managed_dir>/run.json`; `connect` and `service status` read it

*2026-12-25*

**Decision.** At boot, after the listeners are bound and boot work finishes and before the
readiness line, the router writes `<managed_dir>/run.json` (mode 0600, atomic temp+rename)
with `{pid, started_at, data: "host:port", mcp, admin, version}` carrying the ACTUAL bound
addresses; the file is removed on clean shutdown (SIGINT/SIGTERM graceful stop) and by a
drop guard on an early serve/boot error. A record is *live* only when its pid is alive and
its recorded admin listener answers `GET /healthz` (500 ms probe). `atomic-router connect`
reads it first: live → fetches `GET /api/v1/admin/connect` from the recorded admin address
(or renders the recorded addresses without catalog counts if that endpoint does not
answer); `--data-addr`/`--mcp-addr`/`--admin-addr` given to `connect` are validated like
`[listen]`, applied to the configured fallback and tried as admin candidates. Only when
`run.json` is absent, stale or unreadable does `connect` fall back to the configured (or
overridden) addresses, with a note naming `run.json`, the `listening data=… mcp=… admin=…`
readiness line / service log and the admin UI Connect page — never the false "not
answering on the configured admin listener" note for a live router. `service status`
reports `running: yes` from the same live check (not label presence), prints the live
addresses when running, and reports a loaded-but-unanswering service as `running: no` with
the last log lines.

**Why.** With port-0/busy-port fallback and `--*-addr` overrides, the configured addresses
are not the bound ones; all six v0.2.0 tryout reports hit `connect` printing the wrong URLs
(and a misleading note) while the router was live on other ports. `run.json` is the single
runtime source of truth for the CLI and service status; the admin `/connect` endpoint
already had the truth for HTTP/admin-UI clients, and `connect` now reads it through the
recorded address.

**Cost.** One extra state file in the managed directory (addresses only, no secrets, 0600)
and a pid + loopback probe on `connect`/`status`; a killed process (`SIGKILL`) leaves a
stale `run.json` that is detected by the pid and `/healthz` checks rather than removed.

**Refs.** D180, D182, D190, D192; `crates/atomic-router/src/runinfo.rs`,
`crates/atomic-router/src/lib.rs` (`connect`, `serve`), `crates/atomic-router/src/service.rs`;
`spec/data-shapes.md` §2 "Runtime address file and discovery".

**Tests.** `p17_run_json_live_addresses_connect_and_clean_shutdown`,
`p17_connect_reports_busy_port_fallback_and_listen_overrides`,
`p16_connect_cli_summary_live_and_fallback`.

---

### D197. Service mode hardening: per-config launchd label, install-time HOME, idempotent install, verified status, honest installer

*2026-12-25*

**Decision.** (1) The launchd label is unique per canonical config path:
`com.aimlapi.atomic-router.<8 hex of SHA-256(canonical config path)>`; the plist is
`~/Library/LaunchAgents/<label>.plist`, so parallel/temp-HOME installs coexist. (2) The
launchd plist sets `EnvironmentVariables` `HOME=<install-time HOME>` and
`PATH=/usr/bin:/bin:/usr/sbin:/sbin`, and `Umask` 63 (0077); the systemd user unit keeps
`atomic-router.service` but sets `Environment` HOME/PATH and `UMask=0077`. (3) macOS
install is idempotent and race-free: write the plist → bootout an existing job and poll
`launchctl print` until gone → bootstrap (fallback `load -w`, one unload/retry if already
loaded) → enable → `kickstart -k` with backoff retries (100/250/500/1000/2000 ms) and a
loaded check; failures return nonzero with a clear message, restore the previous plist and
re-bootstrap/kickstart a previously loaded job (a fresh failure removes the plist); it
also migrates a pre-D197 fixed-label job (`com.aimlapi.atomic-router` in this HOME:
bootout, remove its plist, restore on failure), `status` warns while a legacy job is
loaded and `uninstall` removes it; `start`/`stop`/`restart` are idempotent. (4) `status` reports installed/loaded from the
unit + service manager and `running` from `run.json` + `/healthz`, warns when the loaded
launchd job's plist path is not this install's unit, and for a loaded-but-unanswering
(crash-looping) service reports `running: no` with a note and the last log lines. (5)
`install.sh` waits (`ATOMIC_ROUTER_START_TIMEOUT`, default 30 s) for `run.json` after a
successful `service install`, prints the ACTUAL bound URLs with a loud WARNING per
configured port that fell back, the admin token path and the client-key line ("Client key:
any value, e.g. atomic-router-local — see `atomic-router connect`"); when running, its
`Next steps` omits the stale "Start the router" line; a failed `service install` or a
service that never answers exits nonzero (1) and says the router is not running.

**Why.** Tryouts exposed a fixed per-user label owned by another temp HOME's install,
launchd dropping the install-time `HOME` (config/logs in the temp HOME, admin token/DB in
the real one), `service install` over a running service booting it out and failing
(kickstart 113) while leaving it down, `status` reporting `running: yes` from label
presence or for a crash-looping config error, `install.sh` exiting 0 on service failure
and printing configured URLs/"Start the router" after starting the service.

**Cost.** Labels are no longer a single fixed string (docs/scripts naming the plist must
read `service status`); launchd builds a hash of the canonical config path; install and
restart can take a few seconds of retry backoff on a real launchd race; Linux keeps one
unit name per user and relies on `run.json` + `/healthz` for `running`.

**Refs.** D182, D183, D196; `crates/atomic-router/src/service.rs`,
`crates/atomic-router/src/main.rs`, `install.sh`; `spec/data-shapes.md` §2 "Service mode".

**Tests.** `p14_launch_agent_plist_contents`, `p14_systemd_unit_contents`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim`,
`p14_linux_service_install_status_uninstall_with_systemctl_shim`,
`p17_service_status_uses_run_json_warns_foreign_job_and_shows_crash_loop_log`,
`p17_macos_install_failure_restores_previous_service_and_returns_nonzero`,
`p13_install_reports_progress_steps_and_installs_service`,
`p13_install_service_fallback_warns_and_prints_bound_urls`,
`p13_install_service_failure_prints_manual_command_and_exits_nonzero`,
`p13_install_service_not_ready_exits_nonzero_and_says_not_running`,
`p17_macos_install_migrates_and_restores_legacy_label`.

---

### D231. Connect key guidance separates the data plane from the MCP plane

*2026-12-25*

**Decision.** `admin_connect_info` (`client_key.note`), the `atomic-router connect`
summary and the admin UI Connect page state the **data-plane** key requirement
(`[auth] data_tokens`) and the **MCP** key requirement (`[mcp] require_token`, D211)
separately; `client_key.mode` still describes the data plane. `connect_snippets` takes
separate data-plane and MCP samples: data-plane fields use the placeholder
`<your data_token>` in required mode, while MCP `Authorization` headers use the any-key
sample `atomic-router-local` unless `mcp_requires_token` is true. The CLI always prints an
`MCP auth` line (required data token or any-key). `connect_info_json` takes a
`ConnectInfoParts` struct instead of ten positional arguments (drops the
`too_many_arguments` allow). UIs show two badges (`Data plane: …`, `MCP: …`) and adapt
Freehand/Cursor MCP headers independently of the data-plane key.

**Why.** The old copy said "the data and MCP planes require one of the configured
`[auth] data_tokens`" whenever `data_tokens` was set, but `/mcp` stays any-key unless
`[mcp] require_token = true` (default false) — contradicting README/usage/spec/security
and the same Connect card.

**Cost.** Snippets in required-data/any-key-MCP mode carry different keys for different
planes; the Connect JSON shape is unchanged (same fields, corrected contents).

**Refs.** D15, D79, D136, D190, D203, D211; `crates/control/src/connect.rs`,
`crates/atomic-router/src/lib.rs`, `ui/src/pages/Connect.tsx`, `ui/src/lib/connect.ts`,
`docs/usage.md`, `docs/self-hosting.md`, `SECURITY.md`, `skills/*`.

**Tests.** `p16_connect_rest_and_mcp_any_key_mode`,
`p16_connect_required_data_tokens_mode` (data plane placeholder, MCP any-key sample, note
text), `p16_connect_mcp_requires_token_flag`, `p16_connect_cli_summary_live_and_fallback`;
`ui/src/lib/helpers.test.ts` (`dataKeyValue`/`mcpKeyValue`).

---

### D232. `atomic-router connect` probes `--admin-addr` before the configured listener

*2026-12-25*

**Decision.** When `run.json` is absent or stale, `connect` tries the `--admin-addr`
override first, then the configured `[listen].admin`, then a stale `run.json`'s admin
listener. `--admin-addr` help and the `connect` doc say that a live router recorded in
`run.json` is read first and the override is otherwise probed before the configured
listener.

**Why.** The code pushed the configured listener first, so with another router answering
on the configured port the override was ignored and the other router's URLs were printed.

**Cost.** None; a stale/foreign configured listener can no longer shadow an explicit
override.

**Refs.** D192, D196, D231; `crates/atomic-router/src/lib.rs`,
`crates/atomic-router/src/main.rs`.

**Tests.** `p16_connect_cli_prefers_admin_addr_override_before_configured`.

---

### D233. Connect's Freehand sample uses a configured plugin's chat model or `<chat-model>`

*2026-12-25*

**Decision.** `ui/src/lib/connect.ts::sampleChatModel` picks the first chat model whose
plugin is `active` and has no `missing_settings`; otherwise the sample uses the
`<chat-model>` placeholder and the card tells the user to set a provider key first. The
Connect resource loads plugins alongside models.

**Why.** On a fresh keyless install the alphabetically first chat model belonged to a
plugin whose `api_key` was unset, so the copy-paste Freehand command failed with
`missing required setting api_key`.

**Cost.** One extra `admin_plugins_list` call on the Connect page; unconfigured installs
show a placeholder until a key is set.

**Refs.** D184, D186, D190, D209; `ui/src/lib/connect.ts`, `ui/src/pages/Connect.tsx`,
`spec/L3-flows/admin-ui.md`, `docs/usage.md`.

**Tests.** `ui/src/lib/helpers.test.ts` (`sampleChatModel`), `p7_admin_ui` bundle needles
(`<chat-model>`, `Data plane:`, `MCP:`).

---

### D234. Linux systemd user unit is unique per canonical config path

*2026-12-25*

**Decision.** Mirror the macOS per-config launchd label: the systemd user unit is
`~/.config/systemd/user/atomic-router-<8 hex of SHA-256(canonical config path)>.service`
(shared hash helper with `service_label`). `service install` migrates the pre-D234 fixed
`atomic-router.service` (disable `--now`, remove, restore on failure); `uninstall` removes
the per-config unit and any legacy unit; `status` warns when the loaded unit's
`FragmentPath` is not this install's unit and when a legacy unit is present/active.
`--help` and `docs/self-hosting.md` describe the per-config unit and migration.

**Why.** A single fixed unit shared by every `--config`/`HOME` let a second install
overwrite and control the first; `status` could not warn on a mismatch because it did not
receive the config.

**Cost.** A different unit name on Linux (the system-wide `/etc/systemd/system` example in
self-hosting is unaffected); migration runs once on upgrade.

**Refs.** D182, D197; `crates/atomic-router/src/service.rs`,
`crates/atomic-router/tests/p14_service.rs`, `docs/self-hosting.md`,
`skills/atomic-router/SKILL.md`, `spec/implementation-plan.md`.

**Tests.** `p14_systemd_unit_contents` (unit name/value path uniqueness),
`p14_linux_service_install_status_uninstall_with_systemctl_shim` (legacy migration,
per-config unit file, systemctl calls).

---

### D240. Installer edge cases, `--help` client-key rule, flag/help wording

*2026-12-25*

**Decision.** `install.sh` requires `HOME` with a clear error, validates
`ATOMIC_ROUTER_START_TIMEOUT` as a positive integer (default 30), documents the
`curl | sh` failure caveat in its header/README/self-hosting, and stops printing the
duplicate `Service logs:` line. `atomic-router --help` gains a `CLIENT KEY` section
(any key e.g. `atomic-router-local` by default; `[auth] data_tokens` for the data plane;
`[mcp] require_token = true` for `/mcp`; separate admin token at
`<managed_dir>/admin.token`), the `connect` subcommand doc states the same rule, and the
`--admin-addr` flag explains its `connect` probe order (D232).

**Why.** A failed `curl` in a pipeline exits 0; a non-numeric timeout aborted with a shell
arith error; `HOME` unset failed with an unbound-variable message; `--help` never stated
the client-key rule.

**Cost.** None.

**Refs.** D152, D180, D192, D232; `install.sh`, `crates/atomic-router/src/main.rs`,
`README.md`, `docs/self-hosting.md`, `spec/implementation-plan.md`.

**Tests.** `p14_help_documents_config_ports_readiness_and_service`,
`p16_connect_cli_summary_live_and_fallback` (`--help` needles), `shellcheck install.sh`,
`p13_distribution` installer tests.
