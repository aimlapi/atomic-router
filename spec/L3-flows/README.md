# L3 — Flows

One sequence diagram per flow, one file per trigger. A flow file has:

- **Trigger** — what starts it.
- **Preconditions** — what must already be true.
- **Diagram** — one Mermaid `sequenceDiagram`.
- **Failure paths** — what happens when a step fails (optional; may be folded into Notes).
- **Open** — anything not yet decided (optional; omit when none — the ledger is closed).

## Flows

| Flow | Trigger |
| --- | --- |
| [llm-chat-request.md](./llm-chat-request.md) | a client sends a chat request in any supported wire format |
| [tool-resolution.md](./tool-resolution.md) | a chat answer carries tool calls that resolve to the router's catalog |
| [standardized-surfaces.md](./standardized-surfaces.md) | a client calls `/v1/decisions`, `/v1/embeddings`, `/v1/audio/speech` or `/v1/audio/transcriptions` |
| [media-images.md](./media-images.md) | a client calls `POST /v1/images/generations` |
| [realtime-session.md](./realtime-session.md) | a client opens an OpenAI Realtime WebSocket session |
| [provider-load.md](./provider-load.md) | process start, install/remove/refresh, or a lazy lookup miss |
| [catalog-discovery.md](./catalog-discovery.md) | an agent pointed at the router lists its models |
| [mcp-tool-call.md](./mcp-tool-call.md) | an agent searches the MCP tools and calls an opaque entry (a tool or a media model) |
| [mcp-admin.md](./mcp-admin.md) | an agent or operator edits the router through the MCP admin tools or the admin REST API |
| [admin-ui.md](./admin-ui.md) | an operator opens the embedded admin SPA on the admin listener and signs in with the admin token |
| [mcp-skills.md](./mcp-skills.md) | an agent asks for the skills the router (and its plugins) bundle |

v0.4.0 adds no new flow files: update (D247) and analytics (D251) are folded into
`provider-load.md` / `mcp-admin.md` / `admin-ui.md`, and streaming keepalive with the
wire/content commit points (D248) into `llm-chat-request.md`; v0.5 adds no new flow files
(registry, update, lazy boot and OAuth are folded into `provider-load.md`/`admin-ui.md`).
