# L1 — Containers

What runs. One process, its planes, the wasm modules it hosts, the local state it owns.
C4 *container* level.

```mermaid
flowchart TB
    clients["Clients<br/>agents · apps"] -->|"standardized APIs<br/>HTTP · SSE · WebSocket"| ingress
    mcpclients["MCP clients"] -->|"MCP over Streamable HTTP (/mcp)"| mcp
    operator["Operator"] -->|"admin UI SPA · admin HTTP API (Bearer token)"| control
    operator -->|"MCP admin tools"| mcp

    subgraph proc["atomic-router — one process"]
        ingress["data plane :8787<br/>standardized API listeners"]
        mcp["MCP server :8788 /mcp<br/>tools · search_tool · skills · admin tools"]
        control["control plane :8789<br/>admin HTTP API /api/v1/admin<br/>+ embedded admin UI SPA"]
        host["provider host<br/>Wasmtime"]
        telemetry["telemetry<br/>records · cost · async writer"]
        state[("SQLite database<br/>plugins · settings · aliases · models · entries · skills · requests")]
        ingress --> host
        mcp --> host
        mcp --> control
        control --> host
        control --> state
        catalog["catalog"] --> state
        catalog --> host
        ingress -.-> telemetry
        mcp -.-> telemetry
        telemetry -->|"records + hourly rollups"| state
        control -->|"analytics (read-only reader)"| state
        updater["update task"] -->|"release check · signed staged binary"| gh["GitHub releases"]
        updater -->|"updates/state.json"| dir
    end

    mods["provider modules (plugins)<br/>*.wasm components"] -.->|"loaded into"| host
    host -->|"provider's own wire"| upstream["Upstream provider APIs"]
    dir[("managed directory ~/.atomic-router<br/>config.toml · router.sqlite3 · admin.token<br/>plugins/&lt;slug&gt;/module.wasm · plugins/&lt;slug&gt;/data/ · models/ · updates/")]
```

## Annotations

- **Two faces to agents.** The standardized API listeners and the MCP server (D26, D27). The
  MCP server exposes everything non-standard (media, tools), `search_tool` (FTS5, D70), the 39
  router-admin tools with feature parity with the admin HTTP API (D63, D247, D251, D261, D266, D272; anonymous usage telemetry is design-only in v0.5.0, D255),
  Agent Skills over the MCP Skills extension (D41), and the `instructions` field pointing at
  them (D47). An available update is surfaced in `_meta["io.atomic-router/update"]` and the
  `search_tool` / `admin_connect_info` JSON only when it exists (D247).
  Standardized models are not MCP tools in v1 (D74).
- **Opaque calls are synchronous single request in → single response out** (D66). The provider
  module encapsulates any multi-step conversation (uploads, ids, polls) — the router never
  sees it.
- **One binary, one process, one machine.** The data plane, MCP server, control plane and wasm
  host share the process (D1) on one developer's workstation (D10); nothing here is a sidecar.
  All listeners bind `127.0.0.1` by default (a non-loopback bind logs a WARN, D136; a busy
  port falls back to an OS-assigned port on the same host and the readiness line prints
  the bound addresses, D180; the actual bound addresses are also written to
  `<managed_dir>/run.json` and read by `connect`/`service status`, D196); any key the protocol requires is accepted on the data and
  MCP planes (D15, D79) unless opt-in `[auth] data_tokens` is set (D136; clients then send
  a configured token, otherwise `atomic-router-local` is the sample key); the REST admin
  plane requires the bearer token
  from `<managed_dir>/admin.token` (D69, D79, min 32 chars, constant-time, live rotation);
  the MCP admin tools are any-key unless `[mcp] require_token = true` (D211), and bounded by the `Host` allowlist (D135); `/healthz`
  and `/readyz` (all listeners) and `/metrics` (admin) need no auth (D136).
- **The router holds the provider keys.** Provider modules declare the settings they need
  (keys are settings of kind `secret`); the operator sets their values in SQLite; the router
  hands each plugin its own values through the host `get-setting` call (D15, D57, D73).
