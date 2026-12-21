# Flow — Router-side tool resolution

- **Trigger.** A model request whose model answers with tool calls, and the router is asked to
  resolve them ([how — Q34]).
- **Preconditions.** The tool names are in `catalog`; the provider modules expose them.

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant R as routing
    participant H as provider_host
    participant M as model module
    participant TP as tool module
    participant MU as Model API
    participant TU as Tool upstream

    C->>I: model request with tool definitions
    I->>R: target
    R-->>I: model module
    I->>H: invoke(normalized request)
    H->>M: invoke
    M->>MU: provider request
    MU-->>M: answer with tool calls
    M-->>H: normalized stream — tool calls
    H-->>I: tool calls

    loop while the answer carries tool calls
        I->>H: run tool(name, input)
        H->>TP: run(tool, input)
        TP->>TU: tool upstream call
        TU-->>TP: result
        TP-->>H: result
        H-->>I: tool result
        I->>H: invoke(normalized request + tool results)
        H->>M: invoke
        M->>MU: provider request
        MU-->>M: next answer or more tool calls
        M-->>H: normalized stream
        H-->>I: ...
    end

    I-->>C: final answer
```

## Open

- How the router is asked to resolve tools, and the loop's limits — Q34.
- Failure paths (a tool errors mid-loop) — Q19/D22: the error is returned; no retry.
