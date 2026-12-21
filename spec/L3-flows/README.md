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
| [router-judgement.md](./router-judgement.md) | a request whose policy names a decision model |
| [catalog-discovery.md](./catalog-discovery.md) | an agent pointed at the router asks for its models and tools |
