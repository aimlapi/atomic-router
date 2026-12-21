# Flow — Tool run (catalog + run)

- **Trigger.** A caller lists the tool catalog or runs a tool by name.
- **Preconditions.** The tool is in `catalog`: some provider module exposes it (D12, D15).

```mermaid
sequenceDiagram
    autonumber
    participant A as Caller
    participant I as ingress
    participant Cat as catalog
    participant H as provider_host
    participant P as provider module
    participant T as Tool upstream

    A->>I: tool catalog request (any key — D15)
    I->>Cat: all tool manifests
    Cat-->>I: manifests
    I-->>A: ALL accumulated tools

    A->>I: run tool (name, input)
    I->>Cat: manifest by name
    Cat-->>I: provider module + manifest
    I->>H: run(module, tool, input)
    H->>P: run(tool, input)
    P->>T: tool's upstream call
    T-->>P: result or handle
    P-->>H: result or handle
    H-->>I: result or handle
    I-->>A: result (sync) or run handle (async — Q36)
```

## Open

- The tool API's routes and shapes, sync result vs async handle — Q36.
- Failure paths: the tool's error is the provider's answer (D16); timeouts — Q38.
