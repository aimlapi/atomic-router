# Flow — LLM chat request

- **Trigger.** A client sends a chat request (`/v1/chat/completions`, `/v1/responses`,
  `/v1/messages`, … — the exact route table is Q8) to `ingress`.
- **Preconditions.** Configuration loaded; at least one provider module registered.

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant R as routing
    participant Cat as catalog
    participant T as translation
    participant H as provider_host
    participant P as provider module
    participant U as Upstream API
    participant Tel as telemetry

    C->>I: request in its native wire format
    I->>I: detect wire format · authenticate
    I->>R: target(identity, model)
    R->>Cat: lookup model
    Cat-->>R: provider · model · supported wire formats
    R-->>I: target
    Note over R: policy vocabulary and decision models — TBD Q2

    alt client format is spoken by the target provider
        Note over I,H: passthrough — body is not parsed
        I->>H: raw request bytes
        H->>P: invoke(bytes, credentials)
        P->>U: provider wire request
        U-->>P: response stream
        P-->>H: stream chunks
        H-->>I: stream chunks
        I-->>C: stream, untouched
    else formats differ
        I->>T: request + from/to formats
        T-->>I: translated request
        I->>H: translated bytes
        H->>P: invoke(bytes, credentials)
        P->>U: provider wire request
        U-->>P: response stream
        P-->>H: stream chunks
        H->>T: provider-format stream
        T-->>H: client-format stream
        H-->>I: stream chunks
        I-->>C: stream in client format
    end

    I-)Tel: request record
```

## Failure paths

- Upstream error, timeout, retry, fallback — TBD Q19.
- Provider module trap / missing capability — TBD Q19.

## Open

- Q2 (routing policy, decision models) · Q7 (passthrough rule) · Q8 (routes, model naming) ·
  Q9 (streaming/realtime) · Q19 (failure) · Q21 (does translation also modify the body?).