- **Provider modules are the only extension unit.** One `.wasm` per provider, loaded into the
  provider host; it is both the connector and the catalog entry (D3). Routing, translation
  and telemetry are built-in code — no other plugin kind exists (D23). They are installed from
  a GitHub release asset (`github:org/repo:tag:asset`) or a local `.wasm` file (`local:<stem>`),
  one installed version per plugin (D29, D31, D39, D40, D77), and run strongly isolated:
  default-deny WASI with one preopen `/data`, an exact-host HTTP/WS allowlist, a per-invocation
  CPU budget and a memory limit (D31, D57, D59). A plugin may declare dependencies on other
  plugins and call their entries/models through `call-plugin` (D148); catalogs are dynamic by
  default — a plugin's `sync()` writes a JSON snapshot under `/data` and `describe()` returns
  it (D147). The `aimlapi` plugin ships in this repository and installs at boot from `[plugins]
  default` (D152, D249); the other eight providers live in the default plugin registry
  `github:aimlapi/atomic-router-plugins` (D260–D263, D273) and install from it. Plugin
  updates come from the registry index or the GitHub `/releases/latest` fallback (D265,
  D266); OAuth settings are host-managed by `crates/oauth` (D270–D272).
- **The provider host is the only code that runs wasm.** Everything else talks to the host,
  not to modules.
- **One SQLite database is the state and the settings** (D20, D24, D55): plugins, settings,
  models, entries, skills, aliases, requests, request_attempts, the FTS index and the two
  hourly analytics rollups (D251), registries and plugin update state (D261, D265), OAuth
  grants/flows/configs (D271) and the persisted descriptor snapshot (D268). `store` is the
  only module that touches it; `control`,
  `telemetry` (append-only, incl. the rollup upserts) and `catalog` (derived) write through
  the single writer connection, and analytics reads use a dedicated read-only WAL reader.
  Self-update state (`updates/`) is a directory in the managed directory, written by the
  `update` task (D247); the planned usage telemetry state `telemetry.json` and task are
  not in v0.5.0 (D255). All configuration is dynamic — changing a value hot-swaps it (D73); the
  boot settings file is the only configuration file and is read once at start (D33, D45,
  D71).
- **Managed directory** `~/.atomic-router/` (D71, D196, D199, D247): `config.toml`,
  `router.sqlite3` (+ `-wal`/`-shm`), `admin.token`, `run.json` (runtime bound addresses),
  `updates/` (`state.json` + staged version + `previous/`)
  — files mode 0600 (staged/previous binaries 0755; dirs 0700) — `plugins/<slug>/module.wasm` (0600),
  `plugins/<slug>/data/` (0700; the plugin's private data dir, preopened as `/data`),
  `models/` (reserved), `logs/` (0700, files 0600; login-service logs, D182); directories
  0700, process `umask(0o077)`. Backup set: `router.sqlite3`, `admin.token`,
  `config.toml`, `plugins/` (modules + `/data`), restored while stopped; a DB-only
  restore self-heals missing modules at boot (D198, D199).
- **Three listeners (D46, D71):** the data plane (`:8787`), the MCP plane (`:8788`) and the
  admin API (`:8789`) each have their own listener and port, so no traffic can block another
  face.
- **The operator's door is the local admin HTTP API** (D19) plus the MCP admin tools that
  mirror it (D27, D63); the CLI only manages the process (`rotate-admin-token`, `service
  install|status|start|stop|restart|uninstall`, `connect`, listener overrides — D180,
  D182, D192, D196, D197; a `telemetry ...` subcommand is planned, D255). It is REST over the state under `/api/v1/admin` (D34, D63):
  every admin operation is an annotated Rust function from which one macro generates both
  the REST route and the MCP admin tool (D37). The same listener also serves the embedded
  admin UI SPA on every non-API path (D131, D132): static files need no auth, the SPA signs
  in with the admin bearer token.
- Shapes and routes: [`data-shapes.md`](./data-shapes.md); the boundary contract:
  [`provider-contract.md`](./provider-contract.md).
