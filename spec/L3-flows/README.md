# L3 — Flows

One sequence diagram per flow, one file per trigger. A flow file has:

- **Trigger** — what starts it.
- **Preconditions** — what must already be true.
- **Diagram** — one Mermaid `sequenceDiagram`.
- **Failure paths** — what happens when a step fails (or `TBD Q<n>`).
- **Open** — links into [`../open-questions.md`](../open-questions.md).

## Flows so far

| Flow | Trigger |
| --- | --- |
| [llm-chat-request.md](./llm-chat-request.md) | a client sends a chat request in any supported wire format |
| [provider-load.md](./provider-load.md) | process start, or an operator adds/removes a provider module |
| [catalog-discovery.md](./catalog-discovery.md) | an agent pointed at the router lists its models |
| [mcp-tool-call.md](./mcp-tool-call.md) | an agent searches the MCP tools and calls one (media, a tool, or a standardised model) |
| [mcp-admin.md](./mcp-admin.md) | an agent edits the router through the MCP admin tools |
| [mcp-skills.md](./mcp-skills.md) | an agent asks for the skills the router (and its plugins) bundle |
| [tool-resolution.md](./tool-resolution.md) | the router resolves a model's tool calls itself |
| [realtime-session.md](./realtime-session.md) | a client opens an OpenAI Realtime WebSocket session |
