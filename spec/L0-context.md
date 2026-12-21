# L0 — Context

Who talks to atomic-router, and what it talks to. C4 *system context* level.

```mermaid
flowchart LR
    subgraph actors["Actors"]
        agents["Coding agents<br/>Claude Code · Codex · Cursor"]
        apps["Apps and SDKs<br/>any OpenAI or Anthropic client"]
        human["Operator"]
    end

    router["atomic-router<br/>local · single binary"]

    subgraph upstream["Upstream providers"]
        llm["LLM APIs"]
        media["Media models"]
        rt["Real-time models"]
        tools["Tool services"]
        decision["Decision models<br/>TBD Q2"]
    end

    agents -->|"its native API format"| router
    apps -->|"its native API format"| router
    human -->|"configure · inspect · route"| router
    router -->|"provider's native wire format"| llm
    router --> media
    router --> rt
    router --> tools
    router --> decision
```

## Annotations

- **Every edge to and from the router is a native format.** Clients never speak a
  router-specific protocol; providers are never asked to speak a client's format unless they
  already do.
- **The router is the only place formats meet.** Translation exists only here.
- **Coding agents are the first-class client** (Claude Code, Codex, Cursor, OpenCode, …), but
  any OpenAI- or Anthropic-shaped client is the same kind of actor.
- **One developer, one workstation.** atomic-router is a local daemon for a single operator
  on the machine where the agents run; no multi-tenant sharing (D10, Q1).
- **Upstream surfaces are open**: what decision models are (Q2), what tools are (Q3), what
  realtime means (Q9), what media means (Q10).
