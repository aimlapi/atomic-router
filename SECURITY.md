# Security

## Reporting a vulnerability

Report vulnerabilities privately through GitHub:
[**Security → Report a vulnerability**](https://github.com/aimlapi/atomic-router/security/advisories/new).
Please do not open a public issue before the report is acknowledged.

Include what you can: the affected version or commit, the surface (data plane, MCP, admin
REST/UI, wasm host, a provider plugin), reproduction steps, and impact. You can expect an
acknowledgement within a few days and a fix or mitigation plan in the advisory.

## Supported versions

The project is at `0.1.x`; `main` is the supported line and fixes land there first.

## Security posture (brief)

atomic-router is a local, single-developer tool. The full threat model is
[`spec/security.md`](./spec/security.md); the short form:

- **Loopback only.** All three listeners bind `127.0.0.1` by default; no TLS, no CORS.
- **Auth is deliberately asymmetric.** The data plane (`:8787`) and MCP plane (`:8788/mcp`,
  including the 19 `admin_*` MCP tools) accept any key or none (D15, D79). The admin REST
  listener (`:8789/api/v1/admin`) requires `Authorization: Bearer <token>` from
  `<managed_dir>/admin.token` (mode 0600, 32 random bytes hex, generated at first boot).
  The admin UI's static assets need no token; the SPA sends the token from `localStorage`.
- **Wasm sandbox.** Plugins are wasm components in an in-process Wasmtime host with
  default-deny WASI (clocks, random, one private `/data` preopen; no env, no stdio, no
  sockets). Outbound HTTP/WS only through host calls matched against the descriptor's
  `hosts` allowlist, with CPU and memory budgets and per-call deadlines.
- **Secrets.** Provider keys live in the local SQLite database, are masked (`"••••"`) in
  admin responses unless `reveal=true`, and never appear in request records, error
  messages or logs.
- **Plugins are unsigned in v1.** The trust anchor is the exact GitHub tag the operator
  installs (`github:org/repo:tag:asset`) plus the recorded sha256; see
  [`spec/security.md`](./spec/security.md).

## Out of scope

- Anyone on the loopback can spend your provider keys through the data or MCP plane — that
  is the zero-setup design (D15).
- A malicious plugin you chose to install, or a compromised upstream provider.
- No encryption at rest beyond filesystem permissions.
