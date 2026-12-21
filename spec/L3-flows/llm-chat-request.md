# Flow — LLM chat request

- **Trigger.** A client sends a chat request (`/v1/chat/completions`, `/v1/responses`,
  `/v1/messages`, …) to `ingress`.
- **Preconditions.** Configuration loaded; at least one provider module registered.
- **Boundary.** Normalized (D13): the client's wire format is decoded at the edge; a provider
  module never sees it.

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant I as ingress
    participant T as translation
    participant R as routing
    participant Cat as catalog
    participant H as provider_host
    participant P as provider module
    participant U as Upstream API
    participant Tel as telemetry

    C->>I: request in its native wire format
    I->>I: detect wire format · authenticate
    I->>T: decode(client wire format)
    T-->>I: normalized request (Switchyard)
    I->>R: target(identity, model name)
    R->>Cat: lookup model name
    Cat-->>R: providers that serve it
    R->>R: pick provider (policy)
    R-->>I: target — provider · model
    Note over R: judged policy — see router-judgement.md

    I->>H: normalized request
    H->>P: invoke(normalized request, credentials)
    P->>U: provider's own wire
    U-->>P: provider response stream
    P-->>H: normalized LlmResponseStream
    H-->>I: normalized stream
    I->>T: encode(client wire format)
    T-->>I: client-format stream
    I-->>C: stream in client format
    I-)Tel: request record
```

A policy that names a decision model judges the request first — its own flow:
[router-judgement.md](./router-judgement.md).

## Passthrough (D16)

Passthrough is the router's posture, not a lane: it validates nothing beyond what routing
needs, rewrites nothing, and returns whatever the provider module answers — success or error.
Anything a module exposes is reachable through the router API without the router learning its
schema.

## Failure paths

- The provider's own answer — success or error — is what the client gets (D16).
- Upstream timeout, retry, fallback — TBD Q19.
- Provider module trap / missing capability — TBD Q19.

## Open

- Q19 (failure) · Q24 (route-table payload) · Q25 (WIT world, stream shape) · Q26 (provider
  pinning) · Q27 (how judged routing is addressed) · Q28 (validating the router's own policy
  payload).
